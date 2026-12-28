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

//! The versions of the rules in storage (ADR 0043).
//!
//! Every version is kept, one storage entry each
//! ([`ParamsVersions`](crate::pallet::ParamsVersions), by position): with
//! the claim window off, a claim may reach back across any number of them.
//! A call loads them from the newest back, only as far as its accounts
//! reach back to (`capita_core::history::reaches_back_to`), at most
//! [`MAX_VERSIONS_PER_CALL`]; an account that reaches back further catches
//! up first ([`Pallet::do_catch_up`]), which anyone may do for it. So the
//! cost of a call never grows with the number of versions, nor does
//! anything an account is entitled to or owes change.

use alloc::vec::Vec;
use core::marker::PhantomData;

use capita_core::history::{
    plan_catch_up, reaches_back_to, MAX_PENDING_VERSIONS, MAX_VERSIONS_PER_CALL,
};
use capita_core::params::Params;
use capita_core::types::{AccountId as CoreId, Timestamp};
use frame_support::pallet_prelude::*;

use crate::days::ChainDays;
use crate::pallet::{Accounts, Balances, Config, Error, Pallet, ParamsCount, ParamsVersions};

/// The versions of the rules a call has loaded: the newest ones, newest
/// first.
pub(crate) struct Versions<T> {
    count: u32,
    newest_first: Vec<Params>,
    _config: PhantomData<T>,
}

impl<T: Config> Versions<T> {
    /// None loaded yet; refuses a chain without rules.
    pub(crate) fn new() -> Result<Self, DispatchError> {
        let count = ParamsCount::<T>::get();
        ensure!(count > 0, Error::<T>::NoParams);
        Ok(Self {
            count,
            newest_first: Vec::new(),
            _config: PhantomData,
        })
    }

    /// Loads older versions until the one in force at `t` is loaded (or the
    /// first one is). Refuses to load more than [`MAX_VERSIONS_PER_CALL`].
    pub(crate) fn back_to(&mut self, t: Timestamp) -> DispatchResult {
        loop {
            if self.newest_first.last().is_some_and(|p| p.valid_from <= t) {
                return Ok(());
            }
            let loaded =
                u32::try_from(self.newest_first.len()).map_err(|_| Error::<T>::Overflow)?;
            let Some(index) = self
                .count
                .checked_sub(loaded)
                .and_then(|n| n.checked_sub(1))
            else {
                return Ok(());
            };
            ensure!(loaded < MAX_VERSIONS_PER_CALL, Error::<T>::TooManyVersions);
            let params = ParamsVersions::<T>::get(index).ok_or(Error::<T>::NoParams)?;
            self.newest_first.push(params);
        }
    }

    /// The version in force at `t`, if loaded.
    pub(crate) fn in_force(&self, t: Timestamp) -> Option<&Params> {
        self.newest_first.iter().find(|p| p.valid_from <= t)
    }

    /// The versions loaded, oldest first, as the rules take them.
    pub(crate) fn oldest_first(mut self) -> Vec<Params> {
        self.newest_first.reverse();
        self.newest_first
    }
}

impl<T: Config> Pallet<T> {
    /// Time and rules of a call: the versions in force from the earliest
    /// moment its accounts reach back to, up to now – `accounted`: the
    /// accounts whose entitlement it accounts (and settles), `settled`: those
    /// it only settles. The day of the call must be closed (whatever the
    /// call does happens after the live numbers of its day are counted):
    /// the clock closes it, at the start of the block. Only after a halt of
    /// the chain, or if more checks end on one day than the blocks of a day
    /// can take in, may a few blocks pass before it has caught up.
    pub(crate) fn context(
        accounted: &[CoreId],
        settled: &[CoreId],
    ) -> Result<(Timestamp, Vec<Params>), DispatchError> {
        let mut versions = Versions::<T>::new()?;
        let now = Self::now();
        ensure!(Self::day_closed(now)?, Error::<T>::DayNotClosed);
        versions.back_to(now)?;
        let charging = versions
            .in_force(now)
            .is_some_and(|p| !p.demurrage.rate.is_zero());
        let reach = |accounts: &[CoreId], accounted: bool| {
            accounts
                .iter()
                .filter_map(Accounts::<T>::get)
                .map(|state| reaches_back_to(&state, accounted, charging, now))
                .fold(now, Ord::min)
        };
        versions.back_to(reach(accounted, true).min(reach(settled, false)))?;
        Ok((now, versions.oldest_first()))
    }

    /// The lender of `account`, if it owes money: settled by a claim or a
    /// repayment.
    pub(crate) fn lender_of(account: CoreId) -> Vec<CoreId> {
        Accounts::<T>::get(account)
            .and_then(|state| state.loan.lender)
            .into_iter()
            .collect()
    }

    /// Versions enacted ahead of time, not in force at `now` (at most one
    /// more than the limit is counted).
    pub(crate) fn pending(now: Timestamp) -> u32 {
        let count = ParamsCount::<T>::get();
        let mut pending: u32 = 0;
        while pending <= MAX_PENDING_VERSIONS {
            let Some(index) = count.checked_sub(pending).and_then(|n| n.checked_sub(1)) else {
                break;
            };
            match ParamsVersions::<T>::get(index) {
                Some(p) if p.valid_from > now => pending = pending.saturating_add(1),
                _ => break,
            }
        }
        pending
    }

    /// The position of the version in force when `account` last settled, as
    /// [`Self::do_catch_up`] asks for it.
    pub(crate) fn version_then(account: &CoreId) -> Result<u32, DispatchError> {
        let state = Accounts::<T>::get(account).ok_or(Error::<T>::NoAccount)?;
        let now = Self::now();
        let mut versions = Versions::<T>::new()?;
        versions.back_to(now)?;
        let current = versions.in_force(now).ok_or(Error::<T>::NoParamsInForce)?;
        let charging = !current.demurrage.rate.is_zero();
        let reach = reaches_back_to(&state, true, charging, now);
        // The versions stand in the order of their beginning.
        let (mut low, mut high) = (0, ParamsCount::<T>::get());
        while high.saturating_sub(low) > 1 {
            let middle = low.midpoint(high);
            let version = ParamsVersions::<T>::get(middle).ok_or(Error::<T>::NoParams)?;
            if version.valid_from <= reach {
                low = middle;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    /// Brings `account` forward across the versions of the rules from
    /// position `from` – the version in force at the moment it reaches back
    /// to – as far as one call may load (`capita_core::history::
    /// plan_catch_up`).
    pub fn do_catch_up(account: CoreId, from: u32) -> DispatchResult {
        let mut versions = Versions::<T>::new()?;
        let now = Self::now();
        ensure!(Self::day_closed(now)?, Error::<T>::DayNotClosed);
        versions.back_to(now)?;
        let current = versions
            .in_force(now)
            .cloned()
            .ok_or(Error::<T>::NoParamsInForce)?;
        let state = Accounts::<T>::get(account).ok_or(Error::<T>::NoAccount)?;
        let reach = reaches_back_to(&state, true, !current.demurrage.rate.is_zero(), now);
        let count = ParamsCount::<T>::get();
        let end = from.saturating_add(MAX_VERSIONS_PER_CALL).min(count);
        let list = (from..end)
            .map(|index| ParamsVersions::<T>::get(index).ok_or(Error::<T>::NoParams))
            .collect::<Result<Vec<_>, _>>()?;
        // `from` is the version in force at the moment the account reaches
        // back to: it had begun, the next had not.
        let first = list.first().ok_or(Error::<T>::NoParams)?;
        ensure!(
            first.valid_from <= reach && list.get(1).is_none_or(|next| next.valid_from > reach),
            Error::<T>::NotTheVersionThen
        );
        let last = list.last().ok_or(Error::<T>::NoParams)?;
        let upto = if end < count {
            last.valid_from.min(now)
        } else {
            now
        };
        let balance = Balances::<T>::get(account);
        let days = ChainDays::<T>::default();
        let plan = plan_catch_up(&state, balance, &list, &current, &days, upto, now)
            .map_err(Self::rule)?;
        Self::apply(plan)
    }
}
