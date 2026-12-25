// Capita Money – pallet-capita-petition
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! A runtime with the pallet alone. The ballot is a stand-in: a person is a
//! number, a proof says it openly. Real proofs are tested in `capita-ballot`
//! and, from the opening to the count, in the runtime's tests.

use core::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use capita_ballot::{petition, Field32, MembershipPublic};
use codec::{Decode, Encode};
use frame_support::derive_impl;
use frame_support::traits::{ConstU32, ConstU64, Get, Hooks};
use frame_support::weights::Weight;
use frame_system::EnsureRoot;
use sp_runtime::{BuildStorage, DispatchError, DispatchResult};

use crate as pallet_capita_petition;
use crate::{Census, Rules, Standing};

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Door: pallet_capita_petition,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

/// 2026-11-28 12:00:00 UTC.
pub const NOON: u64 = 1_795_867_200;
pub const DAY: u64 = 86_400;
const CHAIN: [u8; 32] = [7; 32];

/// The numbers of rules/alpha.toml, switched on.
pub fn alpha() -> Rules {
    Rules {
        on: true,
        roll_every: 30 * DAY,
        share: 20_000,
        fewest: 20,
        collect: 90 * DAY,
        companions: 45 * DAY,
        topic_pause: 365 * DAY,
        discussion: 30 * DAY,
        report: 30 * DAY,
        report_ordinary: 14 * DAY,
        proposal: 14 * DAY,
        answer_max: 180 * DAY,
        vote: 30 * DAY,
        quorum_share: 100_000,
        quorum_fewest: 7,
        core_majority: 750_000,
        per_block: 1_000,
    }
}

/// What a poll asks: question, proposal, basis.
pub type Asked = (Vec<u8>, Vec<u8>, Vec<u8>);

thread_local! {
    pub static NOW: RefCell<u64> = const { RefCell::new(NOON) };
    pub static RULES: RefCell<Rules> = RefCell::new(alpha());
    /// The secrets in the census now, and its version.
    pub static CENSUS: RefCell<(BTreeSet<u64>, u32)> = const { RefCell::new((BTreeSet::new(), 0)) };
    /// What each root held.
    static ROOTS: RefCell<BTreeMap<[u8; 32], BTreeSet<u64>>> = const { RefCell::new(BTreeMap::new()) };
    pub static MEMBERS: RefCell<u64> = const { RefCell::new(0) };
    pub static POLLS: RefCell<Vec<Standing>> = const { RefCell::new(Vec::new()) };
    pub static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
    /// Whether a council is ready.
    pub static COUNCIL: RefCell<bool> = const { RefCell::new(true) };
    pub static KEPT: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
    pub static ROOM: RefCell<usize> = const { RefCell::new(64) };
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
        RULES.with(|r| r.borrow().clone())
    }
}
pub struct TheMembers;
impl Get<u64> for TheMembers {
    fn get() -> u64 {
        MEMBERS.with(|m| *m.borrow())
    }
}
pub struct TheTopics;
impl crate::Topics for TheTopics {
    fn core(topic: &[u8]) -> Option<bool> {
        match topic {
            b"no-debt" | b"new" => Some(true),
            b"promo-league" | b"spam-quota" => Some(false),
            _ => None,
        }
    }
}

pub struct TheBallot;
impl crate::Voting for TheBallot {
    fn chain() -> [u8; 32] {
        CHAIN
    }
    fn census() -> Census {
        CENSUS.with(|c| {
            let (people, version) = &*c.borrow();
            let mut root = [0; 32];
            root[..31]
                .copy_from_slice(&sp_io::hashing::blake2_256(&(people, version).encode())[..31]);
            ROOTS.with(|r| r.borrow_mut().insert(root, people.clone()));
            Census {
                root: Field32(root),
                size: u32::try_from(people.len()).unwrap(),
                version: *version,
                voters: u32::try_from(people.len()).unwrap(),
            }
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
    fn open_poll(
        question: Vec<u8>,
        duration: u64,
        proposal: Vec<u8>,
        basis: Vec<u8>,
    ) -> Result<u32, DispatchError> {
        if !COUNCIL.with(|c| *c.borrow()) {
            return Err(DispatchError::Unavailable);
        }
        ASKED.with(|a| a.borrow_mut().push((question, proposal, basis)));
        let closes = NOW.with(|n| *n.borrow()) + duration;
        POLLS.with(|p| {
            p.borrow_mut().push(Standing {
                closes,
                count_until: closes + 14 * DAY,
                counts: None,
            });
            Ok(u32::try_from(p.borrow().len() - 1).unwrap())
        })
    }
    fn poll(poll: u32) -> Option<Standing> {
        POLLS.with(|p| p.borrow().get(poll as usize).copied())
    }
    fn blank(poll: u32) {
        ASKED.with(|a| a.borrow_mut()[poll as usize].0.clear());
    }
    fn proof_weight() -> Weight {
        Weight::zero()
    }
    fn poll_weight() -> Weight {
        Weight::zero()
    }
}

impl pallet_capita_petition::Config for Test {
    type Rules = TheRules;
    type Voting = TheBallot;
    type Topics = TheTopics;
    type Members = TheMembers;
    type Time = Clock;
    type Paused = frame_support::traits::ConstBool<false>;
    type Authority = EnsureRoot<u64>;
    type MaxTitle = ConstU32<120>;
    type MaxText = ConstU32<1000>;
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
    MEMBERS.with(|m| *m.borrow_mut() += count);
}

/// Somebody joins anew with another secret: the old one is out.
pub fn anew(before: u64, now: u64) {
    CENSUS.with(|c| {
        let mut c = c.borrow_mut();
        c.0.remove(&before);
        c.0.insert(now);
        c.1 += 1;
    });
}

/// An opening as the phone of `who` makes it.
pub fn opening(who: u64, topic: &[u8], title: &[u8]) -> crate::Call<Test> {
    let roll = Door::roll().map_or(0, |(id, _)| id);
    let scope = petition::opening_scope(&CHAIN, roll);
    let text = b"Because.".to_vec();
    let digest = petition::opening_digest(&scope, topic, title, &text);
    crate::Call::open {
        roll,
        topic: topic.to_vec().try_into().unwrap(),
        title: title.to_vec(),
        text,
        nullifier: tag(who, &scope),
        proof: (who, digest.0).encode(),
    }
}

/// A signature as the phone of `who` makes it.
pub fn signature(who: u64, petition: u32) -> crate::Call<Test> {
    let scope = petition::signing_scope(&CHAIN, petition);
    crate::Call::sign {
        petition,
        nullifier: tag(who, &scope),
        proof: (who, petition::signing_digest(&scope).0).encode(),
    }
}

/// Time goes by, with a block at least every hour that something is due.
pub fn pass(secs: u64) {
    let end = NOW.with(|n| *n.borrow()) + secs;
    loop {
        let now = NOW.with(|n| *n.borrow());
        let next = crate::Dues::<Test>::iter_keys()
            .map(|(at, _)| u64::from_be_bytes(at))
            .next()
            .unwrap_or(end)
            .max(now + 1)
            .min(end);
        NOW.with(|n| *n.borrow_mut() = next);
        block();
        if next >= end {
            break;
        }
    }
}

pub fn block() {
    let n = System::block_number() + 1;
    System::set_block_number(n);
    Door::on_initialize(n);
    Door::do_try_state().unwrap();
}

/// A chain with so many people in the census, and its first roll.
pub fn with_people(count: u64, test: impl FnOnce()) {
    NOW.with(|n| *n.borrow_mut() = NOON);
    RULES.with(|r| *r.borrow_mut() = alpha());
    CENSUS.with(|c| *c.borrow_mut() = Default::default());
    MEMBERS.with(|m| *m.borrow_mut() = 0);
    POLLS.with(|p| p.borrow_mut().clear());
    ASKED.with(|p| p.borrow_mut().clear());
    KEPT.with(|p| p.borrow_mut().clear());
    ROOM.with(|p| *p.borrow_mut() = 64);
    COUNCIL.with(|p| *p.borrow_mut() = true);
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    sp_io::TestExternalities::new(storage).execute_with(|| {
        join(1, count);
        block();
        test();
        Door::do_try_state().unwrap();
    });
}
