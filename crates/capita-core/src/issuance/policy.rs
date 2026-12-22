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

//! Swappable formulas of the payout schedule (ADR 0034 point 2, ADR 0037).
//!
//! The make-capita-real rules are not settled. Each formula still open
//! sits behind one trait; each version of it is one implementation with
//! its own name; the rules file picks one per formula with
//! `issuance.<formula>.policy = "<name>"`:
//!
//! | Formula | Trait | Rules file |
//! |---|---|---|
//! | payout per person and age group | [`PayoutAmount`] | `issuance.payout.policy` |
//! | backing measure (how many new Capita may come) | [`BackingMeasure`] | `issuance.backing.policy` |
//! | distribution of the room | [`PotDistribution`] | `issuance.distribution.policy` |
//! | release rate (the payout ceiling) | [`ReleaseRate`] | `issuance.release.policy` |
//!
//! The first name of each list is what the chain did before formulas
//! became swappable (ADR 0036): with it nothing changes. A new idea is a
//! new implementation next to the old ones; old ones stay as long as chain
//! history needs them. The names are part of the chain parameters, stamped
//! with `params_version`, so a running chain switches a formula only with
//! a new parameter version – an edit of the rules file, not of code.
//! `tools/rule-check compare` runs every version side by side.
//!
//! Closed by the owner, so not swappable: the recruit commission (dropped,
//! O93) and the digi-pot (dropped, O56; room above the ceiling or the cap
//! stays unissued).
//!
//! Every implementation is pure arithmetic like the rest of the core: no
//! I/O, no state of its own. What one needs from earlier days the host
//! hands in.

use core::cmp::{max, min};

use crate::errors::CoreError;
use crate::params::IssuanceParams;
use crate::types::{mul_div, Amount, CountryCode, WeightedYears};

use super::dose;
use super::schedule::{self, DayCounts};

/// What every named implementation tells about itself.
pub trait PolicyInfo {
    /// The name the rules file uses.
    fn name(&self) -> &'static str;
    /// Where the formula comes from (owner answer, Claude proposal).
    fn origin(&self) -> &'static str;
}

/// Payout per person and age group: how much one person weighs, what a
/// birthday pays, what the welcome gift is.
pub trait PayoutAmount: PolicyInfo + Sync {
    /// Weighted years of a person of `age`: the share of a birthday in the
    /// room, and what the person counts in the total age weight.
    fn age_weight(&self, rules: &IssuanceParams, age: u16) -> Result<WeightedYears, CoreError>;

    /// What a birthday pays: `paid_per_weighted_year` × the own weight, at
    /// most the yearly cap of the own age group (above it: not issued).
    fn birthday_payout(
        &self,
        rules: &IssuanceParams,
        age: u16,
        residence: Option<CountryCode>,
        paid_per_weighted_year: Amount,
    ) -> Result<Amount, CoreError> {
        let weight = self.age_weight(rules, age)?;
        let cents = mul_div(
            paid_per_weighted_year.cents(),
            weight.millionths(),
            WeightedYears::SCALE,
        )?;
        Ok(min(
            Amount::from_cents(cents),
            schedule::yearly_cap(rules, age, residence),
        ))
    }

    /// The welcome gift at the first verification: the seed, or what one
    /// weighted year is paid that day when that is more (owner O30, O35).
    fn welcome_gift(&self, rules: &IssuanceParams, paid_per_weighted_year: Amount) -> Amount {
        schedule::welcome_gift(&rules.welcome, paid_per_weighted_year)
    }

    /// Whether a weighted year pays the step of the age ladder
    /// ([`super::dose`]) instead of what the market covers.
    fn follows_ladder(&self) -> bool {
        false
    }
}

/// Backing measure: how many new Capita may come into being today.
pub trait BackingMeasure: PolicyInfo + Sync {
    /// The room for new Capita, from the market revenue of the last 365
    /// days and the Capita in circulation.
    fn uncovered_room(
        &self,
        rules: &IssuanceParams,
        market_revenue_last_365_days: Amount,
        capita_in_circulation: Amount,
    ) -> Result<Amount, CoreError>;
}

/// Distribution of the room: over whom the room is shared (the total age
/// weight). What the birthdays do not take stays unissued, a reserve for
/// drought years (owner O19, O56).
pub trait PotDistribution: PolicyInfo + Sync {
    /// The weighted years the room is shared over.
    fn total_age_weight(&self, counts: &DayCounts) -> Result<WeightedYears, CoreError>;

    /// The distribution baseline: `uncovered_room` ÷ `total_age_weight`,
    /// rounded down to the step; zero while nobody counts.
    fn distribution_baseline(
        &self,
        rules: &IssuanceParams,
        uncovered_room: Amount,
        total_age_weight: WeightedYears,
    ) -> Result<Amount, CoreError> {
        schedule::distribution_baseline(&rules.baseline, uncovered_room, total_age_weight)
    }
}

/// Release rate: the payout ceiling, the most one weighted year may be
/// paid today. Paid per weighted year is min(baseline, ceiling)
/// ([`schedule::paid_per_weighted_year`]): no implementation pays more
/// than the market covers. Without effect under the payout formula
/// `age-ladder`, which pays its own step.
pub trait ReleaseRate: PolicyInfo + Sync {
    /// Today's ceiling. `lowest_baseline`: the lowest baseline of the last
    /// `hold_days` days, today included (0 while the record is younger);
    /// `ceiling_before`: the ceiling of the day before, if any.
    fn payout_ceiling(
        &self,
        rules: &IssuanceParams,
        lowest_baseline: Amount,
        ceiling_before: Option<Amount>,
    ) -> Amount;
}

/// Declares the names of one formula: an enum (stored in the chain
/// parameters, SCALE index fixed per name, append only), its list, and
/// the implementation behind each name.
macro_rules! policies {
    (
        $(#[$meta:meta])*
        $enum:ident: $trait:ident {
            $(#[$fmeta:meta])*
            $first:ident = $findex:literal, $ftext:literal => $fimp:ident
            $(,
                $(#[$vmeta:meta])*
                $variant:ident = $index:literal, $text:literal => $imp:ident
            )* $(,)?
        }
    ) => {
        $(#[$meta])*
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
        pub enum $enum {
            $(#[$fmeta])*
            #[cfg_attr(feature = "serde", serde(rename = $ftext))]
            #[cfg_attr(feature = "scale", codec(index = $findex))]
            $first,
            $(
                $(#[$vmeta])*
                #[cfg_attr(feature = "serde", serde(rename = $text))]
                #[cfg_attr(feature = "scale", codec(index = $index))]
                $variant,
            )*
        }

        impl $enum {
            /// Every name, in the order of the list (the first is what the
            /// chain did before formulas became swappable).
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$variant),*];

            /// The name the rules file uses.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    Self::$first => $ftext,
                    $(Self::$variant => $text,)*
                }
            }

            /// The implementation of `name`, if there is one.
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|p| p.name() == name)
            }

            /// The implementation behind the name.
            #[must_use]
            pub fn implementation(self) -> &'static dyn $trait {
                match self {
                    Self::$first => &$fimp,
                    $(Self::$variant => &$imp,)*
                }
            }
        }

        impl Default for $enum {
            fn default() -> Self {
                Self::$first
            }
        }
    };
}

policies! {
    /// Names of [`PayoutAmount`] (`issuance.payout.policy`).
    PayoutPolicy: PayoutAmount {
        /// min(age, lid of the group) × group weight (rule 4 v0.41).
        AgeWeight = 0, "age-weight" => AgeWeight,
        /// One weighted year per member, whatever the age (O30).
        FlatPerPerson = 1, "flat-per-person" => FlatPerPerson,
        /// The dose step × the full age; two use signals raise the step (O-V5).
        AgeLadder = 2, "age-ladder" => AgeLadder,
    }
}

policies! {
    /// Names of [`BackingMeasure`] (`issuance.backing.policy`).
    BackingPolicy: BackingMeasure {
        /// Revenue ÷ target − circulation (O33).
        UncoveredRoom = 0, "uncovered-room" => UncoveredRoom,
        /// Revenue ÷ target, circulation not subtracted (O32 as written).
        FullRevenue = 1, "full-revenue" => FullRevenue,
        /// Months of average revenue ÷ target − circulation (C12, O14).
        MoneyTarget = 2, "money-target" => MoneyTarget,
    }
}

policies! {
    /// Names of [`PotDistribution`] (`issuance.distribution.policy`).
    DistributionPolicy: PotDistribution {
        /// Verified members plus expected new members (O30, O32).
        MembersAndExpected = 0, "members-and-expected" => MembersAndExpected,
        /// Verified members only (O32 as written).
        VerifiedOnly = 1, "verified-only" => VerifiedOnly,
    }
}

policies! {
    /// Names of [`ReleaseRate`] (`issuance.release.policy`).
    ReleasePolicy: ReleaseRate {
        /// Lowest baseline of the hold days, within start … max (O34, C33).
        LowestOfHoldDays = 0, "lowest-of-hold-days" => LowestOfHoldDays,
        /// No ceiling below max: the straight baseline (owner O33).
        StraightBaseline = 1, "straight-baseline" => StraightBaseline,
        /// As `lowest-of-hold-days`, but never falling (C32).
        NeverFalling = 2, "never-falling" => NeverFalling,
    }
}

/// Which version of each open formula is in force (rules file
/// `issuance.<formula>.policy`). Default: what the chain did before
/// formulas became swappable (ADR 0036).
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
pub struct Policies {
    /// Payout per person and age group.
    pub payout: PayoutPolicy,
    /// How many new Capita may come.
    pub backing: BackingPolicy,
    /// Over whom the room is shared.
    pub distribution: DistributionPolicy,
    /// The payout ceiling.
    pub release: ReleasePolicy,
}

impl Policies {
    /// The formulas in force, one line each: `(rules file path, name)`.
    #[must_use]
    pub fn lines(&self) -> [(&'static str, &'static str); 4] {
        [
            line("issuance.payout.policy", self.payout.implementation()),
            line("issuance.backing.policy", self.backing.implementation()),
            line(
                "issuance.distribution.policy",
                self.distribution.implementation(),
            ),
            line("issuance.release.policy", self.release.implementation()),
        ]
    }
}

fn line(path: &'static str, imp: &dyn PolicyInfo) -> (&'static str, &'static str) {
    (path, imp.name())
}

/// The formulas in force, as the host calls them: each picks the
/// implementation the rules name.
impl IssuanceParams {
    /// Weighted years of a person of `age` ([`PayoutAmount::age_weight`]).
    pub fn weight_of_age(&self, age: u16) -> Result<WeightedYears, CoreError> {
        self.policy.payout.implementation().age_weight(self, age)
    }

    /// What a birthday pays ([`PayoutAmount::birthday_payout`]).
    pub fn birthday_payout(
        &self,
        age: u16,
        residence: Option<CountryCode>,
        paid_per_weighted_year: Amount,
    ) -> Result<Amount, CoreError> {
        self.policy.payout.implementation().birthday_payout(
            self,
            age,
            residence,
            paid_per_weighted_year,
        )
    }

    /// The welcome gift ([`PayoutAmount::welcome_gift`]).
    #[must_use]
    pub fn welcome_gift(&self, paid_per_weighted_year: Amount) -> Amount {
        self.policy
            .payout
            .implementation()
            .welcome_gift(self, paid_per_weighted_year)
    }

    /// Whether the age ladder is in force
    /// ([`PayoutAmount::follows_ladder`]).
    #[must_use]
    pub fn follows_ladder(&self) -> bool {
        self.policy.payout.implementation().follows_ladder()
    }
}

// ------------------------------------------------------------------ payout

/// `age-weight` (rule 4 v0.41, owner O32–O34): kids by age, working age
/// min(age, `age_lid`), pension age by age, each × its group weight.
pub struct AgeWeight;

impl PolicyInfo for AgeWeight {
    fn name(&self) -> &'static str {
        "age-weight"
    }
    fn origin(&self) -> &'static str {
        "owner O32-O34 (rule 4 v0.41)"
    }
}

impl PayoutAmount for AgeWeight {
    fn age_weight(&self, rules: &IssuanceParams, age: u16) -> Result<WeightedYears, CoreError> {
        schedule::age_weight(&rules.age_group, age)
    }
}

/// `flat-per-person` (owner O30, before O31 multiplied by age): every
/// verified member weighs one year, whatever the age; the yearly cap of
/// the age group still applies.
pub struct FlatPerPerson;

impl PolicyInfo for FlatPerPerson {
    fn name(&self) -> &'static str {
        "flat-per-person"
    }
    fn origin(&self) -> &'static str {
        "owner O30 (baseline per member, not by age)"
    }
}

impl PayoutAmount for FlatPerPerson {
    fn age_weight(&self, _rules: &IssuanceParams, _age: u16) -> Result<WeightedYears, CoreError> {
        Ok(WeightedYears::from_millionths(WeightedYears::SCALE))
    }
}

/// `age-ladder` (owner O-V5, 2026-12-15): every birthday pays the dose
/// step (1, 2, 3, at most 4 Capita) × the own years of age; two signals
/// about the use of the payouts decide once a year whether the step rises
/// ([`super::dose`]). The uncovered room is still counted, but no longer
/// decides: a birthday always pays.
pub struct AgeLadder;

impl PolicyInfo for AgeLadder {
    fn name(&self) -> &'static str {
        "age-ladder"
    }
    fn origin(&self) -> &'static str {
        "owner O-V5 (Claude C-V4)"
    }
}

impl PayoutAmount for AgeLadder {
    fn age_weight(&self, rules: &IssuanceParams, age: u16) -> Result<WeightedYears, CoreError> {
        dose::ladder_weight(rules, age)
    }

    fn follows_ladder(&self) -> bool {
        true
    }
}

// ----------------------------------------------------------------- backing

/// `uncovered-room` (owner O33): max(0, revenue of the last 365 days ÷
/// `backing_target` − Capita in circulation). Every Capita stays covered
/// by a year of sales.
pub struct UncoveredRoom;

impl PolicyInfo for UncoveredRoom {
    fn name(&self) -> &'static str {
        "uncovered-room"
    }
    fn origin(&self) -> &'static str {
        "owner O33 (C31 b)"
    }
}

impl BackingMeasure for UncoveredRoom {
    fn uncovered_room(
        &self,
        rules: &IssuanceParams,
        market_revenue_last_365_days: Amount,
        capita_in_circulation: Amount,
    ) -> Result<Amount, CoreError> {
        schedule::uncovered_room(
            &rules.baseline,
            market_revenue_last_365_days,
            capita_in_circulation,
        )
    }
}

/// `full-revenue` (owner O32 as written, C31 a): revenue of the last 365
/// days ÷ `backing_target`; the Capita in circulation are not subtracted,
/// so the same sales pay again every year.
pub struct FullRevenue;

impl PolicyInfo for FullRevenue {
    fn name(&self) -> &'static str {
        "full-revenue"
    }
    fn origin(&self) -> &'static str {
        "owner O32 as written (C31 a)"
    }
}

impl BackingMeasure for FullRevenue {
    fn uncovered_room(
        &self,
        rules: &IssuanceParams,
        market_revenue_last_365_days: Amount,
        _capita_in_circulation: Amount,
    ) -> Result<Amount, CoreError> {
        schedule::uncovered_room(&rules.baseline, market_revenue_last_365_days, Amount::ZERO)
    }
}

/// `money-target` (Claude C12, owner O14 "right in principle"): the money
/// target is `money_target_months` of average monthly revenue ÷
/// `backing_target`; room = max(0, target − Capita in circulation).
/// Claude reading: the monthly average is taken over the 365 days the
/// chain counts (C12 named 3 months).
pub struct MoneyTarget;

impl PolicyInfo for MoneyTarget {
    fn name(&self) -> &'static str {
        "money-target"
    }
    fn origin(&self) -> &'static str {
        "Claude C12, owner O14"
    }
}

impl BackingMeasure for MoneyTarget {
    fn uncovered_room(
        &self,
        rules: &IssuanceParams,
        market_revenue_last_365_days: Amount,
        capita_in_circulation: Amount,
    ) -> Result<Amount, CoreError> {
        let months = u64::from(rules.backing.money_target_months);
        let target = mul_div(market_revenue_last_365_days.cents(), months, 12)?;
        schedule::uncovered_room(
            &rules.baseline,
            Amount::from_cents(target),
            capita_in_circulation,
        )
    }
}

// ------------------------------------------------------------ distribution

/// `members-and-expected` (owner O30, O32): the age weights of the
/// verified members plus the expected new members at the average weight,
/// so the room keeps a share for those about to join.
pub struct MembersAndExpected;

impl PolicyInfo for MembersAndExpected {
    fn name(&self) -> &'static str {
        "members-and-expected"
    }
    fn origin(&self) -> &'static str {
        "owner O30, O32"
    }
}

impl PotDistribution for MembersAndExpected {
    fn total_age_weight(&self, counts: &DayCounts) -> Result<WeightedYears, CoreError> {
        schedule::total_age_weight(
            counts.weight_of_verified_members,
            counts.verified_members,
            counts.expected_new_members,
        )
    }
}

/// `verified-only` (owner O32 as written: the sum over the members): only
/// the verified members count; nothing is kept for expected new members.
pub struct VerifiedOnly;

impl PolicyInfo for VerifiedOnly {
    fn name(&self) -> &'static str {
        "verified-only"
    }
    fn origin(&self) -> &'static str {
        "owner O32 as written"
    }
}

impl PotDistribution for VerifiedOnly {
    fn total_age_weight(&self, counts: &DayCounts) -> Result<WeightedYears, CoreError> {
        Ok(counts.weight_of_verified_members)
    }
}

// ----------------------------------------------------------------- release

/// `lowest-of-hold-days` (owner O34, Claude C33): the lowest baseline of
/// the last `hold_days` days, never below `start`, never above `max`. It
/// falls after a drought and must be earned again.
pub struct LowestOfHoldDays;

impl PolicyInfo for LowestOfHoldDays {
    fn name(&self) -> &'static str {
        "lowest-of-hold-days"
    }
    fn origin(&self) -> &'static str {
        "owner O34 (Claude C33)"
    }
}

impl ReleaseRate for LowestOfHoldDays {
    fn payout_ceiling(
        &self,
        rules: &IssuanceParams,
        lowest_baseline: Amount,
        _ceiling_before: Option<Amount>,
    ) -> Amount {
        schedule::payout_ceiling(&rules.payout_ceiling, lowest_baseline)
    }
}

/// `straight-baseline` (owner O33 tends to the straight calculation): no
/// ceiling below `max`, so every day pays the baseline as the market
/// covers it; one big sale lifts it at once.
pub struct StraightBaseline;

impl PolicyInfo for StraightBaseline {
    fn name(&self) -> &'static str {
        "straight-baseline"
    }
    fn origin(&self) -> &'static str {
        "owner O33 (straight calculation)"
    }
}

impl ReleaseRate for StraightBaseline {
    fn payout_ceiling(
        &self,
        rules: &IssuanceParams,
        _lowest_baseline: Amount,
        _ceiling_before: Option<Amount>,
    ) -> Amount {
        rules.payout_ceiling.max
    }
}

/// `never-falling` (Claude C32, replaced by C33): as `lowest-of-hold-days`,
/// but the ceiling never falls below the day before. A drought still pays
/// only the baseline (min), but afterwards the old ceiling is back at
/// once.
pub struct NeverFalling;

impl PolicyInfo for NeverFalling {
    fn name(&self) -> &'static str {
        "never-falling"
    }
    fn origin(&self) -> &'static str {
        "Claude C32 (replaced by C33)"
    }
}

impl ReleaseRate for NeverFalling {
    fn payout_ceiling(
        &self,
        rules: &IssuanceParams,
        lowest_baseline: Amount,
        ceiling_before: Option<Amount>,
    ) -> Amount {
        let today = schedule::payout_ceiling(&rules.payout_ceiling, lowest_baseline);
        let kept = ceiling_before.map_or(today, |before| max(before, today));
        min(kept, rules.payout_ceiling.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_match_the_implementations() {
        for p in PayoutPolicy::ALL {
            assert_eq!(PayoutPolicy::from_name(p.name()), Some(*p));
            assert_eq!(p.implementation().name(), p.name());
        }
        for p in BackingPolicy::ALL {
            assert_eq!(BackingPolicy::from_name(p.name()), Some(*p));
            assert_eq!(p.implementation().name(), p.name());
        }
        for p in DistributionPolicy::ALL {
            assert_eq!(DistributionPolicy::from_name(p.name()), Some(*p));
            assert_eq!(p.implementation().name(), p.name());
        }
        for p in ReleasePolicy::ALL {
            assert_eq!(ReleasePolicy::from_name(p.name()), Some(*p));
            assert_eq!(p.implementation().name(), p.name());
        }
        assert_eq!(PayoutPolicy::from_name("nonsense"), None);
    }

    #[test]
    fn the_default_is_what_the_chain_did_before() {
        let p = Policies::default();
        assert_eq!(p.payout, PayoutPolicy::AgeWeight);
        assert_eq!(p.backing, BackingPolicy::UncoveredRoom);
        assert_eq!(p.distribution, DistributionPolicy::MembersAndExpected);
        assert_eq!(p.release, ReleasePolicy::LowestOfHoldDays);
        assert_eq!(
            p.lines().map(|(path, _)| path),
            [
                "issuance.payout.policy",
                "issuance.backing.policy",
                "issuance.distribution.policy",
                "issuance.release.policy",
            ]
        );
    }
}
