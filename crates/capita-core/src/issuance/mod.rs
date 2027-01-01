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

//! Issuance: how much per-capita money an account may claim (ADR 0002).
//!
//! Nothing is issued until claimed. Two sources feed a claim:
//!
//! - **The payout schedule** (ADR 0036, [`schedule`]): every birthday of
//!   the holder since the last claim pays what one weighted year of age was
//!   paid that day, times the age weight of the holder, at most the yearly
//!   cap – if the account was verified on that day. The first verification
//!   pays the welcome gift once ([`crate::lifecycle::plan_attest`]).
//! - **By rate**: the rate of the ladder step of the account, limited by
//!   its cap. Between two claims the rate may change – a new parameter
//!   version starts, a verification expires, the seniority ramp rises – so
//!   the time is walked piece by piece and split wherever the rate changes.
//!
//! Both obey the claim window: what fell due longer ago lapses.

pub mod dose;
pub mod policy;
pub mod schedule;
pub mod years;

use core::cmp::max;

use alloc::vec;

use crate::account::{AccountState, IssuanceState};
use crate::attributes::VerificationLevel;
use crate::errors::{ArithmeticError, CoreError};
use crate::params::{check_sequence, in_force_at, next_change, Params, MAX_SEGMENTS};
use crate::plan::{begin, next_op, require_active, require_settled, Plan};
use crate::ports::{Event, LedgerOp, MintKind, PayoutDays, TransferPurpose};
use crate::types::{mul_div, Amount, Date, Duration, Rate, Timestamp};

use years::YearsOfLife;

/// Verification level that counts at `t`: the attested level until it
/// expires, afterwards none.
#[must_use]
pub fn level_at(state: &AccountState, t: Timestamp) -> VerificationLevel {
    match state.level_until {
        Some(until) if t >= until => VerificationLevel(0),
        _ => state.level,
    }
}

/// Rate of the ladder step that counts at `t`: the step of the account if
/// its verification level reaches it, otherwise the highest step the level
/// does reach (the step "falls back"); nothing if there is none.
#[must_use]
pub fn step_rate(params: &Params, state: &AccountState, t: Timestamp) -> Rate {
    let level = level_at(state, t);
    params
        .ladder
        .iter()
        .find(|s| s.id == state.tier && s.min_level <= level)
        .or_else(|| params.ladder.iter().rev().find(|s| s.min_level <= level))
        .map_or(Rate::ZERO, |s| s.rate)
}

/// Cap of the account at `t`, as an amount per `params.caps.period`.
///
/// - No residence, or a country without an entry: the global cap.
/// - Otherwise the cap of the country (GNI per person × share, scaled from
///   a year to the cap period), never below the global cap.
/// - With a seniority ramp: the cap rises from the starting level of the
///   account to that target in equal steps, once per cap period, and
///   reaches it after `caps.ramp`. A target at or below the starting level
///   applies at once.
pub fn cap_at(params: &Params, state: &AccountState, t: Timestamp) -> Result<Amount, CoreError> {
    let caps = &params.caps;
    let floor = caps.global_cap;
    let entry = state
        .residence
        .and_then(|r| caps.by_country.iter().find(|c| c.country == r.country));
    let Some(entry) = entry else {
        return Ok(floor);
    };
    let per_year = entry.pct.of(entry.gni_per_capita)?;
    let per_period = mul_div(per_year.cents(), caps.period.secs(), Duration::YEAR.secs())?;
    let target = max(floor, Amount::from_cents(per_period));
    if caps.ramp.is_zero() {
        return Ok(target);
    }
    let from = state.cap_ramp.from;
    let from = mul_div(from.amount().cents(), caps.period.secs(), from.per().secs())?;
    let from = max(floor, Amount::from_cents(from));
    if from >= target {
        return Ok(target);
    }
    let age = t.secs().saturating_sub(state.cap_ramp.since.secs());
    let period = caps.period.secs();
    let done = age
        .checked_div(period)
        .ok_or(ArithmeticError::DivisionByZero)?;
    let total = caps.ramp.secs().div_ceil(period);
    if done >= total {
        return Ok(target);
    }
    let gap = target.checked_sub(from)?;
    let risen = mul_div(gap.cents(), done, total)?;
    Ok(from.checked_add(Amount::from_cents(risen))?)
}

/// Effective rate at `t`: the step rate, limited by the cap.
pub fn effective_rate(
    params: &Params,
    state: &AccountState,
    t: Timestamp,
) -> Result<Rate, CoreError> {
    let cap = Rate::new(cap_at(params, state, t)?, params.caps.period)?;
    Ok(step_rate(params, state, t).min_value(cap))
}

/// Next moment after `t` at which the seniority ramp of the account rises.
fn next_ramp_step(
    params: &Params,
    state: &AccountState,
    t: Timestamp,
) -> Result<Option<Timestamp>, CoreError> {
    let caps = &params.caps;
    if caps.ramp.is_zero() || state.residence.is_none() {
        return Ok(None);
    }
    let since = state.cap_ramp.since;
    let period = caps.period.secs();
    let Some(age) = t.secs().checked_sub(since.secs()) else {
        // The ramp has not started yet: its first step comes one period
        // after its start.
        return Ok(Some(since.checked_add(caps.period)?));
    };
    let done = age
        .checked_div(period)
        .ok_or(ArithmeticError::DivisionByZero)?;
    if done >= caps.ramp.secs().div_ceil(period) {
        return Ok(None);
    }
    let steps = done.checked_add(1).ok_or(ArithmeticError::Overflow)?;
    let offset = steps.checked_mul(period).ok_or(ArithmeticError::Overflow)?;
    Ok(Some(since.checked_add(Duration::from_secs(offset))?))
}

/// Earliest moment in the open interval (`t`, `end`) at which the effective
/// rate may change.
fn next_break(
    list: &[Params],
    state: &AccountState,
    t: Timestamp,
    end: Timestamp,
) -> Result<Option<Timestamp>, CoreError> {
    let rules = next_change(list, t);
    let expiry = state.level_until.filter(|until| *until > t);
    let ramp = next_ramp_step(in_force_at(list, t)?, state, t)?;
    Ok([rules, expiry, ramp]
        .into_iter()
        .flatten()
        .min()
        .filter(|b| *b < end))
}

/// What the birthdays of the holder pay that begin after `from` and not
/// after `upto` (ADR 0026, ADR 0036).
///
/// A birthday begins at 00:00 UTC of its day and pays what one weighted
/// year of age is paid that day (`days`), times the age weight of the age
/// completed, at most the yearly cap – under the rules in force at that
/// moment, if the account is verified at that moment. A birthday on which
/// the verification had run out pays nothing, and never will. An age no
/// document proves counts at most the lid of the rules; what the years above
/// it would have paid is noted as held back ([`YearsOfLife::held`]).
///
/// The verification of the account must not have changed between `from`
/// and `upto` other than by running out: every such change accounts the
/// time before it first (`carry_forward`).
pub fn birthdays_due(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    from: Timestamp,
    upto: Timestamp,
) -> Result<Amount, CoreError> {
    Ok(birthdays(state, list, days, from, upto)?.0)
}

/// [`birthdays_due`], and the years of life after it.
fn birthdays(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    from: Timestamp,
    upto: Timestamp,
) -> Result<(Amount, YearsOfLife), CoreError> {
    let mut years = state.years;
    let Some(born) = state.born else {
        return Ok((Amount::ZERO, years));
    };
    let mut total = Amount::ZERO;
    let mut age = born.age_on(Date::of(from)?);
    let mut pieces: u32 = 0;
    loop {
        age = match age.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        // No birthday that a timestamp cannot name lies after `from`.
        let Some(date) = born.birthday(age) else {
            break;
        };
        let Some(day) = date.start() else {
            break;
        };
        if day > upto {
            break;
        }
        pieces = pieces.checked_add(1).ok_or(ArithmeticError::Overflow)?;
        if pieces > MAX_SEGMENTS {
            return Err(CoreError::TooManySegments);
        }
        if day <= from {
            // Not reached: the age on the day of `from` counts every
            // birthday up to `from`. Kept so that none can pay twice.
            continue;
        }
        let rules = &in_force_at(list, day)?.issuance;
        let level = level_at(state, day);
        if level < rules.min_level || !years.birthday_pays(&rules.years, age) {
            continue;
        }
        let paid = days.paid_on(date).ok_or(CoreError::DayNotClosed)?;
        let residence = state.residence.map(|r| r.country);
        let counted = rules.unproven_age.counted(level, age);
        let payout = rules.birthday_payout(counted, residence, paid)?;
        if counted < age {
            let proven = rules.birthday_payout(age, residence, paid)?;
            let above = proven.checked_sub(payout).unwrap_or(Amount::ZERO);
            years.held = years.held.checked_add(above)?;
        }
        total = total.checked_add(payout)?;
        years.birthday_paid(age, day);
    }
    Ok((total, years))
}

/// Result of [`accrue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accrued {
    /// Entitlement for the time from `from` to the end of the accrual.
    pub amount: Amount,
    /// Start of the time covered (later than the previous end if older
    /// entitlement lapsed).
    pub from: Timestamp,
    /// Bookkeeping after the accrual.
    pub issuance: IssuanceState,
    /// The years of life accounted after it (ADR 0120).
    pub years: YearsOfLife,
}

/// Entitlement of the account from where its bookkeeping stands up to
/// `upto`. Pure: returns the amount and the new bookkeeping, changes
/// nothing.
///
/// `list` holds every parameter version in force between
/// `state.issuance.paid_until` and `upto` (`ParamsStore::in_force`).
/// With a claim window, entitlement older than it lapses; a window of zero
/// means none (rules diary 14): nothing lapses for not being claimed.
pub fn accrue(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    upto: Timestamp,
) -> Result<Accrued, CoreError> {
    let mut iss = state.issuance;
    if upto <= iss.paid_until {
        return accrue_span(state, iss, list, days, upto);
    }
    let window = in_force_at(list, upto)?.claim_window;
    if !window.is_zero() && upto.duration_since(iss.paid_until)? > window {
        lapse(state, &mut iss, list, upto.checked_sub(window)?)?;
    }
    accrue_span(state, iss, list, days, upto)
}

/// Lets the entitlement before `start` lapse: the bookkeeping `iss` of
/// `state` stands at `start` afterwards, with nothing paid for the time
/// before.
pub(crate) fn lapse(
    state: &AccountState,
    iss: &mut IssuanceState,
    list: &[Params],
    start: Timestamp,
) -> Result<(), CoreError> {
    iss.anchor = start;
    iss.paid_since_anchor = Amount::ZERO;
    iss.paid_until = start;
    iss.rate = effective_rate(in_force_at(list, start)?, state, start)?;
    Ok(())
}

/// [`accrue`] without a claim window: everything from where the
/// bookkeeping `iss` stands up to `upto`. Accruing up to a moment and on
/// from there gives the same as accruing at once: segments break at the
/// same moments, and the rate accrues from its anchor.
pub(crate) fn accrue_span(
    state: &AccountState,
    mut iss: IssuanceState,
    list: &[Params],
    days: &dyn PayoutDays,
    upto: Timestamp,
) -> Result<Accrued, CoreError> {
    if upto <= iss.paid_until {
        return Ok(Accrued {
            amount: Amount::ZERO,
            from: iss.paid_until,
            issuance: iss,
            years: state.years,
        });
    }
    let from = iss.paid_until;
    let mut total = Amount::ZERO;
    let mut t = from;
    let mut pieces: u32 = 0;
    loop {
        let rate = effective_rate(in_force_at(list, t)?, state, t)?;
        if !rate.same_value(iss.rate) {
            // The rate changes at `t`: close the segment, start a new one.
            let due = iss.rate.accrued(t.duration_since(iss.anchor)?)?;
            total = total.checked_add(due.checked_sub(iss.paid_since_anchor)?)?;
            iss.anchor = t;
            iss.paid_since_anchor = Amount::ZERO;
            iss.rate = rate;
        }
        let Some(next) = next_break(list, state, t, upto)? else {
            break;
        };
        pieces = pieces.checked_add(1).ok_or(ArithmeticError::Overflow)?;
        if pieces > MAX_SEGMENTS {
            return Err(CoreError::TooManySegments);
        }
        t = next;
    }
    let due = iss.rate.accrued(upto.duration_since(iss.anchor)?)?;
    total = total.checked_add(due.checked_sub(iss.paid_since_anchor)?)?;
    // The birthdays, and the past years of life that flow in: never the same
    // year twice. A birthday can end childhood, so it comes first.
    let (paid, years) = birthdays(state, list, days, from, upto)?;
    let (flowed, years) = years::flow(state, years, list, days, from, upto)?;
    total = total.checked_add(flowed)?.checked_add(paid)?;
    iss.paid_since_anchor = due;
    iss.paid_until = upto;
    Ok(Accrued {
        amount: total,
        from,
        issuance: iss,
        years,
    })
}

/// Accounts everything accrued up to `now` under the present conditions and
/// sets it aside (`carried`) for the next claim; an account the authority
/// froze accrues nothing, a locked one does (`AccountStatus::accrues`).
/// Called before a step,
/// level, residence, date of birth or status changes, so that the change
/// never reaches back in time. With ripening switched on, the amount set
/// aside becomes mintable one ripening period after `now`.
pub(crate) fn carry_forward(
    state: &mut AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    now: Timestamp,
) -> Result<(), CoreError> {
    if !state.status.accrues() {
        return Ok(());
    }
    let accrued = accrue(state, list, days, now)?;
    state.issuance = accrued.issuance;
    state.years = accrued.years;
    set_aside(state, in_force_at(list, now)?, accrued.amount, now)
}

/// Sets `amount` aside (`carried`) for the next claim. With ripening
/// switched on it becomes mintable one ripening period after `now`.
pub(crate) fn set_aside(
    state: &mut AccountState,
    params: &Params,
    amount: Amount,
    now: Timestamp,
) -> Result<(), CoreError> {
    if amount.is_zero() {
        return Ok(());
    }
    let ripe_at = now.checked_add(params.ripening)?;
    let iss = &mut state.issuance;
    iss.carried_ripe_at = if iss.carried.is_zero() {
        ripe_at
    } else {
        max(iss.carried_ripe_at, ripe_at)
    };
    iss.carried = iss.carried.checked_add(amount)?;
    Ok(())
}

/// Takes over the date of birth an identity service states and accounts
/// the welcome gift of the first verification (ADR 0036): the seed, or
/// what one weighted year is paid today when that is more – once per
/// person, set aside for the next claim; a host pays it at once by
/// claiming right after. Only a statement with a date of birth makes a
/// member (a document check, diary 30).
///
/// `state` already carries the level the statement gives. Whatever fell due
/// under the old date of birth must have been accounted before
/// (`carry_forward`). A statement without a date of birth leaves one stated
/// earlier untouched.
///
/// Where the years of life are in force (ADR 0120), there is no gift besides
/// them: the first year is one of them.
pub(crate) fn take_birth(
    state: &mut AccountState,
    params: &Params,
    days: &dyn PayoutDays,
    born: Option<Date>,
    now: Timestamp,
) -> Result<(), CoreError> {
    let before = state.born;
    if let Some(born) = born {
        if born > Date::of(now)? {
            return Err(CoreError::AttestationNotValid);
        }
        state.born = Some(born);
    }
    let corrected = before.filter(|before| Some(*before) != state.born);
    let rules = &params.issuance;
    let mut gift = Amount::ZERO;
    if state.born.is_some() && !state.welcome_gift_made && level_at(state, now) >= rules.min_level {
        // Nor one for whom a step claimed the first year already.
        if !rules.years.on && state.years.none_paid() {
            let paid = days
                .paid_on(Date::of(now)?)
                .ok_or(CoreError::DayNotClosed)?;
            gift = rules.welcome_gift(paid);
        }
        state.welcome_gift_made = true;
        start_hold(state, params, now)?;
        set_aside(state, params, gift, now)?;
    }
    years::document(state, params, days, corrected, gift, now)
}

/// The first verification of a person starts the new-member hold (ADR
/// 0044): what it brought waits, set aside, and nothing else is created.
pub(crate) fn start_hold(
    state: &mut AccountState,
    params: &Params,
    now: Timestamp,
) -> Result<(), CoreError> {
    let rules = &params.issuance;
    if rules.new_member_hold_days > 0 {
        let secs = Duration::DAY
            .secs()
            .checked_mul(u64::from(rules.new_member_hold_days))
            .ok_or(ArithmeticError::Overflow)?;
        let hold = Duration::from_secs(secs);
        state.held_until = Some(now.checked_add(hold)?);
    }
    Ok(())
}

/// Plans a claim of per-capita money.
///
/// Mints the entitlement accrued since the last claim (birthdays and rate,
/// up to `now` minus the ripening delay) plus anything set aside earlier
/// that is ripe. While
/// debt is recorded, `repayment_share` of the amount goes on to the lender.
/// A claim with nothing to mint returns a plan without operations.
///
/// With demurrage switched on and debt recorded, the host settles the
/// account of the lender up to `now` before it applies the plan (the core
/// does not see that account here).
///
/// `list`: every parameter version in force between
/// `state.issuance.paid_until` and `now`; `days`: the live numbers of the
/// days since then (a birthday on a day not closed yet is refused:
/// [`CoreError::DayNotClosed`]).
///
/// During the new-member hold nothing is minted ([`CoreError::OnHold`]);
/// the first claim from its end on releases it: it mints the welcome gift
/// and everything that fell due meanwhile at once (ADR 0044).
///
/// Offene Frage: B4 claim or automatic – "automatic" is the host calling
/// this function on a schedule.
pub fn plan_claim(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    require_active(state)?;
    let params = in_force_at(list, now)?;
    require_settled(state, params, now)?;
    if let Some(until) = state.held_until {
        if now < until {
            return Err(CoreError::OnHold);
        }
        next.held_until = None;
    }

    // Ripening = delayed mint: only what accrued up to the horizon is ripe.
    let mut issued = Amount::ZERO;
    let mut covered = (state.issuance.paid_until, state.issuance.paid_until);
    if let Ok(horizon) = now.checked_sub(params.ripening) {
        let accrued = accrue(state, list, days, horizon)?;
        next.issuance = accrued.issuance;
        next.years = accrued.years;
        issued = accrued.amount;
        covered = (accrued.from, accrued.issuance.paid_until);
    }
    if !next.issuance.carried.is_zero() && now >= next.issuance.carried_ripe_at {
        issued = issued.checked_add(next.issuance.carried)?;
        next.issuance.carried = Amount::ZERO;
    }
    if issued.is_zero() {
        return Ok(Plan::of(next));
    }
    next.issuance.last_claim = now;

    let mut ops = vec![LedgerOp::Mint {
        id: next_op(&mut next)?,
        to: state.id,
        amount: issued,
        kind: MintKind::Issued,
    }];
    let mut repaid = Amount::ZERO;
    // Nothing that cannot leave the account goes to the lender.
    if !state.loan.outstanding.is_zero() && next.years.locked.is_zero() {
        let lender = state
            .loan
            .lender
            .ok_or(CoreError::InvalidState("debt without a lender"))?;
        repaid = params
            .loans
            .repayment_share
            .of(issued)?
            .min(issued)
            .min(state.loan.outstanding);
        if !repaid.is_zero() {
            ops.push(LedgerOp::Transfer {
                id: next_op(&mut next)?,
                from: state.id,
                to: lender,
                amount: repaid,
                purpose: TransferPurpose::LoanRepayment,
            });
            next.loan.outstanding = state.loan.outstanding.checked_sub(repaid)?;
            if next.loan.outstanding.is_zero() {
                next.loan.lender = None;
            }
        }
    }
    let events = vec![Event::Claimed {
        account: state.id,
        issued,
        repaid,
        from: covered.0,
        to: covered.1,
    }];
    Ok(Plan {
        state: next,
        ops,
        events,
    })
}

/// Plans the mint of money bought with ordinary money. The payment itself
/// was handled and confirmed outside the core. Purchased money is available
/// at once; no function exists for the way back.
pub fn plan_purchase(
    state: &AccountState,
    params: &Params,
    amount: Amount,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    let mut next = begin(state, now)?;
    require_active(state)?;
    require_settled(state, params, now)?;
    if amount.is_zero() {
        return Err(CoreError::ZeroAmount);
    }
    let ops = vec![LedgerOp::Mint {
        id: next_op(&mut next)?,
        to: state.id,
        amount,
        kind: MintKind::Purchased,
    }];
    let events = vec![Event::Purchased {
        account: state.id,
        amount,
        at: now,
    }];
    Ok(Plan {
        state: next,
        ops,
        events,
    })
}
