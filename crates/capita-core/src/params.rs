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

//! All numbers and policies of the currency in one versioned value.
//!
//! Nothing in the core is hard-coded: a rule that is still open is a
//! parameter with a neutral default. Parameters change only through the
//! governance port, as a new version with a start time that is not in the
//! past – never retroactively.

use alloc::vec::Vec;

use crate::attributes::{AttrKey, VerificationLevel};
use crate::errors::CoreError;
use crate::issuance::dose::MAX_WINDOW_DAYS;
use crate::issuance::policy::Policies;
use crate::issuance::years::YearsParams;
use crate::types::{
    Amount, CountryCode, Date, Duration, Factor, ParamsVersion, Rate, Share, TierId, Timestamp,
};

/// Most pieces a single claim may be split into (changes of rules, expiry
/// of a verification, steps of the seniority ramp). A guard against
/// unbounded work inside a chain runtime; [`Params::validate`] keeps real
/// parameter sets far below it.
pub const MAX_SEGMENTS: u32 = 1_024;

/// Longest demurrage period, in seconds: keeps the carried remainder of the
/// demurrage calculation within 64 bits (period × 1 000 000 < 2^64).
pub const MAX_DEMURRAGE_PERIOD_SECS: u64 = u64::MAX / 1_000_000;

/// One step of the incentive ladder.
///
/// The ladder is an ordered list; steps can be inserted and rates changed
/// by a new parameter version. User interfaces show only the next possible
/// step.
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
pub struct LadderStep {
    /// Stable identifier of the step.
    pub id: TierId,
    /// Verification level required to stand on this step.
    pub min_level: VerificationLevel,
    /// Issuance rate on this step (before caps).
    pub rate: Rate,
}

/// Input for the cap of one country.
///
/// Cap per year = `gni_per_capita` × `pct`. `gni_per_capita` is a published
/// governance input (World Bank Atlas method, yearly), not an exchange rate.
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
pub struct CountryCap {
    /// The country.
    pub country: CountryCode,
    /// Gross national income per person and year, in guide units.
    pub gni_per_capita: Amount,
    /// Share of it that issuance may reach (`cap_pct_by_country`).
    pub pct: Share,
}

/// Upper limits of issuance. The three phases are three parameter versions:
/// phase 1 `by_country` empty; phase 2 `by_country` filled; phase 3
/// additionally `ramp` above zero.
///
/// Offene Frage: A2 target level and A3 final stage – values, not structure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
pub struct CapParams {
    /// Period the caps refer to (normally [`Duration::MONTH`]).
    pub period: Duration,
    /// Cap for everybody; also the floor below any country cap.
    pub global_cap: Amount,
    /// Caps per country of residence. Empty = global cap only.
    pub by_country: Vec<CountryCap>,
    /// Seniority ramp: account age at which the cap of the country of
    /// residence is fully reached. Zero = no ramp.
    pub ramp: Duration,
}

/// Longest `hold_days` of the payout ceiling: bounds the record of recent
/// baselines a host keeps (ADR 0036).
pub const MAX_HOLD_DAYS: u16 = 1_000;

/// Longest new-member hold, in days (`new_member_hold_days`): a hold is a
/// week or so; a year would keep a person out of every payout.
pub const MAX_NEW_MEMBER_HOLD_DAYS: u16 = 90;

/// Most Capita a person may receive per year, by age group (rule 4 v0.41).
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
pub enum YearlyCap {
    /// The GNI per person of the country of residence
    /// ([`IssuanceParams::gni`]).
    Gni,
    /// This amount, never above the GNI per person: how a government door
    /// lowers the cap for its people.
    Lowered(Amount),
}

/// One age group of the payout schedule: kids, working age or pension
/// age (rule 4 v0.41, ADR 0036).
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
pub struct AgeGroup {
    /// Times the counted years of age: the group's share per year of age.
    pub group_weight: Factor,
    /// Years of age counted at most ("age lid"); `None` = the full age.
    pub age_lid: Option<u16>,
    /// Most Capita per person and year.
    pub yearly_cap: YearlyCap,
}

/// The three age groups. Two borders: below `working_from_age` a person is
/// a kid, from `pension_from_age` on of pension age, in between of working
/// age – no gap, no overlap.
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
pub struct AgeGroups {
    /// First year of working age (18: age of majority).
    pub working_from_age: u16,
    /// First year of pension age (65).
    pub pension_from_age: u16,
    /// Below `working_from_age`.
    pub kids: AgeGroup,
    /// From `working_from_age` up to below `pension_from_age`.
    pub working: AgeGroup,
    /// From `pension_from_age` on.
    pub pension: AgeGroup,
}

/// Gross national income per person and year of one country: the yearly
/// cap of the people living there (World Bank, Atlas method, current US$;
/// 1 Capita ≈ 1 US$, rule 2).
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
pub struct CountryGni {
    /// The country.
    pub country: CountryCode,
    /// GNI per person and year, as Capita.
    pub gni_per_person: Amount,
    /// The year the number is for.
    pub year: u16,
}

/// The GNI table (`rules/gni.csv`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
pub struct GniParams {
    /// Used while the residence is unknown or unproven, and for a country
    /// the table does not list: the lowest in the world (240).
    pub default: Amount,
    /// One entry per country.
    pub by_country: Vec<CountryGni>,
}

impl GniParams {
    /// GNI per person of the country of residence, or the default.
    #[must_use]
    pub fn of(&self, residence: Option<CountryCode>) -> Amount {
        residence
            .and_then(|c| self.by_country.iter().find(|entry| entry.country == c))
            .map_or(self.default, |entry| entry.gni_per_person)
    }
}

/// How the distribution baseline is counted.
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
pub struct BaselineParams {
    /// The baseline moves in these steps, rounded down (1 cent, O30).
    pub step: Amount,
    /// Uncovered room = market revenue ÷ this − Capita in circulation.
    /// × 1 (100 %): every Capita covered by a year of sales; lower = more
    /// Capita, less backing.
    pub backing_target: Factor,
}

/// The payout ceiling: the most Capita per weighted year of age anyone may
/// get. No promise: below it the market decides.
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
pub struct PayoutCeilingParams {
    /// The lowest ceiling: up to it payouts follow the baseline at once.
    pub start: Amount,
    /// The highest ceiling.
    pub max: Amount,
    /// The ceiling is the lowest baseline of the last this many days.
    /// Longer than the 365 days of market revenue, so that one big sale
    /// alone can never lift it.
    pub hold_days: u16,
}

/// The welcome gift.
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
pub struct WelcomeParams {
    /// Capita per verified member, once (the "seed"). Counted in
    /// circulation like every other Capita: sales cover it before any new
    /// Capita come.
    pub seed: Amount,
}

/// Dials of the backing measures that need more than `baseline`
/// ([`crate::issuance::policy::BackingMeasure`]).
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
pub struct BackingParams {
    /// `money-target`: months of average monthly market revenue the money
    /// in circulation may reach (Claude C12: "e.g. 2 months"), 1 to 12.
    pub money_target_months: u8,
}

/// The age ladder with two use signals ([`crate::issuance::dose`], ADR
/// 0050; rules file `issuance.dose.*`). In force only with the payout
/// formula `age-ladder`; the use of the payouts is counted at all times.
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
pub struct DoseParams {
    /// Capita per year of age the ladder starts with.
    pub start: Amount,
    /// By how much one decision raises the step.
    pub rise: Amount,
    /// The highest step.
    pub max: Amount,
    /// The step is decided once a year: the month …
    pub step_month: u8,
    /// … and the day.
    pub step_day: u8,
    /// Days the two signals look back, 1 to
    /// [`MAX_WINDOW_DAYS`](crate::issuance::dose::MAX_WINDOW_DAYS).
    pub window_days: u16,
    /// Fewer active members than this: the step holds.
    pub min_active_members: u32,
    /// Too many: more than this share of what was paid lies unused.
    pub unspent_hold_above: Share,
    /// Too few: more than this share of the buyers has an empty wallet.
    pub empty_rise_above: Share,
    /// Empty = less than this share of the last payout is left.
    pub empty_below: Share,
    /// Working age counts at most the age lid of its group.
    pub working_age_lid: bool,
    /// Pension age counts its years × this.
    pub elderly_factor: Factor,
    /// Whether the two signals decide. Off: the ladder stays on `start`.
    pub signals: bool,
}

/// What an age counts that no document proves (rule 41, owner O47 to O51;
/// ADR 0195; rules file `issuance.unproven_age.*`).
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
pub struct UnprovenAge {
    /// It counts at most so many years. What is above them waits until a
    /// document proves the age. `None`: it counts as stated.
    pub lid: Option<u16>,
    /// From this verification level on, a document proved the age.
    pub proven_from: VerificationLevel,
}

impl UnprovenAge {
    /// The years that count of `age`, stated at `level`.
    #[must_use]
    pub fn counted(&self, level: VerificationLevel, age: u16) -> u16 {
        match self.lid {
            Some(lid) if level < self.proven_from => age.min(lid),
            _ => age,
        }
    }
}

/// The payout schedule (rule 4 v0.41, ADR 0036; rules file `issuance.*`):
/// how many Capita come into being, and who receives them.
///
/// Every day the host counts the live numbers
/// ([`crate::issuance::schedule`]): the uncovered room shared over the
/// total age weight gives the distribution baseline; the payout ceiling
/// limits it. On a birthday a person receives what one weighted year of
/// age is paid that day, times the own age weight, at most the yearly cap
/// of the own age group. At the first verification the welcome gift.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
pub struct IssuanceParams {
    /// Verification level an account needs, on the day itself, for a
    /// birthday or the welcome gift to pay (and to count as a member).
    pub min_level: VerificationLevel,
    /// Age groups and their weights.
    pub age_group: AgeGroups,
    /// GNI per person: the yearly caps.
    pub gni: GniParams,
    /// The distribution baseline.
    pub baseline: BaselineParams,
    /// The payout ceiling.
    pub payout_ceiling: PayoutCeilingParams,
    /// The welcome gift.
    pub welcome: WelcomeParams,
    /// Which version of each open formula is in force (ADR 0037).
    pub policy: Policies,
    /// Dials of the backing measures.
    pub backing: BackingParams,
    /// New-member hold (verification §9.4c, ADR 0044): for this many days
    /// after the first verification of a person nothing is created for
    /// them – neither the welcome gift nor what falls due meanwhile – and
    /// they are not counted as a member. Released by the first claim from
    /// then on, all at once. 0 = no hold.
    pub new_member_hold_days: u16,
    /// The age ladder and its two use signals (ADR 0050).
    pub dose: DoseParams,
    /// One verification per year of life (ADR 0120).
    pub years: YearsParams,
    /// An age no document proves (ADR 0195).
    pub unproven_age: UnprovenAge,
}

impl IssuanceParams {
    /// Nothing is issued: no seed, a ceiling of zero.
    #[must_use]
    pub fn off() -> Self {
        let group = AgeGroup {
            group_weight: Factor::ONE,
            age_lid: None,
            yearly_cap: YearlyCap::Gni,
        };
        Self {
            min_level: VerificationLevel(1),
            age_group: AgeGroups {
                working_from_age: 18,
                pension_from_age: 65,
                kids: group,
                working: group,
                pension: group,
            },
            gni: GniParams {
                default: Amount::ZERO,
                by_country: Vec::new(),
            },
            baseline: BaselineParams {
                step: Amount::from_cents(1),
                backing_target: Factor::ONE,
            },
            payout_ceiling: PayoutCeilingParams {
                start: Amount::ZERO,
                max: Amount::ZERO,
                hold_days: 1,
            },
            welcome: WelcomeParams { seed: Amount::ZERO },
            policy: Policies::default(),
            backing: BackingParams {
                money_target_months: 12,
            },
            new_member_hold_days: 0,
            dose: DoseParams {
                start: Amount::ZERO,
                rise: Amount::ZERO,
                max: Amount::ZERO,
                step_month: 1,
                step_day: 1,
                window_days: 365,
                min_active_members: 0,
                unspent_hold_above: Share::ZERO,
                empty_rise_above: Share::ONE,
                empty_below: Share::ZERO,
                working_age_lid: false,
                elderly_factor: Factor::ONE,
                signals: true,
            },
            years: YearsParams::off(),
            unproven_age: UnprovenAge {
                lid: None,
                proven_from: VerificationLevel(0),
            },
        }
    }

    /// Checks the structural rules of the schedule.
    pub fn validate(&self) -> Result<(), CoreError> {
        let groups = &self.age_group;
        if groups.working_from_age > groups.pension_from_age {
            return Err(CoreError::InvalidParams(
                "working age starts after pension age",
            ));
        }
        for (i, entry) in self.gni.by_country.iter().enumerate() {
            if !entry.country.0.iter().all(u8::is_ascii_uppercase) {
                return Err(CoreError::InvalidParams("country code not upper-case"));
            }
            let later = self.gni.by_country.iter().skip(i.saturating_add(1));
            if later.into_iter().any(|c| c.country == entry.country) {
                return Err(CoreError::InvalidParams("country listed twice"));
            }
        }
        if self.baseline.step.is_zero() {
            return Err(CoreError::InvalidParams("baseline step is zero"));
        }
        if self.baseline.backing_target.is_zero() {
            return Err(CoreError::InvalidParams("backing target is zero"));
        }
        let ceiling = &self.payout_ceiling;
        if ceiling.start > ceiling.max {
            return Err(CoreError::InvalidParams(
                "payout ceiling starts above its maximum",
            ));
        }
        if ceiling.hold_days == 0 || ceiling.hold_days > MAX_HOLD_DAYS {
            return Err(CoreError::InvalidParams(
                "payout ceiling hold days not between 1 and 1000",
            ));
        }
        if !(1..=12).contains(&self.backing.money_target_months) {
            return Err(CoreError::InvalidParams(
                "money target months not between 1 and 12",
            ));
        }
        if self.new_member_hold_days > MAX_NEW_MEMBER_HOLD_DAYS {
            return Err(CoreError::InvalidParams(
                "new-member hold longer than 90 days",
            ));
        }
        let dose = &self.dose;
        if dose.start > dose.max {
            return Err(CoreError::InvalidParams(
                "the age ladder starts above its highest step",
            ));
        }
        // 2001 has no 29 February: the step date must exist every year.
        if Date::new(2001, dose.step_month, dose.step_day).is_err() {
            return Err(CoreError::InvalidParams(
                "the step date is no day of every year",
            ));
        }
        if !(1..=MAX_WINDOW_DAYS).contains(&dose.window_days) {
            return Err(CoreError::InvalidParams(
                "the window of the use signals is not between 1 and 365 days",
            ));
        }
        self.years.validate(self.follows_ladder())
    }
}

/// Rules of interest-free lending. There is no interest field on purpose.
///
/// Offene Frage: C1 who lends (peer, pool), C2 fees (default none), C3
/// default handling (default: deduct from future issuance), C4 maximum
/// amount and term. The fields are hooks; none of them is decided here.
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
pub struct LoanParams {
    /// Highest credit line an account may be granted.
    pub max_credit_line: Amount,
    /// Highest recorded debt an account may owe to a lender.
    pub max_outstanding: Amount,
    /// Share of each claim withheld for repayment while debt is outstanding.
    pub repayment_share: Share,
}

/// What happens to the balance of an account that is closed.
///
/// Offene Frage: B5 – death, exit, duplicate. Default: keep (nothing is
/// destroyed; the host decides later).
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
pub enum ClosedBalance {
    /// The balance stays on the ledger.
    #[default]
    Keep,
    /// A positive balance is burnt when the account is closed.
    Burn,
}

/// Demurrage (a holding fee in the style of Gesell and Wörgl).
///
/// Offene Frage: B2 – whether demurrage is used at all. Default: off
/// (`rate` zero).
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
pub struct DemurrageParams {
    /// Share of the balance charged per `period`. Zero = off.
    pub rate: Share,
    /// Period of the charge.
    pub period: Duration,
    /// Part of the balance that is never charged.
    pub free_allowance: Amount,
}

/// One complete, versioned set of rules.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
pub struct Params {
    /// Version, strictly increasing.
    pub version: ParamsVersion,
    /// From when this version applies.
    pub valid_from: Timestamp,
    /// The incentive ladder, lowest step first.
    pub ladder: Vec<LadderStep>,
    /// The payout schedule: birthdays and the welcome gift.
    pub issuance: IssuanceParams,
    /// How far back a claim may reach; older entitlement lapses. Zero =
    /// no window: nothing lapses (rules diary 14).
    pub claim_window: Duration,
    /// Issuance caps.
    pub caps: CapParams,
    /// Lending rules.
    pub loans: LoanParams,
    /// Demurrage rules.
    pub demurrage: DemurrageParams,
    /// Delay before issued money becomes available. Zero = at once.
    /// Purchased money is always available at once.
    ///
    /// Offene Frage: A1d – ripening period, and whether ripening money may
    /// be lent.
    pub ripening: Duration,
    /// Attribute keys sponsors may target. Public by construction.
    pub sponsor_keys: Vec<AttrKey>,
    /// Treatment of the balance of a closed account.
    pub closed_balance: ClosedBalance,
}

impl Params {
    /// Checks the structural rules every parameter set must obey. It judges
    /// no value: whether a rate or a cap is wise is a matter for governance.
    pub fn validate(&self) -> Result<(), CoreError> {
        let Some(first) = self.ladder.first() else {
            return Err(CoreError::InvalidParams("ladder is empty"));
        };
        let mut level = first.min_level;
        for (i, step) in self.ladder.iter().enumerate() {
            if step.rate.per().is_zero() {
                return Err(CoreError::InvalidParams("ladder rate per zero time"));
            }
            if step.min_level < level {
                return Err(CoreError::InvalidParams(
                    "ladder not ordered by verification level",
                ));
            }
            level = step.min_level;
            if self
                .ladder
                .iter()
                .skip(i.saturating_add(1))
                .any(|s| s.id == step.id)
            {
                return Err(CoreError::InvalidParams("ladder step id used twice"));
            }
        }
        self.issuance.validate()?;
        if self.issuance.years.on && self.ladder.iter().any(|s| !s.rate.amount().is_zero()) {
            return Err(CoreError::InvalidParams(
                "years of life besides a rate of the ladder",
            ));
        }
        if self.caps.period.is_zero() {
            return Err(CoreError::InvalidParams("cap period is zero"));
        }
        for (i, cap) in self.caps.by_country.iter().enumerate() {
            if !cap.country.0.iter().all(u8::is_ascii_uppercase) {
                return Err(CoreError::InvalidParams("country code not upper-case"));
            }
            if cap.pct > Share::ONE {
                return Err(CoreError::InvalidParams("country share above 100 %"));
            }
            let later = self.caps.by_country.iter().skip(i.saturating_add(1));
            if later.into_iter().any(|c| c.country == cap.country) {
                return Err(CoreError::InvalidParams("country listed twice"));
            }
        }
        if !self.caps.ramp.is_zero() {
            // The ramp rises once per cap period until it is complete; a
            // claim reaches back one claim window (plus the ripening delay)
            // at most, without a window as far as the ramp goes.
            let reach = if self.claim_window.is_zero() {
                self.caps.ramp
            } else {
                self.claim_window
            };
            let pieces = reach
                .secs()
                .checked_div(self.caps.period.secs())
                .unwrap_or(u64::MAX);
            if pieces >= u64::from(MAX_SEGMENTS / 2) {
                return Err(CoreError::InvalidParams(
                    "claim window spans too many cap periods",
                ));
            }
        }
        if self.loans.repayment_share > Share::ONE {
            return Err(CoreError::InvalidParams("repayment share above 100 %"));
        }
        if self.demurrage.rate > Share::ONE {
            return Err(CoreError::InvalidParams("demurrage rate above 100 %"));
        }
        if !self.demurrage.rate.is_zero() {
            if self.demurrage.period.is_zero() {
                return Err(CoreError::InvalidParams("demurrage period is zero"));
            }
            if self.demurrage.period.secs() > MAX_DEMURRAGE_PERIOD_SECS {
                return Err(CoreError::InvalidParams("demurrage period too long"));
            }
        }
        for (i, key) in self.sponsor_keys.iter().enumerate() {
            if self
                .sponsor_keys
                .iter()
                .skip(i.saturating_add(1))
                .any(|k| k == key)
            {
                return Err(CoreError::InvalidParams("sponsor key listed twice"));
            }
        }
        Ok(())
    }

    /// Checks that `self` may follow `prev` when enacted at `now`: valid in
    /// itself, a higher version, and a start time neither in the past nor
    /// before the start of `prev`. Rules never change retroactively.
    pub fn validate_successor(&self, prev: &Self, now: Timestamp) -> Result<(), CoreError> {
        self.validate()?;
        if self.version <= prev.version {
            return Err(CoreError::InvalidParams("version not higher"));
        }
        if self.valid_from < now {
            return Err(CoreError::InvalidParams("start time in the past"));
        }
        if self.valid_from <= prev.valid_from {
            return Err(CoreError::InvalidParams(
                "start time not after the previous version",
            ));
        }
        // The numbers of a day follow the rules at its beginning: the first
        // past year, due at once, would be paid by the formula before.
        let begins = self.issuance.years.on && !prev.issuance.years.on;
        if begins && !self.valid_from.secs().is_multiple_of(Duration::DAY.secs()) {
            return Err(CoreError::InvalidParams(
                "years of life begin at the beginning of a day (UTC)",
            ));
        }
        Ok(())
    }
}

/// Checks a list of parameter versions as returned by
/// `ParamsStore::in_force`: not empty, oldest first, versions and start
/// times strictly increasing.
pub fn check_sequence(list: &[Params]) -> Result<(), CoreError> {
    if list.is_empty() {
        return Err(CoreError::NoParamsInForce);
    }
    for pair in list.windows(2) {
        if let [a, b] = pair {
            if b.version <= a.version || b.valid_from <= a.valid_from {
                return Err(CoreError::InvalidParams("versions not in order"));
            }
        }
    }
    Ok(())
}

/// The version in force at `t`: the latest one that has started.
pub fn in_force_at(list: &[Params], t: Timestamp) -> Result<&Params, CoreError> {
    list.iter()
        .rev()
        .find(|p| p.valid_from <= t)
        .ok_or(CoreError::NoParamsInForce)
}

/// Start of the first version that begins after `t`, if any.
pub(crate) fn next_change(list: &[Params], t: Timestamp) -> Option<Timestamp> {
    list.iter().map(|p| p.valid_from).find(|start| *start > t)
}
