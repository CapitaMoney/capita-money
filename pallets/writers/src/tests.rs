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

use std::collections::BTreeSet;

use codec::Decode;
use frame_support::traits::UnfilteredDispatchable;
use frame_support::{assert_noop, assert_ok};
use sp_core::offchain::testing::{TestOffchainExt, TestTransactionPoolExt};
use sp_core::offchain::{OffchainDbExt, OffchainWorkerExt, TransactionPoolExt};
use sp_runtime::testing::UintAuthorityId;
use sp_runtime::traits::ValidateUnsigned;
use sp_runtime::transaction_validity::{
    InvalidTransaction, TransactionSource, TransactionValidity, TransactionValidityError,
};
use sp_runtime::{DispatchError, RuntimeAppPublic};

use crate::mock::*;
use crate::{
    choose, heartbeat_payload, ring_of, Anchors, Blacklist, Candidates, Cursor, Error, Event,
    Heartbeat, KeyOwner,
};

const ANCHORS: [u64; 2] = [100, 101];

/// Account `10 + n` is person `n` with node key `n`.
fn person(n: u32) -> u64 {
    let who = 10 + u64::from(n);
    make_person(who, n);
    who
}

fn join(who: u64, key: u64) -> frame_support::dispatch::DispatchResult {
    Writers::join(
        RuntimeOrigin::signed(who),
        UintAuthorityId(key),
        PROOF.to_vec(),
    )
}

fn heartbeat_call(person: u32, key: u64, shift: u32) -> crate::Call<Test> {
    let heartbeat = Heartbeat { person, shift };
    let signature = UintAuthorityId(key)
        .sign(&heartbeat_payload(&heartbeat))
        .expect("the mock signs");
    crate::Call::heartbeat {
        heartbeat,
        signature,
    }
}

fn validity(person: u32, key: u64, shift: u32) -> TransactionValidity {
    Writers::validate_unsigned(
        TransactionSource::External,
        &heartbeat_call(person, key, shift),
    )
}

/// The node of `person` (key = person number) sends its heartbeat now.
fn beat(person: u32) {
    let shift = crate::CurrentShift::<Test>::get();
    let key = u64::from(person);
    assert_ok!(validity(person, key, shift));
    assert_ok!(heartbeat_call(person, key, shift).dispatch_bypass_filter(RuntimeOrigin::none()));
}

/// Shift `shift` starts; answers the writers planned for the one after.
fn shift(shift: u32) -> Option<Vec<u64>> {
    Writers::start(shift);
    Writers::plan(shift + 1)
}

fn invalid(e: InvalidTransaction) -> TransactionValidity {
    Err(TransactionValidityError::Invalid(e))
}

#[test]
fn choose_takes_the_next_ones_round_the_ring() {
    let ring = |n: u8| [n; 16];
    let online = vec![
        (ring(1), 'a'),
        (ring(3), 'b'),
        (ring(5), 'c'),
        (ring(7), 'd'),
    ];
    let names = |v: Vec<([u8; 16], char)>| v.into_iter().map(|(_, a)| a).collect::<String>();
    assert_eq!(names(choose(&online, None, 3)), "abc");
    assert_eq!(names(choose(&online, Some(ring(5)), 3)), "dab");
    assert_eq!(names(choose(&online, Some(ring(4)), 2)), "cd");
    assert_eq!(names(choose(&online, Some(ring(9)), 2)), "ab");
    // never more than there are
    assert_eq!(names(choose(&online, Some(ring(1)), 9)), "bcda");
    assert_eq!(names(choose(&online[..0], None, 3)), "");
}

#[test]
fn the_anchors_write_the_first_shifts() {
    new_test_ext().execute_with(|| {
        assert_eq!(Anchors::<Test>::get().into_inner(), ANCHORS.to_vec());
        assert_eq!(Writers::plan_genesis(), Some(ANCHORS.to_vec()));
        // nothing changes while no person is online: the same list
        assert_eq!(shift(1), None);
    });
}

#[test]
fn only_a_verified_person_joins_with_a_proof_and_has_one_seat() {
    new_test_ext().execute_with(|| {
        assert_noop!(join(50, 50), Error::<Test>::NotAPerson);
        let alice = person(1);
        assert_noop!(
            Writers::join(
                RuntimeOrigin::signed(alice),
                UintAuthorityId(1),
                b"no".to_vec()
            ),
            DispatchError::Other("bad proof")
        );
        // the key of an anchor's node is taken
        assert_noop!(join(alice, 1000), DispatchError::Other("key of another"));
        assert_ok!(join(alice, 1));
        System::assert_last_event(Event::Joined { person: 1 }.into());
        let candidate = Candidates::<Test>::get(1).expect("a candidate");
        assert_eq!(candidate.account, alice);
        assert_eq!(candidate.ring, ring_of(&1u32));
        assert_eq!(KeyOwner::<Test>::get(UintAuthorityId(1)), Some(1));
        // new keys: the same seat, the old key forgotten
        assert_ok!(join(alice, 7));
        System::assert_last_event(Event::KeysChanged { person: 1 }.into());
        assert_eq!(Candidates::<Test>::count(), 1);
        assert_eq!(KeyOwner::<Test>::get(UintAuthorityId(1)), None);
        assert_eq!(KeyOwner::<Test>::get(UintAuthorityId(7)), Some(1));
        assert_eq!(keys_of(alice), Some(7));
        // the person moved to another account: still one seat, old keys gone
        unmake_person(alice);
        make_person(77, 1);
        assert_ok!(join(77, 8));
        assert_eq!(Candidates::<Test>::count(), 1);
        assert_eq!(keys_of(alice), None);
        assert_eq!(Candidates::<Test>::get(1).map(|c| c.account), Some(77));
    });
}

#[test]
fn candidates_are_bounded() {
    new_test_ext().execute_with(|| {
        for n in 1..=6 {
            assert_ok!(join(person(n), u64::from(n)));
        }
        assert_noop!(join(person(7), 7), Error::<Test>::TooManyCandidates);
        // a candidate still changes keys
        assert_ok!(join(person(6), 66));
    });
}

#[test]
fn an_anchor_sets_and_removes_its_keys_without_a_person() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(100, 2000));
        assert_eq!(keys_of(100), Some(2000));
        System::assert_last_event(Event::AnchorKeysSet { anchor: 100 }.into());
        assert_eq!(Candidates::<Test>::count(), 0);
        assert_ok!(Writers::leave(RuntimeOrigin::signed(100)));
        assert_eq!(keys_of(100), None);
        // an anchor without keys does not write
        assert_eq!(shift(1), Some(vec![101]));
    });
}

#[test]
fn a_heartbeat_counts_once_per_shift_from_the_node_key() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(person(1), 1));
        Writers::start(4);
        // not for now
        assert_eq!(validity(1, 1, 3), invalid(InvalidTransaction::Stale));
        assert_eq!(validity(1, 1, 5), invalid(InvalidTransaction::Future));
        // from nobody known
        assert_eq!(validity(2, 2, 4), invalid(InvalidTransaction::BadSigner));
        // signed by another key (even the person's own would not do)
        assert_eq!(validity(1, 9, 4), invalid(InvalidTransaction::BadProof));
        let other = heartbeat_call(1, 1, 4);
        let crate::Call::heartbeat { signature, .. } = other else {
            unreachable!()
        };
        let forged = crate::Call::<Test>::heartbeat {
            heartbeat: Heartbeat {
                person: 1,
                shift: 5,
            },
            signature,
        };
        Writers::start(5);
        assert_eq!(
            Writers::validate_unsigned(TransactionSource::External, &forged),
            invalid(InvalidTransaction::BadProof)
        );
        Writers::start(4);
        let ok = validity(1, 1, 4).expect("valid");
        assert_eq!(ok.longevity, 10);
        assert_eq!(ok.priority, 100);
        beat(1);
        assert_eq!(
            Candidates::<Test>::get(1).and_then(|c| c.last_heartbeat),
            Some(4)
        );
        // once per shift
        assert_eq!(validity(1, 1, 4), invalid(InvalidTransaction::Stale));
        assert_noop!(
            heartbeat_call(1, 1, 4).dispatch_bypass_filter(RuntimeOrigin::none()),
            Error::<Test>::BadHeartbeat
        );
        // only without signer
        assert_noop!(
            heartbeat_call(1, 1, 4).dispatch_bypass_filter(RuntimeOrigin::signed(11)),
            DispatchError::BadOrigin
        );
    });
}

#[test]
fn with_too_few_persons_online_the_anchors_write_alone() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(person(1), 1));
        assert_ok!(join(person(2), 2));
        Writers::start(1);
        beat(1);
        // one online, two needed
        assert_eq!(shift(2), None);
        System::assert_last_event(
            Event::ShiftPlanned {
                shift: 3,
                anchors: 2,
                persons: 0,
            }
            .into(),
        );
        beat(2);
        beat(1);
        // shift 2 ended: two online
        assert_eq!(shift(3), Some(vec![11, 12, 100, 101]));
        System::assert_last_event(
            Event::ShiftPlanned {
                shift: 4,
                anchors: 2,
                persons: 2,
            }
            .into(),
        );
    });
}

#[test]
fn absent_nodes_drop_out_after_the_grace_shift_and_return_with_a_heartbeat() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(person(1), 1));
        assert_ok!(join(person(2), 2));
        Writers::start(1);
        beat(1);
        beat(2);
        assert_eq!(shift(2), Some(vec![11, 12, 100, 101]));
        // shift 2: only 1 beats; 2 still counts from shift 1 (grace)
        beat(1);
        assert_eq!(shift(3), None);
        // shift 3: nobody beats; 1 counts from 2, 2 is out → too few
        assert_eq!(shift(4), Some(ANCHORS.to_vec()));
        // 2 is back
        beat(1);
        beat(2);
        assert_eq!(shift(5), Some(vec![11, 12, 100, 101]));
        // still a candidate all the time
        assert_eq!(Candidates::<Test>::count(), 2);
    });
}

#[test]
fn online_persons_serve_in_turn() {
    new_test_ext().execute_with(|| {
        for n in 1..=5 {
            assert_ok!(join(person(n), u64::from(n)));
        }
        let mut served = BTreeSet::new();
        for s in 1..=6 {
            Writers::start(s);
            for n in 1..=5 {
                beat(n);
            }
            let writers = Writers::plan(s + 1).expect("the persons change each shift");
            // all anchors plus three persons
            assert_eq!(writers.len(), 5);
            assert!(ANCHORS.iter().all(|a| writers.contains(a)));
            let persons: Vec<u64> = writers
                .into_iter()
                .filter(|w| !ANCHORS.contains(w))
                .collect();
            served.extend(persons);
            if s == 2 {
                // two shifts of three cover all five
                assert_eq!(served.len(), 5);
            }
        }
        assert!(Cursor::<Test>::get().is_some());
    });
}

#[test]
fn without_anchors_too_few_persons_keep_the_writers_as_they_are() {
    new_test_ext().execute_with(|| {
        assert_ok!(Writers::remove_anchor(RuntimeOrigin::root(), 100));
        assert_ok!(Writers::remove_anchor(RuntimeOrigin::root(), 101));
        assert_noop!(
            Writers::remove_anchor(RuntimeOrigin::root(), 101),
            Error::<Test>::NotAnAnchor
        );
        assert_ok!(join(person(1), 1));
        Writers::start(1);
        beat(1);
        // nobody could write: no change, never an empty list
        assert_eq!(shift(2), None);
        assert_ok!(join(person(2), 2));
        beat(1);
        beat(2);
        assert_eq!(shift(3), Some(vec![11, 12]));
    });
}

#[test]
fn the_authority_keeps_the_anchors() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            Writers::add_anchor(RuntimeOrigin::signed(1), 102),
            DispatchError::BadOrigin
        );
        assert_noop!(
            Writers::add_anchor(RuntimeOrigin::root(), 100),
            Error::<Test>::AlreadyAnAnchor
        );
        assert_noop!(
            Writers::add_anchor(RuntimeOrigin::root(), 102),
            Error::<Test>::TooManyAnchors
        );
        assert_ok!(Writers::remove_anchor(RuntimeOrigin::root(), 101));
        assert_ok!(Writers::add_anchor(RuntimeOrigin::root(), 102));
        assert_ok!(join(102, 1002));
        assert_eq!(shift(1), Some(vec![100, 102]));
    });
}

#[test]
fn a_candidate_who_is_no_person_any_more_is_taken_off() {
    new_test_ext().execute_with(|| {
        let alice = person(1);
        assert_ok!(join(alice, 1));
        Writers::start(1);
        beat(1);
        unmake_person(alice);
        assert_eq!(shift(2), None);
        System::assert_has_event(Event::Dropped { person: 1 }.into());
        assert_eq!(Candidates::<Test>::get(1), None);
        assert_eq!(KeyOwner::<Test>::get(UintAuthorityId(1)), None);
        assert_eq!(keys_of(alice), None);
    });
}

#[test]
fn a_blacklisted_person_cannot_write_until_the_bar_is_lifted() {
    new_test_ext().execute_with(|| {
        let alice = person(1);
        assert_ok!(join(alice, 1));
        assert_noop!(
            Writers::blacklist(RuntimeOrigin::signed(alice), 1),
            DispatchError::BadOrigin
        );
        assert_ok!(Writers::blacklist(RuntimeOrigin::root(), 1));
        assert!(Blacklist::<Test>::contains_key(1));
        assert_eq!(Candidates::<Test>::get(1), None);
        assert_eq!(keys_of(alice), None);
        assert_noop!(join(alice, 1), Error::<Test>::Blacklisted);
        assert_ok!(Writers::unblacklist(RuntimeOrigin::root(), 1));
        assert_noop!(
            Writers::unblacklist(RuntimeOrigin::root(), 1),
            Error::<Test>::NotBlacklisted
        );
        assert_ok!(join(alice, 1));
    });
}

#[test]
fn a_person_takes_their_node_back() {
    new_test_ext().execute_with(|| {
        let alice = person(1);
        assert_noop!(
            Writers::leave(RuntimeOrigin::signed(alice)),
            Error::<Test>::NotACandidate
        );
        assert_ok!(join(alice, 1));
        assert_ok!(Writers::leave(RuntimeOrigin::signed(alice)));
        System::assert_last_event(Event::Left { person: 1 }.into());
        assert_eq!(Candidates::<Test>::count(), 0);
        assert_eq!(keys_of(alice), None);
        assert_noop!(
            Writers::leave(RuntimeOrigin::signed(50)),
            Error::<Test>::NotAPerson
        );
    });
}

#[test]
fn the_offchain_worker_sends_one_heartbeat_per_shift_for_the_keys_it_holds() {
    let mut ext = new_test_ext();
    let (offchain, _) = TestOffchainExt::new();
    let (pool, pool_state) = TestTransactionPoolExt::new();
    ext.register_extension(OffchainDbExt::new(offchain.clone()));
    ext.register_extension(OffchainWorkerExt::new(offchain));
    ext.register_extension(TransactionPoolExt::new(pool));
    ext.execute_with(|| {
        assert_ok!(join(person(1), 1));
        assert_ok!(join(person(2), 2));
        Writers::start(3);
        // this node holds key 1 and a key nobody registered
        UintAuthorityId::set_all_keys([1u64, 9]);
        Writers::send_heartbeats(5);
        let sent: Vec<Vec<u8>> = pool_state.write().transactions.drain(..).collect();
        assert_eq!(sent.len(), 1);
        let xt = Extrinsic::decode(&mut &sent[0][..]).expect("an extrinsic");
        let RuntimeCall::Writers(call) = xt.function else {
            panic!("a call of the pallet")
        };
        assert_eq!(call, heartbeat_call(1, 1, 3));
        // not again in the next blocks
        Writers::send_heartbeats(6);
        assert!(pool_state.read().transactions.is_empty());
        // again if it did not arrive within RESEND_AFTER blocks
        Writers::send_heartbeats(5 + u64::from(crate::RESEND_AFTER));
        assert_eq!(pool_state.write().transactions.drain(..).count(), 1);
        // arrived: nothing more this shift
        assert_ok!(call.dispatch_bypass_filter(RuntimeOrigin::none()));
        Writers::send_heartbeats(40);
        assert!(pool_state.read().transactions.is_empty());
        // the next shift: a new one
        Writers::start(4);
        Writers::send_heartbeats(41);
        assert_eq!(pool_state.read().transactions.len(), 1);
    });
}
