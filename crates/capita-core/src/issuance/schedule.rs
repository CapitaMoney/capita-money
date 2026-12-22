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

//! The payout schedule (rule 4 v0.41, ADR 0036): how many Capita may come
//! into being, and who receives them.
//!
//! Every Capita comes out of the **uncovered room**: market revenue of the
//! last 365 days (paid sales between members) minus every Capita in
//! circulation. So each Capita stays covered by a year of real sales.
//!
//! Every day the host counts the **live numbers** ([`live_numbers`]):
//!
//! - `uncovered_room` = max(0, `market_revenue_last_365_days` ÷
//!   `backing_target` − `capita_in_circulation`);
//! - `total_age_weight` = the age weights of all verified members, plus the
//!   expected new members at the average weight;
//! - `distribution_baseline` = `uncovered_room` ÷ `total_age_weight`,
//!   rounded down to the step: what the market could pay per weighted year
//!   of age today;
//! - `payout_ceiling` = the lowest baseline of the last `hold_days` days,
//!   never below `start`, never above `max`.
//!
//! Paid per weighted year = min(baseline, ceiling): a drought pays the
//! (lower) baseline, possibly 0; above the ceiling the rest stays unissued.
//! A person receives on each birthday that day's amount times the own
//! [`age_weight`], at most the yearly cap of the own age group
//! ([`birthday_payout`]); once, at the first verification, the
//! [`welcome_gift`].
//!
//! With the payout formula `age-ladder` a weighted year pays the step of
//! the ladder instead ([`super::dose`], ADR 0050).
//!
//! The functions here are the formulas of the first named implementation
//! of each open formula (ADR 0036). Which one is in force the rules name
//! (`issuance.<formula>.policy`, [`crate::issuance::policy`], ADR 0037):
//! the host calls [`live_numbers`] and the methods of [`IssuanceParams`]
//! (`weight_of_age`, `birthday_payout`, `welcome_gift`), which pick it.
//!
//! Pure arithmetic: the host keeps the counters and the record of past
//! days, the core says what follows from them. Anyone can recompute every
//! number from the public chain.

use core::cmp::{max, min};

use crate::errors::{ArithmeticError, CoreError};
use crate::params::{AgeGroup, AgeGroups, IssuanceParams, PayoutCeilingParams, YearlyCap};
use crate::params::{BaselineParams, WelcomeParams};
use crate::types::{mul_div, Amount, CountryCode, Factor, WeightedYears};

/// Days of market revenue counted: the sales of the last 365 days, today
/// included (owner O33). Part of the definition of
/// `market_revenue_last_365_days`, hence not a dial.
pub const REVENUE_DAYS: u32 = 365;

/// Days an unverified account counts as an expected new member after it
/// joined: the last 12 months (owner O30). Part of the definition of
/// `expected_new_members`, hence not a dial.
pub const EXPECTED_MEMBER_DAYS: u32 = 365;

/// How the distribution baseline moved since the day before: the arrow
/// ▲ ▼ of the dashboard (O28).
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
pub enum BaselineChange {
    /// No change (or no day before).
    #[default]
    Same,
    /// Up by this much.
    Rise(Amount),
    /// Down by this much.
    Fall(Amount),
}

/// What the host counts and hands in to close a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DayCounts {
    /// Verified members (with a date of birth), +1 for each.
    pub verified_members: u64,
    /// Unverified accounts that joined in the last 12 months.
    pub expected_new_members: u64,
    /// Sum of the age weights of the verified members, at their age today.
    pub weight_of_verified_members: WeightedYears,
    /// Paid sales between members in the last 365 days.
    pub market_revenue_last_365_days: Amount,
    /// All issued Capita: payouts, seeds, bought Capita, minus what was
    /// burnt.
    pub capita_in_circulation: Amount,
    /// The step of the age ladder today ([`super::dose`]), if the host
    /// keeps one; `None`: the ladder is at its start.
    pub dose_step: Option<Amount>,
}

/// The live numbers of one day (ADR 0036; spec `payout-variables.md`).
/// Nobody sets them: the chain counts them.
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
pub struct LiveNumbers {
    /// Verified members.
    pub verified_members: u64,
    /// Unverified accounts that joined in the last 12 months.
    pub expected_new_members: u64,
    /// Paid sales between members, last 365 days.
    pub market_revenue_last_365_days: Amount,
    /// All issued Capita.
    pub capita_in_circulation: Amount,
    /// How many new Capita may come.
    pub uncovered_room: Amount,
    /// Age weights of the members plus the expected new members.
    pub total_age_weight: WeightedYears,
    /// What the market could pay per weighted year of age today.
    pub distribution_baseline: Amount,
    /// The most anyone may get per weighted year of age today.
    pub payout_ceiling: Amount,
    /// Rise or fall of the baseline since the day before.
    pub distribution_baseline_change: BaselineChange,
    /// The step of the age ladder, while the payout formula `age-ladder`
    /// is in force: then a weighted year pays this, whatever the market
    /// covers.
    pub dose_step: Option<Amount>,
}

impl LiveNumbers {
    /// What one weighted year of age is paid today.
    #[must_use]
    pub fn paid_per_weighted_year(&self) -> Amount {
        self.dose_step.unwrap_or_else(|| {
            paid_per_weighted_year(self.distribution_baseline, self.payout_ceiling)
        })
    }
}

/// `uncovered_room` = max(0, `market_revenue_last_365_days` ÷
/// `backing_target` − `capita_in_circulation`): how many new Capita may
/// come (owner O33).
pub fn uncovered_room(
    rules: &BaselineParams,
    market_revenue_last_365_days: Amount,
    capita_in_circulation: Amount,
) -> Result<Amount, CoreError> {
    let covered = mul_div(
        market_revenue_last_365_days.cents(),
        u64::from(Factor::SCALE),
        u64::from(rules.backing_target.ppm()),
    )?;
    Ok(Amount::from_cents(
        covered.saturating_sub(capita_in_circulation.cents()),
    ))
}

/// The age group a person of `age` belongs to.
#[must_use]
pub fn age_group(groups: &AgeGroups, age: u16) -> &AgeGroup {
    if age >= groups.pension_from_age {
        &groups.pension
    } else if age >= groups.working_from_age {
        &groups.working
    } else {
        &groups.kids
    }
}

/// `age_weight` of a person: kids by age × kids weight, working age
/// min(age, `age_lid`) × working weight, pension age by age × pension
/// weight (rule 4 v0.41). In general: min(age, lid of the group) × group
/// weight.
pub fn age_weight(groups: &AgeGroups, age: u16) -> Result<WeightedYears, CoreError> {
    let group = age_group(groups, age);
    let counted = group.age_lid.map_or(age, |lid| min(age, lid));
    let millionths = u64::from(counted)
        .checked_mul(u64::from(group.group_weight.ppm()))
        .ok_or(ArithmeticError::Overflow)?;
    Ok(WeightedYears::from_millionths(millionths))
}

/// `total_age_weight` = the age weights of the verified members +
/// `expected_new_members` × their average age weight (owner O30). Without
/// any verified member there is no average: the expected count nothing.
pub fn total_age_weight(
    weight_of_verified_members: WeightedYears,
    verified_members: u64,
    expected_new_members: u64,
) -> Result<WeightedYears, CoreError> {
    if verified_members == 0 {
        return Ok(weight_of_verified_members);
    }
    let expected = mul_div(
        weight_of_verified_members.millionths(),
        expected_new_members,
        verified_members,
    )?;
    Ok(weight_of_verified_members.checked_add(WeightedYears::from_millionths(expected))?)
}

/// `amount` rounded down to a whole number of `step`s.
fn round_down(amount: Amount, step: Amount) -> Amount {
    let cents = amount.cents();
    let rest = cents.checked_rem(step.cents()).unwrap_or(0);
    Amount::from_cents(cents.saturating_sub(rest))
}

/// `distribution_baseline` = `uncovered_room` ÷ `total_age_weight`,
/// rounded down to the step (owner O30, O32): what the market could pay
/// per weighted year of age. Zero while nobody counts.
pub fn distribution_baseline(
    rules: &BaselineParams,
    uncovered_room: Amount,
    total_age_weight: WeightedYears,
) -> Result<Amount, CoreError> {
    if total_age_weight.is_zero() {
        return Ok(Amount::ZERO);
    }
    let cents = mul_div(
        uncovered_room.cents(),
        WeightedYears::SCALE,
        total_age_weight.millionths(),
    )?;
    Ok(round_down(Amount::from_cents(cents), rules.step))
}

/// The lowest of the last `hold_days` baselines. `baselines`: one per day,
/// oldest first, today last. A day before the record began counts as 0:
/// a young chain keeps the lowest ceiling until it has `hold_days` days.
#[must_use]
pub fn lowest_baseline(baselines: &[Amount], hold_days: u16) -> Amount {
    let hold = usize::from(hold_days);
    if hold == 0 || baselines.len() < hold {
        return Amount::ZERO;
    }
    baselines
        .iter()
        .rev()
        .take(hold)
        .copied()
        .min()
        .unwrap_or(Amount::ZERO)
}

/// `payout_ceiling` = the lowest baseline of the last `hold_days` days
/// (the highest level the market covered on every one of them), never
/// below `start`, never above `max` (owner O34, C33). It falls after a
/// drought and must be earned again.
#[must_use]
pub fn payout_ceiling(rules: &PayoutCeilingParams, lowest_baseline: Amount) -> Amount {
    min(max(lowest_baseline, rules.start), rules.max)
}

/// Paid per weighted year of age = min(baseline, ceiling): not enough
/// revenue pays the baseline (drought share, may be 0); above the ceiling
/// the rest stays unissued.
#[must_use]
pub fn paid_per_weighted_year(distribution_baseline: Amount, payout_ceiling: Amount) -> Amount {
    min(distribution_baseline, payout_ceiling)
}

/// The yearly cap of a person of `age` living in `residence`: the GNI per
/// person of that country (unknown or unproven: the default, the lowest
/// in the world), or the lowered cap of the group when lower.
#[must_use]
pub fn yearly_cap(rules: &IssuanceParams, age: u16, residence: Option<CountryCode>) -> Amount {
    let gni = rules.gni.of(residence);
    match age_group(&rules.age_group, age).yearly_cap {
        YearlyCap::Gni => gni,
        YearlyCap::Lowered(cap) => min(cap, gni),
    }
}

/// `birthday_payout` = min(`paid_per_weighted_year` × `age_weight`,
/// `yearly_cap`), with the amount of the birthday itself (owner O32).
/// Above the cap: not issued.
pub fn birthday_payout(
    rules: &IssuanceParams,
    age: u16,
    residence: Option<CountryCode>,
    paid_per_weighted_year: Amount,
) -> Result<Amount, CoreError> {
    let weight = age_weight(&rules.age_group, age)?;
    let cents = mul_div(
        paid_per_weighted_year.cents(),
        weight.millionths(),
        WeightedYears::SCALE,
    )?;
    Ok(min(
        Amount::from_cents(cents),
        yearly_cap(rules, age, residence),
    ))
}

/// `welcome_gift` = the seed (owner O35: 1 Capita), or what one weighted
/// year is paid that day when that is more (O30 example: baseline 1.23 →
/// newcomers get 1.23). Claude reading: "the baseline" as paid, under the
/// ceiling – the ceiling is the most anyone may get.
#[must_use]
pub fn welcome_gift(rules: &WelcomeParams, paid_per_weighted_year: Amount) -> Amount {
    max(rules.seed, paid_per_weighted_year)
}

/// The rise or fall from `before` to `now`.
#[must_use]
pub fn baseline_change(before: Option<Amount>, now: Amount) -> BaselineChange {
    match before {
        Some(b) if now > b => {
            BaselineChange::Rise(Amount::from_cents(now.cents().saturating_sub(b.cents())))
        }
        Some(b) if now < b => {
            BaselineChange::Fall(Amount::from_cents(b.cents().saturating_sub(now.cents())))
        }
        _ => BaselineChange::Same,
    }
}

/// Closes a day: the live numbers that follow from the counts, by the
/// formulas the rules name ([`crate::issuance::policy`]).
///
/// `earlier_baselines`: the baselines of the days before, oldest first
/// (the host keeps at least `hold_days` − 1 of them; fewer = a young
/// record, the missing days count as 0). `ceiling_before`: the payout
/// ceiling of the day before, `None` on the first day.
pub fn live_numbers(
    rules: &IssuanceParams,
    counts: &DayCounts,
    earlier_baselines: &[Amount],
    ceiling_before: Option<Amount>,
) -> Result<LiveNumbers, CoreError> {
    let policy = &rules.policy;
    let uncovered_room = policy.backing.implementation().uncovered_room(
        rules,
        counts.market_revenue_last_365_days,
        counts.capita_in_circulation,
    )?;
    let distribution = policy.distribution.implementation();
    let total_age_weight = distribution.total_age_weight(counts)?;
    let distribution_baseline =
        distribution.distribution_baseline(rules, uncovered_room, total_age_weight)?;
    let hold = rules.payout_ceiling.hold_days;
    let lowest_earlier = lowest_baseline(earlier_baselines, hold.saturating_sub(1));
    let lowest = if hold <= 1 {
        distribution_baseline
    } else {
        min(lowest_earlier, distribution_baseline)
    };
    let payout_ceiling =
        policy
            .release
            .implementation()
            .payout_ceiling(rules, lowest, ceiling_before);
    Ok(LiveNumbers {
        verified_members: counts.verified_members,
        expected_new_members: counts.expected_new_members,
        market_revenue_last_365_days: counts.market_revenue_last_365_days,
        capita_in_circulation: counts.capita_in_circulation,
        uncovered_room,
        total_age_weight,
        distribution_baseline,
        payout_ceiling,
        distribution_baseline_change: baseline_change(
            earlier_baselines.last().copied(),
            distribution_baseline,
        ),
        dose_step: rules
            .follows_ladder()
            .then(|| counts.dose_step.unwrap_or(rules.dose.start)),
    })
}
