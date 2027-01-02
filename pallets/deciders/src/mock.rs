// Capita Money – pallet-capita-deciders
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

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_ballot::Point;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;
use frame_support::derive_impl;
use frame_support::dispatch::DispatchResult;
use frame_support::traits::Get;
use sp_runtime::{BuildStorage, DispatchError};

use crate as pallet_capita_deciders;
use crate::{Look, Rules, Shift, Subject};

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Deciders: pallet_capita_deciders,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

pub fn alpha() -> Rules {
    Rules {
        on: true,
        jury_from: 1000,
        seats: 5,
        answer_within: 168,
        wait_for_lot: 48,
        count_within: 72,
        redraws: 2,
        min_secrets: 5,
        draws_per_shift: 10,
        open_per_person: 3,
    }
}

thread_local! {
    pub static RULES: RefCell<Rules> = RefCell::new(alpha());
    pub static SHIFT: RefCell<Shift> = const { RefCell::new(10) };
    /// Members stand at the places 0.. as the accounts 1000..
    pub static MEMBERS: RefCell<u32> = const { RefCell::new(2000) };
    pub static OPEN: RefCell<BTreeMap<Vec<u8>, Look<u64>>> = const { RefCell::new(BTreeMap::new()) };
    pub static DONE: RefCell<Vec<(Subject<u64>, u8)>> = const { RefCell::new(Vec::new()) };
    /// New keys, and the first one of the same person.
    pub static KEYS: RefCell<BTreeMap<u64, u64>> = const { RefCell::new(BTreeMap::new()) };
    pub static FAILS: RefCell<bool> = const { RefCell::new(false) };
    /// Whether a council of trustees stands.
    pub static COUNCIL: RefCell<bool> = const { RefCell::new(true) };
    /// Accounts that are locked.
    pub static LOCKED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

pub struct TheRules;
impl Get<Rules> for TheRules {
    fn get() -> Rules {
        RULES.with(|r| *r.borrow())
    }
}
pub struct ShiftNow;
impl Get<Shift> for ShiftNow {
    fn get() -> Shift {
        SHIFT.with(|s| *s.borrow())
    }
}
pub struct People;
impl crate::Members<u64> for People {
    fn count() -> u32 {
        MEMBERS.with(|m| *m.borrow())
    }
    fn at(place: u32) -> Option<u64> {
        (place < Self::count()).then(|| {
            let first = 1000 + u64::from(place);
            KEYS.with(|k| {
                k.borrow()
                    .iter()
                    .find(|(_, f)| **f == first)
                    .map(|(new, _)| *new)
            })
            .unwrap_or(first)
        })
    }
    fn person(account: &u64) -> u64 {
        KEYS.with(|k| k.borrow().get(account).copied())
            .unwrap_or(*account)
    }
    fn speaks(account: &u64) -> bool {
        !LOCKED.with(|l| l.borrow().contains(account))
    }
}
/// Three trustees, of whom two open a sum.
pub const TRUSTEES: [u64; 3] = [61, 62, 63];
/// The share of a trustee: on the line 5 + 7·x.
pub fn share(number: u16) -> Scalar {
    Scalar::from(5_u64 + 7 * u64::from(number))
}
fn public(secret: Scalar) -> Point {
    Point::of(&(secret * G))
}
pub struct Council;
impl crate::Trustees<u64> for Council {
    fn chain() -> [u8; 32] {
        [1; 32]
    }
    fn ready() -> Option<(u32, Point)> {
        COUNCIL.with(|c| c.borrow().then(|| (4, public(Scalar::from(5_u64)))))
    }
    fn needed(council: u32) -> Option<u16> {
        (council == 4 && COUNCIL.with(|c| *c.borrow())).then_some(2)
    }
    fn trustee(council: u32, who: &u64) -> Option<(u16, Point)> {
        let at = TRUSTEES.iter().position(|t| t == who)?;
        let number = u16::try_from(at).ok()? + 1;
        (council == 4).then(|| (number, public(share(number))))
    }
}
pub struct Things;
impl crate::Subjects<u64> for Things {
    fn look(subject: &Subject<u64>) -> Option<Look<u64>> {
        OPEN.with(|o| o.borrow().get(&codec::Encode::encode(subject)).cloned())
    }
    fn carry_out(subject: &Subject<u64>, answer: u8, _file: [u8; 32]) -> DispatchResult {
        if FAILS.with(|f| *f.borrow()) {
            return Err(DispatchError::Other("no"));
        }
        settle(subject);
        DONE.with(|d| d.borrow_mut().push((subject.clone(), answer)));
        Ok(())
    }
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

/// `subject` waits for a decision between `parties`.
pub fn quarrel(subject: &Subject<u64>, parties: &[u64], answers: u8, board_only: bool) {
    let look = Look {
        parties: parties.to_vec(),
        answers,
        board_only,
    };
    OPEN.with(|o| o.borrow_mut().insert(codec::Encode::encode(subject), look));
}

/// Nothing is left to decide about `subject`.
pub fn settle(subject: &Subject<u64>) {
    OPEN.with(|o| o.borrow_mut().remove(&codec::Encode::encode(subject)));
}

impl pallet_capita_deciders::Config for Test {
    type Rules = TheRules;
    type Subjects = Things;
    type Members = People;
    type Trustees = Council;
    type ShiftNow = ShiftNow;
    type AuthorityOrigin = frame_system::EnsureRoot<u64>;
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap()
        .into();
    ext.execute_with(|| System::set_block_number(1));
    ext
}
