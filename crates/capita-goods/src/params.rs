// SPDX-License-Identifier: AGPL-3.0-only
//! The values of the goods rules (`[goods]` of a rules file).

use crate::{sanction::Ladder, GoodsError};
use capita_core::types::{Duration, Share};

/// The values of the goods rules, as the rules file states them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub struct GoodsParams {
    /// Length of one ban, in calendar months (the 17th to the 17th).
    pub ban_months: u8,
    /// Time without a violation after which the ladder starts again.
    pub reset_after: Duration,
    /// Compensation for the seller, as a multiple of the price.
    pub compensation_factor: u8,
    /// Reward for whoever finds a stolen work, as a multiple of the price.
    pub finder_reward_factor: u8,
    /// Downloads one sale gives; each one is the same personal copy.
    pub max_downloads: u8,
    /// Time an accused member has to answer before the decision.
    pub answer_time: Duration,
    /// Time the earnings of a newly registered work are held, so that a
    /// compensation is still possible.
    pub earnings_hold: Duration,
    /// Similarity of the text print from which an upload counts as the
    /// same work as a registered one.
    pub match_threshold: Share,
    /// Similarity of the picture print from which it counts as the same
    /// picture.
    pub image_threshold: Share,
    /// Time an offered work waits for the copyright check.
    pub check_within: Duration,
    /// Works of one seller waiting for the check or a decision, at most.
    pub open_offers: u32,
    /// Whether a member may report a registered work on the ledger.
    pub reports: bool,
    /// Reports of one finder waiting for a decision, at most.
    pub open_reports: u32,
    /// From this many wrong reports within [`GoodsParams::reset_after`] on,
    /// each brings a pause of [`GoodsParams::ban_months`].
    pub wrong_reports: u8,
    /// How long nobody can report a work that was found to be the seller's.
    pub report_again: Duration,
    /// How long somebody who was judged without a word of theirs may still
    /// object.
    pub late_objection: Duration,
    /// Packages one seller may register, at most. They stay for good: open
    /// sales ask for them.
    pub packages: u32,
    /// A buyer may give the licence away.
    pub gift: bool,
    /// A buyer may sell the licence on.
    pub resale: bool,
}

impl GoodsParams {
    /// The ladder of copyright violations (rules 27 and 28).
    #[must_use]
    pub const fn ladder(&self) -> Ladder {
        Ladder {
            ban_months: self.ban_months,
            reset_after: self.reset_after,
        }
    }

    /// Checks that the values fit together.
    pub fn validate(&self) -> Result<(), GoodsError> {
        if !(1..=12).contains(&self.ban_months) {
            return Err(GoodsError::InvalidParams("ban_months: 1 to 12"));
        }
        if self.reset_after.is_zero() {
            return Err(GoodsError::InvalidParams(
                "reset_after: some time, not \"off\"",
            ));
        }
        if self.max_downloads == 0 {
            return Err(GoodsError::InvalidParams("max_downloads: at least 1"));
        }
        if self.match_threshold.is_zero() {
            return Err(GoodsError::InvalidParams(
                "match_threshold: above 0 %, else every upload matches",
            ));
        }
        // two pictures that have nothing in common agree in half of the bits
        if self.image_threshold.ppm() <= Share::SCALE / 2 {
            return Err(GoodsError::InvalidParams(
                "image_threshold: above 50 %, else unlike pictures match",
            ));
        }
        if self.check_within.is_zero() || self.answer_time.is_zero() {
            return Err(GoodsError::InvalidParams(
                "check_within, answer_time: some time, not \"off\"",
            ));
        }
        if self.open_offers == 0 {
            return Err(GoodsError::InvalidParams("open_offers: at least one"));
        }
        if self.open_reports == 0 || self.wrong_reports == 0 {
            return Err(GoodsError::InvalidParams(
                "open_reports, wrong_reports: at least one",
            ));
        }
        if self.late_objection.is_zero() {
            return Err(GoodsError::InvalidParams(
                "late_objection: some time, not \"off\"",
            ));
        }
        if self.packages > 10_000 {
            return Err(GoodsError::InvalidParams("packages: at most 10000"));
        }
        if self.resale && !self.gift {
            return Err(GoodsError::InvalidParams(
                "resale needs gift: a resale moves the licence like a gift",
            ));
        }
        Ok(())
    }
}
