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

//! One verification per year of life (rules 4 and 5, owner O149, O150;
//! ADR 0120; rules file `issuance.years.*`).
//!
//! **Every year of life pays once**: year `k` pays what the birthday of age
//! `k` pays – with the age ladder on its first step, `k` Givens. A year is
//! reached in one of three ways:
//!
//! - **a step**: a verification claims the next year of childhood at once
//!   ([`plan_prove`], or a document with [`crate::lifecycle::plan_attest`]);
//! - **the past flows in**: from the step `full_from` on, every
//!   `back_pay_days` days the next year of childhood, up to the age the
//!   person had then ([`flow`]);
//! - **the birthday**, from `full_from` on
//!   ([`super::birthdays_due`]).
//!
//! [`YearsOfLife`] keeps the years that were paid, one bit each, and nothing
//! pays a year whose bit is set. So no year can pay twice, in whatever order
//! the steps come, however the rules change and whatever date of birth is
//! corrected – and no year that was never paid is lost for one that was.
//!
//! Before `full_from` nobody knows whether two accounts are two people. So
//! what the steps before it brought cannot leave the account (`locked`),
//! and who stops there gets the next year only after `next_year_days`, with
//! another look at the face ([`StepKind::FaceCheck`]).

use alloc::vec::Vec;

use crate::account::AccountState;
use crate::attributes::{AttrKey, Attribute};
use crate::errors::{ArithmeticError, CoreError};
use crate::params::{check_sequence, in_force_at, next_change, Params};
use crate::plan::{begin, require_active, Plan};
use crate::ports::PayoutDays;
use crate::types::{mul_div, Amount, Date, Duration, Timestamp};

use super::{carry_forward, level_at, set_aside, start_hold};

/// Most years of childhood that flow in at once: a bound on the days whose
/// numbers one call reads. A check holds 15 months at most, so with a year
/// a week more never waits; what is left comes with the next call.
pub const MAX_YEARS_AT_ONCE: u32 = 70;

/// The attribute with which an identity service states a step: this plus
/// the number of the step ([`StepKind::attribute`]). The list of a service
/// (`Issuer::attributes`) says which steps it may state.
pub const STEP_ATTRIBUTES: u16 = 1_000;

/// A step of verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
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
#[repr(u8)]
pub enum StepKind {
    /// An e-mail address.
    Email = 0,
    /// A short video of the own face: a living human.
    Selfie = 1,
    /// Passport or identity card with a date of birth: one person, the age.
    /// Proven by a verification with a date of birth, never by a step claim.
    Document = 2,
    /// One cent from a bank account, with a code.
    BankCent = 3,
    /// A letter to the address, with a code.
    AddressLetter = 4,
    /// A short look at the face, once a year, for who stopped before
    /// `full_from`. The one step that repeats.
    FaceCheck = 5,
}

impl StepKind {
    /// Every step, by its number.
    pub const ALL: [Self; 6] = [
        Self::Email,
        Self::Selfie,
        Self::Document,
        Self::BankCent,
        Self::AddressLetter,
        Self::FaceCheck,
    ];

    /// Its number: on the chain and in the attribute.
    #[must_use]
    pub const fn number(self) -> u8 {
        self as u8
    }

    /// The name the rules file uses.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Selfie => "selfie",
            Self::Document => "document",
            Self::BankCent => "bank-cent",
            Self::AddressLetter => "address-letter",
            Self::FaceCheck => "face-check",
        }
    }

    /// The step of that name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The attribute that states the step.
    #[must_use]
    pub fn attribute(self) -> AttrKey {
        AttrKey(STEP_ATTRIBUTES.saturating_add(u16::from(self.number())))
    }

    /// The step an attribute states, if it states one.
    #[must_use]
    pub fn of_attribute(key: AttrKey) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.attribute() == key)
    }

    const fn bit(self) -> u8 {
        1 << self.number()
    }
}

/// The step a statement is about: one attribute, and that one a step.
/// `Err`: a step among other things, which no service states.
pub fn step_stated(attributes: &[Attribute]) -> Result<Option<StepKind>, CoreError> {
    let mut steps = attributes
        .iter()
        .filter_map(|a| StepKind::of_attribute(a.key));
    match (steps.next(), attributes.len()) {
        (None, _) => Ok(None),
        (Some(step), 1) => Ok(Some(step)),
        _ => Err(CoreError::AttestationNotValid),
    }
}

/// One step as the rules list it. The order of the list is the order in
/// which the app shows the steps; the chain takes them in any.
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
pub struct StepRule {
    /// Which.
    pub kind: StepKind,
    /// How many years of life it claims: 0 or 1, in principle more.
    pub years: u8,
    /// Whether it can be done now. A step nobody offers yet is closed.
    pub open: bool,
}

/// One verification per year of life (rules file `issuance.years.*`).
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
pub struct YearsParams {
    /// In force. Off: the welcome gift and the birthdays as before.
    pub on: bool,
    /// The steps, in the order the app shows them.
    pub steps: Vec<StepRule>,
    /// From this step on every birthday pays by the real age, and what is
    /// in the account can leave it.
    pub full_from: StepKind,
    /// Every so many days a past year flows in, from `full_from` on. 0: the
    /// past does not flow in; only steps claim years of childhood.
    pub back_pay_days: u16,
    /// Who stopped before `full_from` gets the next year after so many days.
    pub next_year_days: u16,
}

impl YearsParams {
    /// Not in force, no steps.
    #[must_use]
    pub fn off() -> Self {
        Self {
            on: false,
            steps: Vec::new(),
            full_from: StepKind::Document,
            back_pay_days: 0,
            next_year_days: 365,
        }
    }

    /// The rule of a step that is open.
    fn open_step(&self, kind: StepKind) -> Option<&StepRule> {
        self.steps.iter().find(|s| s.kind == kind && s.open)
    }

    /// Checks the structure. `by_age`: whether the payout formula pays by
    /// age whatever the market sold.
    pub fn validate(&self, by_age: bool) -> Result<(), CoreError> {
        let err = |what| Err(CoreError::InvalidParams(what));
        for (i, step) in self.steps.iter().enumerate() {
            let later = self.steps.iter().skip(i.saturating_add(1));
            if later.into_iter().any(|s| s.kind == step.kind) {
                return err("a verification step listed twice");
            }
        }
        if !(1..=1_000).contains(&self.next_year_days) || self.back_pay_days > 365 {
            return err("the days between two years of life are out of range");
        }
        if !self.on {
            return Ok(());
        }
        if !by_age {
            return err("years of life need the payout formula age-ladder");
        }
        if self.full_from == StepKind::FaceCheck || self.open_step(self.full_from).is_none() {
            return err("the step with the full payout is not an open step");
        }
        if self.open_step(StepKind::Document).is_none() {
            return err("years of life need the document step: it proves the age");
        }
        Ok(())
    }
}

/// The highest year of life that can be kept, and paid.
pub const LAST_YEAR: u16 = 127;

/// Which years of life an account was paid.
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
pub struct YearsOfLife {
    /// The steps proven, one bit each.
    pub proven: u8,
    /// The years accounted, bit `k` for year `k`: by a step, by the flow of
    /// the past, by a birthday, or year 1 as the welcome gift. Year 0: the
    /// welcome gift of a baby, whose first birthday pays as well.
    pub paid: u128,
    /// The age at the step with the full payout: here childhood ends, later
    /// years are paid by birthdays. `None` before that step.
    pub until: Option<u16>,
    /// When the last year of childhood was accounted (or `until` set).
    pub since: Timestamp,
    /// What the steps before the full payout brought: it cannot leave the
    /// account before that step.
    pub locked: Amount,
    /// What birthdays did not pay because no document proves the age (rule
    /// 41, ADR 0195). Not created; it comes with the document.
    pub held: Amount,
}

impl YearsOfLife {
    /// Whether `kind` was proven.
    #[must_use]
    pub const fn has(&self, kind: StepKind) -> bool {
        self.proven & kind.bit() != 0
    }

    /// Whether year `year` was paid (or cannot be: nobody gets that old).
    #[must_use]
    pub fn is_paid(&self, year: u16) -> bool {
        year > LAST_YEAR || self.paid & bit_of(year) != 0
    }

    /// Whether no year of life was paid yet.
    #[must_use]
    pub const fn none_paid(&self) -> bool {
        self.paid >> 1 == 0
    }

    /// The first year not paid yet.
    #[must_use]
    pub fn next(&self) -> u16 {
        // Bit 0 is no year.
        let years = (self.paid | 1).trailing_ones();
        u16::try_from(years).unwrap_or(u16::MAX)
    }

    /// The years still to flow in.
    #[must_use]
    pub fn left(&self) -> u16 {
        let years = 1..=self.until.unwrap_or(0).min(LAST_YEAR);
        let left = years.filter(|year| !self.is_paid(*year)).count();
        u16::try_from(left).unwrap_or(u16::MAX)
    }

    /// Year `year` is paid.
    fn pay(&mut self, year: u16) {
        self.paid |= bit_of(year);
    }

    /// Whether a birthday that completes `age` years pays: not a year paid
    /// before – the date of birth may have been corrected since –, not one
    /// of childhood, and none before the step with the full payout.
    pub(crate) fn birthday_pays(&self, rules: &YearsParams, age: u16) -> bool {
        !self.is_paid(age)
            && match self.until {
                Some(until) => age > until,
                None => !rules.on,
            }
    }

    /// The birthday of `age` was paid on `day`. If the years were not in
    /// force and childhood had no end yet, it ended just before: so that no
    /// later rule lets the past reach a year a birthday paid.
    pub(crate) fn birthday_paid(&mut self, age: u16, day: Timestamp) {
        self.pay(age);
        if self.until.is_none() {
            self.until = Some(age.saturating_sub(1));
            self.since = day;
            self.locked = Amount::ZERO;
        }
    }

    /// The years of an account that was a member before years were counted:
    /// `born`, opened at `opened`, its birthdays accounted up to
    /// `accounted`. The welcome gift was year 1; the age at the opening ends
    /// childhood, for later birthdays were paid by their day or missed –
    /// which of the two is not known any more, so all count as paid.
    pub fn of_member(
        born: Date,
        opened: Timestamp,
        accounted: Timestamp,
        now: Timestamp,
    ) -> Result<Self, CoreError> {
        let until = born.age_on(Date::of(opened)?);
        let reached = born.age_on(Date::of(accounted)?);
        let mut years = Self {
            proven: StepKind::Document.bit(),
            paid: 0,
            until: Some(until),
            since: now,
            locked: Amount::ZERO,
            held: Amount::ZERO,
        };
        years.pay(until.min(1));
        for year in until.saturating_add(1)..=reached.min(LAST_YEAR) {
            years.pay(year);
        }
        Ok(years)
    }
}

impl AccountState {
    /// What of the balance cannot leave the account: brought by steps
    /// before the one with the full payout, and created already.
    #[must_use]
    pub fn locked_years(&self) -> Amount {
        self.years
            .locked
            .checked_sub(self.issuance.carried)
            .unwrap_or(Amount::ZERO)
    }
}

/// The bit of a year; none beyond [`LAST_YEAR`].
fn bit_of(year: u16) -> u128 {
    1_u128.checked_shl(year.into()).unwrap_or(0)
}

fn days(n: u16) -> Result<Duration, CoreError> {
    let secs = Duration::DAY.secs().checked_mul(u64::from(n));
    Ok(Duration::from_secs(secs.ok_or(ArithmeticError::Overflow)?))
}

/// What year `year` of the holder pays by the numbers of `at`: as much as
/// the birthday of that age.
fn year_pays(
    state: &AccountState,
    params: &Params,
    payouts: &dyn PayoutDays,
    year: u16,
    at: Timestamp,
) -> Result<Amount, CoreError> {
    let paid = payouts
        .paid_on(Date::of(at)?)
        .ok_or(CoreError::DayNotClosed)?;
    let residence = state.residence.map(|r| r.country);
    params.issuance.birthday_payout(year, residence, paid)
}

/// The years of childhood of `years` that flow in after `from` and not after
/// `upto`, and what they bring. One every `back_pay_days` days while the rules are
/// in force and the verification holds; time without one moves the rest
/// back, nothing lapses. Years above the lid of an age no document proves
/// wait for the document (ADR 0195).
pub(crate) fn flow(
    state: &AccountState,
    mut years: YearsOfLife,
    list: &[Params],
    payouts: &dyn PayoutDays,
    from: Timestamp,
    upto: Timestamp,
) -> Result<(Amount, YearsOfLife), CoreError> {
    let mut total = Amount::ZERO;
    let mut t = from;
    let mut paid: u32 = 0;
    while years.left() > 0 && paid < MAX_YEARS_AT_ONCE {
        let params = in_force_at(list, t)?;
        let rules = &params.issuance;
        let due = if rules.years.on && rules.years.back_pay_days > 0 {
            let next = years.since.checked_add(days(rules.years.back_pay_days)?)?;
            Some(next.max(t)).filter(|due| *due <= upto)
        } else {
            None
        };
        let change = next_change(list, t).filter(|start| *start <= upto);
        match (due, change) {
            (due, Some(change)) if due.is_none_or(|due| change <= due) => t = change,
            (Some(due), _) => {
                let level = level_at(state, due);
                let year = years.next();
                if level < rules.min_level || rules.unproven_age.counted(level, year) < year {
                    // It comes one span after the next verification
                    // ([`resume`]), or after the document.
                    break;
                }
                total = total.checked_add(year_pays(state, params, payouts, year, due)?)?;
                years.pay(year);
                years.since = due;
                paid = paid.saturating_add(1);
                t = due;
            }
            (None, _) => break,
        }
    }
    Ok((total, years))
}

/// Claims the next `n` years of childhood at once and sets them aside; not
/// a year the person has not lived.
fn claim_years(
    state: &mut AccountState,
    params: &Params,
    payouts: &dyn PayoutDays,
    n: u8,
    now: Timestamp,
) -> Result<(), CoreError> {
    let lived = match (state.years.until, state.born) {
        (Some(until), _) => until,
        (None, Some(born)) => born.age_on(Date::of(now)?),
        (None, None) => u16::MAX,
    };
    let level = level_at(state, now);
    for _ in 0..n {
        let year = state.years.next();
        let unproven = params.issuance.unproven_age.counted(level, year) < year;
        if year > lived.min(LAST_YEAR) || unproven {
            break;
        }
        let amount = year_pays(state, params, payouts, year, now)?;
        if state.years.until.is_none() {
            if state.years.none_paid() && !state.welcome_gift_made {
                // The first Capita of the account wait like a welcome gift.
                start_hold(state, params, now)?;
            }
            state.years.locked = state.years.locked.checked_add(amount)?;
            state.years.since = now;
        }
        state.years.pay(year);
        set_aside(state, params, amount, now)?;
    }
    Ok(())
}

/// The full payout begins if its step is proven and the age known: past
/// years flow in from now on, birthdays pay, nothing is locked any longer.
fn begin_full_payout(
    state: &mut AccountState,
    params: &Params,
    now: Timestamp,
) -> Result<(), CoreError> {
    let rules = &params.issuance.years;
    let step = if rules.on {
        rules.full_from
    } else {
        StepKind::Document
    };
    let (None, Some(born), true) = (state.years.until, state.born, state.years.has(step)) else {
        return Ok(());
    };
    state.years.until = Some(born.age_on(Date::of(now)?));
    state.years.since = now;
    state.years.locked = Amount::ZERO;
    Ok(())
}

/// The account was verified with a date of birth: the document step.
/// `state` carries level, date of birth and the welcome gift already; what
/// fell due before must have been accounted (`carry_forward`).
/// `corrected`: the date of birth stated before, if it was another.
/// `gift`: what the first verification just brought as the welcome gift.
pub(crate) fn document(
    state: &mut AccountState,
    params: &Params,
    payouts: &dyn PayoutDays,
    corrected: Option<Date>,
    gift: Amount,
    now: Timestamp,
) -> Result<(), CoreError> {
    let Some(born) = state.born else {
        return Ok(());
    };
    if let Some(before) = corrected {
        state.years.held = of_held(state.years.held, params, before, born, now)?;
    }
    // Whatever the level: `state` holds the new date from now on.
    if let (Some(until), Some(before)) = (state.years.until, corrected) {
        let today = Date::of(now)?;
        let (old, new) = (before.age_on(today), born.age_on(today));
        // The past ends at the age of today, less the birthdays missed: those
        // that passed without being paid. No other year is lost.
        let passed = until.saturating_add(1)..=old.min(LAST_YEAR);
        let missed = passed.filter(|year| !state.years.is_paid(*year)).count();
        let until = new.saturating_sub(u16::try_from(missed).unwrap_or(u16::MAX));
        state.years.until = Some(until);
        // The gift to a baby was year 1 of somebody older, unless a first
        // birthday came on top already.
        if until > 0 && state.years.is_paid(0) && !state.years.is_paid(1) {
            state.years.paid &= !bit_of(0);
            state.years.pay(1);
        }
    }
    if level_at(state, now) < params.issuance.min_level {
        return Ok(());
    }
    if level_at(state, now) >= params.issuance.unproven_age.proven_from {
        // The age is proven: what waited for that comes.
        let held = core::mem::take(&mut state.years.held);
        set_aside(state, params, held, now)?;
    }
    let first = !state.years.has(StepKind::Document);
    state.years.proven |= StepKind::Document.bit();
    begin_full_payout(state, params, now)?;
    if !gift.is_zero() {
        // The welcome gift is the first year of life – or, before the first
        // birthday, none.
        state.years.pay(born.age_on(Date::of(now)?).min(1));
    }
    let rules = &params.issuance.years;
    match rules.open_step(StepKind::Document) {
        Some(step) if rules.on && first => claim_years(state, params, payouts, step.years, now),
        _ => Ok(()),
    }
}

/// What of `held` ([`YearsOfLife::held`]) is due to somebody who was taken
/// for born on `stated` and was born on `born`: as much of it as the years
/// above the lid weigh today, compared with those stated, and never more.
fn of_held(
    held: Amount,
    params: &Params,
    stated: Date,
    born: Date,
    now: Timestamp,
) -> Result<Amount, CoreError> {
    let rules = &params.issuance;
    let today = Date::of(now)?;
    let above = |born: Date| -> Result<u64, CoreError> {
        let lid = rules.weight_of_age(rules.unproven_age.lid.unwrap_or(0))?;
        let weight = rules.weight_of_age(born.age_on(today))?;
        Ok(weight.millionths().saturating_sub(lid.millionths()))
    };
    let (before, after) = (above(stated)?, above(born)?);
    if after >= before {
        // As old as stated, or older.
        return Ok(held);
    }
    Ok(Amount::from_cents(mul_div(held.cents(), after, before)?))
}

/// The person moved from `old` to `new`: the years follow. What steps
/// before the full payout brought the new key is given back, for the person
/// was paid those years already or will be. Answers how much of that was
/// created and has to be burnt.
pub(crate) fn follow(old: &AccountState, new: &mut AccountState) -> Amount {
    let created = new.locked_years();
    let waiting = new.years.locked.min(new.issuance.carried);
    new.issuance.carried = new
        .issuance
        .carried
        .checked_sub(waiting)
        .unwrap_or(Amount::ZERO);
    new.years = old.years;
    created
}

/// The past flows on, from now: the authority reopened the account, or it
/// is verified again after its verification had run out. The time between
/// brings no year and costs none.
pub(crate) fn resume(state: &mut AccountState, now: Timestamp) {
    if state.years.until.is_some() {
        state.years.since = now;
    }
}

/// Plans what a proven step brings: the next years of childhood at once.
///
/// - Any step but the document one ([`crate::lifecycle::plan_attest`]), in
///   any order, each once.
/// - [`StepKind::FaceCheck`] repeats: before the step with the full payout
///   it brings the next year once `next_year_days` passed since the last.
/// - After that step the verification must hold.
pub fn plan_prove(
    state: &AccountState,
    list: &[Params],
    payouts: &dyn PayoutDays,
    kind: StepKind,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    require_active(state)?;
    let params = in_force_at(list, now)?;
    let rules = &params.issuance.years;
    let step = rules
        .open_step(kind)
        .filter(|_| rules.on && kind != StepKind::Document)
        .ok_or(CoreError::StepNotOpen)?;
    if state.years.until.is_some() && level_at(state, now) < params.issuance.min_level {
        return Err(CoreError::VerificationLapsed);
    }
    if kind == StepKind::FaceCheck {
        // From the full payout on the yearly check is a verification.
        if state.years.until.is_some() || state.years.none_paid() {
            return Err(CoreError::StepNotOpen);
        }
        if now < state.years.since.checked_add(days(rules.next_year_days)?)? {
            return Err(CoreError::YearNotOver);
        }
    } else if state.years.has(kind) {
        return Err(CoreError::StepProven);
    }
    carry_forward(&mut next, list, payouts, now)?;
    next.years.proven |= kind.bit();
    begin_full_payout(&mut next, params, now)?;
    claim_years(&mut next, params, payouts, step.years, now)?;
    Ok(Plan::of(next))
}
