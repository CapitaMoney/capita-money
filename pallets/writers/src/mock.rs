// Capita Money – pallet-capita-writers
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

//! A runtime with the pallet alone: persons and node keys are lists in
//! memory; a node key is a number, its "signature" names it.

use std::cell::RefCell;
use std::collections::BTreeMap;

use frame_support::derive_impl;
use frame_support::traits::{ConstU32, ConstU64};
use frame_system::EnsureRoot;
use sp_runtime::testing::UintAuthorityId;
use sp_runtime::{BuildStorage, DispatchError};

use crate as pallet_capita_writers;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Writers: pallet_capita_writers,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

pub type Extrinsic = sp_runtime::testing::TestXt<RuntimeCall, ()>;

impl<LocalCall> frame_system::offchain::CreateTransactionBase<LocalCall> for Test
where
    RuntimeCall: From<LocalCall>,
{
    type RuntimeCall = RuntimeCall;
    type Extrinsic = Extrinsic;
}

impl<LocalCall> frame_system::offchain::CreateBare<LocalCall> for Test
where
    RuntimeCall: From<LocalCall>,
{
    fn create_bare(call: Self::RuntimeCall) -> Self::Extrinsic {
        Extrinsic::new_bare(call)
    }
}

thread_local! {
    /// Account → person.
    pub static PERSONS: RefCell<BTreeMap<u64, u32>> = const { RefCell::new(BTreeMap::new()) };
    /// Account → its node key.
    pub static KEYS: RefCell<BTreeMap<u64, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// The writer of the block now.
    pub static AUTHOR: RefCell<Option<u64>> = const { RefCell::new(None) };
    /// The slot of the block now.
    pub static SLOT: RefCell<u64> = const { RefCell::new(0) };
    /// The stalls noted: (delay, from, change dropped).
    pub static STALLS: RefCell<Vec<(u64, u64, bool)>> = const { RefCell::new(Vec::new()) };
}

pub struct ListedAuthor;

impl frame_support::traits::FindAuthor<u64> for ListedAuthor {
    fn find_author<'a, I>(_digests: I) -> Option<u64>
    where
        I: 'a + IntoIterator<Item = (frame_support::ConsensusEngineId, &'a [u8])>,
    {
        AUTHOR.with(|a| *a.borrow())
    }
}

pub struct ListedSlot;

impl frame_support::traits::Get<crate::Slot> for ListedSlot {
    fn get() -> crate::Slot {
        SLOT.with(|s| crate::Slot::from(*s.borrow()))
    }
}

pub struct ListedStalls;

impl crate::Stall<u64> for ListedStalls {
    fn note(delay: u64, from: u64, change_dropped: bool) {
        STALLS.with(|s| s.borrow_mut().push((delay, from, change_dropped)));
    }
}

/// `who` becomes person `person`.
pub fn make_person(who: u64, person: u32) {
    PERSONS.with(|p| p.borrow_mut().insert(who, person));
}

/// `who` is no person any more.
pub fn unmake_person(who: u64) {
    PERSONS.with(|p| p.borrow_mut().remove(&who));
}

pub fn keys_of(who: u64) -> Option<u64> {
    KEYS.with(|k| k.borrow().get(&who).copied())
}

pub struct ListedPersons;

impl crate::Persons<u64, u32> for ListedPersons {
    fn person_of(who: &u64) -> Option<u32> {
        PERSONS.with(|p| p.borrow().get(who).copied())
    }
    fn is_person(person: &u32, who: &u64) -> bool {
        Self::person_of(who).as_ref() == Some(person)
    }
}

/// The proof the mock takes: "ok".
pub const PROOF: &[u8] = b"ok";

pub struct ListedKeys;

impl crate::NodeKeys<u64, UintAuthorityId> for ListedKeys {
    type Keys = UintAuthorityId;

    fn register(
        who: &u64,
        keys: UintAuthorityId,
        proof: &[u8],
    ) -> Result<UintAuthorityId, DispatchError> {
        if proof != PROOF {
            return Err(DispatchError::Other("bad proof"));
        }
        KEYS.with(|k| {
            let mut k = k.borrow_mut();
            if k.iter().any(|(owner, key)| *key == keys.0 && owner != who) {
                return Err(DispatchError::Other("key of another"));
            }
            k.insert(*who, keys.0);
            Ok(keys)
        })
    }

    fn unregister(who: &u64) {
        KEYS.with(|k| k.borrow_mut().remove(who));
    }

    fn has_keys(who: &u64) -> bool {
        keys_of(*who).is_some()
    }
}

impl pallet_capita_writers::Config for Test {
    type PersonId = u32;
    type Persons = ListedPersons;
    type AuthorityId = UintAuthorityId;
    type NodeKeys = ListedKeys;
    type AuthorityOrigin = EnsureRoot<u64>;
    type PerShift = ConstU32<3>;
    type MinPersons = ConstU32<2>;
    type Grace = ConstU32<1>;
    type MaxAnchors = ConstU32<2>;
    type MaxWriters = ConstU32<5>;
    type MaxCandidates = ConstU32<6>;
    type UnsignedPriority = ConstU64<100>;
    type HeartbeatLongevity = ConstU64<10>;
    type FindAuthor = ListedAuthor;
    type SlotNow = ListedSlot;
    type KeyOwnerProof = sp_core::Void;
    type EquivocationReportSystem = ();
    type Stall = ListedStalls;
    type StallAfter = ConstU64<10>;
    type StallDelay = ConstU64<2>;
    type KeepShifts = ConstU32<4>;
    type OnChance = Told;
    type WeightInfo = ();
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = ListedPersons;
}

/// Persons and keys of the benchmarks: account `n` is person `n`, its key
/// `n + 5000`.
#[cfg(feature = "runtime-benchmarks")]
impl crate::BenchmarkHelper<u64, u32, UintAuthorityId> for ListedPersons {
    fn person(who: &u64) -> u32 {
        // accounts of the benchmarks are random numbers
        let person = *who as u32;
        make_person(*who, person);
        person
    }

    fn node_keys(who: &u64) -> (UintAuthorityId, Vec<u8>) {
        (UintAuthorityId(who.wrapping_add(5000)), PROOF.to_vec())
    }
}

/// The anchors of the tests: accounts 100 and 101, both with keys.
pub fn new_test_ext() -> sp_io::TestExternalities {
    PERSONS.with(|p| p.borrow_mut().clear());
    AUTHOR.with(|a| *a.borrow_mut() = None);
    SLOT.with(|s| *s.borrow_mut() = 0);
    STALLS.with(|s| s.borrow_mut().clear());
    KEYS.with(|k| {
        let mut k = k.borrow_mut();
        k.clear();
        k.insert(100, 1000);
        k.insert(101, 1001);
    });
    let storage = RuntimeGenesisConfig {
        system: Default::default(),
        writers: pallet_capita_writers::GenesisConfig {
            anchors: vec![100, 101],
        },
    }
    .build_storage()
    .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| {
        System::set_block_number(1);
        Writers::plan_genesis();
    });
    ext
}

frame_support::parameter_types! {
    pub static Chances: Vec<crate::Chance> = Vec::new();
}

/// Notes the chances it is told.
pub struct Told;

impl crate::OnChance for Told {
    fn on_chance(chance: &crate::Chance) {
        Chances::mutate(|all| all.push(*chance));
    }
}

/// The chances told since the last look.
pub fn told() -> Vec<crate::Chance> {
    Chances::take()
}
