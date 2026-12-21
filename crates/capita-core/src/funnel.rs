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

//! The funnel pattern (owner H3, `verification.md` §9.7; ADR 0046).
//!
//! Somebody who buys or rents accounts, or forces people, wants their
//! payouts: each of them passes almost all of every payout on to one
//! address. Payments are public (rules diary 23), so the pattern is visible
//! to anybody – and counted by the ledger itself, an open rule with no
//! staff and no server (rules diary 43).
//!
//! Per sending account the ledger keeps one small record, [`Pass`]: its
//! latest payout and where most of it went. Once a payout is passed on –
//! at least `pass_share` of it to one receiver within `pass_within` – the
//! receiver's count of such senders goes up by one; the sender's next
//! payout, or its end (a move to a new key, closing), takes it down again.
//! A receiver's count is thus the number of accounts whose latest payout it
//! received almost whole.
//!
//! The ledger only counts. Each sender's own app reads its record and the
//! count of its receiver and shows a private notice from
//! `funnel.notice_from` senders on, with the way to take the account back
//! (A5, A6). Nobody is punished: the senders are most likely the victims.
//!
//! Limits: one record per sender and one number per receiver, never a list
//! of pairs – so the receiver most of a payout went to is followed as one
//! candidate. A payment to another address that is larger than what the
//! candidate received so far becomes the new candidate. Who pays out in
//! pieces smaller than an earlier payment elsewhere, or spreads payouts over
//! many addresses, is not seen: the notice is a help for the person, not a
//! wall against the harvester.

use crate::errors::ArithmeticError;
use crate::types::{AccountId, Amount, Duration, Share, Timestamp};

/// The values of rule namespace `funnel` the ledger needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunnelRules {
    /// The part of a payout that, sent to one receiver, passes it on
    /// (`funnel.pass_share`; more than half).
    pub pass_share: Share,
    /// How long after a payout the payments to the receiver count
    /// (`funnel.pass_within`).
    pub pass_within: Duration,
}

/// What the ledger keeps of one sending account: its latest payout and
/// where most of it went.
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
pub struct Pass {
    /// The latest payout.
    pub payout: Amount,
    /// When it was paid out.
    pub at: Timestamp,
    /// The receiver most of it went to so far, if any.
    pub to: Option<AccountId>,
    /// What `to` received of it.
    pub sent: Amount,
    /// The payout was passed on to `to`: the account counts at `to`.
    pub passed: bool,
}

/// A change of a sender's record and of the counts of receivers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The record from now on: `None` deletes it.
    pub pass: Option<Pass>,
    /// The receiver whose count goes up by one.
    pub add: Option<AccountId>,
    /// The receiver whose count goes down by one.
    pub remove: Option<AccountId>,
}

/// The receiver an ending record counted at, if it counted.
fn counted_at(old: Option<&Pass>) -> Option<AccountId> {
    old.filter(|p| p.passed).and_then(|p| p.to)
}

/// A payout of `amount` to the account at `now`: a new record. The account
/// no longer counts where its previous payout went. `None` if the payout
/// is nothing (no change).
#[must_use]
pub fn paid_out(old: Option<&Pass>, amount: Amount, now: Timestamp) -> Option<Step> {
    if amount.is_zero() {
        return None;
    }
    Some(Step {
        pass: Some(Pass {
            payout: amount,
            at: now,
            to: None,
            sent: Amount::from_cents(0),
            passed: false,
        }),
        add: None,
        remove: counted_at(old),
    })
}

/// A payment of `amount` from the account to `to` at `now`. `None` if it
/// changes nothing: no payout yet, the payout already passed on, the time
/// for it over, or a payment smaller than what the candidate received.
pub fn paid(
    old: Option<&Pass>,
    to: AccountId,
    amount: Amount,
    now: Timestamp,
    rules: &FunnelRules,
) -> Result<Option<Step>, ArithmeticError> {
    let Some(old) = old else { return Ok(None) };
    let end = old.at.checked_add(rules.pass_within)?;
    if old.passed || amount.is_zero() || now > end {
        return Ok(None);
    }
    let mut pass = *old;
    if pass.to == Some(to) {
        pass.sent = pass.sent.checked_add(amount)?;
    } else if amount > pass.sent {
        pass.to = Some(to);
        pass.sent = amount;
    } else {
        return Ok(None);
    }
    // At least one cent: a share of a tiny payout rounds down to nothing.
    let needed = rules.pass_share.of(pass.payout)?.max(Amount::from_cents(1));
    let add = if pass.sent >= needed {
        pass.passed = true;
        pass.to
    } else {
        None
    };
    Ok(Some(Step {
        pass: Some(pass),
        add,
        remove: None,
    }))
}

/// The account is gone – moved to a new key, or closed: its record ends
/// and it no longer counts.
#[must_use]
pub fn gone(old: Option<&Pass>) -> Option<Step> {
    old.map(|old| Step {
        pass: None,
        add: None,
        remove: counted_at(Some(old)),
    })
}
