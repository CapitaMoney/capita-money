// SPDX-License-Identifier: AGPL-3.0-only
//! Whoever reports stolen works (rule 28, ADR 0192): a wrong report earns
//! nothing, and repeated ones bring a pause.
//!
//! The pause stops reports only. Selling, buying, chat and Capita go on.

use crate::{calendar::add_months, GoodsError, GoodsParams};
use capita_core::types::Timestamp;

/// What the ledger remembers of a finder.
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
pub struct Finder {
    /// Reports waiting for a decision.
    pub open: u32,
    /// Wrong ones, until [`GoodsParams::reset_after`] has passed since the
    /// last.
    pub wrong: u8,
    /// When the last wrong one was decided.
    pub last: Option<Timestamp>,
    /// No report before then.
    pub paused_until: Option<Timestamp>,
}

impl Finder {
    /// Whether they may not report at `now`.
    #[must_use]
    pub fn paused(&self, now: Timestamp) -> bool {
        self.paused_until.is_some_and(|until| now < until)
    }

    /// The finder after a report was found wrong at `now`.
    ///
    /// # Errors
    /// Only on times beyond the calendar.
    pub fn was_wrong(&self, rules: &GoodsParams, now: Timestamp) -> Result<Self, GoodsError> {
        let counts = match self.last {
            Some(last) => {
                now.duration_since(last).map_err(|_| GoodsError::Clock)? < rules.reset_after
            }
            None => false,
        };
        let wrong = if counts { self.wrong } else { 0 }.saturating_add(1);
        let paused_until = if wrong >= rules.wrong_reports {
            // like the bans of the ladder: one after the other
            let from = self.paused_until.map_or(now, |until| until.max(now));
            Some(add_months(from, rules.ban_months)?)
        } else {
            self.paused_until
        };
        Ok(Self {
            open: self.open,
            wrong,
            last: Some(now),
            paused_until,
        })
    }
}
