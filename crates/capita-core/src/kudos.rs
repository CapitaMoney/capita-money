// Capita Money – capita-core
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! Kudos reserved for somebody without an account (rule 38: owner O106 –
//! O108, Claude defaults C108/C109; ADR 0048).
//!
//! A member gives kudos to a site, a creator or a service that has no
//! account yet. The Capita stay in the giver's account, locked: the giver
//! cannot spend them, so the promise is not empty. When the receiver joins
//! and claims them, they move; unclaimed after `kudos.reserve_for` (90
//! days) the lock simply ends – they were never anywhere else.
//!
//! What the chain knows of the receiver: nothing. A reservation is keyed by
//! a one-time Ed25519 key the giver's app makes; its secret half travels
//! only in the giver's own mail to the receiver. Whoever claims signs
//! [`claim_message`] – the key and the receiving account – with it, so a
//! claim seen on its way to the chain cannot be redirected to another
//! account. A guessable key (a hash of the site's address) would tell
//! everybody who got kudos and prove nothing about who owns the site.
//!
//! Per giver the ledger keeps a short list of open reservations, at most
//! `kudos.max_open`. Expired ones stop counting at once and are dropped the
//! next time the list is written.

use alloc::vec::Vec;

use crate::errors::ArithmeticError;
use crate::types::{AccountId, Amount, Duration, Timestamp};

/// Words in front of every signed claim: a signature for something else
/// never counts as one.
pub const CLAIM_CONTEXT: &[u8; 18] = b"capita kudos claim";

/// Bytes of [`claim_message`].
pub const CLAIM_MESSAGE_LEN: usize = 18 + 32 + 32;

/// The values of rule namespace `kudos` the ledger needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KudosRules {
    /// How long kudos stay reserved for their receiver (`kudos.reserve_for`).
    pub reserve_for: Duration,
    /// Most open reservations of one giver (`kudos.max_open`).
    pub max_open: u32,
}

/// One reservation: who may claim (the one-time key), how much, until when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub struct Reservation {
    /// The public half of the one-time key.
    pub key: [u8; 32],
    /// The Capita reserved.
    pub amount: Amount,
    /// The first moment they are no longer reserved.
    pub until: Timestamp,
}

impl Reservation {
    /// Whether it still holds at `now`.
    #[must_use]
    pub fn live(&self, now: Timestamp) -> bool {
        now < self.until
    }
}

/// Why a reservation or a claim was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KudosError {
    /// Nothing to reserve: the amount is zero.
    NothingToReserve,
    /// The giver's free Capita do not cover the amount.
    NotEnough,
    /// The giver has `max_open` reservations open.
    TooMany,
    /// No reservation under that key.
    NotReserved,
    /// The reservation has ended: unclaimed in time.
    Expired,
    /// See [`ArithmeticError`].
    Arithmetic(ArithmeticError),
}

impl From<ArithmeticError> for KudosError {
    fn from(e: ArithmeticError) -> Self {
        Self::Arithmetic(e)
    }
}

/// The bytes the receiver signs with the one-time key to claim into
/// `receiver`.
#[must_use]
pub fn claim_message(key: &[u8; 32], receiver: &AccountId) -> [u8; CLAIM_MESSAGE_LEN] {
    let mut out = [0u8; CLAIM_MESSAGE_LEN];
    let (context, rest) = out.split_at_mut(CLAIM_CONTEXT.len());
    let (k, r) = rest.split_at_mut(32);
    context.copy_from_slice(CLAIM_CONTEXT);
    k.copy_from_slice(key);
    r.copy_from_slice(&receiver.0);
    out
}

/// What the open reservations of a giver hold back at `now`.
///
/// # Errors
/// Only on sums beyond all money.
pub fn held(open: &[Reservation], now: Timestamp) -> Result<Amount, ArithmeticError> {
    open.iter()
        .filter(|r| r.live(now))
        .try_fold(Amount::ZERO, |sum, r| sum.checked_add(r.amount))
}

/// A giver's list after a change, and the keys that left it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// The open reservations from now on.
    pub open: Vec<Reservation>,
    /// Keys no longer reserved: ended, claimed, or dropped.
    pub gone: Vec<[u8; 32]>,
}

/// Splits `open` into the live reservations and the keys of the ended ones.
fn tidy(open: &[Reservation], now: Timestamp) -> Change {
    let (live, ended): (Vec<_>, Vec<_>) = open.iter().partition(|r| r.live(now));
    Change {
        open: live,
        gone: ended.iter().map(|r| r.key).collect(),
    }
}

/// Reserves `amount` under `key` for `reserve_for` from `now`. `free` is
/// what the giver can still spend: the balance less every hold, the open
/// reservations included. Ended reservations leave the list.
///
/// The caller makes sure `key` is not in use anywhere.
///
/// # Errors
/// [`KudosError::NothingToReserve`], [`KudosError::NotEnough`],
/// [`KudosError::TooMany`], or an overflow of the time.
pub fn reserve(
    open: &[Reservation],
    key: [u8; 32],
    amount: Amount,
    free: Amount,
    now: Timestamp,
    rules: KudosRules,
) -> Result<Change, KudosError> {
    if amount.is_zero() {
        return Err(KudosError::NothingToReserve);
    }
    if amount > free {
        return Err(KudosError::NotEnough);
    }
    let mut change = tidy(open, now);
    if change.open.len() >= rules.max_open as usize {
        return Err(KudosError::TooMany);
    }
    let until = now.checked_add(rules.reserve_for)?;
    change.open.push(Reservation { key, amount, until });
    Ok(change)
}

/// Takes the reservation under `key` out of `open` to be claimed: the
/// amount, and the list without it and without ended ones.
///
/// # Errors
/// [`KudosError::NotReserved`], or [`KudosError::Expired`] once it ended.
pub fn claim(
    open: &[Reservation],
    key: &[u8; 32],
    now: Timestamp,
) -> Result<(Amount, Change), KudosError> {
    let found = open
        .iter()
        .find(|r| r.key == *key)
        .ok_or(KudosError::NotReserved)?;
    if !found.live(now) {
        return Err(KudosError::Expired);
    }
    let amount = found.amount;
    let mut change = tidy(open, now);
    change.open.retain(|r| r.key != *key);
    change.gone.push(*key);
    Ok((amount, change))
}

/// The list of an account a giver moved to (a new key after a lost one):
/// its own reservations, then the moved ones, at most `max_open`; ended
/// ones and what does not fit leave (their Capita are free again).
#[must_use]
pub fn merge(into: &[Reservation], from: &[Reservation], now: Timestamp, max_open: u32) -> Change {
    let mut change = tidy(into, now);
    let moved = tidy(from, now);
    change.gone.extend(moved.gone);
    for r in moved.open {
        if change.open.len() < max_open as usize {
            change.open.push(r);
        } else {
            change.gone.push(r.key);
        }
    }
    change
}
