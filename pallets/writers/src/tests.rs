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

use codec::{Decode, Encode};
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
    choose, heartbeat_payload, ring_of, seal_of, Anchors, Blacklist, Candidates, Chance, ChanceNow,
    Cursor, Error, Event, Heartbeat, KeyOwner, Seals,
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

/// The secret the node of `person` seals in `shift`.
fn secret(person: u32, shift: u32) -> [u8; 32] {
    sp_io::hashing::blake2_256(&(person, shift).encode())
}

/// The heartbeat of a node that opens what it has to.
fn honest(person: u32, shift: u32) -> Heartbeat<u32> {
    Heartbeat {
        person,
        shift,
        opens: Writers::seal_due(&person, shift).map(|(sealed, _)| secret(person, sealed)),
        seals: seal_of(&person, shift, &secret(person, shift)),
    }
}

fn heartbeat_call(person: u32, key: u64, shift: u32) -> crate::Call<Test> {
    signed(honest(person, shift), key)
}

fn signed(heartbeat: Heartbeat<u32>, key: u64) -> crate::Call<Test> {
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
            heartbeat: honest(1, 5),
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
        let crate::Call::heartbeat { heartbeat, .. } = &call else {
            panic!("a heartbeat")
        };
        assert_eq!((heartbeat.person, heartbeat.shift), (1, 3));
        // the first one has nothing to open
        assert_eq!(heartbeat.opens, None);
        // not again in the next blocks
        Writers::send_heartbeats(6);
        assert!(pool_state.read().transactions.is_empty());
        // again if it did not arrive within RESEND_AFTER blocks
        Writers::send_heartbeats(5 + u64::from(crate::RESEND_AFTER));
        let again: Vec<Vec<u8>> = pool_state.write().transactions.drain(..).collect();
        // the same seal: whichever of the two arrives, the node can open it
        assert_eq!(again, sent);
        // arrived: nothing more this shift
        assert_ok!(call.dispatch_bypass_filter(RuntimeOrigin::none()));
        Writers::send_heartbeats(40);
        assert!(pool_state.read().transactions.is_empty());
        // the next shift: a new one
        Writers::start(4);
        Writers::send_heartbeats(41);
        let sent: Vec<Vec<u8>> = pool_state.write().transactions.drain(..).collect();
        assert_eq!(sent.len(), 1);
        // it opens the secret of the shift before
        let xt = Extrinsic::decode(&mut &sent[0][..]).expect("an extrinsic");
        let RuntimeCall::Writers(call) = xt.function else {
            panic!("a call of the pallet")
        };
        assert_ok!(call.dispatch_bypass_filter(RuntimeOrigin::none()));
        assert_eq!(ChanceNow::<Test>::get().opened, 1);
        assert_eq!(
            Candidates::<Test>::get(1).and_then(|c| c.last_heartbeat),
            Some(4)
        );
    });
}

// ---- the chance of a shift (ADR 0191) ----------------------------------

#[test]
fn the_opened_secrets_make_the_chance_whatever_their_order() {
    let chance = |order: [u32; 3]| {
        new_test_ext().execute_with(|| {
            for n in 1..=3 {
                assert_ok!(join(person(n), u64::from(n)));
            }
            Writers::start(4);
            (1..=3).for_each(beat);
            assert_eq!(ChanceNow::<Test>::get(), Chance::default());
            Writers::start(5);
            assert!(told().iter().all(|chance| chance.opened == 0));
            order.into_iter().for_each(beat);
            Writers::start(6);
            assert_eq!(ChanceNow::<Test>::get(), Chance::default());
            told()
        })
    };
    let one = chance([1, 2, 3]);
    assert_eq!(one.len(), 1);
    assert_eq!((one[0].shift, one[0].opened), (5, 3));
    assert_ne!(one[0].mix, [0; 32]);
    assert_eq!(chance([3, 1, 2]), one);
}

#[test]
fn nobody_opens_another_secret_than_the_one_sealed() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(person(1), 1));
        Writers::start(4);
        // nothing sealed yet, nothing to open
        let mut first = honest(1, 4);
        first.opens = Some([7; 32]);
        let refused = |beat: Heartbeat<u32>| {
            assert_eq!(
                Writers::validate_unsigned(TransactionSource::External, &signed(beat, 1)),
                invalid(InvalidTransaction::BadProof)
            );
        };
        refused(first);
        beat(1);
        Writers::start(5);
        let mut other = honest(1, 5);
        other.opens = Some([7; 32]);
        refused(other);
        beat(1);
        // a shift was missed: the seal is void, the node starts anew
        Writers::start(7);
        let mut late = honest(1, 7);
        assert_eq!(late.opens, None);
        late.opens = Some(secret(1, 5));
        refused(late);
        beat(1);
        assert_eq!(ChanceNow::<Test>::get().opened, 0);
        assert_eq!(
            Candidates::<Test>::get(1).and_then(|c| c.last_heartbeat),
            Some(7)
        );
    });
}

#[test]
fn a_node_that_lost_its_secret_is_online_and_adds_nothing() {
    new_test_ext().execute_with(|| {
        assert_ok!(join(person(1), 1));
        Writers::start(4);
        beat(1);
        Writers::start(5);
        let mut silent = honest(1, 5);
        silent.opens = None;
        assert_ok!(signed(silent, 1).dispatch_bypass_filter(RuntimeOrigin::none()));
        assert_eq!(ChanceNow::<Test>::get().opened, 0);
        assert_eq!(
            Candidates::<Test>::get(1).and_then(|c| c.last_heartbeat),
            Some(5)
        );
        // and no second try in the shift
        assert_eq!(validity(1, 1, 5), invalid(InvalidTransaction::Stale));
        Writers::start(6);
        beat(1);
        assert_eq!(ChanceNow::<Test>::get().opened, 1);
    });
}

#[test]
fn registering_anew_opens_no_door_to_a_chosen_secret() {
    new_test_ext().execute_with(|| {
        let who = person(1);
        assert_ok!(join(who, 1));
        Writers::start(4);
        beat(1);
        // New keys within the shift, with and without leaving: the node may
        // beat again, but what is sealed now is not opened now.
        for (key, leaves) in [(7, false), (1, true)] {
            if leaves {
                assert_ok!(Writers::leave(RuntimeOrigin::signed(who)));
                assert_eq!(Seals::<Test>::get(1), None);
            }
            assert_ok!(join(who, key));
            let mut chosen = honest(1, 4);
            assert_eq!(chosen.opens, None);
            chosen.opens = Some(secret(1, 4));
            assert_eq!(
                Writers::validate_unsigned(TransactionSource::External, &signed(chosen, key)),
                invalid(InvalidTransaction::BadProof)
            );
            assert_ok!(heartbeat_call(1, key, 4).dispatch_bypass_filter(RuntimeOrigin::none()));
        }
        // and nothing is opened twice
        Writers::start(5);
        beat(1);
        assert_ok!(join(who, 7));
        assert_ok!(heartbeat_call(1, 7, 5).dispatch_bypass_filter(RuntimeOrigin::none()));
        assert_eq!(ChanceNow::<Test>::get().opened, 1);
    });
}

// ---- stage 3 (ADR 0049): equivocation, finality reports, stall --------

type TestHeader = frame_system::pallet_prelude::HeaderFor<Test>;

/// A block for `slot` with `state` as its state root, sealed by `key`.
fn sealed(slot: u64, state: u8, key: u64) -> TestHeader {
    use sp_runtime::traits::Header as _;
    use sp_runtime::{Digest, DigestItem};
    let aura = sp_consensus_aura::AURA_ENGINE_ID;
    let mut header = TestHeader::new(
        7,
        Default::default(),
        sp_core::H256::repeat_byte(state),
        Default::default(),
        Digest {
            logs: vec![DigestItem::PreRuntime(
                aura,
                crate::Slot::from(slot).encode(),
            )],
        },
    );
    let signature = UintAuthorityId(key)
        .sign(&header.hash())
        .expect("the mock signs");
    header
        .digest_mut()
        .push(DigestItem::Seal(aura, signature.encode()));
    header
}

fn proof(
    key: u64,
    slot: u64,
    first: TestHeader,
    second: TestHeader,
) -> crate::BlockEquivocationProof<TestHeader, UintAuthorityId> {
    crate::BlockEquivocationProof {
        offender: UintAuthorityId(key),
        slot: crate::Slot::from(slot),
        first_header: first,
        second_header: second,
    }
}

#[test]
fn two_blocks_of_one_writer_for_one_slot_prove_an_equivocation() {
    use crate::equivocation::check_block_equivocation_proof as check;
    // two different blocks, both sealed by key 1 for slot 5
    assert!(check(&proof(1, 5, sealed(5, 1, 1), sealed(5, 2, 1))));
    // the same block twice is no equivocation
    assert!(!check(&proof(1, 5, sealed(5, 1, 1), sealed(5, 1, 1))));
    // another writer's block, or a block for another slot, proves nothing
    assert!(!check(&proof(1, 5, sealed(5, 1, 1), sealed(5, 2, 2))));
    assert!(!check(&proof(1, 5, sealed(5, 1, 1), sealed(6, 2, 1))));
    // a block without seal proves nothing
    let mut unsealed = sealed(5, 2, 1);
    let _ = sp_runtime::traits::Header::digest_mut(&mut unsealed).pop();
    assert!(!check(&proof(1, 5, sealed(5, 1, 1), unsealed)));
}

#[test]
fn finality_stands_still_when_most_recent_writers_saw_nothing_final() {
    use crate::equivocation::stalled;
    // (block of the report, last final block seen); now 100, window 10
    // all recent writers far behind: stalled, from the lowest they saw
    assert_eq!(stalled(&[(95, 40), (98, 50), (99, 45)], 100, 10), Some(40));
    // most of them see final blocks: no stall
    assert_eq!(stalled(&[(95, 40), (98, 97), (99, 98)], 100, 10), None);
    // half is not more than half
    assert_eq!(stalled(&[(95, 40), (99, 98)], 100, 10), None);
    // writers that went quiet long ago do not count, either way
    assert_eq!(stalled(&[(20, 19), (30, 29), (99, 40)], 100, 10), Some(40));
    assert_eq!(stalled(&[(20, 1), (30, 2), (99, 98)], 100, 10), None);
    // no reports at all: nothing to say
    assert_eq!(stalled::<u64>(&[], 100, 10), None);
}

fn note_finality(author: u64, block: u64, finalized: u64) {
    System::set_block_number(block);
    AUTHOR.with(|a| *a.borrow_mut() = Some(author));
    // a new block: on_finalize took the flag of the last one off
    crate::FinalityNoted::<Test>::kill();
    assert_ok!(Writers::note_finality(RuntimeOrigin::none(), finalized));
}

#[test]
fn a_shift_after_a_stall_is_forced_through() {
    new_test_ext().execute_with(|| {
        // shift 1 runs from block 1; both anchors write, finality stands at 3
        note_finality(100, 40, 3);
        note_finality(101, 41, 3);
        note_finality(100, 42, 3);
        // a block cannot report a final block after its parent
        note_finality(101, 43, 99);
        // one report per block
        assert_noop!(
            Writers::note_finality(RuntimeOrigin::none(), 1),
            Error::<Test>::FinalityNotedTwice
        );
        assert_eq!(
            crate::FinalityReports::<Test>::get().into_inner(),
            vec![(100, 42, 3), (101, 43, 42)]
        );
        // one of two far behind is not more than half: no stall
        System::set_block_number(44);
        Writers::start(2);
        assert!(STALLS.with(|s| s.borrow().is_empty()));
        assert!(crate::FinalityReports::<Test>::get().is_empty());

        note_finality(100, 50, 3);
        note_finality(101, 51, 3);
        System::set_block_number(52);
        Writers::start(3);
        // shift 2 began in block 44, never final: its change is dropped
        assert_eq!(STALLS.with(|s| s.borrow().clone()), vec![(2, 3, true)]);
        System::assert_has_event(
            Event::StallNoted {
                from: 3,
                writers: 2,
            }
            .into(),
        );
        // a liar cannot lift the start above the change still pending:
        // shift 3 began in block 52
        note_finality(100, 60, 3);
        note_finality(101, 61, 59);
        System::set_block_number(62);
        Writers::start(4);
        assert!(STALLS.with(|s| s.borrow().len()) == 1);
        // shift 4 began in block 62; a lone writer claims block 65 final
        // and nothing since: the start stays below 62, the change of block
        // 62 counts as final (not dropped)
        note_finality(100, 80, 65);
        System::set_block_number(82);
        Writers::start(5);
        assert_eq!(STALLS.with(|s| s.borrow()[1]), (2, 61, false));
    });
}

#[test]
fn finality_reports_come_from_the_writer_only_as_an_inherent() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            Writers::note_finality(RuntimeOrigin::signed(100), 0),
            DispatchError::BadOrigin
        );
        // without a writer in the digest the report is dropped
        AUTHOR.with(|a| *a.borrow_mut() = None);
        assert_ok!(Writers::note_finality(RuntimeOrigin::none(), 0));
        assert!(crate::FinalityReports::<Test>::get().is_empty());
        // never from the pool
        let call = crate::Call::<Test>::note_finality { finalized: 0 };
        assert_eq!(
            <Writers as ValidateUnsigned>::validate_unsigned(TransactionSource::External, &call),
            invalid(InvalidTransaction::Call)
        );
        // made from the node's inherent data
        use frame_support::inherent::ProvideInherent;
        let mut data = sp_inherents::InherentData::new();
        data.put_data(crate::INHERENT_IDENTIFIER, &9u64).unwrap();
        assert_eq!(
            Writers::create_inherent(&data),
            Some(crate::Call::note_finality { finalized: 9 })
        );
        assert!(Writers::create_inherent(&sp_inherents::InherentData::new()).is_none());
    });
}

#[test]
fn a_slot_belongs_to_the_shift_it_was_written_in() {
    new_test_ext().execute_with(|| {
        let slot = crate::Slot::from;
        // shift 0 from slot 0; shift 1 starts in the block of slot 9 – whose
        // writer is of shift 0 – and owns the slots from 10; shift 2 from 20
        SLOT.with(|s| *s.borrow_mut() = 9);
        Writers::start(1);
        SLOT.with(|s| *s.borrow_mut() = 19);
        Writers::start(2);
        assert!(Writers::slot_in_shift(slot(9), 0));
        assert!(!Writers::slot_in_shift(slot(10), 0));
        assert!(Writers::slot_in_shift(slot(10), 1));
        assert!(Writers::slot_in_shift(slot(19), 1));
        assert!(!Writers::slot_in_shift(slot(20), 1));
        // the shift now runs on
        assert!(Writers::slot_in_shift(slot(500), 2));
        // shifts are forgotten after KeepShifts (4)
        for shift in 3..=6 {
            SLOT.with(|s| *s.borrow_mut() = u64::from(shift) * 10 - 1);
            Writers::start(shift);
        }
        assert!(!Writers::slot_in_shift(slot(25), 2));
        assert!(Writers::slot_in_shift(slot(35), 3));
    });
}

#[test]
fn an_equivocating_person_is_barred_and_an_anchor_loses_its_keys() {
    use sp_staking::offence::{OffenceDetails, OnOffenceHandler};
    new_test_ext().execute_with(|| {
        let alice = person(1);
        assert_ok!(join(alice, 1));
        let details = |who: u64| OffenceDetails {
            offender: (who, ()),
            reporters: vec![],
        };
        let report = |offenders: &[OffenceDetails<u64, (u64, ())>]| {
            <Writers as OnOffenceHandler<u64, (u64, ()), _>>::on_offence(
                offenders,
                &vec![sp_runtime::Perbill::zero(); offenders.len()],
                1,
            )
        };
        // the offence pallet passes the earlier offenders of the same time
        // first, the new one last
        report(&[details(alice)]);
        // the person: barred, node taken off, keys gone
        assert!(Blacklist::<Test>::contains_key(1));
        assert!(Candidates::<Test>::get(1).is_none());
        assert!(KeyOwner::<Test>::get(UintAuthorityId(1)).is_none());
        assert_eq!(keys_of(alice), None);
        assert_noop!(join(alice, 2), Error::<Test>::Blacklisted);
        System::assert_has_event(
            Event::Equivocated {
                writer: alice,
                person: Some(1),
            }
            .into(),
        );
        // the anchor is reported in the same time slot later; Alice, whose
        // bar the authority lifted meanwhile, is not punished again
        assert_ok!(Writers::unblacklist(RuntimeOrigin::root(), 1));
        assert_ok!(join(alice, 2));
        report(&[details(alice), details(100)]);
        assert!(!Blacklist::<Test>::contains_key(1));
        assert_eq!(keys_of(alice), Some(2));
        // the anchor stays an anchor but writes no more until new keys
        assert_eq!(keys_of(100), None);
        assert!(Anchors::<Test>::get().contains(&100));
        System::assert_has_event(
            Event::Equivocated {
                writer: 100,
                person: None,
            }
            .into(),
        );
        assert_ok!(join(100, 1100));
        assert_eq!(keys_of(100), Some(1100));
    });
}
