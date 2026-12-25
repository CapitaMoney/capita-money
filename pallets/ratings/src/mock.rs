// SPDX-License-Identifier: AGPL-3.0-only
//! A chain with only the ratings on it. A proof is the secret of a person
//! and the digest it is bound to; the census is a set of secrets.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use capita_ballot::{ratings, Field32, MembershipPublic};
use capita_ratings::{Limits, Report};
use codec::{Decode, Encode};
use frame_support::derive_impl;
use frame_support::traits::{ConstU64, Get, Hooks};
use frame_support::weights::Weight;
use sp_runtime::{BuildStorage, DispatchError, DispatchResult};

use crate as pallet_capita_ratings;
use crate::Rules;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Ratings: pallet_capita_ratings,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

pub const DAY: u64 = 86_400;
pub const MONTH: u64 = 30 * DAY;
/// The first second of month 700.
pub const START: u64 = 700 * MONTH;
pub const CHAIN: [u8; 32] = [7; 32];

pub fn alpha() -> Rules {
    Rules {
        on: true,
        period: MONTH,
        fewest: 20,
        limits: Limits {
            kinds: 3,
            per_row: 300,
        },
        per_block: 5,
    }
}

thread_local! {
    pub static NOW: RefCell<u64> = const { RefCell::new(START) };
    pub static RULES: RefCell<Rules> = RefCell::new(alpha());
    pub static CENSUS: RefCell<(BTreeSet<u64>, u32)> = const { RefCell::new((BTreeSet::new(), 0)) };
    static ROOTS: RefCell<BTreeMap<[u8; 32], BTreeSet<u64>>> = const { RefCell::new(BTreeMap::new()) };
    pub static KEPT: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
    pub static ROOM: RefCell<usize> = const { RefCell::new(64) };
    pub static PAUSED: RefCell<bool> = const { RefCell::new(false) };
}

pub struct Clock;
impl frame_support::traits::UnixTime for Clock {
    fn now() -> core::time::Duration {
        core::time::Duration::from_secs(NOW.with(|n| *n.borrow()))
    }
}
pub struct TheRules;
impl Get<Rules> for TheRules {
    fn get() -> Rules {
        RULES.with(|r| *r.borrow())
    }
}
pub struct Paused;
impl Get<bool> for Paused {
    fn get() -> bool {
        PAUSED.with(|p| *p.borrow())
    }
}

pub struct TheCensus;
impl crate::Census for TheCensus {
    fn chain() -> [u8; 32] {
        CHAIN
    }
    fn now() -> (Field32, u32, u32, u32) {
        CENSUS.with(|c| {
            let (people, version) = &*c.borrow();
            let mut root = [0; 32];
            root[..31]
                .copy_from_slice(&sp_io::hashing::blake2_256(&(people, version).encode())[..31]);
            ROOTS.with(|r| r.borrow_mut().insert(root, people.clone()));
            let count = u32::try_from(people.len()).unwrap();
            (Field32(root), count, *version, count)
        })
    }
    fn keep(version: u32, until: u64) -> DispatchResult {
        KEPT.with(|k| {
            if k.borrow().len() >= ROOM.with(|r| *r.borrow()) {
                return Err(DispatchError::Exhausted);
            }
            k.borrow_mut().push((version, until));
            Ok(())
        })
    }
    fn proves(proof: &[u8], public: &MembershipPublic) -> bool {
        let Ok((secret, digest)) = <(u64, [u8; 32])>::decode(&mut &proof[..]) else {
            return false;
        };
        ROOTS.with(|r| {
            r.borrow()
                .get(&public.root.0)
                .is_some_and(|p| p.contains(&secret))
        }) && tag(secret, &public.scope) == public.nullifier
            && digest == public.digest.0
    }
    fn proof_weight() -> Weight {
        Weight::zero()
    }
}

impl pallet_capita_ratings::Config for Test {
    type Rules = TheRules;
    type Census = TheCensus;
    type Time = Clock;
    type Paused = Paused;
    type UnsignedPriority = ConstU64<{ 1 << 19 }>;
}

/// The tag of a person in a scope.
pub fn tag(secret: u64, scope: &Field32) -> Field32 {
    let mut out = [0; 32];
    out[..31].copy_from_slice(&sp_io::hashing::blake2_256(&(secret, scope.0).encode())[..31]);
    Field32(out)
}

/// `count` people, numbers from `from`, come into the census.
pub fn join(from: u64, count: u64) {
    CENSUS.with(|c| {
        let mut c = c.borrow_mut();
        c.0.extend(from..from + count);
        c.1 += 1;
    });
}

/// A report as the phone of `who` makes it.
pub fn made(who: u64, month: u32, report: Report) -> crate::Call<Test> {
    let scope = ratings::scope(&CHAIN, month);
    crate::Call::report {
        month,
        report,
        nullifier: tag(who, &scope),
        proof: (who, ratings::digest(&scope, &report.to_bytes()).0).encode(),
    }
}

/// The next block, `later` seconds after the last one.
pub fn block(later: u64) {
    NOW.with(|n| *n.borrow_mut() += later);
    let next = System::block_number() + 1;
    System::set_block_number(next);
    Ratings::on_initialize(next);
}

/// A chain at the beginning of month 700 with `people` in its census.
pub fn with(people: u64, test: impl FnOnce()) {
    NOW.with(|n| *n.borrow_mut() = START);
    RULES.with(|r| *r.borrow_mut() = alpha());
    CENSUS.with(|c| *c.borrow_mut() = (BTreeSet::new(), 0));
    ROOTS.with(|r| r.borrow_mut().clear());
    KEPT.with(|k| k.borrow_mut().clear());
    ROOM.with(|r| *r.borrow_mut() = 64);
    PAUSED.with(|p| *p.borrow_mut() = false);
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    sp_io::TestExternalities::new(storage).execute_with(|| {
        join(0, people);
        block(0);
        test();
    });
}
