// Capita Money – pallet-capita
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

//! The live numbers of the payout schedule (ADR 0036): what the chain
//! counts, and how it closes a day.
//!
//! Counted as things happen: verified members by birthday and by age (so
//! that a day only looks at the people whose birthday it is), accounts
//! opened per day (expected new members), paid sales per day (market
//! revenue). A day closes when the clock of the chain reaches it (ADR
//! 0042): the timestamp of a block is set before any call of the block, and
//! setting it closes the days not closed yet, in order, at most
//! [`DAYS_PER_BLOCK`] in one block – so no call closes a day, and a block
//! after a halt of the chain is not overloaded; the blocks after it close
//! the rest, and calls wait for that (`DayNotClosed`). The numbers of the
//! day follow from the counts (`capita_core::issuance::schedule::
//! live_numbers`), are stored as the live numbers and as the record of the
//! day, which birthdays and welcome gifts are paid with.
//!
//! The age weights are summed anew at every close from the members by age
//! ([`AgeCounts`](crate::pallet::AgeCounts)): new rules need no recount
//! over all members, and the cost of a close does not grow with them.

use alloc::vec::Vec;
use core::marker::PhantomData;

use capita_core::account::{AccountState, AccountStatus};
use capita_core::errors::CoreError;
use capita_core::history::MAX_VERSIONS_PER_CALL;
use capita_core::issuance::dose::{self, DoseStep, UseCounts, UseRecord};
use capita_core::issuance::level_at;
use capita_core::issuance::schedule::{
    live_numbers, DayCounts, EXPECTED_MEMBER_DAYS, REVENUE_DAYS,
};
use capita_core::lifecycle;
use capita_core::params::{DoseParams, IssuanceParams, Params, MAX_HOLD_DAYS};
use capita_core::ports::PayoutDays;
use capita_core::types::{AccountId as CoreId, Amount, Date, Timestamp, WeightedYears};
use frame_support::pallet_prelude::*;
use frame_support::storage::{with_storage_layer, with_transaction, TransactionOutcome};
use frame_support::traits::OnTimestampSet;

use crate::pallet::{
    Accounts, AgeCounts, Balances, BirthdayCohorts, CapitaInCirculation, ClosedUntil, Config,
    CountedSales, CurrentDoseStep, DayRecords, DayRules, DistributionBaseline,
    DistributionBaselineChange, EndsAt, EndsFrom, EndsOn, Error, Event, ExpectedNewMembers,
    LapsedFrom, LapsedMembers, LapsedOn, MarketRevenueLast365Days, Members, OpenedOn, Pallet,
    ParamsCount, ParamsVersions, PayoutCeiling, PlaceAt, PlaceOf, Places, RecentBaselines, Rested,
    SalesOn, TotalAgeWeight, TotalSupply, UncoveredRoom, UseOf, UseOn, VerifiedMembers,
    WeightOfVerifiedMembers,
};
use crate::WeightInfo;

/// Most days one block closes. A day close costs some 25 milliseconds of a
/// block's 2 seconds (`weights.rs`), so a block after a halt keeps most of
/// its room for calls; after a halt of a year the chain has caught up
/// within 46 blocks (under 5 minutes).
pub const DAYS_PER_BLOCK: u32 = 8;

/// Seconds of a day.
const DAY_SECONDS: u64 = 86_400;

/// Most members one block stops counting on the last day of their
/// verification, once that day is closed: the day after counts without
/// them, and nobody has to wait at midnight. 700 000 a day, some 0.6
/// milliseconds each.
pub const LAPSES_PER_BLOCK: u32 = 50;

/// Most of them before a day is closed that comes too early for that (after
/// a halt): the day waits until all have left.
pub const LAPSES_BEFORE_CLOSE: u32 = 400;

/// What one of them may cost, in reads and in writes.
const LAPSE_COST: u64 = 14;

/// Days after which an account that could not close is looked at again.
pub const REST_AGAIN: u32 = 30;

/// The age from which the years until an account closes by itself count.
const GROWN_UP: u16 = 18;

/// Setting the clock of a block closes the days it reached (ADR 0042). The
/// runtime names the pallet in `pallet_timestamp::Config::OnTimestampSet`.
impl<T: Config, Moment> OnTimestampSet<Moment> for Pallet<T> {
    fn on_timestamp_set(_moment: Moment) {
        let weight = Pallet::<T>::close_due_days();
        frame_system::Pallet::<T>::register_extra_weight_unchecked(
            weight,
            DispatchClass::Mandatory,
        );
    }
}

/// The record of closed days, as the rules ask for it: what one weighted
/// year of age was paid on a day.
pub struct ChainDays<T>(PhantomData<T>);

impl<T> Default for ChainDays<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T: Config> PayoutDays for ChainDays<T> {
    fn paid_on(&self, day: Date) -> Option<Amount> {
        let number = day.day_number()?;
        DayRecords::<T>::get(number).map(|numbers| numbers.paid_per_weighted_year())
    }
}

/// The day number of a moment.
pub(crate) fn day_of(t: Timestamp) -> Result<u32, CoreError> {
    Date::of(t)?
        .day_number()
        .ok_or(CoreError::OutOfRange("time before 1970"))
}

/// The day an account was opened.
fn opened_day(state: &AccountState) -> Option<u32> {
    day_of(state.opened_at).ok()
}

/// Weighted years of `count` people of `age`.
fn weight_of(rules: &IssuanceParams, age: u16, count: u32) -> Result<WeightedYears, CoreError> {
    Ok(rules.weight_of_age(age)?.times(u64::from(count))?)
}

/// Where a date of birth is filed: month and day.
fn cohort(born: Date) -> (u8, u8) {
    (born.month(), born.day())
}

impl<T: Config> Pallet<T> {
    /// The last closed day, as a date: the day members are counted on.
    fn closed_date() -> Result<Date, DispatchError> {
        let day = ClosedUntil::<T>::get().ok_or(Error::<T>::DayNotClosed)?;
        Date::from_day_number(day).map_err(Self::rule)
    }

    /// Whether the day of `now` is closed.
    pub(crate) fn day_closed(now: Timestamp) -> Result<bool, DispatchError> {
        let today = day_of(now).map_err(Self::rule)?;
        Ok(ClosedUntil::<T>::get().is_some_and(|last| last >= today))
    }

    /// The day to close next, if the clock has reached one: the day after
    /// the last closed, or today on a chain that never closed one.
    fn due_day() -> Option<u32> {
        let today = day_of(Self::now()).ok()?;
        match ClosedUntil::<T>::get() {
            Some(last) if last >= today => None,
            Some(last) => Some(last.saturating_add(1)),
            None => Some(today),
        }
    }

    /// Closes the days the clock has reached, in order, at most
    /// [`DAYS_PER_BLOCK`]; answers the weight used. Each day closes as a
    /// whole or not at all: a day that cannot close (an overflow – a bug)
    /// stays open and is tried again with the next block, and the calls
    /// that need it fail until then.
    ///
    /// A day counts whose verification holds when it begins. The numbers of
    /// today are taken: whoever is not verified any more when tomorrow
    /// begins leaves the counts in the course of today
    /// ([`LAPSES_PER_BLOCK`]). Only who is left over then, as after a halt,
    /// leaves right before the day is closed ([`LAPSES_BEFORE_CLOSE`]).
    ///
    /// While an update converts the records (ADR 0170) no day closes, for not
    /// all of them can be read. The days that end meanwhile close afterwards,
    /// as after a halt.
    pub fn close_due_days() -> Weight {
        if T::Paused::get() {
            return T::DbWeight::get().reads(2);
        }
        let (weight, _) = Self::close_due();
        let Ok(today) = day_of(Self::now()) else {
            return weight;
        };
        if !Self::ready() {
            return weight;
        }
        let mut left = LAPSES_PER_BLOCK;
        let (_, lapsed) = Self::lapse_until(today.saturating_add(1), &mut left);
        weight
            .saturating_add(lapsed)
            .saturating_add(Self::rest_one(today).1)
    }

    /// Closes the next account that was without a verification for too long
    /// (rule 20), one a block. What stands in the way – a freeze by the
    /// authority, a move that waits, children, an open purchase – puts it off
    /// by [`REST_AGAIN`] days. Answers whether that was all for `today`.
    fn rest_one(today: u32) -> (bool, Weight) {
        let db = T::DbWeight::get();
        let after = T::CloseAfter::get();
        let (Some(last), Some(start)) = (
            today.checked_sub(after).filter(|_| after > 0),
            LapsedFrom::<T>::get(),
        ) else {
            return (true, db.reads(2));
        };
        let mut day = start;
        let mut looked = 0_u32;
        let account = loop {
            if day > last || looked == LAPSES_PER_BLOCK {
                break None;
            }
            looked = looked.saturating_add(1);
            if let Some(account) = LapsedOn::<T>::iter_key_prefix(day).next() {
                break Some(account);
            }
            day = day.saturating_add(1);
        };
        if day != start {
            LapsedFrom::<T>::put(day);
        }
        let weight = db.reads_writes(u64::from(looked).saturating_add(2), 1);
        let Some(account) = account else {
            return (day > last, weight);
        };
        let may = matches!(
            Self::status_of(&account),
            Some(AccountStatus::Active | AccountStatus::HolderFrozen)
        ) && !<T::Dependants as crate::Dependants>::any(&account)
            && !<T::Holds as crate::Holds>::promised(&account);
        let closed = may
            .then_some(())
            .ok_or(DispatchError::Unavailable)
            .and_then(|()| {
                with_storage_layer(|| {
                    Self::do_set_status(account, AccountStatus::Closed)?;
                    Rested::<T>::insert(account, today);
                    Self::deposit_event(Event::ClosedByItself { account });
                    Ok(())
                })
            });
        let weight = weight.saturating_add(Self::rest_weight());
        let Err(why) = closed else {
            return (false, weight);
        };
        // Asleep across more versions of the rules than one step loads: they
        // are taken in one step a block, then it closes.
        if why == Error::<T>::TooManyVersions.into()
            && with_storage_layer(|| Self::do_catch_up(account, Self::version_then(&account)?))
                .is_ok()
        {
            return (false, weight);
        }
        Self::note_lapse(account, last.saturating_add(REST_AGAIN));
        (false, weight)
    }

    /// The most [`Self::rest_one`] costs beyond its look at the days.
    fn rest_weight() -> Weight {
        T::WeightInfo::set_status()
            .saturating_add(Self::years_weight())
            .saturating_add(<T::Holds as crate::Holds>::weight())
            .saturating_add(<T::Moves as crate::Moves>::weight())
            .saturating_add(<T::Dependants as crate::Dependants>::weight())
            .saturating_add(T::WeightInfo::catch_up())
            .saturating_add(T::DbWeight::get().reads_writes(24, 6))
    }

    /// The person of an account that closed by itself was verified again: it
    /// opens, empty. Does nothing for any other account.
    pub(crate) fn reopen(account: CoreId, list: &[Params], now: Timestamp) -> DispatchResult {
        if Rested::<T>::take(account).is_none() {
            return Ok(());
        }
        let state = Accounts::<T>::get(account).ok_or(Error::<T>::NoAccount)?;
        let plan = lifecycle::plan_reopen(&state, list, now).map_err(Self::rule)?;
        Self::apply(plan)?;
        // A member once: the count takes them back as one whose check ran out.
        Self::note_lapse(account, day_of(now).map_err(Self::rule)?);
        Ok(())
    }

    /// Notes from which day on `account` is without a verification.
    fn note_lapse(account: CoreId, day: u32) {
        Self::forget_lapse(&account);
        LapsedMembers::<T>::insert(account, day);
        LapsedOn::<T>::insert(day, account, ());
        if LapsedFrom::<T>::get().is_none_or(|from| from > day) {
            LapsedFrom::<T>::put(day);
        }
    }

    /// Takes the note back; answers whether there was one.
    fn forget_lapse(account: &CoreId) -> bool {
        let Some(day) = LapsedMembers::<T>::take(account) else {
            return false;
        };
        LapsedOn::<T>::remove(day, account);
        true
    }

    /// The first day without the verification of `state`: the one after its
    /// end, or today for one that was taken back. For a child not before the
    /// day it is grown up: it cannot do anything about parents who no longer
    /// verify.
    pub(crate) fn lapse_day(state: Option<AccountState>) -> u32 {
        let today = day_of(Self::now()).unwrap_or(0);
        let grown = state
            .as_ref()
            .and_then(|state| state.born?.birthday(GROWN_UP)?.day_number())
            .unwrap_or(0);
        state
            .and_then(|state| state.level_until)
            .and_then(|until| u32::try_from(until.secs().div_ceil(DAY_SECONDS)).ok())
            // Members leave in the course of the day before.
            .map_or(today, |day| day.min(today.saturating_add(1)))
            .max(grown)
    }

    /// Files a lapsed member by the day, in the update that began to count it.
    pub(crate) fn file_lapsed(account: CoreId) {
        Self::note_lapse(account, Self::lapse_day(Accounts::<T>::get(account)));
    }

    /// Whether the clock's day is closed, so that everybody can pay and be
    /// paid. After a halt it takes a few blocks, and not while an update
    /// converts the records.
    #[must_use]
    pub fn ready() -> bool {
        !T::Paused::get() && Self::day_closed(Self::now()).unwrap_or(false)
    }

    /// Stops counting the members whose verification ran out by the
    /// beginning of `last`, at most `left`; answers whether that was all, and
    /// the weight used.
    fn lapse_until(last: u32, left: &mut u32) -> (bool, Weight) {
        let db = T::DbWeight::get();
        let mut weight = db.reads(1);
        // Nobody was ever counted whose verification ends.
        let Some(start) = EndsFrom::<T>::get() else {
            return (true, weight);
        };
        let mut day = start;
        while day <= last && *left > 0 {
            let ended: Vec<CoreId> = EndsOn::<T>::iter_key_prefix(day)
                .take(usize::try_from(*left).unwrap_or(usize::MAX))
                .collect();
            weight.saturating_accrue(db.reads(1));
            if ended.is_empty() {
                day = day.saturating_add(1);
                *left = left.saturating_sub(1);
            }
            for account in ended {
                *left = left.saturating_sub(1);
                weight.saturating_accrue(db.reads_writes(LAPSE_COST, LAPSE_COST));
                let result = with_transaction(|| match Self::lapse(account) {
                    Ok(()) => TransactionOutcome::Commit(Ok(())),
                    Err(error) => TransactionOutcome::Rollback(Err::<(), DispatchError>(error)),
                });
                if result.is_err() {
                    // A bug. The day must close all the same.
                    frame_support::defensive!("a member could not be uncounted");
                    Self::forget_end(account);
                }
            }
        }
        if day != start {
            EndsFrom::<T>::put(day);
            weight.saturating_accrue(db.writes(1));
        }
        (day > last, weight)
    }

    /// The verification of a member ran out.
    pub(crate) fn lapse(account: CoreId) -> DispatchResult {
        Self::uncount_member(account)?;
        Self::file_lapsed(account);
        Self::deposit_event(Event::MemberLapsed { account });
        Ok(())
    }

    /// Whether `account` is a member, counted or with a verification that
    /// ran out: no longer an expected new one.
    pub(crate) fn was_member(account: &CoreId) -> bool {
        Members::<T>::contains_key(account) || LapsedMembers::<T>::contains_key(account)
    }

    /// Notes when the verification of the counted member `account` ends.
    pub(crate) fn note_end(account: CoreId, until: Option<Timestamp>) -> DispatchResult {
        Self::forget_end(account);
        let Some(until) = until else {
            return Ok(());
        };
        let day =
            u32::try_from(until.secs().div_ceil(DAY_SECONDS)).map_err(|_| Error::<T>::Overflow)?;
        EndsAt::<T>::insert(account, day);
        EndsOn::<T>::insert(day, account, ());
        if EndsFrom::<T>::get().is_none_or(|from| from > day) {
            EndsFrom::<T>::put(day);
        }
        Ok(())
    }

    fn forget_end(account: CoreId) {
        if let Some(day) = EndsAt::<T>::take(account) {
            EndsOn::<T>::remove(day, account);
        }
    }

    /// Closes every day the clock has reached, as the blocks after a jump
    /// of the clock would: for tests and benchmarks, which set the clock
    /// without making the blocks in between.
    #[cfg(any(feature = "std", feature = "runtime-benchmarks"))]
    pub fn catch_up_days() {
        loop {
            let at = || {
                let counted = VerifiedMembers::<T>::get();
                (
                    ClosedUntil::<T>::get(),
                    DayRules::<T>::get(),
                    EndsFrom::<T>::get(),
                    counted,
                )
            };
            let before = at();
            Self::close_due_days();
            if at() == before {
                break;
            }
        }
        if let (true, Ok(today)) = (Self::ready(), day_of(Self::now())) {
            while !Self::rest_one(today).0 {}
        }
    }

    /// [`Self::close_due_days`]: the weight used and the days closed.
    fn close_due() -> (Weight, u32) {
        let db = T::DbWeight::get();
        // The clock and the last closed day; the rules only if a day is due.
        let mut weight = db.reads(2);
        let Some(mut day) = Self::due_day() else {
            return (weight, 0);
        };
        // The rules: the version the last close found in force, and those
        // that began since – each read once, at most a call's worth per
        // block (the rest waits for the next block).
        let count = ParamsCount::<T>::get();
        let mut index = DayRules::<T>::get();
        weight.saturating_accrue(db.reads(3));
        let Some(mut rules) = ParamsVersions::<T>::get(index).filter(|_| index < count) else {
            return (weight, 0);
        };
        let mut ahead: Option<Params> = None;
        let mut looked: u32 = 0;
        let mut closed = 0;
        let mut left = LAPSES_BEFORE_CLOSE;
        'days: while closed < DAYS_PER_BLOCK {
            let Some(start) = Date::from_day_number(day)
                .ok()
                .and_then(|date| date.start())
            else {
                frame_support::defensive!("a day without a start");
                break;
            };
            // The version in force at the start of the day.
            loop {
                if ahead.is_none() {
                    let Some(next) = index.checked_add(1).filter(|next| *next < count) else {
                        break;
                    };
                    if looked >= MAX_VERSIONS_PER_CALL {
                        break 'days;
                    }
                    looked = looked.saturating_add(1);
                    weight.saturating_accrue(db.reads(1));
                    ahead = ParamsVersions::<T>::get(next);
                }
                match ahead.take() {
                    Some(next) if next.valid_from <= start => {
                        index = index.saturating_add(1);
                        rules = next;
                    }
                    later => {
                        ahead = later;
                        break;
                    }
                }
            }
            let (all_left, lapsed) = Self::lapse_until(day, &mut left);
            weight.saturating_accrue(lapsed);
            if !all_left {
                break;
            }
            let result = with_transaction(|| match Self::close_day(&rules, day) {
                Ok(looked_back) => TransactionOutcome::Commit(Ok(looked_back)),
                Err(error) => TransactionOutcome::Rollback(Err(error)),
            });
            weight.saturating_accrue(T::WeightInfo::close_day());
            let Ok(looked_back) = result else {
                frame_support::defensive!("a day could not be closed");
                break;
            };
            weight.saturating_accrue(db.reads(u64::from(looked_back)));
            closed = closed.saturating_add(1);
            match Self::due_day() {
                Some(next) => day = next,
                None => break,
            }
        }
        if index != DayRules::<T>::get() {
            DayRules::<T>::put(index);
            weight.saturating_accrue(db.writes(1));
        }
        (weight, closed)
    }

    /// Closes one day: drops what left the windows, ages the members whose
    /// birthday it is, counts the live numbers and keeps them. Answers how
    /// many days of use the age ladder looked back on (once a year).
    fn close_day(params: &Params, day: u32) -> Result<u32, DispatchError> {
        let date = Date::from_day_number(day).map_err(Self::rule)?;
        let rules = &params.issuance;

        // Revenue: the sales of the 365 days before this one.
        if let Some(old) = day.checked_sub(REVENUE_DAYS.saturating_add(1)) {
            let out = SalesOn::<T>::get(old);
            MarketRevenueLast365Days::<T>::mutate(|revenue| {
                *revenue = revenue.checked_sub(out).unwrap_or(Amount::ZERO);
            });
        }
        // Expected new members: accounts of the last 12 months.
        if let Some(old) = day.checked_sub(EXPECTED_MEMBER_DAYS.saturating_add(1)) {
            let out = OpenedOn::<T>::take(old);
            ExpectedNewMembers::<T>::mutate(|n| *n = n.saturating_sub(u64::from(out)));
        }
        // Age weights: the people whose birthday it is become a year older,
        // then the weights of all ages are summed under the rules of the
        // day.
        Self::age_birthdays(date);
        WeightOfVerifiedMembers::<T>::put(Self::weight_by_age(rules)?);

        let (dose_step, looked_back) = if rules.follows_ladder() {
            let (step, looked_back) = Self::dose_step(&rules.dose, date, day)?;
            (Some(step), looked_back)
        } else {
            (None, 0)
        };

        let circulation =
            u64::try_from(TotalSupply::<T>::get()).map_err(|_| Error::<T>::Overflow)?;
        let counts = DayCounts {
            verified_members: VerifiedMembers::<T>::get(),
            expected_new_members: ExpectedNewMembers::<T>::get(),
            weight_of_verified_members: WeightOfVerifiedMembers::<T>::get(),
            market_revenue_last_365_days: MarketRevenueLast365Days::<T>::get(),
            capita_in_circulation: Amount::from_cents(circulation),
            dose_step,
        };
        let mut recent = RecentBaselines::<T>::get();
        let ceiling_before = ClosedUntil::<T>::get().map(|_| PayoutCeiling::<T>::get());
        let numbers = live_numbers(rules, &counts, &recent, ceiling_before).map_err(Self::rule)?;
        if recent.len() >= usize::from(MAX_HOLD_DAYS) {
            recent.remove(0);
        }
        recent
            .try_push(numbers.distribution_baseline)
            .map_err(|_| Error::<T>::InvalidState)?;
        RecentBaselines::<T>::put(recent);

        CapitaInCirculation::<T>::put(numbers.capita_in_circulation);
        UncoveredRoom::<T>::put(numbers.uncovered_room);
        TotalAgeWeight::<T>::put(numbers.total_age_weight);
        DistributionBaseline::<T>::put(numbers.distribution_baseline);
        PayoutCeiling::<T>::put(numbers.payout_ceiling);
        DistributionBaselineChange::<T>::put(numbers.distribution_baseline_change);
        DayRecords::<T>::insert(day, numbers);
        ClosedUntil::<T>::put(day);
        Self::deposit_event(Event::DayClosed { day, numbers });
        Ok(looked_back)
    }

    /// The step of the age ladder on `day`, decided anew if it is due, and
    /// how many days of use that looked back on.
    fn dose_step(rules: &DoseParams, date: Date, day: u32) -> Result<(Amount, u32), DispatchError> {
        let before = CurrentDoseStep::<T>::get();
        let mut step = before.unwrap_or_else(|| DoseStep::first(rules, day));
        let mut looked_back = 0;
        if step.is_due(rules, date, day) {
            looked_back = u32::from(rules.window_days);
            let used = Self::use_of_window(day.saturating_sub(looked_back), day)?;
            let signal = dose::signal(rules, &used);
            step = step.after(rules, signal, day).map_err(Self::rule)?;
            Self::deposit_event(Event::DoseDecided {
                day,
                used,
                signal,
                step: step.amount,
            });
        }
        if before != Some(step) {
            CurrentDoseStep::<T>::put(step);
        }
        Ok((step.amount, looked_back))
    }

    /// What the members whose last birthday payout fell on the days
    /// `first` … before `end` do with it.
    fn use_of_window(first: u32, end: u32) -> Result<UseCounts, DispatchError> {
        (first..end)
            .try_fold(UseCounts::default(), |sum, day| {
                sum.plus(UseOn::<T>::get(day))
            })
            .map_err(Self::rule)
    }

    /// Replaces what a member is counted with: `old` out, `new` in.
    fn recount_use(
        account: CoreId,
        old: Option<UseRecord>,
        new: Option<UseRecord>,
    ) -> DispatchResult {
        if old == new {
            return Ok(());
        }
        // Most payments move only the unspent part: one day, one write.
        if let (Some(a), Some(b)) = (old, new) {
            if a.day == b.day {
                if a.counted != b.counted {
                    let sum = UseOn::<T>::get(a.day)
                        .minus(a.counted)
                        .and_then(|sum| sum.plus(b.counted))
                        .map_err(Self::rule)?;
                    UseOn::<T>::insert(a.day, sum);
                }
                UseOf::<T>::insert(account, b);
                return Ok(());
            }
        }
        if let Some(a) = old {
            let sum = UseOn::<T>::get(a.day)
                .minus(a.counted)
                .map_err(Self::rule)?;
            if sum == UseCounts::default() {
                UseOn::<T>::remove(a.day);
            } else {
                UseOn::<T>::insert(a.day, sum);
            }
        }
        match new {
            Some(b) => {
                if b.counted != UseCounts::default() {
                    let sum = UseOn::<T>::get(b.day).plus(b.counted).map_err(Self::rule)?;
                    UseOn::<T>::insert(b.day, sum);
                }
                UseOf::<T>::insert(account, b);
            }
            None => UseOf::<T>::remove(account),
        }
        Ok(())
    }

    /// `account` fetched a payout. The first one carries the welcome gift
    /// and only opens the record; each later one is a year's payout.
    pub(crate) fn use_paid(
        rules: &DoseParams,
        account: CoreId,
        paid: Amount,
        now: Timestamp,
    ) -> DispatchResult {
        let day = day_of(now).map_err(Self::rule)?;
        let old = UseOf::<T>::get(account);
        let new = match old {
            None => UseRecord::first(day),
            Some(record) => record
                .paid(rules, day, paid, Balances::<T>::get(account))
                .map_err(Self::rule)?,
        };
        Self::recount_use(account, old, Some(new))
    }

    /// Capita left (`spent`) or reached `account`.
    pub(crate) fn use_moved(rules: &DoseParams, account: CoreId, spent: bool) -> DispatchResult {
        let Some(old) = UseOf::<T>::get(account) else {
            return Ok(());
        };
        let new = old
            .moved(rules, Balances::<T>::get(account), spent)
            .map_err(Self::rule)?;
        Self::recount_use(account, Some(old), Some(new))
    }

    /// The member moved to a new key: the record follows the person.
    pub(crate) fn move_use(from: CoreId, to: CoreId) -> DispatchResult {
        let Some(record) = UseOf::<T>::take(from) else {
            return Ok(());
        };
        Self::end_use(to)?;
        UseOf::<T>::insert(to, record);
        Ok(())
    }

    /// The account is closed for good: its record ends.
    pub(crate) fn end_use(account: CoreId) -> DispatchResult {
        Self::recount_use(account, UseOf::<T>::get(account), None)
    }

    /// The members whose birthday is `date` become a year older: they move
    /// from the old age to the new. Born on 29 February, the birthday of a
    /// year without that day is 1 March.
    fn age_birthdays(date: Date) {
        let mut cohorts = alloc::vec![cohort(date)];
        if cohort(date) == (3, 1) && !date.in_leap_year() {
            cohorts.push((2, 29));
        }
        for key in cohorts {
            for (year, count) in BirthdayCohorts::<T>::iter_prefix(key) {
                let age = date.year().saturating_sub(year);
                if age == 0 {
                    continue;
                }
                Self::uncount_age(age.saturating_sub(1), count);
                AgeCounts::<T>::mutate(age, |n| *n = n.saturating_add(count));
            }
        }
    }

    /// `count` people fewer of `age`.
    fn uncount_age(age: u16, count: u32) {
        AgeCounts::<T>::mutate_exists(age, |entry| {
            if let Some(n) = entry {
                *n = n.saturating_sub(count);
                if *n == 0 {
                    *entry = None;
                }
            }
        });
    }

    /// Sum of the age weights of all members by [`AgeCounts`].
    fn weight_by_age(rules: &IssuanceParams) -> Result<WeightedYears, DispatchError> {
        let mut weight = WeightedYears::ZERO;
        for (age, count) in AgeCounts::<T>::iter() {
            let add = weight_of(rules, age, count).map_err(Self::rule)?;
            weight = weight.checked_add(add).map_err(|e| Self::rule(e.into()))?;
        }
        Ok(weight)
    }

    /// A new account: one more expected new member, for 12 months.
    pub(crate) fn count_opened(state: &AccountState) {
        if let Some(day) = opened_day(state) {
            OpenedOn::<T>::mutate(day, |n| *n = n.saturating_add(1));
            ExpectedNewMembers::<T>::mutate(|n| *n = n.saturating_add(1));
        }
    }

    /// An account that joined in the last 12 months stops being expected:
    /// it became a member, or it was closed.
    pub(crate) fn forget_opened(state: &AccountState) {
        let Some(day) = opened_day(state) else {
            return;
        };
        let mut taken = false;
        OpenedOn::<T>::mutate_exists(day, |entry| {
            if let Some(n) = entry {
                if *n > 0 {
                    *n = n.saturating_sub(1);
                    taken = true;
                }
                if *n == 0 {
                    *entry = None;
                }
            }
        });
        if taken {
            ExpectedNewMembers::<T>::mutate(|n| *n = n.saturating_sub(1));
        }
    }

    /// The person of `account` becomes a member (first verification with a
    /// date of birth, the welcome gift): counted in `VerifiedMembers`, by
    /// the date of birth and by the age on the last closed day; the age
    /// weights count it from the next close.
    ///
    /// Counted while the verification holds: whose ran out comes back with
    /// the next one; whose was taken back leaves at once.
    ///
    /// No recruit commission (owner O93, rules v0.66): a new member
    /// brings the recruiter nothing.
    pub(crate) fn count_member(state: &AccountState, born: Date, now: Timestamp) -> DispatchResult {
        let counted = Members::<T>::contains_key(state.id);
        if level_at(state, now).0 == 0 {
            if counted {
                return Self::lapse(state.id);
            }
            if !LapsedMembers::<T>::contains_key(state.id) {
                Self::forget_opened(state);
                Self::note_lapse(state.id, Self::lapse_day(Some(state.clone())));
            }
            return Ok(());
        }
        Self::note_end(state.id, state.level_until)?;
        if counted {
            return Self::redate_member(state.id, born);
        }
        Self::add_born(born)?;
        Members::<T>::insert(state.id, born);
        VerifiedMembers::<T>::mutate(|n| *n = n.saturating_add(1));
        Self::take_place(state.id);
        if !Self::forget_lapse(&state.id) {
            Self::forget_opened(state);
        }
        Self::deposit_event(Event::MemberCounted { account: state.id });
        Ok(())
    }

    /// A member leaves: the account is closed for good, or the
    /// verification ran out ([`Self::lapse`]).
    pub(crate) fn uncount_member(account: CoreId) -> DispatchResult {
        Self::forget_end(account);
        Self::forget_lapse(&account);
        let Some(born) = Members::<T>::take(account) else {
            return Ok(());
        };
        Self::remove_born(born)?;
        VerifiedMembers::<T>::mutate(|n| *n = n.saturating_sub(1));
        Self::leave_place(account);
        Ok(())
    }

    /// Gives a verified member the next place, once.
    pub(crate) fn take_place(account: CoreId) {
        if PlaceOf::<T>::contains_key(account) {
            return;
        }
        let place = Places::<T>::get();
        PlaceAt::<T>::insert(place, account);
        PlaceOf::<T>::insert(account, place);
        Places::<T>::put(place.saturating_add(1));
    }

    /// Takes the place of a member back; the last one moves into it.
    fn leave_place(account: CoreId) {
        let Some(place) = PlaceOf::<T>::take(account) else {
            return;
        };
        let last = Places::<T>::get().saturating_sub(1);
        Places::<T>::put(last);
        let Some(moved) = PlaceAt::<T>::take(last) else {
            return;
        };
        if moved != account {
            PlaceAt::<T>::insert(place, moved);
            PlaceOf::<T>::insert(moved, place);
        }
    }

    /// The date of birth of a member was corrected: filed anew.
    fn redate_member(account: CoreId, born: Date) -> DispatchResult {
        let Some(old) = Members::<T>::get(account) else {
            return Ok(());
        };
        if old == born {
            return Ok(());
        }
        Self::remove_born(old)?;
        Self::add_born(born)?;
        Members::<T>::insert(account, born);
        Ok(())
    }

    /// One person born on `born` more: in the cohort of the birthday and at
    /// the age on the last closed day.
    fn add_born(born: Date) -> DispatchResult {
        let age = born.age_on(Self::closed_date()?);
        BirthdayCohorts::<T>::mutate(cohort(born), born.year(), |n| *n = n.saturating_add(1));
        AgeCounts::<T>::mutate(age, |n| *n = n.saturating_add(1));
        Ok(())
    }

    /// One person born on `born` fewer.
    fn remove_born(born: Date) -> DispatchResult {
        let age = born.age_on(Self::closed_date()?);
        BirthdayCohorts::<T>::mutate_exists(cohort(born), born.year(), |entry| {
            if let Some(n) = entry {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    *entry = None;
                }
            }
        });
        Self::uncount_age(age, 1);
        Ok(())
    }

    /// The member moved to a new key: the count follows the person.
    pub(crate) fn move_member(from: CoreId, to: CoreId) {
        if let Some(born) = Members::<T>::take(from) {
            Members::<T>::insert(to, born);
        }
        if let Some(place) = PlaceOf::<T>::take(from) {
            PlaceAt::<T>::insert(place, to);
            PlaceOf::<T>::insert(to, place);
        }
        if let Some(day) = LapsedMembers::<T>::get(from) {
            Self::forget_lapse(&from);
            Self::note_lapse(to, day);
        }
        if let Some(day) = EndsAt::<T>::take(from) {
            EndsOn::<T>::remove(day, from);
            EndsAt::<T>::insert(to, day);
            EndsOn::<T>::insert(day, to, ());
        }
    }

    /// Records a paid sale between two members for the market revenue: for
    /// the market of the same runtime (escrow, 2discuss AF), which moves
    /// the money; the call `record_sale` does the same for an origin.
    ///
    /// Counting limits (C13): both sides are members, not the same one (also
    /// if a check ran out before the sale was paid);
    /// each item counts once per buyer and seller. Offers, gifts, kudos and
    /// plain transfers never count. Returns whether the sale counted.
    pub fn do_record_sale(
        buyer: CoreId,
        seller: CoreId,
        item: [u8; 32],
        amount: Amount,
    ) -> Result<bool, DispatchError> {
        let (now, _list) = Self::context(&[], &[])?;
        ensure!(!amount.is_zero(), Error::<T>::ZeroAmount);
        ensure!(buyer != seller, Error::<T>::SameAccount);
        ensure!(
            Self::was_member(&buyer) && Self::was_member(&seller),
            Error::<T>::NotAMember
        );
        let counted = !CountedSales::<T>::contains_key((buyer, seller), item);
        if counted {
            let today = day_of(now).map_err(Self::rule)?;
            CountedSales::<T>::insert((buyer, seller), item, ());
            SalesOn::<T>::try_mutate(today, |sum| sum.checked_add(amount).map(|s| *sum = s))
                .map_err(|e| Self::rule(e.into()))?;
            MarketRevenueLast365Days::<T>::try_mutate(|sum| {
                sum.checked_add(amount).map(|s| *sum = s)
            })
            .map_err(|e| Self::rule(e.into()))?;
        }
        Self::deposit_event(Event::SaleRecorded {
            buyer,
            seller,
            item,
            amount,
            counted,
        });
        Ok(counted)
    }

    /// The invariants of the counts (`try-runtime`, tests).
    #[cfg(any(test, feature = "try-runtime"))]
    pub(crate) fn days_try_state() -> Result<(), &'static str> {
        let members = u64::try_from(Members::<T>::iter().count()).map_err(|_| "overflow")?;
        if members != VerifiedMembers::<T>::get() {
            return Err("verified members differ from the members counted");
        }
        let places = Places::<T>::get();
        if u64::from(places) != members
            || PlaceAt::<T>::iter_keys().count() != PlaceOf::<T>::iter_keys().count()
        {
            return Err("the places differ from the members counted");
        }
        for (place, account) in PlaceAt::<T>::iter() {
            if place >= places
                || PlaceOf::<T>::get(account) != Some(place)
                || !Members::<T>::contains_key(account)
            {
                return Err("a place is noted wrongly");
            }
        }
        let (mut ending, today) = (0_usize, day_of(Self::now()).map_err(|_| "clock")?);
        let from = EndsFrom::<T>::get();
        for (day, account, ()) in EndsOn::<T>::iter() {
            ending = ending.saturating_add(1);
            if EndsAt::<T>::get(account) != Some(day) || from.is_none_or(|from| from > day) {
                return Err("the end of a verification is noted wrongly");
            }
            if !Members::<T>::contains_key(account) {
                return Err("the end of a verification of nobody counted");
            }
        }
        if EndsAt::<T>::iter().count() != ending {
            return Err("the ends of verifications differ from their days");
        }
        for account in Members::<T>::iter_keys() {
            let state = crate::pallet::Accounts::<T>::get(account).ok_or("a member's account")?;
            let day = match state.level_until {
                Some(until) => Some(
                    u32::try_from(until.secs().div_ceil(DAY_SECONDS)).map_err(|_| "overflow")?,
                ),
                None => None,
            };
            if EndsAt::<T>::get(account) != day {
                return Err("a member counted without the end of the verification");
            }
            // Worked off up to here: whoever ended before is not counted.
            if day.is_some_and(|day| day < today && from.is_some_and(|from| from > day)) {
                return Err("a member counted after the verification ran out");
            }
            if LapsedMembers::<T>::contains_key(account) {
                return Err("a member counted and lapsed");
            }
        }
        let from = LapsedFrom::<T>::get();
        let mut lapsed = 0_usize;
        for (day, account, ()) in LapsedOn::<T>::iter() {
            lapsed = lapsed.saturating_add(1);
            if LapsedMembers::<T>::get(account) != Some(day) || from.is_none_or(|from| from > day) {
                return Err("a verification that ran out is noted wrongly");
            }
        }
        if LapsedMembers::<T>::iter_keys().count() != lapsed {
            return Err("the verifications that ran out differ from their days");
        }
        for account in Rested::<T>::iter_keys() {
            if Self::status_of(&account) != Some(AccountStatus::Closed)
                || LapsedMembers::<T>::contains_key(account)
            {
                return Err("an account that closed by itself is open or still waits");
            }
        }
        let in_cohorts: u64 = BirthdayCohorts::<T>::iter()
            .map(|(_, _, n)| u64::from(n))
            .sum();
        if in_cohorts != members {
            return Err("birthday cohorts differ from the members");
        }
        let opened: u64 = OpenedOn::<T>::iter().map(|(_, n)| u64::from(n)).sum();
        if opened != ExpectedNewMembers::<T>::get() {
            return Err("expected new members differ from the accounts opened");
        }
        let mut used = alloc::collections::BTreeMap::<u32, UseCounts>::new();
        for record in UseOf::<T>::iter_values() {
            if record.counted != UseCounts::default() {
                let sum = used.entry(record.day).or_default();
                *sum = sum.plus(record.counted).map_err(|_| "overflow")?;
            }
        }
        if used != UseOn::<T>::iter().collect() {
            return Err("the use of the payouts by day differs from the members' records");
        }
        if let Some(day) = ClosedUntil::<T>::get() {
            let date = Date::from_day_number(day).map_err(|_| "closed day")?;
            let mut by_age = alloc::collections::BTreeMap::<u16, u32>::new();
            for ((month, dom), year, count) in BirthdayCohorts::<T>::iter() {
                let born = Date::new(year, month, dom).map_err(|_| "a date of birth")?;
                let n = by_age.entry(born.age_on(date)).or_default();
                *n = n.saturating_add(count);
            }
            let stored: alloc::collections::BTreeMap<u16, u32> = AgeCounts::<T>::iter().collect();
            if stored != by_age {
                return Err("members by age differ from the birthday cohorts");
            }
            let first = day.saturating_sub(REVENUE_DAYS);
            let revenue = (first..=day).try_fold(Amount::ZERO, |sum, d| {
                sum.checked_add(SalesOn::<T>::get(d))
                    .map_err(|_| "overflow")
            })?;
            if revenue != MarketRevenueLast365Days::<T>::get() {
                return Err("market revenue differs from the sales of the last 365 days");
            }
        }
        Ok(())
    }
}
