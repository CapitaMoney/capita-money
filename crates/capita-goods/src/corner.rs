// SPDX-License-Identifier: AGPL-3.0-only
//! The 1-cent corner (rule 37, ADR 0153): a ladder of prices.
//!
//! A seller has places. What stands on place *n* costs at most *n* cents;
//! the seller may ask for less. Everybody begins with a few places, and
//! every further person who buys opens the next one: so the number of works
//! grows with the people who want them, and junk stays at the bottom.
//!
//! Whoever has not shown an ID sells here and nowhere else (rule 36). Their
//! earnings wait for the ID ([`capita_core::escrow::Purchase::without_id`]).

use crate::GoodsError;
use capita_core::types::{Amount, Duration};

/// The most places a [`Shop`] can note.
pub const MOST_PLACES: u16 = 128;

/// The values of `market.corner.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerParams {
    /// Places everybody begins with.
    pub places: u16,
    /// Places at most, whoever bought.
    pub most: u16,
    /// What one place higher adds to the highest price.
    pub step: Amount,
    /// How long after a purchase the earnings wait for the seller's ID; then
    /// the buyer has the Capita back.
    pub show_id_within: Duration,
    /// Whether a seller without an ID must have proven an e-mail address.
    pub needs_email: bool,
}

impl CornerParams {
    /// The most the work on place `n` may cost.
    #[must_use]
    pub fn price(&self, n: u16) -> Amount {
        Amount::from_cents(self.step.cents().saturating_mul(u64::from(n)))
    }

    /// Checks that the values fit together.
    ///
    /// # Errors
    /// The first one that does not.
    pub fn validate(&self) -> Result<(), GoodsError> {
        if !(1..=MOST_PLACES).contains(&self.most) {
            return Err(GoodsError::InvalidParams("most: 1 to 128"));
        }
        if !(1..=self.most).contains(&self.places) {
            return Err(GoodsError::InvalidParams("places: 1 to most"));
        }
        if self.step.is_zero() {
            return Err(GoodsError::InvalidParams("step: at least one cent"));
        }
        if self.show_id_within.is_zero() {
            return Err(GoodsError::InvalidParams(
                "show_id_within: some time, not \"off\"",
            ));
        }
        Ok(())
    }
}

/// The places of one seller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
pub struct Shop {
    /// Which places are taken: the lowest bit is place 1.
    pub taken: u128,
    /// Different verified people who bought here.
    pub buyers: u16,
}

impl Shop {
    /// The highest place that is open.
    #[must_use]
    pub fn open(&self, rules: &CornerParams) -> u16 {
        rules.places.saturating_add(self.buyers).min(rules.most)
    }

    /// How many places are taken.
    #[must_use]
    pub const fn used(&self) -> u32 {
        self.taken.count_ones()
    }

    /// Takes the lowest free place, if one is open. So nobody climbs to a
    /// high price by leaving low places empty.
    pub fn take(&mut self, rules: &CornerParams) -> Option<u16> {
        let free = u16::try_from(self.taken.trailing_ones()).ok()?;
        if free >= self.open(rules) {
            return None;
        }
        self.taken |= Self::bit(free.checked_add(1)?);
        free.checked_add(1)
    }

    /// Place `n` is free again.
    pub fn give_back(&mut self, n: u16) {
        self.taken &= !Self::bit(n);
    }

    /// Whether place `n` is taken.
    #[must_use]
    pub fn has(&self, n: u16) -> bool {
        self.taken & Self::bit(n) != 0
    }

    /// Whether one more buyer would open a place.
    #[must_use]
    pub fn grows(&self, rules: &CornerParams) -> bool {
        self.open(rules) < rules.most
    }

    fn bit(n: u16) -> u128 {
        n.checked_sub(1)
            .and_then(|at| 1_u128.checked_shl(at.into()))
            .unwrap_or(0)
    }
}
