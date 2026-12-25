// Capita Money – pallet-capita-ballot
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! A runtime with the pallet alone: persons and clock of the tests, a
//! census of depth 4, five trustees of whom three count.

use core::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use frame_support::derive_impl;
use frame_support::traits::{ConstU32, ConstU64, ConstU8};
use frame_system::EnsureRoot;
use sp_runtime::traits::IdentityLookup;
use sp_runtime::{AccountId32, BuildStorage};

use crate as pallet_capita_ballot;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Ballot: pallet_capita_ballot,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountId = AccountId32;
    type Lookup = IdentityLookup<Self::AccountId>;
}

/// 2026-11-28 12:00:00 UTC.
pub const NOON: u64 = 1_795_867_200;
pub const DAY: u64 = 86_400;
pub const DEPTH: u8 = 4;

thread_local! {
    pub static NOW: RefCell<u64> = const { RefCell::new(NOON) };
    /// When the verification of some ends; the others' does not.
    pub static UNTIL: RefCell<BTreeMap<AccountId32, u64>> = const { RefCell::new(BTreeMap::new()) };
    pub static PERSONS: RefCell<BTreeSet<AccountId32>> = const { RefCell::new(BTreeSet::new()) };
}

pub struct Clock;

impl frame_support::traits::UnixTime for Clock {
    fn now() -> core::time::Duration {
        core::time::Duration::from_secs(NOW.with(|n| *n.borrow()))
    }
}

pub fn advance(secs: u64) {
    NOW.with(|n| *n.borrow_mut() += secs);
}

pub struct Lists;

impl crate::Persons<AccountId32> for Lists {
    fn person(who: &AccountId32) -> Option<[u8; 32]> {
        PERSONS.with(|p| p.borrow().contains(who)).then(|| {
            let mut out: [u8; 32] = *who.as_ref();
            out[31] ^= 0xaa;
            out
        })
    }

    fn until(person: &[u8; 32]) -> Option<u64> {
        let mut who = *person;
        who[31] ^= 0xaa;
        let who = AccountId32::from(who);
        let ends = UNTIL.with(|u| u.borrow().get(&who).copied());
        let known = PERSONS.with(|p| p.borrow().contains(&who));
        known
            .then(|| ends.unwrap_or(u64::MAX))
            .filter(|until| crate::Pallet::<Test>::now() < *until)
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn make_person(who: &AccountId32) {
        PERSONS.with(|p| p.borrow_mut().insert(who.clone()));
    }
}

impl pallet_capita_ballot::Config for Test {
    type Persons = Lists;
    type Time = Clock;
    type Paused = frame_support::traits::ConstBool<false>;
    type PollOrigin = EnsureRoot<AccountId32>;
    type Membership = capita_ballot::Groth16Poseidon;
    type Count = capita_ballot::HomomorphicElGamal;
    type CensusDepth = ConstU8<DEPTH>;
    type JoinAgain = ConstU64<DAY>;
    type Trustees = ConstU32<5>;
    type Threshold = ConstU32<3>;
    type MaxOptions = ConstU32<8>;
    type MinDuration = ConstU64<3600>;
    type MaxDuration = ConstU64<{ 90 * DAY }>;
    type CountWindow = ConstU64<{ 14 * DAY }>;
    type MaxRevotes = ConstU8<2>;
    type BallotsPerBlock = ConstU32<3>;
    type ReencryptPerBlock = ConstU32<4>;
    type MaxText = ConstU32<200>;
    type CouncilStep = ConstU64<DAY>;
    type UnsignedPriority = ConstU64<{ 1 << 20 }>;
    type WeightInfo = ();
}

pub fn account(n: u8) -> AccountId32 {
    AccountId32::new([n; 32])
}

/// An account a verified person stands behind.
pub fn person(n: u8) -> AccountId32 {
    let who = account(n);
    PERSONS.with(|p| p.borrow_mut().insert(who.clone()));
    who
}

pub fn new_test_ext(verifying_key: Vec<u8>) -> sp_io::TestExternalities {
    NOW.with(|n| *n.borrow_mut() = NOON);
    UNTIL.with(|u| u.borrow_mut().clear());
    PERSONS.with(|p| p.borrow_mut().clear());
    let storage = RuntimeGenesisConfig {
        system: Default::default(),
        ballot: pallet_capita_ballot::GenesisConfig {
            verifying_key,
            _config: Default::default(),
        },
    }
    .build_storage()
    .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| System::set_block_number(1));
    ext
}
