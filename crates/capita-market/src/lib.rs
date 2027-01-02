// Capita Money – capita-market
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

//! # capita-market
//!
//! The market of [Capita Money](https://capitamoney.com) without a central
//! server (`docs/adr/0090-market-offers.md`; rules diary 7, 13, 36, 42).
//!
//! - [`offer`]: one thing offered – a digital work, a tangible thing, work
//!   done online – with its photos, price and ways of delivery.
//! - [`shelf`]: everything one seller offers, named by hash and signed once
//!   with a key of their account. Create, change and end are the same act:
//!   a new version of the shelf.
//! - [`banned`]: what may not be sold (rule 13), as far as words show it.
//! - [`countries`]: what the law of one country bans.
//! - [`notice`]: an offer taken down by the team after a report.
//! - [`report`]: somebody reports an offer; the line in which reports wait.
//! - [`age`]: from what age an offer is fit to be seen.
//! - [`photo`]: what counts as a photo, and that it says nothing about where
//!   it was taken.
//! - [`catalog`]: the shelves a host or a phone holds.
//! - [`search`]: looking through them – on the phone, so nobody learns what
//!   somebody looks for.
//! - [`chain`]: what the market reads from the ledger: whether somebody may
//!   sell, whose a work is, whether an order is paid.
//! - [`order`]: what travels between buyer and seller about one purchase,
//!   sealed, bound to the 32 bytes the purchase carries on the ledger.
//! - `files`: which large files a host keeps for the offers (ADR 0130).
//! - [`net`]: hosts and phones exchanging all this.
//! - [`ticket`]: listening for a time (ADR 0154): the ring of keys a ticket
//!   opens, and the time that is left.
//! - [`hearing`]: the words of both sides of a quarrel, sealed to those who
//!   decide it (ADR 0196).
//! - [`phone`]: one phone's market, for the screens.
//! - `door`: the same with text in and out, for the app.
//!
//! The money is not here: buying, holding and releasing is the ledger's
//! (`pallet-capita-market`, ADR 0057).

#![forbid(unsafe_code)]

pub mod age;
pub mod banned;
mod bytes;
pub mod catalog;
pub mod chain;
pub mod countries;
#[cfg(feature = "door")]
pub mod door;
#[cfg(all(feature = "fs", not(target_family = "wasm")))]
pub mod files;
pub mod hearing;
pub mod net;
pub mod notice;
pub mod offer;
pub mod order;
pub mod phone;
pub mod photo;
pub mod report;
pub mod rules;
pub mod search;
pub mod shelf;
pub mod ticket;
pub mod word;

pub use rules::MarketRules;

use banned::Reason;

/// Why an offer, a shelf or an order does not count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Bytes that are not what the format describes.
    Malformed(&'static str),
    /// A field that is empty, too long or does not fit the others; which.
    Field(&'static str),
    /// The seller did not say that nothing banned is offered.
    NotDeclared,
    /// Banned (rule 13): why, and the word that shows it.
    Banned(Reason, String),
    /// Banned in this country (rule 13, [`countries`]).
    NotInCountry([u8; 2]),
    /// The signature does not hold.
    BadSignature,
    /// The key that signed is not one of the account's.
    KeyNotOnAccount,
    /// Not valid today.
    Expired,
    /// A newer version of the shelf is known.
    Outdated,
    /// More offers, or more bytes of photos, than one seller may show.
    TooMuch,
    /// The seller may not sell: not verified, a second account, locked,
    /// banned (rules 21, 27, 36).
    MayNotSell,
    /// The work is not in the registry as this seller's (rules 27, 28).
    NotRegistered,
    /// Taken down by the team, or by the seller, or changed since.
    Gone,
    /// The purchase on the ledger is not what was ordered.
    OtherPurchase(&'static str),
    /// The ledger knows no purchase for this order (yet).
    NotBought,
    /// The ledger cannot be read just now: neither yes nor no.
    NotNow,
    /// The market is closed (`market.open`).
    Closed,
    /// The host keeps as many sellers, or as many answers, as it can.
    Full,
    /// Something about a listening ticket ([`ticket`]), in one word.
    Ticket(&'static str),
}

impl Fault {
    /// A short name for the app, which has the words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Malformed(_) => "malformed",
            Self::Field(_) => "field",
            Self::NotDeclared => "not-declared",
            Self::Banned(..) => "banned",
            Self::NotInCountry(_) => "not-in-country",
            Self::BadSignature => "signature",
            Self::KeyNotOnAccount => "key",
            Self::Expired => "expired",
            Self::Outdated => "outdated",
            Self::TooMuch => "too-much",
            Self::MayNotSell => "may-not-sell",
            Self::NotRegistered => "not-registered",
            Self::Gone => "gone",
            Self::OtherPurchase(_) => "other-purchase",
            Self::NotBought => "not-bought",
            Self::NotNow => "not-now",
            Self::Closed => "closed",
            Self::Full => "full",
            Self::Ticket(_) => "ticket",
        }
    }

    /// What it is about: the field, the word, the part of the purchase.
    #[must_use]
    pub fn about(&self) -> String {
        match self {
            Self::Malformed(w) | Self::Field(w) | Self::OtherPurchase(w) | Self::Ticket(w) => {
                (*w).to_owned()
            }
            Self::Banned(reason, word) => format!("{}/{word}", reason.name()),
            Self::NotInCountry(c) => String::from_utf8_lossy(c).into_owned(),
            _ => String::new(),
        }
    }
}

impl core::fmt::Display for Fault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Fault {}

impl From<capita_chat::ChatError> for Fault {
    fn from(e: capita_chat::ChatError) -> Self {
        match e {
            capita_chat::ChatError::Malformed(what) => Self::Malformed(what),
            capita_chat::ChatError::Unreadable => Self::Malformed("sealed letter"),
            _ => Self::Malformed("letter"),
        }
    }
}

/// An account, as its 32 bytes.
pub type Account = [u8; 32];
/// The SHA-256 an offer or a photo is named by.
pub type Hash = [u8; 32];
