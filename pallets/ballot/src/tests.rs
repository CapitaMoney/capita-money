// Capita Money – pallet-capita-ballot
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The whole way of a secret poll: census, council, ballots, re-votes,
//! re-encryption, count by three of five trustees.

use ark_bn254::{Bn254, Fr};
use capita_ballot::ballot::make::{ballot, Vote, Voter};
use capita_ballot::ballot::Ballot as BallotData;
use capita_ballot::census::{commitment, path_and_root, poseidon, secret_from};
use capita_ballot::elgamal::{reencrypt, Pair};
use capita_ballot::snark::prove::{proving_key, setup};
use capita_ballot::trustee::{side, Partial};
use capita_ballot::wire::{Field32, Point, Scalar32};
use curve25519_dalek::scalar::Scalar;
use frame_support::{assert_noop, assert_ok};
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{
    Ballots, Call, Complaints, CouncilState, Councils, Error, Fault, LeafCount, Polls, Root,
    ShareKeys, Tally, Voters,
};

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
        assert_ok!(Ballot::check(signed(&trustee_account(j)), council, vec![]));
    }
    let c = Councils::<Test>::get(council).unwrap();
    assert_eq!(c.state, CouncilState::Ready);
    shares
}

fn open_poll(options: usize) -> u32 {
    open_poll_for(options, DAY)
}

fn open_poll_for(options: usize, duration: u64) -> u32 {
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
        duration,
        Vec::new(),
        Vec::new()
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
    make_vote(keys, poll, voter, Some(choice), round, r)
}

/// `choice` none: the ballot under the safe PIN.
fn make_vote(
    keys: &Keys,
    poll: u32,
    voter: u8,
    choice: Option<usize>,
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
    let chosen: Vec<bool> = (0..p.options.len()).map(|i| Some(i) == choice).collect();
    let v = Voter {
        secret: secret(voter),
        path,
        depth: DEPTH,
        proving_key: &keys.proving,
    };
    let vote = match choice {
        Some(_) => Vote::Choose(&chosen),
        None => Vote::Unchanged,
    };
    let nullifier = capita_ballot::ballot::make::nullifier_of(&ctx, &v.secret).unwrap();
    let before = crate::LastCast::<Test>::get(poll, nullifier).filter(|_| round > 1);
    ballot(
        &ctx,
        &v,
        vote,
        round,
        before.as_ref().map(|c| c.as_slice()),
        r,
    )
    .unwrap()
}

/// The fingerprint of a poll's encrypted sum, as a trustee names it.
fn digest(poll: u32) -> [u8; 32] {
    capita_ballot::trustee::tally_digest(&Tally::<Test>::get(poll))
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
        // a new phone, a day later at the earliest: the old leaf emptied, and
        // filled again, for nothing open rests on it
        let fresh = Field32::of(&commitment(&poseidon(), &secret(33)));
        advance(DAY - 1);
        assert_noop!(
            Ballot::register(signed(&who), fresh),
            Error::<Test>::TooSoon
        );
        advance(1);
        assert_ok!(Ballot::register(signed(&who), fresh));
        assert_eq!(LeafCount::<Test>::get(), 3);
        assert_eq!(Voters::<Test>::get(), 3);
        // the root equals the tree rebuilt from the leaves as they stand
        let leaves = [secret(1), secret(2), secret(33)]
            .iter()
            .map(|s| commitment(&poseidon(), s))
            .collect::<Vec<_>>();
        let (_, rebuilt) = path_and_root(&poseidon(), DEPTH, &leaves, 0).unwrap();
        assert_eq!(Root::<Test>::get(), Field32::of(&rebuilt));
    });
}

/// Who is a voter no longer leaves the census with the next blocks, two in
/// each; who joined anew meanwhile stays.
#[test]
fn who_votes_no_longer_leaves_the_census() {
    use frame_support::traits::Hooks as _;
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        for n in 1..=5 {
            register(n);
        }
        let of = |who: &AccountId32| {
            <<Test as crate::Config>::Persons as crate::Persons<_>>::person(who)
                .expect("a verified person")
        };
        for n in 1..=4 {
            Ballot::leaves(of(&person(n)), true);
        }
        Ballot::leaves([99; 32], true); // nobody
        let fresh = commitment(&poseidon(), &secret(33));
        assert_ok!(Ballot::register(signed(&person(3)), Field32::of(&fresh)));
        let version = crate::CensusVersion::<Test>::get();
        for block in 2..=4 {
            Ballot::on_initialize(block);
        }
        assert_eq!(crate::Leaving::<Test>::iter().count(), 0);
        assert_eq!(crate::CensusVersion::<Test>::get(), version + 2);
        let none = Fr::from(0u64);
        let mut leaves = vec![none; 5];
        leaves[2] = fresh; // moved: joined at once, in the place just emptied
        leaves[4] = commitment(&poseidon(), &secret(5));
        let (_, rebuilt) = path_and_root(&poseidon(), DEPTH, &leaves, 2).unwrap();
        assert_eq!(Root::<Test>::get(), Field32::of(&rebuilt));
        for (n, joined) in [(1, false), (2, false), (3, true), (4, false), (5, true)] {
            let leaf = crate::LeafOf::<Test>::get(of(&person(n)));
            assert_eq!(leaf.is_some(), joined, "{n}");
        }
        assert_eq!(Voters::<Test>::get(), 2);
        // verified again, joined again, in a place somebody left
        register(1);
        let place = crate::LeafOf::<Test>::get(of(&person(1))).unwrap();
        assert!([0, 1, 3].contains(&place.leaf));
        assert_eq!(LeafCount::<Test>::get(), 5);
        assert_eq!(Voters::<Test>::get(), 3);
    });
}

/// One person who joins anew day after day while a poll is open: a place a
/// day until it closes, then none any more. The poll keeps its census, and
/// its turnout counts voters, not places.
#[test]
fn joining_again_and_again_uses_up_no_places() {
    use frame_support::traits::Hooks as _;
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(17);
        ready_council(&mut r);
        for n in 1..=3 {
            register(n);
        }
        advance(DAY);
        let who = person(3);
        let again = |n: u64| {
            let c = commitment(&poseidon(), &Fr::from(1_000 + n));
            Ballot::register(signed(&who), Field32::of(&c))
        };
        assert_ok!(again(0));
        let poll = open_poll_for(2, 5 * DAY);
        let p = Polls::<Test>::get(poll).unwrap();
        assert_eq!((p.census_size, p.eligible), (3, 3));
        let census = Ballot::census_of(&p);
        let mut n = 0;
        while Ballot::now() + DAY < p.closes {
            advance(DAY);
            n += 1;
            assert_ok!(again(n));
            assert_noop!(again(n), Error::<Test>::TooSoon);
            assert_eq!(Ballot::census_of(&p), census, "day {n}");
        }
        assert_eq!(n, 4);
        let places = LeafCount::<Test>::get();
        assert_eq!(places, 3 + 4);
        assert_eq!(Voters::<Test>::get(), 3);
        // Another poll, opened now, counts the voters and not the places.
        let later = Polls::<Test>::get(open_poll_for(2, 20 * DAY)).unwrap();
        assert_eq!((later.census_size, later.eligible), (places, 3));
        // An old voter still votes in the first poll.
        let vote = make(&k, poll, 1, 0, 1, &mut r);
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, vote));

        // Closed: the emptied places are filled again, the oldest first, as
        // far as the later poll does not rest on them.
        NOW.with(|now| *now.borrow_mut() = p.closes);
        Ballot::on_initialize(9);
        let census = Ballot::census_of(&later);
        for _ in 0..n {
            assert_ok!(again(n + 100));
            assert_eq!(Ballot::census_of(&later), census);
            advance(DAY);
        }
        assert_eq!(LeafCount::<Test>::get(), places);
        assert_eq!(Voters::<Test>::get(), 3);
    });
}

/// Records of a runtime whose census only grew: the voters are counted, the
/// emptied places wait to be filled, the polls keep their census.
#[test]
fn a_census_that_only_grew_is_taken_over() {
    use codec::Encode as _;
    use frame_support::storage::unhashed::put_raw;
    use frame_support::traits::{OnRuntimeUpgrade as _, StorageVersion};
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        let mut r = rng(18);
        ready_council(&mut r);
        let leaf = |n: u8| Field32([n; 32]);
        let old = vec![
            (leaf(1), Some(6u32)),
            (leaf(2), None),
            (leaf(3), Some(4)),
            (leaf(4), None),
        ];
        put_raw(&crate::Leaves::<Test>::hashed_key_for(0), &old.encode());
        LeafCount::<Test>::put(4);
        crate::CensusVersion::<Test>::put(6);
        put_raw(
            &crate::LeafOf::<Test>::hashed_key_for([8; 32]),
            &1u32.encode(),
        );
        let poll = open_poll(2);
        // As written then: without the last field, opened after version 5.
        let mut p = Polls::<Test>::get(poll).unwrap();
        (p.census_size, p.census_version) = (3, 5);
        let mut bytes = p.encode();
        bytes.truncate(bytes.len() - 4);
        put_raw(&Polls::<Test>::hashed_key_for(poll), &bytes);
        crate::InUse::<Test>::kill();
        StorageVersion::new(1).put::<Ballot>();

        crate::migrations::Migrations::<Test>::on_runtime_upgrade();

        assert_eq!(StorageVersion::get::<Ballot>(), 2);
        assert_eq!(Voters::<Test>::get(), 2);
        assert_eq!(crate::EmptiedEnds::<Test>::get(), (0, 2));
        assert_eq!(crate::Emptied::<Test>::get(0), Some((2, 4)));
        assert_eq!(crate::Emptied::<Test>::get(1), Some((0, 6)));
        let place = crate::LeafOf::<Test>::get([8; 32]).unwrap();
        assert_eq!((place.leaf, place.since), (1, 0));
        let p = Polls::<Test>::get(poll).unwrap();
        assert_eq!(p.eligible, 2);
        assert_eq!(Ballot::census_of(&p), [leaf(1), leaf(2), Field32([0; 32])]);
        assert_eq!(crate::InUse::<Test>::get().to_vec(), [(5, p.closes)]);
        // Place 2 was empty when the poll opened: filled again at once.
        // Place 0 was not: it waits.
        register(1);
        register(2);
        assert_eq!(LeafCount::<Test>::get(), 5);
        assert_eq!(Ballot::census_of(&p), [leaf(1), leaf(2), Field32([0; 32])]);
    });
}

#[test]
fn council_steps_in_order() {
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
        // a second council: steps out of order are refused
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
        assert_noop!(
            Ballot::check(signed(&trustee_account(1)), 1, vec![]),
            Error::<Test>::WrongStep
        );
        // the step's time is not over: nobody can close it
        assert_noop!(
            Ballot::close_step(signed(&account(9)), 1),
            Error::<Test>::StepNotOver
        );
        for (j, (_, key, proof)) in (1..=5u16).zip(&boxes) {
            assert_ok!(Ballot::join(signed(&trustee_account(j)), 1, *key, *proof));
        }
        assert_noop!(
            Ballot::join(signed(&trustee_account(1)), 1, boxes[0].1, boxes[0].2),
            Error::<Test>::WrongStep
        );
        let keys: Vec<Point> = boxes.iter().map(|b| b.1).collect();
        for i in 1..=5u16 {
            let d = side::deal(&ctx, i, 3, &keys, &mut r).unwrap();
            assert_ok!(Ballot::deal(signed(&trustee_account(i)), 1, d));
        }
        assert_eq!(
            Councils::<Test>::get(1).unwrap().state,
            CouncilState::Checking
        );
        // a ready council cannot be closed again
        assert_noop!(Ballot::close_step(root(), 0), Error::<Test>::WrongStep);
        assert_noop!(
            Ballot::create_poll(
                root(),
                1,
                b"q".to_vec(),
                vec![b"a".to_vec(), b"b".to_vec()],
                1,
                1,
                DAY,
                Vec::new(),
                Vec::new()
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
            Ballot::decrypt(
                signed(&trustee_account(1)),
                poll,
                digest(poll),
                vec![],
                None
            ),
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
                digest(poll),
                partials_of(poll, j, &shares, &mut r),
                None
            ));
        }
        let p1 = partials_of(poll, 4, &shares, &mut r);
        // a decryption of another sum (made too early): stale, not judged
        assert_noop!(
            Ballot::decrypt(signed(&trustee_account(4)), poll, [7; 32], p1.clone(), None),
            Error::<Test>::StaleTally
        );
        assert_noop!(
            Ballot::decrypt(
                signed(&trustee_account(4)),
                poll,
                digest(poll),
                p1.clone(),
                Some(vec![3, 0, 1])
            ),
            Error::<Test>::WrongCount
        );
        // a decryption of trustee 4 sent by trustee 3: its proof fails –
        // trustee 3 is left out of the council for good, nothing else kept
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(3)),
            poll,
            digest(poll),
            p1.clone(),
            Some(vec![2, 1, 1])
        ));
        let c = Councils::<Test>::get(0).unwrap();
        assert_eq!(c.out[2], Some(Fault::WrongDecryption { poll }));
        assert_eq!(c.state, CouncilState::Ready);
        assert!(crate::Partials::<Test>::get(poll, 3).is_none());
        assert!(Polls::<Test>::get(poll).unwrap().result.is_none());
        assert_noop!(
            Ballot::decrypt(
                signed(&trustee_account(3)),
                poll,
                digest(poll),
                partials_of(poll, 3, &shares, &mut r),
                None
            ),
            Error::<Test>::LeftOut
        );
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(4)),
            poll,
            digest(poll),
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
            Ballot::decrypt(
                signed(&trustee_account(1)),
                poll,
                digest(poll),
                vec![],
                None
            ),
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
            digest(empty),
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
            Ballot::decrypt(
                signed(&trustee_account(1)),
                poll,
                digest(poll),
                vec![],
                None
            ),
            Error::<Test>::NotCountable
        );
    });
}

// ------------------------------------------------------------ the blame step

/// A council's trustees as the tests play them: box secrets, deals, the
/// shares each dealer sealed.
struct Played {
    id: u32,
    ctx: [u8; 32],
    boxes: Vec<Scalar>,
    deals: Vec<capita_ballot::trustee::Deal>,
    dealt: Vec<Vec<Scalar>>,
}

/// Opens a council; the trustees in `join` send box keys, then – when the
/// council reaches the deals – the trustees in `deal` deal. `spoil` may
/// change the deals before they are sent.
fn play(
    r: &mut ChaCha20Rng,
    join: &[u16],
    deal: &[u16],
    spoil: impl FnOnce(&mut Played),
) -> Played {
    let id = crate::NextCouncil::<Test>::get();
    assert_ok!(Ballot::open_council(
        root(),
        (1..=5).map(trustee_account).collect()
    ));
    let ctx = Ballot::council_context(id);
    let made: Vec<_> = (1..=5u16).map(|j| side::box_key(&ctx, j, r)).collect();
    for j in join {
        let (_, key, proof) = made[usize::from(*j - 1)];
        assert_ok!(Ballot::join(signed(&trustee_account(*j)), id, key, proof));
    }
    if join.len() < 5 {
        advance(DAY);
        assert_ok!(Ballot::close_step(signed(&account(99)), id));
    }
    let keys: Vec<Option<Point>> = (1..=5u16)
        .map(|j| join.contains(&j).then_some(made[usize::from(j - 1)].1))
        .collect();
    let (deals, dealt): (Vec<_>, Vec<_>) = (1..=5u16)
        .map(|i| side::deal_keeping(&ctx, i, 3, &keys, r).unwrap())
        .unzip();
    let mut p = Played {
        id,
        ctx,
        boxes: made.iter().map(|m| m.0).collect(),
        deals,
        dealt,
    };
    spoil(&mut p);
    if Councils::<Test>::get(id).unwrap().state == CouncilState::Dealing {
        for i in deal {
            assert_ok!(Ballot::deal(
                signed(&trustee_account(*i)),
                id,
                p.deals[usize::from(*i - 1)].clone()
            ));
        }
    }
    p
}

impl Played {
    /// Trustee `j` opens its boxes from the dealers left in: good shares,
    /// complaints.
    fn check(&self, j: u16) -> (Vec<(u16, Scalar)>, Vec<u16>) {
        let c = Councils::<Test>::get(self.id).unwrap();
        let view: Vec<(u16, &[Point], &capita_ballot::trustee::ShareBox)> = (1..=5u16)
            .filter(|i| c.out[usize::from(*i - 1)].is_none())
            .map(|i| {
                let d = &self.deals[usize::from(i - 1)];
                (i, d.commitments.as_slice(), &d.boxes[usize::from(j - 1)])
            })
            .collect();
        side::check_boxes(&self.ctx, j, &self.boxes[usize::from(j - 1)], &view)
    }

    /// Trustee `j`'s share once the council stands, from its boxes and the
    /// answers on the chain; checked against its public share.
    fn share(&self, j: u16) -> Scalar {
        let c = Councils::<Test>::get(self.id).unwrap();
        let qual: Vec<u16> = (1..=5u16)
            .filter(|i| c.out[usize::from(*i - 1)].is_none())
            .collect();
        let revealed: Vec<(u16, Scalar)> = qual
            .iter()
            .filter_map(|i| {
                Complaints::<Test>::get(self.id, i)
                    .iter()
                    .find(|k| k.by == j)
                    .and_then(|k| k.answer)
                    .map(|s| (*i, s.decode().unwrap()))
            })
            .collect();
        let x = side::final_share(&self.check(j).0, &revealed, &qual).unwrap();
        assert_eq!(
            Point::of(&(x * curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT)),
            ShareKeys::<Test>::get(self.id, j).unwrap()
        );
        x
    }
}

fn out(council: u32) -> Vec<Option<Fault>> {
    Councils::<Test>::get(council).unwrap().out.into_inner()
}

fn state(council: u32) -> CouncilState {
    Councils::<Test>::get(council).unwrap().state
}

/// Polls with a council whose key was made by the trustees left in: three
/// of them count it right.
fn count_with(council: u32, by: &[(u16, Scalar)], r: &mut ChaCha20Rng, k: &Keys) {
    for n in 1..=3 {
        if LeafCount::<Test>::get() < 3 {
            register(n);
        }
    }
    let poll = crate::NextPoll::<Test>::get();
    assert_ok!(Ballot::create_poll(
        root(),
        council,
        b"Which?".to_vec(),
        vec![b"a".to_vec(), b"b".to_vec()],
        1,
        1,
        DAY,
        Vec::new(),
        Vec::new()
    ));
    for (n, choice) in [(1u8, 0usize), (2, 1), (3, 1)] {
        assert_ok!(Ballot::cast(
            RuntimeOrigin::none(),
            poll,
            make(k, poll, n, choice, 1, r)
        ));
    }
    advance(DAY);
    let p = Polls::<Test>::get(poll).unwrap();
    for (k, (j, x)) in by.iter().enumerate() {
        let partials = side::partials(&p.scope.0, *j, x, &Tally::<Test>::get(poll), r).unwrap();
        let counts = (k + 1 == by.len()).then(|| vec![1, 2]);
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(*j)),
            poll,
            digest(poll),
            partials,
            counts
        ));
    }
    assert_eq!(
        Polls::<Test>::get(poll)
            .unwrap()
            .result
            .unwrap()
            .into_inner(),
        vec![1, 2]
    );
}

/// Dealer 2 seals trustee 4 a share off its polynomial. Trustee 4
/// complains; dealer 2 answers with the committed share in public; the
/// complaint is settled and the council stands with all five.
#[test]
fn a_complaint_answered_right_is_settled() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(11);
        let p = play(&mut r, &[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], |p| {
            let off = p.dealt[1][3] + Scalar::ONE;
            let key = Councils::<Test>::get(p.id).unwrap().box_keys[3].unwrap();
            p.deals[1].boxes[3] = side::seal(&p.ctx, 2, 4, &key, &off, &mut rng(12)).unwrap();
        });
        for j in 1..=5u16 {
            let complaints = p.check(j).1;
            assert_eq!(complaints, if j == 4 { vec![2] } else { vec![] });
            assert_ok!(Ballot::check(signed(&trustee_account(j)), p.id, complaints));
        }
        assert_eq!(state(p.id), CouncilState::Answering);
        // only dealer 2 has something to answer, and only trustee 4's
        assert_noop!(
            Ballot::answer(
                signed(&trustee_account(3)),
                p.id,
                vec![(4, Scalar32::of(&Scalar::ONE))]
            ),
            Error::<Test>::NoComplaint
        );
        let answers = side::answers(&p.dealt[1], &[4]).unwrap();
        assert_noop!(
            Ballot::answer(
                signed(&trustee_account(2)),
                p.id,
                side::answers(&p.dealt[1], &[3]).unwrap()
            ),
            Error::<Test>::NoComplaint
        );
        assert_noop!(
            Ballot::answer(
                signed(&trustee_account(2)),
                p.id,
                vec![answers[0], answers[0]]
            ),
            Error::<Test>::NoComplaint
        );
        assert_noop!(
            Ballot::answer(signed(&trustee_account(2)), p.id, vec![]),
            Error::<Test>::NoComplaint
        );
        assert_ok!(Ballot::answer(signed(&trustee_account(2)), p.id, answers));
        assert_eq!(state(p.id), CouncilState::Ready);
        assert_eq!(out(p.id), vec![None; 5]);
        let x: Vec<(u16, Scalar)> = [1u16, 4, 5].iter().map(|j| (*j, p.share(*j))).collect();
        count_with(p.id, &x, &mut r, &k);
    });
}

/// Dealer 2 cheats and answers the complaint with another share: proven,
/// it is left out with its polynomial. The council stands with four; the
/// key is theirs, and three of them count.
#[test]
fn a_wrong_answer_leaves_the_dealer_out() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(13);
        let p = play(&mut r, &[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], |p| {
            p.deals[1].boxes[0].sealed[3] ^= 8;
        });
        for j in 1..=5u16 {
            let complaints = p.check(j).1;
            assert_ok!(Ballot::check(signed(&trustee_account(j)), p.id, complaints));
        }
        assert_eq!(state(p.id), CouncilState::Answering);
        let wrong = vec![(1u16, Scalar32::of(&(p.dealt[1][0] + Scalar::ONE)))];
        assert_ok!(Ballot::answer(signed(&trustee_account(2)), p.id, wrong));
        assert_eq!(
            out(p.id),
            vec![None, Some(Fault::WrongAnswer), None, None, None]
        );
        assert_eq!(state(p.id), CouncilState::Ready);
        assert!(ShareKeys::<Test>::get(p.id, 2).is_none());
        // the dealer left out can do nothing more
        assert_noop!(
            Ballot::answer(
                signed(&trustee_account(2)),
                p.id,
                side::answers(&p.dealt[1], &[1]).unwrap()
            ),
            Error::<Test>::WrongStep
        );
        let x: Vec<(u16, Scalar)> = [1u16, 3, 5].iter().map(|j| (*j, p.share(*j))).collect();
        count_with(p.id, &x, &mut r, &k);
        // and never decrypts
        let poll = crate::NextPoll::<Test>::get();
        assert_ok!(Ballot::create_poll(
            root(),
            p.id,
            b"Again?".to_vec(),
            vec![b"a".to_vec(), b"b".to_vec()],
            1,
            1,
            DAY,
            Vec::new(),
            Vec::new()
        ));
        advance(DAY);
        assert_noop!(
            Ballot::decrypt(
                signed(&trustee_account(2)),
                poll,
                digest(poll),
                vec![],
                None
            ),
            Error::<Test>::LeftOut
        );
    });
}

/// Nobody answers a complaint in time: after the step closes the dealer is
/// out (`NoAnswer`). A false complaint against an honest dealer is answered
/// right and costs it nothing.
#[test]
fn no_answer_in_time_and_a_false_complaint() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(14);
        let p = play(&mut r, &[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], |p| {
            p.deals[4].boxes[2].ephemeral =
                Point::of(&curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT);
        });
        // trustee 3 rightly complains about dealer 5; trustee 1 falsely
        // about dealer 4; trustees 2 and 4 check nothing (silence is no
        // complaint)
        assert_eq!(p.check(3).1, vec![5]);
        assert_ok!(Ballot::check(signed(&trustee_account(3)), p.id, vec![5]));
        assert_ok!(Ballot::check(signed(&trustee_account(1)), p.id, vec![4]));
        assert_noop!(
            Ballot::check(signed(&trustee_account(1)), p.id, vec![]),
            Error::<Test>::AlreadyDone
        );
        for bad in [vec![5u16], vec![0], vec![6], vec![1, 1]] {
            assert_noop!(
                Ballot::check(signed(&trustee_account(5)), p.id, bad),
                Error::<Test>::BadComplaint
            );
        }
        assert_ok!(Ballot::check(signed(&trustee_account(5)), p.id, vec![]));
        assert_eq!(state(p.id), CouncilState::Checking);
        assert_noop!(
            Ballot::close_step(signed(&account(99)), p.id),
            Error::<Test>::StepNotOver
        );
        advance(DAY);
        assert_ok!(Ballot::close_step(signed(&account(99)), p.id));
        assert_eq!(state(p.id), CouncilState::Answering);
        // dealer 4 answers the false complaint: settled, nobody blamed
        let answer = side::answers(&p.dealt[3], &[1]).unwrap();
        assert_eq!(answer[0].1, Scalar32::of(&p.check(1).0[3].1));
        assert_ok!(Ballot::answer(signed(&trustee_account(4)), p.id, answer));
        assert_eq!(state(p.id), CouncilState::Answering);
        // dealer 5 stays silent
        advance(DAY);
        assert_ok!(Ballot::close_step(root(), p.id));
        assert_eq!(
            out(p.id),
            vec![None, None, None, None, Some(Fault::NoAnswer)]
        );
        assert_eq!(state(p.id), CouncilState::Ready);
        let x: Vec<(u16, Scalar)> = [2u16, 3, 4].iter().map(|j| (*j, p.share(*j))).collect();
        count_with(p.id, &x, &mut r, &k);
    });
}

/// Two trustees never join: the others go on, dealing the empty box to
/// them, and the council stands with three. With only two joined it fails.
#[test]
fn absent_trustees_are_left_out() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(15);
        let p = play(&mut r, &[1, 3, 5], &[1, 3, 5], |_| {});
        assert_eq!(
            out(p.id),
            vec![
                None,
                Some(Fault::NoBoxKey),
                None,
                Some(Fault::NoBoxKey),
                None
            ]
        );
        assert_eq!(state(p.id), CouncilState::Checking);
        assert_noop!(
            Ballot::deal(signed(&trustee_account(2)), p.id, p.deals[1].clone()),
            Error::<Test>::WrongStep
        );
        // a complaint against a trustee left out is no complaint
        assert_noop!(
            Ballot::check(signed(&trustee_account(1)), p.id, vec![2]),
            Error::<Test>::BadComplaint
        );
        assert_noop!(
            Ballot::check(signed(&trustee_account(2)), p.id, vec![]),
            Error::<Test>::LeftOut
        );
        for j in [1u16, 3, 5] {
            assert!(p.check(j).1.is_empty());
            assert_ok!(Ballot::check(signed(&trustee_account(j)), p.id, vec![]));
        }
        assert_eq!(state(p.id), CouncilState::Ready);
        let x: Vec<(u16, Scalar)> = [1u16, 3, 5].iter().map(|j| (*j, p.share(*j))).collect();
        count_with(p.id, &x, &mut r, &k);

        // too few: two join
        let q = play(&mut r, &[2, 4], &[], |_| {});
        assert_eq!(state(q.id), CouncilState::Failed);
        assert_noop!(Ballot::close_step(root(), q.id), Error::<Test>::WrongStep);
    });
}

/// A trustee who never deals is left out (`NoDeal`); the others' shares
/// sum without its polynomial.
#[test]
fn a_dealer_who_never_deals_is_left_out() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(16);
        let p = play(&mut r, &[1, 2, 3, 4, 5], &[1, 2, 4, 5], |_| {});
        assert_eq!(state(p.id), CouncilState::Dealing);
        advance(DAY);
        assert_ok!(Ballot::close_step(signed(&account(99)), p.id));
        assert_eq!(out(p.id), vec![None, None, Some(Fault::NoDeal), None, None]);
        assert_eq!(state(p.id), CouncilState::Checking);
        // nobody checks; the step ends without complaints: the key stands
        advance(DAY);
        assert_ok!(Ballot::close_step(signed(&account(99)), p.id));
        assert_eq!(state(p.id), CouncilState::Ready);
        let x: Vec<(u16, Scalar)> = [2u16, 4, 5].iter().map(|j| (*j, p.share(*j))).collect();
        count_with(p.id, &x, &mut r, &k);
    });
}

/// Three dealers cheat and none answers: two are left in, fewer than the
/// threshold – the council fails, every cheater recorded.
#[test]
fn too_many_cheaters_fail_the_council() {
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        let mut r = rng(17);
        let p = play(&mut r, &[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], |p| {
            for i in [2usize, 3, 4] {
                p.deals[i].boxes[0].sealed[0] ^= 1;
            }
        });
        assert_eq!(p.check(1).1, vec![3, 4, 5]);
        assert_ok!(Ballot::check(
            signed(&trustee_account(1)),
            p.id,
            vec![3, 4, 5]
        ));
        for j in 2..=5u16 {
            assert_ok!(Ballot::check(signed(&trustee_account(j)), p.id, vec![]));
        }
        advance(DAY);
        assert_ok!(Ballot::close_step(signed(&account(99)), p.id));
        assert_eq!(state(p.id), CouncilState::Failed);
        assert_eq!(
            out(p.id),
            vec![
                None,
                None,
                Some(Fault::NoAnswer),
                Some(Fault::NoAnswer),
                Some(Fault::NoAnswer)
            ]
        );
        assert!(System::events().iter().any(|e| matches!(
            e.event,
            RuntimeEvent::Ballot(crate::Event::TrusteeLeftOut {
                trustee: 5,
                fault: Fault::NoAnswer,
                ..
            })
        )));
    });
}

/// Bad decryptions leave trustees out one by one; with fewer than the
/// threshold left in, the council fails and takes no new poll.
#[test]
fn bad_decryptions_until_the_council_fails() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(18);
        let shares = ready_council(&mut r);
        register(1);
        let poll = open_poll(2);
        assert_ok!(Ballot::cast(
            RuntimeOrigin::none(),
            poll,
            make(&k, poll, 1, 0, 1, &mut r)
        ));
        advance(DAY);
        let wrong: Vec<Scalar> = shares.iter().map(|s| s + Scalar::ONE).collect();
        for j in [1u16, 2] {
            assert_ok!(Ballot::decrypt(
                signed(&trustee_account(j)),
                poll,
                digest(poll),
                partials_of(poll, j, &wrong, &mut r),
                None
            ));
            assert_eq!(state(0), CouncilState::Ready);
        }
        // a decryption of the wrong length is refused, not judged
        assert_noop!(
            Ballot::decrypt(
                signed(&trustee_account(3)),
                poll,
                digest(poll),
                partials_of(poll, 3, &wrong, &mut r)[..1].to_vec(),
                None
            ),
            Error::<Test>::Encoding
        );
        assert_ok!(Ballot::decrypt(
            signed(&trustee_account(3)),
            poll,
            digest(poll),
            partials_of(poll, 3, &wrong, &mut r),
            None
        ));
        assert_eq!(state(0), CouncilState::Failed);
        assert_eq!(
            out(0),
            vec![
                Some(Fault::WrongDecryption { poll }),
                Some(Fault::WrongDecryption { poll }),
                Some(Fault::WrongDecryption { poll }),
                None,
                None
            ]
        );
        assert_noop!(
            Ballot::create_poll(
                root(),
                0,
                b"q".to_vec(),
                vec![b"a".to_vec(), b"b".to_vec()],
                1,
                1,
                DAY,
                Vec::new(),
                Vec::new()
            ),
            Error::<Test>::WrongStep
        );
    });
}

// ------------------------------------------------------------ the benchmarks' ballots

/// The file of ballots the benchmark of `cast` takes (`bench-ballots.scale`).
const BENCH_BALLOTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bench-ballots.scale");
const TEST_VK: &[u8] = include_bytes!("../../../crates/capita-ballot/keys/census-20.vk");

/// The ballot before the benchmarks' ballots: the pairs of nothing.
fn nothing(options: u8) -> Vec<capita_ballot::Ciphertext> {
    vec![capita_ballot::elgamal::Pair::zero().wire(); usize::from(options)]
}

/// Makes `bench-ballots.scale` again: one voter in a census of one leaf of
/// the test chains' depth 20, a re-vote (round 2) with 2 … 8 options
/// choosing all of them (the widest range proof). Run after a change of
/// the ballot or its proofs:
/// `cargo test -p pallet-capita-ballot write_bench_ballots -- --ignored`.
#[test]
#[ignore]
fn write_bench_ballots() {
    use capita_ballot::ballot::PollContext;
    use codec::Encode;
    let pk = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../app/features/voting/keys/census-20.pk"
    ))
    .unwrap();
    let proving = proving_key(&pk).unwrap();
    let p = poseidon();
    let voter_secret = secret(77);
    let (path, census_root) = path_and_root(&p, 20, &[commitment(&p, &voter_secret)], 0).unwrap();
    let mut r = rng(77);
    let key = Point::of(
        &(Scalar::from(123_456_789u64) * curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT),
    );
    let scope = capita_ballot::census::scope(&[0xbe; 32], 0);
    let root = Field32::of(&census_root);
    let ballots: Vec<BallotData> = (2u8..=8)
        .map(|options| {
            let ctx = PollContext {
                scope,
                key,
                root,
                options,
                min: 1,
                max: options,
            };
            let voter = Voter {
                secret: voter_secret,
                path: path.clone(),
                depth: 20,
                proving_key: &proving,
            };
            let all = vec![true; usize::from(options)];
            ballot(
                &ctx,
                &voter,
                Vote::Choose(&all),
                2,
                Some(&nothing(options)),
                &mut r,
            )
            .unwrap()
        })
        .collect();
    std::fs::write(BENCH_BALLOTS, (scope, key, root, ballots).encode()).unwrap();
}

/// The benchmarks' ballots still pass the chain's checks with the test
/// key: a change of the ballot's proofs must make them again
/// ([`write_bench_ballots`]).
#[test]
fn bench_ballots_hold() {
    use capita_ballot::ballot::PollContext;
    use codec::Decode;
    let bytes = std::fs::read(BENCH_BALLOTS).unwrap();
    let (scope, key, root, ballots) =
        <(Field32, Point, Field32, Vec<BallotData>)>::decode(&mut bytes.as_slice()).unwrap();
    assert_eq!(ballots.len(), 7);
    for (b, options) in ballots.iter().zip(2u8..) {
        let ctx = PollContext {
            scope,
            key,
            root,
            options,
            min: 1,
            max: options,
        };
        assert_eq!(b.round, 2);
        b.verify::<capita_ballot::Groth16Poseidon>(&ctx, Some(&nothing(options)), TEST_VK)
            .unwrap();
    }
}

#[test]
fn a_poll_keeps_its_proposal_and_research_basis_for_good() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(7);
        register(1);
        ready_council(&mut r);
        let two = || vec![b"Yes".to_vec(), b"No".to_vec()];
        // a plain question keeps no texts
        let plain = open_poll(2);
        assert!(crate::PollTexts::<Test>::get(plain).is_none());
        // a proposal with its research basis, fixed at the opening
        assert_ok!(Ballot::create_poll(
            root(),
            0,
            b"Sundays?".to_vec(),
            two(),
            1,
            1,
            DAY,
            b"Open the market on Sundays.".to_vec(),
            b"https://example.org/research".to_vec(),
        ));
        let text = crate::PollTexts::<Test>::get(plain + 1).unwrap();
        assert_eq!(
            text.proposal.to_vec(),
            b"Open the market on Sundays.".to_vec()
        );
        assert_eq!(
            text.basis.to_vec(),
            b"https://example.org/research".to_vec()
        );
        // each text holds at most voting.max_text bytes
        assert_noop!(
            Ballot::create_poll(
                root(),
                0,
                b"q".to_vec(),
                two(),
                1,
                1,
                DAY,
                vec![b'p'; 201],
                Vec::new()
            ),
            Error::<Test>::Text
        );
        assert_noop!(
            Ballot::create_poll(
                root(),
                0,
                b"q".to_vec(),
                two(),
                1,
                1,
                DAY,
                Vec::new(),
                vec![b'b'; 201]
            ),
            Error::<Test>::Text
        );
    });
}

/// The safe PIN (ADR 0054): a ballot cast under force leaves the voter's
/// vote as it was – before the voter's own, after it, and when the block
/// author re-encrypted in between – and looks like any other.
#[test]
fn a_ballot_under_force_changes_nothing_and_shows_nothing() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(54);
        for voter in 1..=2 {
            register(voter);
        }
        let shares = ready_council(&mut r);
        let poll = open_poll(2);
        let cast = |b: BallotData| Ballot::cast(RuntimeOrigin::none(), poll, b);
        let reencrypted = |seed: u8| {
            let plan = Ballot::plan_reencryption(&[seed; 32]);
            assert!(!plan.is_empty());
            assert_ok!(Ballot::reencrypt(RuntimeOrigin::none(), plan));
        };
        // voter 1 is forced first and votes freely later
        let forced = make_vote(&k, poll, 1, None, 1, &mut r);
        assert_ok!(cast(forced.clone()));
        next_block();
        reencrypted(1);
        next_block();
        let free = make(&k, poll, 1, 0, 2, &mut r);
        let shape = |b: &BallotData| (b.choices.len(), codec::Encode::encoded_size(b));
        assert_ok!(cast(free.clone()));
        next_block();
        reencrypted(2);
        next_block();
        // a ballot made after another one than the last is refused
        let nullifier = free.nullifier;
        let last = crate::LastCast::<Test>::get(poll, nullifier).unwrap();
        crate::LastCast::<Test>::insert(
            poll,
            nullifier,
            sp_runtime::BoundedVec::truncate_from(forced.choices),
        );
        let stale = make_vote(&k, poll, 1, None, 3, &mut r);
        crate::LastCast::<Test>::insert(poll, nullifier, last);
        assert_noop!(cast(stale), Error::<Test>::BallotProof);
        // … and is forced again
        let again = make_vote(&k, poll, 1, None, 3, &mut r);
        assert_eq!(shape(&again), shape(&free));
        assert_ok!(cast(again));
        // voter 2 is only ever forced: the ballot is there, no option gets it
        next_block();
        assert_ok!(cast(make_vote(&k, poll, 2, None, 1, &mut r)));
        assert_eq!(Polls::<Test>::get(poll).unwrap().voters, 2);

        advance(DAY);
        let sum = digest(poll);
        for j in [1u16, 2, 3] {
            let partials = partials_of(poll, j, &shares, &mut r);
            let counts = (j == 3).then(|| vec![1, 0]);
            assert_ok!(Ballot::decrypt(
                signed(&trustee_account(j)),
                poll,
                sum,
                partials,
                counts
            ));
        }
        let result = Polls::<Test>::get(poll).unwrap().result.unwrap();
        assert_eq!(result.into_inner(), vec![1, 0]);
    });
}

/// A ballot from before `LastCast` was kept: the voter can change it even
/// when the block author re-encrypts it while the new one is on its way.
#[test]
fn a_ballot_from_before_the_upgrade_can_still_be_changed() {
    let k = keys();
    new_test_ext(k.verifying.clone()).execute_with(|| {
        let mut r = rng(55);
        register(1);
        ready_council(&mut r);
        let poll = open_poll(2);
        let first = make(&k, poll, 1, 0, 1, &mut r);
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, first.clone()));
        // what the phone reads and works with
        let second = make(&k, poll, 1, 1, 2, &mut r);
        crate::LastCast::<Test>::remove(poll, first.nullifier);
        next_block();
        let plan = Ballot::plan_reencryption(&[3; 32]);
        assert_ok!(Ballot::reencrypt(RuntimeOrigin::none(), plan));
        assert_ok!(Ballot::cast(RuntimeOrigin::none(), poll, second));
    });
}

/// A verification ends without a word: the census looks by itself. Renewed
/// in time – before the look or while the leaf waits – the place stays.
#[test]
fn a_verification_that_ends_takes_the_place_along() {
    use crate::mock::{NOW, UNTIL};
    use crate::{LeafOf, Leaving, LookAgain};
    use frame_support::traits::Hooks as _;
    let k = keys();
    new_test_ext(k.verifying).execute_with(|| {
        let now = Ballot::now();
        let of = |n| {
            <<Test as crate::Config>::Persons as crate::Persons<_>>::person(&person(n))
                .expect("a verified person")
        };
        for n in 1..=3 {
            UNTIL.with(|u| u.borrow_mut().insert(person(n), now + 100));
            register(n);
        }
        register(4); // without an end
        UNTIL.with(|u| u.borrow_mut().insert(person(2), now + 500)); // renewed
        let turn = |block| {
            Ballot::on_initialize(block);
            LeafOf::<Test>::iter().count()
        };
        assert_eq!(turn(2), 4);
        NOW.with(|n| *n.borrow_mut() = now + 100);
        for block in 3..=6 {
            turn(block);
        }
        assert!(LeafOf::<Test>::contains_key(of(2)));
        assert!(LeafOf::<Test>::contains_key(of(4)));
        assert_eq!(LeafOf::<Test>::iter().count(), 2);
        // Waiting to be emptied and verified again meanwhile: stays – unless
        // the account moved, for then the secret is on the old phone.
        Ballot::leaves(of(2), false);
        assert_eq!(turn(7), 2);
        Ballot::leaves(of(2), true);
        Ballot::leaves(of(2), false);
        assert_eq!(turn(8), 1);
        // Known by another name: one place, not two.
        Ballot::renamed(of(4), of(3));
        assert_eq!(LeafOf::<Test>::iter_keys().collect::<Vec<_>>(), [of(3)]);
        assert_eq!(Leaving::<Test>::iter().count(), 0);
        assert!(LookAgain::<Test>::iter().count() <= 3);
    });
}
