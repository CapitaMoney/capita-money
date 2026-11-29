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
//! | distribution of the room (and the digi-pot) | [`PotDistribution`] | `issuance.distribution.policy` |
//! | release rate (the payout ceiling) | [`ReleaseRate`] | `issuance.release.policy` |
//! | recruit commission (referral reward) | [`RecruitReward`] | `issuance.recruit_commission.policy` |
//!
//! The first name of each list is what the chain did before formulas
//! became swappable (ADR 0036): with it nothing changes. A new idea is a
//! new implementation next to the old ones; old ones stay as long as chain
//! history needs them. The names are part of the chain parameters, stamped
//! with `params_version`, so a running chain switches a formula only with
//! a new parameter version – an edit of the rules file, not of code.
//!
//! An implementation the chain cannot run yet ([`PolicyInfo::on_chain`]
//! false: nothing on the chain pays it) is there for comparison only
//! (`tools/rule-check compare`); the rules file refuses it.
//!
//! Every implementation is pure arithmetic like the rest of the core: no
//! I/O, no state of its own. What one needs from earlier days the host
//! hands in.

use core::cmp::{max, min};

use crate::errors::{ArithmeticError, CoreError};
use crate::params::IssuanceParams;
use crate::types::{mul_div, Amount, CountryCode, WeightedYears};

use super::schedule::{self, DayCounts};

/// What every named implementation tells about itself.
pub trait PolicyInfo {
    /// The name the rules file uses.
    fn name(&self) -> &'static str;
    /// Where the formula comes from (owner answer, Claude proposal).
    fn origin(&self) -> &'static str;
    /// Whether the chain can run it. False: for comparison only, the
    /// rules file refuses it.
    fn on_chain(&self) -> bool {
        true
    }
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
/// weight), and what of it goes to a digi-pot.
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

    /// Capita of the room offered this month as a digi-pot, shared by the
    /// members who claim it (owner O12, O13). Zero: what the birthdays do
    /// not take stays unissued, a reserve for drought years (owner O19).
    fn digi_pot_of_month(
        &self,
        _rules: &IssuanceParams,
        _uncovered_room: Amount,
        _total_age_weight: WeightedYears,
        _paid_per_weighted_year: Amount,
    ) -> Result<Amount, CoreError> {
        Ok(Amount::ZERO)
    }
}

/// Release rate: the payout ceiling, the most one weighted year may be
/// paid today. Paid per weighted year is always min(baseline, ceiling)
/// ([`schedule::paid_per_weighted_year`]): no implementation pays more
/// than the market covers.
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

/// Recruit commission (referral reward): Capita for the recruiter when a
/// recruit's first verification succeeds. Counted in circulation like
/// every Capita, so sales cover it before any new Capita come.
pub trait RecruitReward: PolicyInfo + Sync {
    /// What the recruiter receives for one more verified recruit.
    /// `paid_recruits_last_365_days`: recruits already paid to this
    /// recruiter in the 365 days before.
    fn commission(
        &self,
        rules: &IssuanceParams,
        paid_per_weighted_year: Amount,
        paid_recruits_last_365_days: u16,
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
        /// As `members-and-expected`, plus a monthly digi-pot (O13, C26).
        DigiPot = 2, "digi-pot" => DigiPot,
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

policies! {
    /// Names of [`RecruitReward`] (`issuance.recruit_commission.policy`).
    RecruitCommissionPolicy: RecruitReward {
        /// Nothing (not built on the chain yet).
        Off = 0, "none" => NoCommission,
        /// A flat amount per verified recruit, a yearly limit (O38).
        Flat = 1, "flat" => FlatCommission,
        /// One weighted year that day per recruit, same limit (O36).
        WeightedYear = 2, "weighted-year" => WeightedYearCommission,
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
    /// Over whom the room is shared; the digi-pot.
    pub distribution: DistributionPolicy,
    /// The payout ceiling.
    pub release: ReleasePolicy,
    /// Capita for a recruiter.
    pub recruit_commission: RecruitCommissionPolicy,
}

impl Policies {
    /// The formulas in force, one line each: `(rules file path, name, on
    /// chain)`.
    #[must_use]
    pub fn lines(&self) -> [(&'static str, &'static str, bool); 5] {
        [
            line("issuance.payout.policy", self.payout.implementation()),
            line("issuance.backing.policy", self.backing.implementation()),
            line(
                "issuance.distribution.policy",
                self.distribution.implementation(),
            ),
            line("issuance.release.policy", self.release.implementation()),
            line(
                "issuance.recruit_commission.policy",
                self.recruit_commission.implementation(),
            ),
        ]
    }

    /// The first formula the chain cannot run, as its rules file path and
    /// name; `None` if it can run all of them.
    #[must_use]
    pub fn not_on_chain(&self) -> Option<(&'static str, &'static str)> {
        self.lines()
            .into_iter()
            .find(|(_, _, on_chain)| !on_chain)
            .map(|(path, name, _)| (path, name))
    }
}

fn line(path: &'static str, imp: &dyn PolicyInfo) -> (&'static str, &'static str, bool) {
    (path, imp.name(), imp.on_chain())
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

    /// The recruit commission for one more verified recruit
    /// ([`RecruitReward::commission`]).
    #[must_use]
    pub fn recruit_commission(
        &self,
        paid_per_weighted_year: Amount,
        paid_recruits_last_365_days: u16,
    ) -> Amount {
        self.policy.recruit_commission.implementation().commission(
            self,
            paid_per_weighted_year,
            paid_recruits_last_365_days,
        )
    }

    /// The digi-pot of a month ([`PotDistribution::digi_pot_of_month`]),
    /// from the live numbers of the day it is offered.
    pub fn digi_pot_of_month(&self, numbers: &schedule::LiveNumbers) -> Result<Amount, CoreError> {
        self.policy.distribution.implementation().digi_pot_of_month(
            self,
            numbers.uncovered_room,
            numbers.total_age_weight,
            numbers.paid_per_weighted_year(),
        )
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

/// `digi-pot` (owner O12, O13; Claude C26 in the words of rule 4 v0.41):
/// birthdays as `members-and-expected`; of the room, what stays above a
/// reserve of one year of payouts one Capita higher than today's level
/// goes into a monthly digi-pot, at most one month of payouts at today's
/// level. Vermutung (Claude, ungeprüft): this is how C26 ("room above a
/// 12-month reserve at lid + 1, capped at the month's birthday payouts")
/// reads now that the lid is gone. The chain has no digi-pot claim yet:
/// comparison only.
pub struct DigiPot;

impl PolicyInfo for DigiPot {
    fn name(&self) -> &'static str {
        "digi-pot"
    }
    fn origin(&self) -> &'static str {
        "owner O12, O13; Claude C26"
    }
    fn on_chain(&self) -> bool {
        false
    }
}

impl PotDistribution for DigiPot {
    fn total_age_weight(&self, counts: &DayCounts) -> Result<WeightedYears, CoreError> {
        MembersAndExpected.total_age_weight(counts)
    }

    fn digi_pot_of_month(
        &self,
        rules: &IssuanceParams,
        uncovered_room: Amount,
        total_age_weight: WeightedYears,
        paid_per_weighted_year: Amount,
    ) -> Result<Amount, CoreError> {
        let one_capita = Amount::CENTS_PER_CAPITA;
        let level = min(
            paid_per_weighted_year.cents().saturating_add(one_capita),
            rules.payout_ceiling.max.cents(),
        );
        let reserve = mul_div(level, total_age_weight.millionths(), WeightedYears::SCALE)?;
        let month = mul_div(
            paid_per_weighted_year.cents(),
            total_age_weight.millionths(),
            WeightedYears::SCALE
                .checked_mul(12)
                .ok_or(ArithmeticError::Overflow)?,
        )?;
        let above = uncovered_room.cents().saturating_sub(reserve);
        Ok(Amount::from_cents(min(above, month)))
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

// ----------------------------------------------------------------- recruit

/// `none`: no recruit commission (the chain pays none yet).
pub struct NoCommission;

impl PolicyInfo for NoCommission {
    fn name(&self) -> &'static str {
        "none"
    }
    fn origin(&self) -> &'static str {
        "not built (ADR 0036)"
    }
}

impl RecruitReward for NoCommission {
    fn commission(&self, _rules: &IssuanceParams, _paid: Amount, _recruits: u16) -> Amount {
        Amount::ZERO
    }
}

/// `flat` (owner O38): `recruit_commission.amount` per verified recruit,
/// for at most `yearly_max_recruits` recruits in any 365 days; the same at
/// any payout level. Not on the chain yet (the recruiter is not recorded).
pub struct FlatCommission;

impl PolicyInfo for FlatCommission {
    fn name(&self) -> &'static str {
        "flat"
    }
    fn origin(&self) -> &'static str {
        "owner O38"
    }
    fn on_chain(&self) -> bool {
        false
    }
}

impl RecruitReward for FlatCommission {
    fn commission(&self, rules: &IssuanceParams, _paid: Amount, recruits: u16) -> Amount {
        let r = &rules.recruit_commission;
        if recruits < r.yearly_max_recruits {
            r.amount
        } else {
            Amount::ZERO
        }
    }
}

/// `weighted-year` (owner O36, replaced by O38): what one weighted year is
/// paid that day, per verified recruit (0 in a drought), same yearly
/// limit. Not on the chain yet.
pub struct WeightedYearCommission;

impl PolicyInfo for WeightedYearCommission {
    fn name(&self) -> &'static str {
        "weighted-year"
    }
    fn origin(&self) -> &'static str {
        "owner O36 (replaced by O38)"
    }
    fn on_chain(&self) -> bool {
        false
    }
}

impl RecruitReward for WeightedYearCommission {
    fn commission(&self, rules: &IssuanceParams, paid: Amount, recruits: u16) -> Amount {
        if recruits < rules.recruit_commission.yearly_max_recruits {
            paid
        } else {
            Amount::ZERO
        }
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
        for p in RecruitCommissionPolicy::ALL {
            assert_eq!(RecruitCommissionPolicy::from_name(p.name()), Some(*p));
            assert_eq!(p.implementation().name(), p.name());
        }
        assert_eq!(PayoutPolicy::from_name("nonsense"), None);
    }

    #[test]
    fn the_default_is_what_the_chain_did_before_and_runs_on_the_chain() {
        let p = Policies::default();
        assert_eq!(p.payout, PayoutPolicy::AgeWeight);
        assert_eq!(p.backing, BackingPolicy::UncoveredRoom);
        assert_eq!(p.distribution, DistributionPolicy::MembersAndExpected);
        assert_eq!(p.release, ReleasePolicy::LowestOfHoldDays);
        assert_eq!(p.recruit_commission, RecruitCommissionPolicy::Off);
        assert_eq!(p.not_on_chain(), None);
        let digi = Policies {
            distribution: DistributionPolicy::DigiPot,
            ..p
        };
        assert_eq!(
            digi.not_on_chain(),
            Some(("issuance.distribution.policy", "digi-pot"))
        );
    }
}
