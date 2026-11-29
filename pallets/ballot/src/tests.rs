// Capita Money – pallet-capita-ballot
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The whole way of a secret poll: census, council, ballots, re-votes,
//! re-encryption, count by three of five trustees.

use ark_bn254::{Bn254, Fr};
use capita_ballot::ballot::make::{ballot, Voter};
use capita_ballot::ballot::Ballot as BallotData;
use capita_ballot::census::{commitment, path_and_root, poseidon, secret_from};
use capita_ballot::elgamal::{reencrypt, Pair};
use capita_ballot::snark::prove::{proving_key, setup};
use capita_ballot::trustee::{side, Partial};
use capita_ballot::wire::{Field32, Point};
use curve25519_dalek::scalar::Scalar;
use frame_support::{assert_noop, assert_ok};
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{Ballots, Call, CouncilState, Councils, Error, LeafCount, Polls, Root, Tally};

struct Keys {
    proving: ark_groth16::ProvingKey<Bn254>,
    verifying: Vec<u8>,
}

fn keys() -> Keys {
    let mut rng = ChaCha20Rng::seed_from_u64(42);
    let k = setup(DEPTH, &mut rng).unwrap();
    Keys {
        proving: proving_key(&k.proving).unwrap(),
        verifying: k.verifying,
    }
}

fn rng(n: u64) -> ChaCha20Rng {
    ChaCha20Rng::seed_from_u64(n)
}

fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}

fn signed(who: &AccountId32) -> RuntimeOrigin {
    RuntimeOrigin::signed(who.clone())
}

fn secret(n: u8) -> Fr {
    secret_from(&[n; 64])
}

fn register(n: u8) -> AccountId32 {
    let who = person(n);
    let c = commitment(&poseidon(), &secret(n));
    assert_ok!(Ballot::register(signed(&who), Field32::of(&c)));
    who
}

fn trustee_account(j: u16) -> AccountId32 {
    account(200 + u8::try_from(j).unwrap())
}

/// Opens council 0 and runs the key generation; answers each trustee's
/// share.
fn ready_council(r: &mut ChaCha20Rng) -> Vec<Scalar> {
    let trustees: Vec<AccountId32> = (1..=5).map(trustee_account).collect();
    assert_ok!(Ballot::open_council(root(), trustees.clone()));
    let council = 0;
    let ctx = Ballot::council_context(council);
    let boxes: Vec<_> = (1..=5u16).map(|j| side::box_key(&ctx, j, r)).collect();
    // dealing before all joined is refused
    for (j, (_, key, proof)) in (1..=5u16).zip(&boxes) {
        assert_ok!(Ballot::join(
            signed(&trustee_account(j)),
            council,
            *key,
            *proof
        ));
    }
    assert_eq!(
        Councils::<Test>::get(council).unwrap().state,
        CouncilState::Dealing
    );
    let box_keys: Vec<Point> = boxes.iter().map(|b| b.1).collect();
    let deals: Vec<_> = (1..=5u16)
        .map(|i| side::deal(&ctx, i, 3, &box_keys, r).unwrap())
        .collect();
    // a deal under another trustee's name fails its proof
    assert_noop!(
        Ballot::deal(signed(&trustee_account(2)), council, deals[0].clone()),
        Error::<Test>::TrusteeProof
    );
    for (i, d) in (1..=5u16).zip(&deals) {
        assert_ok!(Ballot::deal(
            signed(&trustee_account(i)),
            council,
            d.clone()
        ));
    }
    let shares: Vec<Scalar> = (1..=5u16)
        .map(|j| {
            (1..=5u16)
                .map(|i| {
                    let d = &deals[usize::from(i - 1)];
                    side::open(
                        &ctx,
                        i,
                        j,
                        &boxes[usize::from(j - 1)].0,
                        &d.boxes[usize::from(j - 1)],
                        &d.commitments,
                    )
                    .unwrap()
                })
                .sum()
        })
        .collect();
    for j in 1..=5u16 {
        assert_ok!(Ballot::check(signed(&trustee_account(j)), council, true));
    }
    let c = Councils::<Test>::get(council).unwrap();
    assert_eq!(c.state, CouncilState::Ready);
    shares
}

fn open_poll(options: usize) -> u32 {
    let poll = crate::NextPoll::<Test>::get();
    let names: Vec<Vec<u8>> = (0..options)
        .map(|i| format!("option {i}").into_bytes())
        .collect();
    assert_ok!(Ballot::create_poll(
        root(),
        0,
        b"Which one?".to_vec(),
        names,
        1,
        1,
        DAY
    ));
    poll
}

fn make(
    keys: &Keys,
    poll: u32,
    voter: u8,
    choice: usize,
    round: u8,
    r: &mut ChaCha20Rng,
) -> BallotData {
    let p = Polls::<Test>::get(poll).unwrap();
    let leaves: Vec<Fr> = Ballot::census_of(&p)
        .iter()
        .map(|l| l.decode().unwrap())
        .collect();
    let mine = commitment(&poseidon(), &secret(voter));
    let index = u32::try_from(leaves.iter().position(|l| *l == mine).unwrap()).unwrap();
    let (path, rebuilt) = path_and_root(&poseidon(), DEPTH, &leaves, index).unwrap();
    assert_eq!(
        Field32::of(&rebuilt),
        p.root,
        "the phone rebuilds the poll's census"
    );
    let ctx = Ballot::context(&p);
    let chosen: Vec<bool> = (0..p.options.len()).map(|i| i == choice).collect();
    let v = Voter {
        secret: secret(voter),
        path,
        depth: DEPTH,
        proving_key: &keys.proving,
    };
    ballot(&ctx, &v, &chosen, round, r).unwrap()
}

fn next_block() {
    let n = System::block_number();
    System::set_block_number(n + 1);
}

fn partials_of(poll: u32, j: u16, shares: &[Scalar], r: &mut ChaCha20Rng) -> Vec<Partial> {
    let p = Polls::<Test>::get(poll).unwrap();
    side::partials(
        &p.scope.0,
        j,
        &shares[usize::from(j - 1)],
        &Tally::<Test>::get(poll),
        r,
    )
    .unwrap()
}

#[test]
fn census_one_leaf_per_person() {
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        let outsider = account(9);
        let c = commitment(&poseidon(), &secret(9));
        assert_noop!(
            Ballot::register(signed(&outsider), Field32::of(&c)),
            Error::<Test>::NotAPerson
        );
        assert_noop!(
            Ballot::register(signed(&person(8)), Field32([0xff; 32])),
            Error::<Test>::Encoding
        );
        register(1);
        register(2);
        let who = register(3);
        // a new phone: a new leaf, the old one empty
        let fresh = commitment(&poseidon(), &secret(33));
        assert_ok!(Ballot::register(signed(&who), Field32::of(&fresh)));
        assert_eq!(LeafCount::<Test>::get(), 4);
        // the root equals the tree rebuilt from the leaves as they stand
        let leaves = [secret(1), secret(2), Fr::from(0u64), secret(33)]
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if i == 2 {
                    Fr::from(0u64)
                } else {
                    commitment(&poseidon(), s)
                }
            })
            .collect::<Vec<_>>();
        let (_, rebuilt) = path_and_root(&poseidon(), DEPTH, &leaves, 0).unwrap();
        assert_eq!(Root::<Test>::get(), Field32::of(&rebuilt));
    });
}

#[test]
fn council_steps_in_order_and_a_complaint_stops_it() {
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        let mut r = rng(1);
        assert_noop!(
            Ballot::open_council(root(), (1..=4).map(trustee_account).collect()),
            Error::<Test>::Trustees
        );
        let mut twice: Vec<AccountId32> = (1..=4).map(trustee_account).collect();
        twice.push(trustee_account(1));
        assert_noop!(Ballot::open_council(root(), twice), Error::<Test>::Trustees);
        assert_noop!(
            Ballot::open_council(signed(&account(1)), (1..=5).map(trustee_account).collect()),
            sp_runtime::DispatchError::BadOrigin
        );
        ready_council(&mut r);
        // a second council: one trustee finds a bad share
        assert_ok!(Ballot::open_council(
            root(),
            (1..=5).map(trustee_account).collect()
        ));
        let ctx = Ballot::council_context(1);
        let boxes: Vec<_> = (1..=5u16).map(|j| side::box_key(&ctx, j, &mut r)).collect();
        assert_noop!(
            Ballot::join(signed(&account(1)), 1, boxes[0].1, boxes[0].2),
            Error::<Test>::NotATrustee
        );
        for (j, (_, key, proof)) in (1..=5u16).zip(&boxes) {
            assert_ok!(Ballot::join(signed(&trustee_account(j)), 1, *key, *proof));
        }
        let keys: Vec<Point> = boxes.iter().map(|b| b.1).collect();
        for i in 1..=5u16 {
            let d = side::deal(&ctx, i, 3, &keys, &mut r).unwrap();
            assert_ok!(Ballot::deal(signed(&trustee_account(i)), 1, d));
        }
        assert_ok!(Ballot::check(signed(&trustee_account(4)), 1, false));
        assert_eq!(
            Councils::<Test>::get(1).unwrap().state,
            CouncilState::Failed
        );
        assert_noop!(
            Ballot::create_poll(
                root(),
                1,
                b"q".to_vec(),
                vec![b"a".to_vec(), b"b".to_vec()],
                1,
                1,
                DAY
            ),
            Error::<Test>::WrongStep
        );
    });
}

#[test]
fn a_secret_poll_from_opening_to_count() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(2);
        for n in 1..=5 {
            register(n);
        }
        let shares = ready_council(&mut r);
        let poll = open_poll(3);
        // registered after the opening: not in this poll's census
        register(6);

        // voters 1, 2, 3 for option 0; 4 for option 2; 5 abstains
        for (voter, choice) in [(1u8, 0usize), (2, 0), (3, 0)] {
            assert_ok!(Ballot::cast(
                RuntimeOrigin::none(),
                poll,
                make(&k, poll, voter, choice, 1, &mut r)
            ));
        }
        // the block took its three ballots
        let fourth = make(&k, poll, 4, 2, 1, &mut r);
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, fourth.clone()),
            Error::<Test>::BlockFull
        );
        next_block();
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, fourth.clone()));
        // the same ballot again, and an older round: refused
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, fourth.clone()),
            Error::<Test>::Round
        );
        // voter 3 changes the vote to option 1 (round 2): the last counts
        let changed = make(&k, poll, 3, 1, 2, &mut r);
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, changed.clone()));
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, changed),
            Error::<Test>::Round
        );
        // skipping a round: refused
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, make(&k, poll, 2, 1, 3, &mut r)),
            Error::<Test>::Round
        );
        // voter 6 is not in the census of the poll: no ballot can pass
        let p = Polls::<Test>::get(poll).unwrap();
        assert_eq!(p.voters, 4);
        assert_eq!(p.census_size, 5);

        // another ballot under voter 1's membership proof: the binding fails
        let mut swapped = make(&k, poll, 1, 2, 2, &mut r);
        let honest = make(&k, poll, 1, 0, 2, &mut r);
        swapped.membership = honest.membership.clone();
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, swapped),
            Error::<Test>::BallotProof
        );

        // the block author re-encrypts; the stored bytes change
        next_block();
        let before = Ballots::<Test>::get(poll, fourth.nullifier).unwrap();
        let items = Ballot::plan_reencryption(&[7; 32]);
        assert!(!items.is_empty() && items.len() <= 4);
        assert_ok!(Ballot::reencrypt(RuntimeOrigin::none(), items.clone()));
        assert_noop!(
            Ballot::reencrypt(RuntimeOrigin::none(), items),
            Error::<Test>::Twice
        );
        next_block();
        let items = Ballot::plan_reencryption(&[8; 32]);
        assert_ok!(Ballot::reencrypt(RuntimeOrigin::none(), items));
        let after = Ballots::<Test>::get(poll, fourth.nullifier).unwrap();
        assert_ne!(
            before.choices, after.choices,
            "fresh ballots are re-encrypted first"
        );
        assert_eq!(after.round, 1);

        // a block author who changes a vote under cover of re-encryption
        next_block();
        let stored = Ballots::<Test>::get(poll, fourth.nullifier).unwrap();
        let key = p.key.decode().unwrap();
        let context = Ballot::ballot_context(&p.scope, &fourth.nullifier);
        let mut choices = Vec::new();
        let mut proofs = Vec::new();
        for (o, old) in stored.choices.iter().enumerate() {
            let (new, proof) = reencrypt(
                &key,
                old,
                &context,
                o as u32,
                &Scalar::from(3u64),
                &Scalar::from(4u64),
            )
            .unwrap();
            choices.push(new);
            proofs.push(proof);
        }
        let shifted = choices[0].pair().unwrap();
        choices[0] = Pair {
            a: shifted.a,
            b: shifted.b + curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT,
        }
        .wire();
        let forged = crate::Reencryption {
            poll,
            nullifier: fourth.nullifier,
            choices,
            proofs,
        };
        assert_noop!(
            Ballot::reencrypt(RuntimeOrigin::none(), vec![forged]),
            Error::<Test>::BallotProof
        );

        // counting before the closing: refused
        assert_noop!(
            Ballot::decrypt(signed(&trustee_account(1)), poll, vec![], None),
            Error::<Test>::NotCountable
        );
        advance(DAY);
        // ballots after the closing: refused
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, make(&k, poll, 5, 0, 1, &mut r)),
            Error::<Test>::NotOpen
        );
        // trustees 2 and 5 decrypt; with two, no count
        for j in [2u16, 5] {
            assert_ok!(Ballot::decrypt(
                signed(&trustee_account(j)),
                poll,
                partials_of(poll, j, &shares, &mut r),
                None
            ));
        }
        let p1 = partials_of(poll, 4, &shares, &mut r);
        // a partial of trustee 4 sent by trustee 3
        assert_noop!(
            Ballot::decrypt(signed(&trustee_account(3)), poll, p1.clone(), None),
            Error::<Test>::TrusteeProof
        );
        assert_noop!(
            Ballot::decrypt(
                signed(&trustee_account(4)),
                poll,
                p1.clone(),
                Some(vec![3, 0, 1])
            ),
            Error::<Test>::WrongCount
        );
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(4)),
            poll,
            p1,
            Some(vec![2, 1, 1])
        ));
        assert_eq!(
            Polls::<Test>::get(poll)
                .unwrap()
                .result
                .unwrap()
                .into_inner(),
            vec![2, 1, 1]
        );
        assert_noop!(
            Ballot::decrypt(signed(&trustee_account(1)), poll, vec![], None),
            Error::<Test>::Counted
        );
    });
}

#[test]
fn the_pool_checks_ballots_before_taking_them() {
    use frame_support::pallet_prelude::{InvalidTransaction, TransactionSource, ValidateUnsigned};
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(3);
        for n in 1..=3 {
            register(n);
        }
        ready_council(&mut r);
        let poll = open_poll(2);
        let b = make(&k, poll, 1, 1, 1, &mut r);
        let call = Call::<Test>::cast {
            poll,
            ballot: b.clone(),
        };
        assert!(
            crate::Pallet::<Test>::validate_unsigned(TransactionSource::External, &call).is_ok()
        );
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, b.clone()));
        assert_eq!(
            crate::Pallet::<Test>::validate_unsigned(TransactionSource::External, &call),
            Err(InvalidTransaction::Stale.into())
        );
        // the inherent never comes through the pool
        let inherent = Call::<Test>::reencrypt { items: vec![] };
        assert!(
            crate::Pallet::<Test>::validate_unsigned(TransactionSource::External, &inherent)
                .is_err()
        );
        // revotes: round 1 + 2 changes allowed by the mock
        next_block();
        assert_ok!(Ballot::cast(
            RuntimeOrigin::none(),
            poll,
            make(&k, poll, 1, 0, 2, &mut r)
        ));
        assert_ok!(Ballot::cast(
            RuntimeOrigin::none(),
            poll,
            make(&k, poll, 1, 1, 3, &mut r)
        ));
        assert_noop!(
            Ballot::cast(RuntimeOrigin::none(), poll, make(&k, poll, 1, 0, 4, &mut r)),
            Error::<Test>::Revotes
        );
        // nobody voted in a second poll: counted as zero without trustees' work
        let empty = open_poll(2);
        advance(DAY);
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(1)),
            empty,
            vec![],
            None
        ));
        assert_eq!(
            Polls::<Test>::get(empty)
                .unwrap()
                .result
                .unwrap()
                .into_inner(),
            vec![0, 0]
        );
        // after the time to count: refused
        advance(14 * DAY);
        assert_noop!(
            Ballot::decrypt(signed(&trustee_account(1)), poll, vec![], None),
            Error::<Test>::NotCountable
        );
    });
}
