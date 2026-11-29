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
//! Counted as things happen: verified members and their age weights
//! (by birthday, so that a day only looks at the people whose birthday it
//! is), accounts opened per day (expected new members), paid sales per day
//! (market revenue). Closed once per day, at the first call of the day,
//! before anything else: the numbers of the day follow from the counts
//! (`capita_core::issuance::schedule::live_numbers`), are stored as the
//! live numbers and as the record of the day, which birthdays and welcome
//! gifts are paid with. Days without any call are closed in order by the
//! next one: nothing changed on them but time.

use core::marker::PhantomData;

use capita_core::account::AccountState;
use capita_core::errors::CoreError;
use capita_core::issuance::schedule::{
    live_numbers, DayCounts, EXPECTED_MEMBER_DAYS, REVENUE_DAYS,
};
use capita_core::params::{in_force_at, IssuanceParams, Params, MAX_HOLD_DAYS};
use capita_core::ports::PayoutDays;
use capita_core::types::{AccountId as CoreId, Amount, Date, Timestamp, WeightedYears};
use frame_support::pallet_prelude::*;

use crate::pallet::{
    BirthdayCohorts, CapitaInCirculation, ClosedUntil, Config, CountedSales, DayRecords,
    DistributionBaseline, DistributionBaselineChange, Error, Event, ExpectedNewMembers,
    MarketRevenueLast365Days, Members, OpenedOn, Pallet, PayoutCeiling, RecentBaselines, SalesOn,
    TotalAgeWeight, TotalSupply, UncoveredRoom, VerifiedMembers, WeightOfVerifiedMembers,
    WeightsCountedWith,
};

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
    /// The rules in force on a day: those at its start, or the first
    /// version if none had started yet.
    fn rules_of_day(list: &[Params], date: Date) -> Result<&Params, DispatchError> {
        let start = date.start().ok_or(Error::<T>::OutOfRange)?;
        in_force_at(list, start)
            .ok()
            .or_else(|| list.first())
            .ok_or_else(|| Error::<T>::NoParams.into())
    }

    /// The rules of the last closed day.
    fn rules_of_closed_day(list: &[Params]) -> Result<&IssuanceParams, DispatchError> {
        let day = ClosedUntil::<T>::get().ok_or(Error::<T>::DayNotClosed)?;
        let date = Date::from_day_number(day).map_err(Self::rule)?;
        Ok(&Self::rules_of_day(list, date)?.issuance)
    }

    /// The last closed day, as a date: the day members are counted on.
    fn closed_date() -> Result<Date, DispatchError> {
        let day = ClosedUntil::<T>::get().ok_or(Error::<T>::DayNotClosed)?;
        Date::from_day_number(day).map_err(Self::rule)
    }

    /// Closes every day up to the day of `now` that is not closed yet.
    /// Called first by every call that needs the rules.
    pub(crate) fn close_days(list: &[Params], now: Timestamp) -> DispatchResult {
        let today = day_of(now).map_err(Self::rule)?;
        let mut day = match ClosedUntil::<T>::get() {
            Some(last) if last >= today => return Ok(()),
            Some(last) => last.saturating_add(1),
            None => today,
        };
        while day <= today {
            Self::close_day(list, day)?;
            day = day.saturating_add(1);
        }
        Ok(())
    }

    /// Closes one day: drops what left the windows, ages the members whose
    /// birthday it is, counts the live numbers and keeps them.
    fn close_day(list: &[Params], day: u32) -> DispatchResult {
        let date = Date::from_day_number(day).map_err(Self::rule)?;
        let params = Self::rules_of_day(list, date)?;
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
        // Age weights: everybody anew under other rules, else only the
        // people whose birthday it is.
        if WeightsCountedWith::<T>::get() == Some(params.version) {
            Self::age_birthdays(rules, date)?;
        } else {
            Self::recount_weights(rules, date)?;
            WeightsCountedWith::<T>::put(params.version);
        }

        let circulation =
            u64::try_from(TotalSupply::<T>::get()).map_err(|_| Error::<T>::Overflow)?;
        let counts = DayCounts {
            verified_members: VerifiedMembers::<T>::get(),
            expected_new_members: ExpectedNewMembers::<T>::get(),
            weight_of_verified_members: WeightOfVerifiedMembers::<T>::get(),
            market_revenue_last_365_days: MarketRevenueLast365Days::<T>::get(),
            capita_in_circulation: Amount::from_cents(circulation),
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
        Ok(())
    }

    /// The members whose birthday is `date` become a year older: their
    /// weight moves from the old age to the new. Born on 29 February, the
    /// birthday of a year without that day is 1 March.
    fn age_birthdays(rules: &IssuanceParams, date: Date) -> DispatchResult {
        let mut cohorts = alloc::vec![cohort(date)];
        if cohort(date) == (3, 1) && !date.in_leap_year() {
            cohorts.push((2, 29));
        }
        let mut weight = WeightOfVerifiedMembers::<T>::get();
        for key in cohorts {
            for (year, count) in BirthdayCohorts::<T>::iter_prefix(key) {
                let age = date.year().saturating_sub(year);
                if age == 0 {
                    continue;
                }
                let older = weight_of(rules, age, count).map_err(Self::rule)?;
                let before = weight_of(rules, age.saturating_sub(1), count).map_err(Self::rule)?;
                weight = weight
                    .checked_add(older)
                    .map_err(|e| Self::rule(e.into()))?
                    .checked_sub(before)
                    .unwrap_or(WeightedYears::ZERO);
            }
        }
        WeightOfVerifiedMembers::<T>::put(weight);
        Ok(())
    }

    /// Counts the age weights of all members anew, at their age on `date`.
    /// Runs when the rules change (rare); it reads every birthday cohort.
    fn recount_weights(rules: &IssuanceParams, date: Date) -> DispatchResult {
        WeightOfVerifiedMembers::<T>::put(Self::weights_on(rules, date)?);
        Ok(())
    }

    /// Sum of the age weights of all members at their age on `date`.
    pub(crate) fn weights_on(
        rules: &IssuanceParams,
        date: Date,
    ) -> Result<WeightedYears, DispatchError> {
        let mut weight = WeightedYears::ZERO;
        for ((month, day), year, count) in BirthdayCohorts::<T>::iter() {
            let born = Date::new(year, month, day).map_err(Self::rule)?;
            let add = weight_of(rules, born.age_on(date), count).map_err(Self::rule)?;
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
    /// date of birth, the welcome gift): counted in `VerifiedMembers` and,
    /// by the date of birth, in the age weights.
    ///
    /// Hook for the recruit commission (2discuss E, not decided, not
    /// built): it would be paid here, once per new member, out of the
    /// uncovered room – counted in circulation like every Capita, so the
    /// backing holds.
    pub(crate) fn count_member(
        list: &[Params],
        state: &AccountState,
        born: Date,
    ) -> DispatchResult {
        if Members::<T>::contains_key(state.id) {
            return Self::redate_member(list, state.id, born);
        }
        let rules = Self::rules_of_closed_day(list)?;
        let today = Self::closed_date()?;
        let weight = weight_of(rules, born.age_on(today), 1).map_err(Self::rule)?;
        Members::<T>::insert(state.id, born);
        BirthdayCohorts::<T>::mutate(cohort(born), born.year(), |n| *n = n.saturating_add(1));
        WeightOfVerifiedMembers::<T>::try_mutate(|sum| sum.checked_add(weight).map(|s| *sum = s))
            .map_err(|e| Self::rule(e.into()))?;
        VerifiedMembers::<T>::mutate(|n| *n = n.saturating_add(1));
        Self::forget_opened(state);
        Self::deposit_event(Event::MemberCounted { account: state.id });
        Ok(())
    }

    /// A member leaves (the account is closed for good).
    pub(crate) fn uncount_member(list: &[Params], account: CoreId) -> DispatchResult {
        let Some(born) = Members::<T>::take(account) else {
            return Ok(());
        };
        Self::remove_cohort(list, born)?;
        VerifiedMembers::<T>::mutate(|n| *n = n.saturating_sub(1));
        Ok(())
    }

    /// The date of birth of a member was corrected: filed anew.
    fn redate_member(list: &[Params], account: CoreId, born: Date) -> DispatchResult {
        let Some(old) = Members::<T>::get(account) else {
            return Ok(());
        };
        if old == born {
            return Ok(());
        }
        Self::remove_cohort(list, old)?;
        let rules = Self::rules_of_closed_day(list)?;
        let weight = weight_of(rules, born.age_on(Self::closed_date()?), 1).map_err(Self::rule)?;
        BirthdayCohorts::<T>::mutate(cohort(born), born.year(), |n| *n = n.saturating_add(1));
        WeightOfVerifiedMembers::<T>::try_mutate(|sum| sum.checked_add(weight).map(|s| *sum = s))
            .map_err(|e| Self::rule(e.into()))?;
        Members::<T>::insert(account, born);
        Ok(())
    }

    /// Takes one person born on `born` out of the cohorts and the weights.
    fn remove_cohort(list: &[Params], born: Date) -> DispatchResult {
        let rules = Self::rules_of_closed_day(list)?;
        let weight = weight_of(rules, born.age_on(Self::closed_date()?), 1).map_err(Self::rule)?;
        BirthdayCohorts::<T>::mutate_exists(cohort(born), born.year(), |entry| {
            if let Some(n) = entry {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    *entry = None;
                }
            }
        });
        WeightOfVerifiedMembers::<T>::mutate(|sum| {
            *sum = sum.checked_sub(weight).unwrap_or(WeightedYears::ZERO);
        });
        Ok(())
    }

    /// The member moved to a new key: the count follows the person.
    pub(crate) fn move_member(from: CoreId, to: CoreId) {
        if let Some(born) = Members::<T>::take(from) {
            Members::<T>::insert(to, born);
        }
    }

    /// Records a paid sale between two members for the market revenue: for
    /// the market of the same runtime (escrow, 2discuss AF), which moves
    /// the money; the call `record_sale` does the same for an origin.
    ///
    /// Counting limits (C13): both sides are members, not the same one;
    /// each item counts once per buyer and seller. Offers, gifts, kudos and
    /// plain transfers never count. Returns whether the sale counted.
    pub fn do_record_sale(
        buyer: CoreId,
        seller: CoreId,
        item: [u8; 32],
        amount: Amount,
    ) -> Result<bool, DispatchError> {
        let (now, _list) = Self::context()?;
        ensure!(!amount.is_zero(), Error::<T>::ZeroAmount);
        ensure!(buyer != seller, Error::<T>::SameAccount);
        ensure!(
            Members::<T>::contains_key(buyer) && Members::<T>::contains_key(seller),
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
        let list = crate::pallet::ParamsHistory::<T>::get();
        if let (Some(day), false) = (ClosedUntil::<T>::get(), list.is_empty()) {
            let date = Date::from_day_number(day).map_err(|_| "closed day")?;
            let rules = &Self::rules_of_day(&list, date)
                .map_err(|_| "rules")?
                .issuance;
            if Self::weights_on(rules, date).map_err(|_| "weights")?
                != WeightOfVerifiedMembers::<T>::get()
            {
                return Err("age weights differ from the members");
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
