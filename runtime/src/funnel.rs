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

//! The funnel notice (owner H3, `docs/adr/0046-funnel-notice.md`).
//!
//! Wiring only. The ledger (`pallet-capita`) tells of every payout, payment
//! and account that is gone; `pallet-capita-funnel` counts. Neither knows
//! the other.

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::weights::Weight;

use crate::Funnel;

/// Who learns of the money that moves: the funnel count.
pub struct Watchers;

impl pallet_capita::Watch for Watchers {
    fn paid_out(account: &CoreId, amount: Amount, now: Timestamp) {
        Funnel::paid_out(account, amount, now);
    }

    fn paid(from: &CoreId, to: &CoreId, amount: Amount, now: Timestamp) {
        Funnel::paid(from, to, amount, now);
    }

    fn gone(account: &CoreId) {
        Funnel::gone(account);
    }

    fn weight() -> Weight {
        Funnel::weight()
    }
}
