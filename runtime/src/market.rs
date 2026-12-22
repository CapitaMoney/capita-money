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

//! The market (rules 36 and 42, `docs/adr/0057-escrow.md`).
//!
//! Wiring only. `pallet-capita-market` keeps the sales and pays through the
//! ledger; the ledger asks what is held (`crate::kudos::Holders`).

use capita_core::account::AccountStatus;
use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::storage::with_storage_layer;
use frame_support::weights::Weight;
use pallet_capita::WeightInfo as _;

use crate::{Capita, Runtime};

/// The ledger as the market sees it.
pub struct Ledger;

impl pallet_capita_market::Ledger for Ledger {
    fn now() -> Timestamp {
        Capita::now()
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

    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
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
