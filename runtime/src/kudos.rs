// Capita Money – runtime of the test chain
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

//! Kudos reserved for somebody without an account (rule 38,
//! `docs/adr/0048-reserved-kudos.md`).
//!
//! Wiring only. The ledger (`pallet-capita`) asks what is held back before
//! a key spends and tells of moves and closings; `pallet-capita-kudos`
//! keeps the reservations and pays through the ledger. Neither knows the
//! other.

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;
use pallet_capita::WeightInfo as _;

use crate::{Capita, Kudos, Market, Runtime, Works};

/// Who holds Capita back in accounts: the reserved kudos and the running
/// purchases (`crate::market`).
pub struct Holders;

impl pallet_capita::Holds for Holders {
    fn held(account: &CoreId, now: Timestamp) -> Amount {
        Kudos::held(account, now)
            .checked_add(Market::held(account))
            .unwrap_or(Amount::from_cents(u64::MAX))
    }

    fn moved(from: &CoreId, to: &CoreId, now: Timestamp) {
        Kudos::moved(from, to, now);
        // Violations under the new key, from before: the person's.
        let (person, account) = (Market::first(from), Market::first(to));
        Works::joined(&person, &account);
        Market::joined(&person, &account);
        Market::moved(from, to);
    }

    fn closed(account: &CoreId) {
        Kudos::closed(account);
        Market::closed(account);
    }

    fn promised(account: &CoreId) -> bool {
        !Market::held(account).is_zero()
    }

    fn barred(account: &CoreId, now: Timestamp) -> bool {
        !Works::allows(
            &Market::first(account),
            capita_goods::sanction::Action::Send,
            now,
        )
    }

    fn weight() -> Weight {
        Kudos::weight()
            .saturating_add(Market::weight())
            .saturating_add(Works::weight().saturating_mul(2))
            .saturating_add(Works::known_weight())
            .saturating_add(Market::known_weight())
    }
}

/// The ledger as the kudos pallet sees it.
pub struct Ledger;

impl pallet_capita_kudos::Ledger for Ledger {
    fn now() -> Timestamp {
        Capita::now()
    }

    fn spendable(account: &CoreId) -> Amount {
        Capita::spendable(account)
    }

    fn resolve(account: &CoreId) -> CoreId {
        Capita::resolve(*account)
    }

    fn is_member(account: &CoreId) -> bool {
        Capita::has_person(account)
    }

    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
        // Who is banned gets nothing. A banned giver has nothing spendable,
        // so a promise of theirs is not paid during the ban either.
        frame_support::ensure!(
            !<Holders as pallet_capita::Holds>::barred(&to, Capita::now()),
            pallet_capita::Error::<Runtime>::Barred
        );
        Capita::do_pay(from, to, amount)
    }

    fn pay_weight() -> Weight {
        pallet_capita::weights::SubstrateWeight::<Runtime>::transfer()
            .saturating_add(<crate::funnel::Watchers as pallet_capita::Watch>::weight())
            .saturating_add(<Holders as pallet_capita::Holds>::weight())
    }
}
