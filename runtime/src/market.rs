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

//! The market (rules 36 and 42, `docs/adr/0057-escrow.md`) and the registry
//! of works (rules 27 and 28, `docs/adr/0058-registry-of-works.md`).
//!
//! Wiring only. `pallet-capita-market` keeps the sales and pays through the
//! ledger; the ledger asks what is held (`crate::kudos::Holders`).

use capita_core::account::AccountStatus;
use capita_core::issuance::years::StepKind;
use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::storage::with_storage_layer;

use frame_support::weights::Weight;
use pallet_capita::WeightInfo as _;
use pallet_capita_works::Selling;

use capita_goods::sanction::Action;

use crate::{Capita, Market, Runtime, Works};

/// The ledger as the market sees it.
pub struct Ledger;

impl pallet_capita_market::Ledger for Ledger {
    fn now() -> Timestamp {
        Capita::now()
    }

    fn ready() -> bool {
        Capita::ready()
    }

    fn spendable(account: &CoreId) -> Amount {
        Capita::spendable(account)
    }

    fn resolve(account: &CoreId) -> CoreId {
        Capita::resolve(*account)
    }

    fn gone(account: &CoreId) -> bool {
        Capita::status_of(account).is_none_or(|status| status == AccountStatus::Closed)
    }

    fn active(account: &CoreId) -> bool {
        Capita::status_of(account) == Some(AccountStatus::Active)
    }

    fn verified(account: &CoreId) -> bool {
        Capita::person_of(account).is_some()
    }

    /// By the clock, not by the claim that ends the hold: a buyer's Capita do
    /// not wait for that. A verification that ran out changes nothing: the
    /// ledger knows who it is.
    fn receives(account: &CoreId) -> bool {
        pallet_capita::Accounts::<Runtime>::get(account).is_some_and(|state| {
            let over = |until| until <= Capita::now();
            state.person.is_some() && state.held_until.is_none_or(over)
        })
    }

    fn known(account: &CoreId) -> bool {
        Capita::has_person(account)
    }

    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
        // A banned seller receives nothing: the price stays held and is
        // paid when the ban is over (`Purchase::unpaid`).
        frame_support::ensure!(
            !<crate::kudos::Holders as pallet_capita::Holds>::barred(&to, Capita::now()),
            pallet_capita::Error::<Runtime>::Barred
        );
        Capita::do_pay(from, to, amount)
    }

    fn sold(buyer: CoreId, seller: CoreId, item: [u8; 32], amount: Amount) {
        // Between members only (C13); what does not count stops no payment.
        let _ = with_storage_layer(|| Capita::do_record_sale(buyer, seller, item, amount));
    }

    fn pay_weight() -> Weight {
        type Weights = pallet_capita::weights::SubstrateWeight<Runtime>;
        Weights::transfer()
            .saturating_add(Weights::record_sale())
            .saturating_add(<crate::funnel::Watchers as pallet_capita::Watch>::weight())
            .saturating_add(<crate::kudos::Holders as pallet_capita::Holds>::weight())
    }
}

/// The registry of works as the market sees it.
pub struct Goods;

impl pallet_capita_market::Goods for Goods {
    fn for_sale(item: &[u8; 32], seller: &CoreId) -> bool {
        Works::for_sale(item, seller)
    }

    fn taken(item: &[u8; 32], seller: &CoreId) -> bool {
        Works::taken(item, seller)
    }

    fn free_from(item: &[u8; 32]) -> Option<Timestamp> {
        Works::free_from(item)
    }

    fn corner(item: &[u8; 32], seller: &CoreId) -> Option<Amount> {
        Works::corner(item, seller)
    }

    fn bought(item: &[u8; 32], seller: &CoreId, buyer: &CoreId, amount: Amount, sale: u64) {
        Works::bought(item, seller, buyer, amount, sale);
    }

    fn sent(item: &[u8; 32], seller: &CoreId, amount: Amount) {
        Works::sent(item, seller, amount);
    }

    fn returned(seller: &CoreId, buyer: &CoreId, sale: u64) {
        Works::returned(seller, buyer, sale);
    }

    fn allows(first: &CoreId, action: Action, now: Timestamp) -> bool {
        Works::allows(first, action, now)
    }

    fn weight() -> Weight {
        Works::weight()
    }

    fn item_weight() -> Weight {
        Works::item_weight().saturating_add(Works::sent_weight())
    }
}

/// Whether somebody who is not verified, or a new member still in the hold,
/// may offer works in the 1-cent corner (rule 36, ADR 0153). Whoever waits to
/// take over an account with this key does not: a shop would stand in the way
/// of that.
fn without_id(account: &CoreId) -> bool {
    let who = crate::AccountId::from(account.0);
    crate::configs::MarketWithoutId::get()
        && (!crate::configs::MarketCorner::get().needs_email
            || Capita::has_person(account)
            || pallet_capita_credential::StepsOf::<Runtime>::contains_key(&who, StepKind::Email))
        && !pallet_capita_credential::MoveOf::<Runtime>::contains_key(&who)
}

/// The accounts as the registry of works sees them.
pub struct Sellers;

impl pallet_capita_works::Accounts for Sellers {
    fn now() -> Timestamp {
        Capita::now()
    }

    fn first(account: &CoreId) -> CoreId {
        Market::first(account)
    }

    fn current(account: &CoreId) -> bool {
        Capita::resolve(*account) == *account
    }

    fn selling(account: &CoreId) -> Option<Selling> {
        let may = Capita::status_of(account) == Some(AccountStatus::Active)
            && Market::allows(&Market::first(account), Action::Sell, Capita::now());
        if !may {
            None
        } else if Capita::person_of(account).is_some() {
            Some(Selling::Freely)
        } else {
            without_id(account).then_some(Selling::InCorner)
        }
    }

    fn verified(account: &CoreId) -> bool {
        Capita::status_of(account) == Some(AccountStatus::Active)
            && Capita::person_of(account).is_some()
    }

    fn weight() -> Weight {
        <Runtime as frame_system::Config>::DbWeight::get()
            .reads(8)
            .saturating_add(Works::weight())
    }
}

/// Who found a stolen work is paid out of what the market still holds for the
/// thief (ADR 0192).
pub struct Finders;

impl pallet_capita_works::Rewards for Finders {
    fn owe(seller: &CoreId, finder: &CoreId, amount: Amount, case: u64) {
        Market::owe(seller, finder, amount, case);
    }

    fn withdraw(seller: &CoreId, case: u64) {
        Market::withdraw(seller, case);
    }

    fn weight() -> Weight {
        Market::reward_weight()
    }
}
