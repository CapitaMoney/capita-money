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

//! The age ladder with two use signals (rule 4, owner O-V5; ADR 0050):
//! the payout formula `age-ladder`.
//!
//! Every birthday pays the **dose step** × the own years of age, whatever
//! the market sold: 1, later 2, 3, at most 4 Capita per year of age. Once
//! a year, on the step date, two signals about the **use** of the Capita
//! already paid decide whether the step rises:
//!
//! - **too many**: of the Capita paid by birthdays in the last
//!   `window_days` days, more than `unspent_hold_above` still lie unused →
//!   the step holds;
//! - **too few**: of the members who buy or give, more than
//!   `empty_rise_above` have less than `empty_below` of their last payout
//!   left → the step rises by `rise`, up to `max`.
//!
//! Both at once: hold. Neither: hold. Fewer than `min_active_members`
//! active members: hold – so few people say little. The step never falls.
//! It is decided only after it has stood for a whole window: the signals
//! then speak about payouts of this step, not of the one before.
//!
//! **Active** is a member who fetched a birthday payout within the window:
//! a sign of life by the own key. The host keeps one [`UseRecord`] per
//! member and the sums ([`UseCounts`]) by the day of the last payout, so
//! that a change of one balance changes one record and one sum, and whoever
//! stays away longer than the window drops out by itself.

use core::cmp::min;

use crate::errors::{ArithmeticError, CoreError};
use crate::params::{DoseParams, IssuanceParams};
use crate::types::{mul_div, Amount, Balance, Date, Factor, Share, WeightedYears};

use super::schedule;

/// Most days the signals may look back (`window_days`): a member has one
/// payout a year, and the steps are decided a year apart.
pub const MAX_WINDOW_DAYS: u16 = 365;

/// What the members whose last birthday payout fell on one day do with it;
/// or the sum over the days of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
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
pub struct UseCounts {
    /// Members counted.
    pub members: u32,
    /// What their last payouts brought them.
    pub paid: Amount,
    /// Of `paid`, what still lies unused in their wallets.
    pub unspent: Amount,
    /// Members who paid somebody since the payout before the last.
    pub buyers: u32,
    /// Of `buyers`, those with a nearly empty wallet.
    pub empty: u32,
}

impl UseCounts {
    /// The sum of two counts.
    pub fn plus(self, other: Self) -> Result<Self, CoreError> {
        let add = |a: u32, b: u32| a.checked_add(b).ok_or(ArithmeticError::Overflow);
        Ok(Self {
            members: add(self.members, other.members)?,
            paid: self.paid.checked_add(other.paid)?,
            unspent: self.unspent.checked_add(other.unspent)?,
            buyers: add(self.buyers, other.buyers)?,
            empty: add(self.empty, other.empty)?,
        })
    }

    /// These counts without `other`, which is part of them.
    pub fn minus(self, other: Self) -> Result<Self, CoreError> {
        let sub = |a: u32, b: u32| a.checked_sub(b).ok_or(ArithmeticError::Underflow);
        Ok(Self {
            members: sub(self.members, other.members)?,
            paid: self.paid.checked_sub(other.paid)?,
            unspent: self.unspent.checked_sub(other.unspent)?,
            buyers: sub(self.buyers, other.buyers)?,
            empty: sub(self.empty, other.empty)?,
        })
    }

    /// The share of `paid` that lies unused; zero while nothing was paid.
    #[must_use]
    pub fn unspent_share(&self) -> Share {
        share_of(self.unspent.cents(), self.paid.cents())
    }

    /// The share of `buyers` with a nearly empty wallet; zero without
    /// buyers.
    #[must_use]
    pub fn empty_share(&self) -> Share {
        share_of(u64::from(self.empty), u64::from(self.buyers))
    }
}

/// `part` ÷ `whole`, rounded down to a millionth; `part` is a part of it.
fn share_of(part: u64, whole: u64) -> Share {
    mul_div(part, u64::from(Share::SCALE), whole)
        .ok()
        .and_then(|ppm| u32::try_from(ppm).ok())
        .and_then(|ppm| Share::from_ppm(ppm).ok())
        .unwrap_or(Share::ZERO)
}

/// What one member does with the last birthday payout.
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
pub struct UseRecord {
    /// The day the last payout was fetched, days since 1970-01-01: the day
    /// this member is counted under.
    pub day: u32,
    /// Paid somebody since the last payout.
    pub spent: bool,
    /// Paid somebody between the last payout and the one before.
    pub spent_before: bool,
    /// What this member adds to the counts of `day`.
    pub counted: UseCounts,
}

impl UseRecord {
    /// The first payout of a member. It carries the welcome gift, no
    /// year's payout to measure, so it counts nothing yet.
    #[must_use]
    pub fn first(day: u32) -> Self {
        Self {
            day,
            spent: false,
            spent_before: false,
            counted: UseCounts::default(),
        }
    }

    /// A payout of `paid` fetched on `day`; `balance` afterwards.
    pub fn paid(
        self,
        rules: &DoseParams,
        day: u32,
        paid: Amount,
        balance: Balance,
    ) -> Result<Self, CoreError> {
        Self {
            day,
            spent: false,
            spent_before: self.spent,
            counted: UseCounts {
                members: 1,
                paid,
                ..UseCounts::default()
            },
        }
        .counted_at(rules, balance)
    }

    /// The balance is `balance` now; `spent`: because the member paid
    /// somebody.
    pub fn moved(
        self,
        rules: &DoseParams,
        balance: Balance,
        spent: bool,
    ) -> Result<Self, CoreError> {
        Self {
            spent: self.spent || spent,
            ..self
        }
        .counted_at(rules, balance)
    }

    /// Counts the record anew at `balance`. Unspent is what is left, at
    /// most the payout: what a member earned on top is not issued twice.
    /// Handing the same Capita around in a circle changes nothing here.
    fn counted_at(mut self, rules: &DoseParams, balance: Balance) -> Result<Self, CoreError> {
        let paid = self.counted.paid;
        if self.counted.members == 0 {
            return Ok(self);
        }
        let left = balance.positive_part();
        let buyer = self.spent || self.spent_before;
        let empty = buyer && left < rules.empty_below.of(paid)?;
        self.counted = UseCounts {
            members: 1,
            paid,
            unspent: min(left, paid),
            buyers: u32::from(buyer),
            empty: u32::from(empty),
        };
        Ok(self)
    }
}

/// What the two signals say.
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
pub enum Signal {
    /// Fewer active members than the signals need: hold.
    TooFewMembers,
    /// Too many: most of what was paid lies unused. Hold, also when many
    /// wallets are empty at the same time.
    Unused,
    /// Too few: many who buy have run empty. Step up.
    Empty,
    /// Neither: hold.
    Quiet,
}

/// Reads the two signals.
#[must_use]
pub fn signal(rules: &DoseParams, used: &UseCounts) -> Signal {
    if used.members < rules.min_active_members {
        Signal::TooFewMembers
    } else if used.unspent_share() > rules.unspent_hold_above {
        Signal::Unused
    } else if used.empty_share() > rules.empty_rise_above {
        Signal::Empty
    } else {
        Signal::Quiet
    }
}

/// Where the ladder stands.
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
pub struct DoseStep {
    /// Capita per year of age.
    pub amount: Amount,
    /// The day it began, days since 1970-01-01.
    pub since: u32,
}

impl DoseStep {
    /// The first step, on the day the ladder comes into force.
    #[must_use]
    pub fn first(rules: &DoseParams, day: u32) -> Self {
        Self {
            amount: rules.start,
            since: day,
        }
    }

    /// Whether the step is decided anew on `date` (`day` as a number): the
    /// step date, once the step has stood for a whole window; never while
    /// the signals are off.
    #[must_use]
    pub fn is_due(&self, rules: &DoseParams, date: Date, day: u32) -> bool {
        rules.signals
            && (date.month(), date.day()) == (rules.step_month, rules.step_day)
            && day.saturating_sub(self.since) >= u32::from(rules.window_days)
    }

    /// The step after `signal`: one `rise` up if it says so, at most
    /// `max`; never lower than before, whatever the rules say by now.
    pub fn after(self, rules: &DoseParams, signal: Signal, day: u32) -> Result<Self, CoreError> {
        if signal != Signal::Empty {
            return Ok(self);
        }
        let amount = min(self.amount.checked_add(rules.rise)?, rules.max);
        if amount <= self.amount {
            return Ok(self);
        }
        Ok(Self { amount, since: day })
    }
}

/// Years of a person of `age` on the ladder: the own age, or with the
/// working-age lid switched on at most the lid of the group; × the weight
/// of the group; × `elderly_factor` from pension age on.
pub fn ladder_weight(rules: &IssuanceParams, age: u16) -> Result<WeightedYears, CoreError> {
    let groups = &rules.age_group;
    let years = if rules.dose.working_age_lid {
        schedule::age_weight(groups, age)?
    } else {
        times(
            WeightedYears::from_years(u64::from(age))?,
            schedule::age_group(groups, age).group_weight,
        )?
    };
    if age >= groups.pension_from_age {
        times(years, rules.dose.elderly_factor)
    } else {
        Ok(years)
    }
}

fn times(years: WeightedYears, factor: Factor) -> Result<WeightedYears, CoreError> {
    Ok(WeightedYears::from_millionths(mul_div(
        years.millionths(),
        u64::from(factor.ppm()),
        u64::from(Factor::SCALE),
    )?))
}
