// Capita Money – pallet-capita-ballot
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

//! Benchmarks of every call of the pallet (frame-benchmarking v2), each in
//! its worst case: all trustees of the rules, the most options, the most
//! complaints, a re-vote that replaces a ballot. `scripts/benchmark-pallet.sh`
//! runs them in the runtime and writes `weights.rs`.
//!
//! The trustees' keys, deals and decryptions are made here, with a fixed
//! seed. Ballots are not: a Groth16 proof takes seconds to make inside the
//! runtime. They come from `bench-ballots.scale` (one per number of options,
//! for the verifying key of the test chains), made by the test
//! `tests::write_bench_ballots` and checked by `tests::bench_ballots_hold`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use alloc::vec;
use alloc::vec::Vec;

use capita_ballot::ballot::Ballot;
use capita_ballot::count::CountMethod;
use capita_ballot::elgamal::{reencrypt_from_seed, Pair};
use capita_ballot::trustee::{self, side, Deal, Partial};
use capita_ballot::wire::{Ciphertext, Field32, Point, Scalar32};
use codec::Decode;
use curve25519_dalek::scalar::Scalar;
use frame_benchmarking::v2::*;
use frame_support::traits::{EnsureOrigin, Get, Hooks};
use frame_support::BoundedVec;
use frame_system::pallet_prelude::BlockNumberFor;
use frame_system::RawOrigin;
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;
use sp_runtime::traits::One;

use crate::*;

/// The verifying key of the test chains: the ballots below are made for it.
const TEST_KEY: &[u8] = include_bytes!("../../../crates/capita-ballot/keys/census-20.vk");

/// Ballots of one voter, made for the test key: scope, election key, census
/// root, then one ballot per number of options (2, 3, …), round 2 (a
/// re-vote), choosing 1 to all.
const BALLOTS: &[u8] = include_bytes!("bench-ballots.scale");

/// The ballots of [`BALLOTS`].
pub struct BenchBallots {
    /// Scope of the poll.
    pub scope: Field32,
    /// Election key.
    pub key: Point,
    /// Census root (one leaf).
    pub root: Field32,
    /// Ballot with 2, 3, … options.
    pub ballots: Vec<Ballot>,
}

/// Reads [`BALLOTS`].
pub fn bench_ballots() -> BenchBallots {
    let (scope, key, root, ballots) =
        <(Field32, Point, Field32, Vec<Ballot>)>::decode(&mut &BALLOTS[..])
            .expect("bench-ballots.scale is SCALE of (scope, key, root, ballots)");
    BenchBallots {
        scope,
        key,
        root,
        ballots,
    }
}

fn rng() -> ChaCha20Rng {
    ChaCha20Rng::seed_from_u64(0x00ba_1107)
}

fn n<T: Config>() -> u16 {
    T::Trustees::get() as u16
}

fn trustees<T: Config>() -> Vec<T::AccountId> {
    (0..T::Trustees::get())
        .map(|i| account("trustee", i, 0))
        .collect()
}

fn signed<T: Config>(j: u16) -> RawOrigin<T::AccountId> {
    RawOrigin::Signed(account("trustee", u32::from(j) - 1, 0))
}

fn root_origin<T: Config>() -> T::RuntimeOrigin {
    T::PollOrigin::try_successful_origin().expect("an origin that may open councils")
}

/// A council at its start; its number.
fn opened<T: Config>() -> u32 {
    let id = NextCouncil::<T>::get();
    Pallet::<T>::open_council(root_origin::<T>(), trustees::<T>()).unwrap();
    id
}

/// What the trustees of a council know.
struct Secrets {
    id: u32,
    deals: Vec<Deal>,
    /// `dealt[i][j]`: dealer `i + 1`'s share for trustee `j + 1`.
    dealt: Vec<Vec<Scalar>>,
}

/// A council whose first `joined` trustees sent their box keys.
fn joined<T: Config>(
    r: &mut ChaCha20Rng,
    joined: u16,
) -> (u32, Vec<(Scalar, Point, Scalar32, Scalar32)>) {
    let id = opened::<T>();
    let ctx = Pallet::<T>::council_context(id);
    let keys: Vec<_> = (1..=n::<T>())
        .map(|j| {
            let (y, key, proof) = side::box_key(&ctx, j, r);
            (y, key, proof.c, proof.z)
        })
        .collect();
    for (j, (_, key, c, z)) in (1..=joined).zip(&keys) {
        let proof = capita_ballot::proofs::DleqProof { c: *c, z: *z };
        Pallet::<T>::join(signed::<T>(j).into(), id, *key, proof).unwrap();
    }
    (id, keys)
}

/// A council whose trustees all joined and whose first `dealt` trustees
/// sent their deals; the deals of all are made.
fn dealt<T: Config>(r: &mut ChaCha20Rng, dealt: u16) -> Secrets {
    let (id, keys) = joined::<T>(r, n::<T>());
    let ctx = Pallet::<T>::council_context(id);
    let box_keys: Vec<Option<Point>> = keys.iter().map(|k| Some(k.1)).collect();
    let threshold = T::Threshold::get() as u16;
    let (deals, shares): (Vec<Deal>, Vec<Vec<Scalar>>) = (1..=n::<T>())
        .map(|i| side::deal_keeping(&ctx, i, threshold, &box_keys, r).unwrap())
        .unzip();
    for (i, d) in (1..=dealt).zip(&deals) {
        Pallet::<T>::deal(signed::<T>(i).into(), id, d.clone()).unwrap();
    }
    Secrets {
        id,
        deals,
        dealt: shares,
    }
}

/// Lets the time of a council's step run out.
fn step_over<T: Config>(id: u32) {
    Councils::<T>::mutate(id, |c| {
        if let Some(c) = c {
            c.step_ends = 0;
        }
    });
}

/// A ready council (all trustees left in) and each trustee's share.
fn ready<T: Config>(r: &mut ChaCha20Rng) -> (u32, Vec<Scalar>) {
    let s = dealt::<T>(r, n::<T>());
    for j in 1..=n::<T>() {
        Pallet::<T>::check(signed::<T>(j).into(), s.id, vec![]).unwrap();
    }
    assert_eq!(Councils::<T>::get(s.id).unwrap().state, CouncilState::Ready);
    let shares = (0..usize::from(n::<T>()))
        .map(|j| s.dealt.iter().map(|d| d[j]).sum())
        .collect();
    (s.id, shares)
}

/// A poll of a council with `options` options, the longest text the rules
/// allow, inserted as `create_poll` would leave it.
fn poll<T: Config>(council: u32, key: Point, options: u32, opens: u64, closes: u64) -> u32 {
    let id = NextPoll::<T>::get();
    let text = T::MaxText::get().saturating_sub(options) as usize;
    let p = Poll::<T> {
        council,
        question: BoundedVec::truncate_from(vec![b'?'; text]),
        options: BoundedVec::truncate_from(
            (0..options)
                .map(|o| BoundedVec::truncate_from(vec![b'a' + o as u8]))
                .collect(),
        ),
        min: 1,
        max: options as u8,
        opens,
        closes,
        root: Root::<T>::get(),
        census_size: 1,
        census_version: 0,
        scope: capita_ballot::census::scope(&Pallet::<T>::chain(), id),
        key,
        voters: 0,
        result: None,
        eligible: 1,
    };
    Polls::<T>::insert(id, p);
    NextPoll::<T>::put(id + 1);
    id
}

/// `count` ciphertexts that are points (encryptions of 0 under `key`).
fn zeros(key: &Point, count: u32, r: &mut ChaCha20Rng) -> Vec<Ciphertext> {
    let key = key.decode().unwrap();
    (0..count)
        .map(|_| Pair::encrypt(&key, 0, &Scalar::random(r)).wire())
        .collect()
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A person's second leaf (a new phone): the old leaf emptied, two
    /// paths of the census tree written.
    #[benchmark]
    fn register() {
        let who: T::AccountId = whitelisted_caller();
        T::Persons::make_person(&who);
        let mut first = [0u8; 32];
        first[0] = 1;
        Pallet::<T>::register(RawOrigin::Signed(who.clone()).into(), Field32(first)).unwrap();
        LeafOf::<T>::mutate(T::Persons::person(&who).expect("made"), |place| {
            if let Some(place) = place {
                place.since = 0;
            }
        });
        let mut second = [0u8; 32];
        second[0] = 2;
        #[extrinsic_call]
        register(RawOrigin::Signed(who), Field32(second));
        assert_eq!(Voters::<T>::get(), 1);
        assert_eq!(LeafCount::<T>::get(), 1); // the emptied leaf filled again
    }

    /// The verifying key of the test chains.
    #[benchmark]
    fn set_verifying_key() {
        let origin = root_origin::<T>();
        #[extrinsic_call]
        set_verifying_key(origin as T::RuntimeOrigin, TEST_KEY.to_vec());
        assert_eq!(VerifyingKey::<T>::get().len(), TEST_KEY.len());
    }

    #[benchmark]
    fn open_council() {
        let origin = root_origin::<T>();
        #[extrinsic_call]
        open_council(origin as T::RuntimeOrigin, trustees::<T>());
        assert_eq!(NextCouncil::<T>::get(), 1);
    }

    /// The last trustee joins: dealing begins.
    #[benchmark]
    fn join() {
        let mut r = rng();
        let (id, keys) = joined::<T>(&mut r, n::<T>() - 1);
        let (_, key, c, z) = keys[usize::from(n::<T>()) - 1];
        let proof = capita_ballot::proofs::DleqProof { c, z };
        #[extrinsic_call]
        join(signed::<T>(n::<T>()), id, key, proof);
        assert_eq!(Councils::<T>::get(id).unwrap().state, CouncilState::Dealing);
    }

    /// The last trustee deals: checking begins.
    #[benchmark]
    fn deal() {
        let mut r = rng();
        let s = dealt::<T>(&mut r, n::<T>() - 1);
        let last = s.deals[usize::from(n::<T>()) - 1].clone();
        #[extrinsic_call]
        deal(signed::<T>(n::<T>()), s.id, last);
        assert_eq!(
            Councils::<T>::get(s.id).unwrap().state,
            CouncilState::Checking
        );
    }

    /// The last trustee checks, with `c` complaints; a complaint of
    /// trustee 1 stays open, so the dealers must answer (the end of the key
    /// generation is [`finish`]).
    #[benchmark]
    fn check(c: Linear<0, { T::Trustees::get() - 1 }>) {
        let mut r = rng();
        let s = dealt::<T>(&mut r, n::<T>());
        let last = n::<T>();
        Pallet::<T>::check(signed::<T>(1).into(), s.id, vec![last]).unwrap();
        for j in 2..last {
            Pallet::<T>::check(signed::<T>(j).into(), s.id, vec![]).unwrap();
        }
        let complaints: Vec<u16> = (1..=c as u16).collect();
        #[extrinsic_call]
        check(signed::<T>(last), s.id, complaints);
        assert_eq!(
            Councils::<T>::get(s.id).unwrap().state,
            CouncilState::Answering
        );
    }

    /// Dealer 1 answers `a` complaints, all right; a complaint against
    /// dealer 2 stays open.
    #[benchmark]
    fn answer(a: Linear<1, { T::Trustees::get() - 1 }>) {
        let mut r = rng();
        let s = dealt::<T>(&mut r, n::<T>());
        for j in 1..=n::<T>() {
            let complaints = if j == 1 {
                vec![2]
            } else if j <= a as u16 + 1 {
                vec![1]
            } else {
                vec![]
            };
            Pallet::<T>::check(signed::<T>(j).into(), s.id, complaints).unwrap();
        }
        let complainers: Vec<u16> = (2..=a as u16 + 1).collect();
        let shares = side::answers(&s.dealt[0], &complainers).unwrap();
        #[extrinsic_call]
        answer(signed::<T>(1), s.id, shares);
        assert!(Complaints::<T>::get(s.id, 1)
            .iter()
            .all(|k| k.answer.is_some()));
    }

    /// The answers' time runs out with every dealer accused by every other
    /// trustee and none answered: all are left out.
    #[benchmark]
    fn close_step() {
        let mut r = rng();
        let s = dealt::<T>(&mut r, n::<T>());
        for j in 1..=n::<T>() {
            let all: Vec<u16> = (1..=n::<T>()).filter(|i| *i != j).collect();
            Pallet::<T>::check(signed::<T>(j).into(), s.id, all).unwrap();
        }
        step_over::<T>(s.id);
        let caller: T::AccountId = whitelisted_caller();
        #[extrinsic_call]
        close_step(RawOrigin::Signed(caller), s.id);
        assert_eq!(
            Councils::<T>::get(s.id).unwrap().state,
            CouncilState::Failed
        );
    }

    /// The end of the key generation with every trustee left in: the
    /// election key and every public share.
    #[benchmark]
    fn finish() {
        let mut r = rng();
        let s = dealt::<T>(&mut r, n::<T>());
        #[block]
        {
            let mut c = Councils::<T>::get(s.id).unwrap();
            Pallet::<T>::finish(s.id, &mut c).unwrap();
            Councils::<T>::insert(s.id, c);
        }
        assert_eq!(Councils::<T>::get(s.id).unwrap().state, CouncilState::Ready);
    }

    /// A poll with `o` options and the longest text.
    #[benchmark]
    fn create_poll(o: Linear<2, { T::MaxOptions::get() }>) {
        let mut r = rng();
        let (id, _) = ready::<T>(&mut r);
        VerifyingKey::<T>::put(BoundedVec::truncate_from(TEST_KEY.to_vec()));
        let origin = root_origin::<T>();
        let text = T::MaxText::get().saturating_sub(o) as usize;
        let options: Vec<Vec<u8>> = (0..o).map(|k| vec![b'a' + k as u8]).collect();
        #[extrinsic_call]
        create_poll(
            origin as T::RuntimeOrigin,
            id,
            vec![b'?'; text],
            options,
            1,
            o as u8,
            T::MinDuration::get(),
            vec![b'p'; T::MaxText::get() as usize],
            vec![b'b'; T::MaxText::get() as usize],
        );
        assert_eq!(NextPoll::<T>::get(), 1);
    }

    /// A re-vote with `o` options: every proof checked (Groth16, one
    /// disjunctive proof per option, the range of the sum), the old ballot
    /// taken out of the sum and the new one added.
    #[benchmark]
    fn cast(o: Linear<2, { T::MaxOptions::get() }>) {
        let b = bench_ballots();
        let ballot = b.ballots[o as usize - 2].clone();
        VerifyingKey::<T>::put(BoundedVec::truncate_from(TEST_KEY.to_vec()));
        let now = Pallet::<T>::now();
        let id = poll::<T>(0, b.key, o, now, now + 1_000);
        Polls::<T>::mutate(id, |p| {
            let p = p.as_mut().unwrap();
            p.scope = b.scope;
            p.root = b.root;
            p.voters = 1;
        });
        let mut r = rng();
        let old = zeros(&b.key, o, &mut r);
        // The proofs of the benchmark's ballots refer to a first ballot
        // whose ciphertexts are the pairs of nothing.
        LastCast::<T>::insert(
            id,
            ballot.nullifier,
            BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(vec![
                capita_ballot::elgamal::Pair::zero().wire();
                o as usize
            ]),
        );
        Ballots::<T>::insert(
            id,
            ballot.nullifier,
            StoredBallot::<T> {
                choices: BoundedVec::truncate_from(old.clone()),
                round: 1,
            },
        );
        Tally::<T>::insert(
            id,
            BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(old),
        );
        #[extrinsic_call]
        cast(RawOrigin::None, id, ballot);
        assert_eq!(
            Ballots::<T>::get(id, b.ballots[o as usize - 2].nullifier)
                .unwrap()
                .round,
            2
        );
    }

    /// The block author re-encrypts `r` ballots of `o` options.
    #[benchmark]
    fn reencrypt(
        r: Linear<1, { T::ReencryptPerBlock::get().max(1) }>,
        o: Linear<2, { T::MaxOptions::get() }>,
    ) {
        let mut g = rng();
        let key = Point::of(
            &(Scalar::random(&mut g) * curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT),
        );
        let now = Pallet::<T>::now();
        let id = poll::<T>(0, key, o, now, now + 1_000);
        let p = Polls::<T>::get(id).unwrap();
        let mut sum = Vec::new();
        let mut items = Vec::new();
        for k in 0..r {
            let mut n = [0u8; 32];
            n[..4].copy_from_slice(&k.to_le_bytes());
            let nullifier = Field32(n);
            let old = zeros(&key, o, &mut g);
            sum = if sum.is_empty() {
                old.clone()
            } else {
                T::Count::replace(&sum, None, &old).unwrap()
            };
            Ballots::<T>::insert(
                id,
                nullifier,
                StoredBallot::<T> {
                    choices: BoundedVec::truncate_from(old.clone()),
                    round: 1,
                },
            );
            let context = Pallet::<T>::ballot_context(&p.scope, &nullifier);
            let mut choices = Vec::new();
            let mut proofs = Vec::new();
            for (option, c) in old.iter().enumerate() {
                let (new, proof) = reencrypt_from_seed(
                    &key.decode().unwrap(),
                    c,
                    &context,
                    option as u32,
                    &[k as u8; 32],
                )
                .unwrap();
                choices.push(new);
                proofs.push(proof);
            }
            items.push(Reencryption {
                poll: id,
                nullifier,
                choices,
                proofs,
            });
        }
        Tally::<T>::insert(
            id,
            BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(sum),
        );
        #[extrinsic_call]
        reencrypt(RawOrigin::None, items);
        assert!(LastReencryption::<T>::get().is_some());
    }

    /// The last trustee decrypts a poll of `o` options after all others did,
    /// and publishes the counts: its proofs, then all trustees' parts
    /// combined and the counts checked.
    #[benchmark]
    fn decrypt(o: Linear<2, { T::MaxOptions::get() }>) {
        let mut r = rng();
        let (council, shares) = ready::<T>(&mut r);
        let key = Councils::<T>::get(council).unwrap().key.unwrap();
        let now = Pallet::<T>::now();
        let id = poll::<T>(council, key, o, now, now);
        let election = key.decode().unwrap();
        let votes = 10u32;
        let mut sum = vec![Pair::zero(); o as usize];
        for v in 0..votes {
            for (option, s) in sum.iter_mut().enumerate() {
                *s = s.add(&Pair::encrypt(
                    &election,
                    u64::from(option as u32 == v % o),
                    &Scalar::random(&mut r),
                ));
            }
        }
        let tally: Vec<Ciphertext> = sum.iter().map(Pair::wire).collect();
        Tally::<T>::insert(
            id,
            BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(tally.clone()),
        );
        Polls::<T>::mutate(id, |p| p.as_mut().unwrap().voters = votes);
        let scope = Polls::<T>::get(id).unwrap().scope;
        let made: Vec<Vec<Partial>> = (1..=n::<T>())
            .map(|j| {
                side::partials(&scope.0, j, &shares[usize::from(j) - 1], &tally, &mut r).unwrap()
            })
            .collect();
        for j in 1..n::<T>() {
            Partials::<T>::insert(
                id,
                j,
                BoundedVec::<Partial, T::MaxOptions>::truncate_from(
                    made[usize::from(j) - 1].clone(),
                ),
            );
        }
        let by: Vec<(u16, &[Partial])> = (1..=n::<T>())
            .map(|j| (j, made[usize::from(j) - 1].as_slice()))
            .collect();
        let counts = side::find_counts(
            &trustee::decrypted(&tally, &by, T::Threshold::get() as u16).unwrap(),
            u64::from(votes),
        )
        .unwrap();
        let digest = trustee::tally_digest(&tally);
        let last = made[usize::from(n::<T>()) - 1].clone();
        #[extrinsic_call]
        decrypt(signed::<T>(n::<T>()), id, digest, last, Some(counts));
        assert!(Polls::<T>::get(id).unwrap().result.is_some());
    }

    /// The start of a block with `p` open polls, all closed now: the list
    /// is emptied.
    #[benchmark]
    fn on_initialize(p: Linear<0, 64>) {
        let key = Point::of(&curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT);
        let mut open = Vec::new();
        for _ in 0..p {
            open.push(poll::<T>(0, key, 2, 0, 0));
        }
        OpenPolls::<T>::put(BoundedVec::truncate_from(open));
        #[block]
        {
            Pallet::<T>::on_initialize(BlockNumberFor::<T>::one());
        }
        assert!(OpenPolls::<T>::get().is_empty());
    }

    impl_benchmark_test_suite!(
        Pallet,
        crate::mock::new_test_ext(alloc::vec::Vec::new()),
        crate::mock::Test
    );
}
