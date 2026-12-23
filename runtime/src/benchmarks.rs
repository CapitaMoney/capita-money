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

//! What the benchmarks of the pallets ask of this runtime: open accounts,
//! persons, node keys, the clock (`runtime-benchmarks` only – never in a
//! runtime of a chain). Everything goes the way the chain goes: an account
//! is opened by `pallet-capita`, a person is a member of Duniter's
//! identities, node keys are session keys made in the keystore of the node
//! that runs the benchmarks.

use alloc::vec::Vec;
use codec::Encode;

use crate::identity::DuniterIdentities;
use crate::{AccountId, Capita, Identity, IdtyIndex, RuntimeCall, RuntimeOrigin, SessionKeys};

/// The helper of every pallet's benchmarks.
pub struct Bench;

/// Noon on 2027-03-01.
const NOON: u64 = 1_803_902_400;

/// Opens the Capita account of `who`, if it is not open. On a chain whose
/// clock never ran no day is closed, and nobody opens an account.
fn open(who: &AccountId) {
    if Capita::now().secs() == 0 {
        set_time(NOON);
    }
    if Capita::status_of(&Capita::id(who.clone())).is_none() {
        Capita::open(RuntimeOrigin::signed(who.clone())).expect("a new account opens");
    }
}

/// The clock of the chain, in seconds. Written straight into storage:
/// `set_timestamp` would tell Aura, whose slot check fails on a jump. The
/// days it reached close as the blocks in between would close them.
fn set_time(secs: u64) {
    pallet_timestamp::Now::<crate::Runtime>::put(secs.saturating_mul(1_000));
    Capita::catch_up_days();
}

/// The call a key without a person may send that costs least: withdrawing
/// a move it never asked for fails at the first read. A call open to new
/// keys (`crate::quota::WhoSends`).
fn new_key_call() -> RuntimeCall {
    RuntimeCall::Credential(pallet_capita_credential::Call::stop_move {})
}

impl pallet_capita::BenchmarkHelper for Bench {
    fn set_time(secs: u64) {
        set_time(secs);
    }
}

impl pallet_capita_door::BenchmarkHelper<AccountId> for Bench {
    fn open(who: &AccountId) {
        open(who);
    }
}

impl pallet_capita_credential::BenchmarkHelper<AccountId> for Bench {
    fn open(who: &AccountId) {
        open(who);
    }

    fn set_time(secs: u64) {
        set_time(secs);
    }
}

impl pallet_capita_quota::BenchmarkHelper<RuntimeCall> for Bench {
    fn new_key_call() -> RuntimeCall {
        new_key_call()
    }
}

impl pallet_capita_keys::BenchmarkHelper<RuntimeCall> for Bench {
    fn new_key_call() -> RuntimeCall {
        new_key_call()
    }

    fn set_time(secs: u64) {
        set_time(secs);
    }
}

impl pallet_capita_writers::BenchmarkHelper<AccountId, IdtyIndex, SessionKeys> for Bench {
    /// A member identity, as a presented claim makes one.
    fn person(who: &AccountId) -> IdtyIndex {
        use pallet_capita_credential::Memberships;
        open(who);
        DuniterIdentities::grant(who, None).expect("a new identity is granted");
        Identity::identity_index_of(who).expect("the identity was created")
    }

    fn node_keys(who: &AccountId) -> (SessionKeys, Vec<u8>) {
        let generated = SessionKeys::generate(&who.encode(), None);
        (generated.keys, generated.proof.encode())
    }
}
