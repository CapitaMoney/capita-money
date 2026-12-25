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

//! Escrow: every sale is held until the goods are there (rule 42: owner
//! O17, O55; Claude defaults C54, C135; ADR 0057).
//!
//! The Capita stay in the buyer's account, locked: the buyer cannot spend
//! them, the seller sees that they are there. No third account ever holds
//! them, a refund moves nothing, and every held Capita ends in full with
//! the buyer or the seller.
//!
//! | Stage | What it waits for | If nothing happens |
//! |---|---|---|
//! | [`Stage::Waiting`] | the seller sends or hands over; after `send_within` the buyer may cancel | refund after `max_hold` |
//! | [`Stage::Sent`] | the buyer confirms or complains | paid after `release_digital` or `release_shipping` |
//! | [`Stage::Complained`] | the decider | refund after `max_hold` |
//! | [`Stage::Accepted`] | the end of the hold on a new work's earnings (rule 28), or a payment that could not be made (an account is locked) | paid then, or tried again |
//! | [`Stage::Paid`], [`Stage::Refunded`] | – | forgotten after `keep_ended` |
//!
//! One flow for all goods. Pick-up knows no "sent": the buyer confirms at
//! the handover (scans the seller's code). Pure: no clock, no ledger.

use crate::errors::ArithmeticError;
use crate::types::{AccountId, Amount, Duration, Timestamp};

/// The values of `market.escrow.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EscrowRules {
    /// From then on the buyer may cancel what was not sent.
    pub send_within: Duration,
    /// Digital goods: paid this long after the delivery without complaint.
    pub release_digital: Duration,
    /// Shipped goods: paid this long after "sent" without complaint.
    pub release_shipping: Duration,
    /// The longest a purchase that nobody sent, or a complaint nobody
    /// decided, is held; then the buyer has the Capita back.
    pub max_hold: Duration,
    /// How long an ended purchase stays readable (a shop looks it up).
    pub keep_ended: Duration,
}

/// How the goods reach the buyer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub enum Delivery {
    /// A download: "sent" once it is ready for the buyer.
    Digital,
    /// Handed over in person: the buyer's confirmation is the handover.
    PickUp,
    /// Sent by post.
    Shipping,
}

/// Where a purchase stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub enum Stage {
    /// Bought and held; not delivered yet.
    Waiting,
    /// Sent, or ready for download.
    Sent,
    /// The buyer complained in time.
    Complained,
    /// Due to the seller, and nobody can complain any more: the earnings
    /// of a new work are still held, the seller has not shown an ID yet, or
    /// an account is locked.
    Accepted,
    /// The seller has the Capita.
    Paid,
    /// The buyer has them back.
    Refunded,
}

impl Stage {
    /// Whether the Capita are held.
    #[must_use]
    pub const fn open(self) -> bool {
        !matches!(self, Self::Paid | Self::Refunded)
    }
}

/// What is known against the seller of a purchase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub enum Blame {
    /// Nothing.
    None,
    /// The buyer complained. Stays, also when the seller gives the Capita
    /// back before the decider spoke.
    Complaint,
    /// The decider found a violation; once per purchase.
    Violation,
}

/// One purchase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub struct Purchase {
    /// Who bought (the account then).
    pub buyer: AccountId,
    /// Who sells (the account then).
    pub seller: AccountId,
    /// What: the seller's 32 bytes for the thing, the same for every buyer.
    pub item: [u8; 32],
    /// The order it pays: 32 bytes the shop made for this one order.
    pub order: [u8; 32],
    /// The price, held in full.
    pub amount: Amount,
    /// How it is delivered.
    pub delivery: Delivery,
    /// Where it stands.
    pub stage: Stage,
    /// What is known against the seller.
    pub blame: Blame,
    /// When it was bought.
    pub bought: Timestamp,
    /// When this stage ends by itself.
    pub due: Timestamp,
}

/// What the decider says to a complaint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub enum Verdict {
    /// The buyer gets the Capita back.
    Refund,
    /// The seller gets them.
    Release,
}

/// What somebody does to a purchase, or time does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The seller: "sent", or "the download is ready".
    Send,
    /// The buyer: "received, all fine". Also ends a complaint.
    Confirm,
    /// The buyer: "something is wrong".
    Complain,
    /// The buyer: "it never came on its way".
    Cancel,
    /// The seller gives the Capita back.
    GiveBack,
    /// The decider's word.
    Decide(Verdict),
    /// The stage has run out.
    TimeUp,
}

/// Why a step was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscrowError {
    /// The purchase has ended.
    Ended,
    /// Not a step of this stage.
    WrongStage,
    /// Too early: the time for it has not come.
    TooEarly,
    /// Too late to complain: the purchase counts as accepted.
    TooLate,
    /// See [`ArithmeticError`].
    Arithmetic(ArithmeticError),
}

impl From<ArithmeticError> for EscrowError {
    fn from(e: ArithmeticError) -> Self {
        Self::Arithmetic(e)
    }
}

impl Purchase {
    /// A new purchase, held from `now`.
    ///
    /// # Errors
    /// Only on times beyond the calendar.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        buyer: AccountId,
        seller: AccountId,
        item: [u8; 32],
        order: [u8; 32],
        amount: Amount,
        delivery: Delivery,
        rules: &EscrowRules,
        now: Timestamp,
    ) -> Result<Self, EscrowError> {
        Ok(Self {
            buyer,
            seller,
            item,
            order,
            amount,
            delivery,
            stage: Stage::Waiting,
            blame: Blame::None,
            bought: now,
            due: now.checked_add(rules.max_hold)?,
        })
    }

    /// The purchase after `step`. `free_from`: until when the earnings of
    /// this work are held (rule 28); `None` for everything else.
    ///
    /// # Errors
    /// When the step does not fit the stage or the time.
    pub fn after(
        &self,
        step: Step,
        rules: &EscrowRules,
        free_from: Option<Timestamp>,
        now: Timestamp,
    ) -> Result<Self, EscrowError> {
        use Stage::{Accepted, Complained, Sent, Waiting};
        if !self.stage.open() {
            return Err(EscrowError::Ended);
        }
        let refund = || self.at(Stage::Refunded, now, rules.keep_ended);
        let pay = || match free_from {
            Some(free) if now < free => Ok(Self {
                stage: Accepted,
                due: free,
                ..*self
            }),
            _ => self.at(Stage::Paid, now, rules.keep_ended),
        };
        match (step, self.stage) {
            (Step::Send, Waiting) => match self.delivery {
                Delivery::Digital => self.at(Sent, now, rules.release_digital),
                Delivery::Shipping => self.at(Sent, now, rules.release_shipping),
                Delivery::PickUp => Err(EscrowError::WrongStage),
            },
            (Step::Confirm, Waiting | Sent | Complained) => pay(),
            (Step::Complain, Sent) if now < self.due => Ok(Self {
                blame: Blame::Complaint,
                ..self.at(Complained, now, rules.max_hold)?
            }),
            (Step::Complain, Sent) => Err(EscrowError::TooLate),
            (Step::Cancel, Waiting) if now < self.bought.checked_add(rules.send_within)? => {
                Err(EscrowError::TooEarly)
            }
            (Step::Cancel, Waiting) => refund(),
            (Step::GiveBack, _) => refund(),
            (Step::Decide(Verdict::Refund), Complained | Accepted) => refund(),
            (Step::Decide(Verdict::Release), Complained) => pay(),
            (Step::TimeUp, _) if now < self.due => Err(EscrowError::TooEarly),
            (Step::TimeUp, Waiting | Complained) => refund(),
            (Step::TimeUp, Sent) => pay(),
            (Step::TimeUp, Accepted) => pay(),
            _ => Err(EscrowError::WrongStage),
        }
    }

    /// The purchase when it should be paid now and the ledger refuses (the
    /// buyer or the seller is locked): the seller's word stands, and it is
    /// tried again, first after `wait`. Whoever locks an account wins nothing.
    ///
    /// # Errors
    /// Only on times beyond the calendar.
    pub fn unpaid(&self, wait: Duration, now: Timestamp) -> Result<Self, EscrowError> {
        self.at(Stage::Accepted, now, wait)
    }

    /// The purchase when it should be paid now and the seller has not shown
    /// an ID (rule 36: everyone can sell, only the verified receive). The
    /// Capita wait until `within` after the purchase; then the buyer has them
    /// back.
    ///
    /// # Errors
    /// Only on times beyond the calendar.
    pub fn without_id(
        &self,
        within: Duration,
        rules: &EscrowRules,
        now: Timestamp,
    ) -> Result<Self, EscrowError> {
        let until = self.bought.checked_add(within)?;
        if now < until {
            return Ok(Self {
                stage: Stage::Accepted,
                due: until,
                ..*self
            });
        }
        self.at(Stage::Refunded, now, rules.keep_ended)
    }

    /// How long to wait before the next try, after `tries` in vain: 1, 2,
    /// 4, 8 … days, at most a year. Who never comes back costs less and less
    /// work, and no sale is ever forgotten.
    #[must_use]
    pub fn patience(tries: u8) -> Duration {
        let days = 1_u64.checked_shl(tries.into()).unwrap_or(365).min(365);
        Duration::from_secs(days.saturating_mul(86_400))
    }

    /// The decider finds a violation of the seller: only where the buyer
    /// complained and has the Capita back, and once.
    ///
    /// # Errors
    /// [`EscrowError::WrongStage`] otherwise.
    pub fn violated(&self) -> Result<Self, EscrowError> {
        if self.stage != Stage::Refunded || self.blame != Blame::Complaint {
            return Err(EscrowError::WrongStage);
        }
        Ok(Self {
            blame: Blame::Violation,
            ..*self
        })
    }

    /// The same purchase in `stage` for `lasts` from `now`.
    fn at(&self, stage: Stage, now: Timestamp, lasts: Duration) -> Result<Self, EscrowError> {
        Ok(Self {
            stage,
            due: now.checked_add(lasts)?,
            ..*self
        })
    }
}
