// Capita Money – capita-trustee
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee tool against what the runtime writes (`vectors.json`, from
//! `a_secret_poll_on_the_test_chain`) and through a whole council on a
//! chain kept in memory.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_ballot::elgamal::Pair;
use capita_ballot::proofs::SchnorrProof;
use capita_ballot::trustee::{self, Deal, Partial};
use capita_ballot::wire::{Ciphertext, Field32, Point};
use capita_trustee::{
    at, calls, check, count, deal, hex, index_of, join, unhex, Chain, Council, Fail, Poll,
    StoredDeal, PALLET,
};
use codec::{Decode, Encode};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde_json::Value;

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../app/features/voting/vectors.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn bytes(v: &Value) -> Vec<u8> {
    unhex(v.as_str().unwrap()).unwrap()
}

fn decode<T: Decode>(v: &Value) -> T {
    let raw = bytes(v);
    let mut input = raw.as_slice();
    let out = T::decode(&mut input).unwrap();
    assert!(input.is_empty(), "bytes left over");
    out
}

/// The call's pallet and index, and its arguments.
fn args<T: Decode>(call: &[u8], index: u8) -> T {
    assert_eq!(call[..2], [PALLET, index]);
    let mut input = &call[2..];
    let out = T::decode(&mut input).unwrap();
    assert!(input.is_empty(), "bytes left over");
    out
}

#[test]
fn the_addresses_are_the_runtimes() {
    let v = vectors();
    let t = &v["trustee"];
    assert_eq!(hex(&at::council(0)), t["council"]["at"].as_str().unwrap());
    assert_eq!(hex(&at::deal(0, 1)), t["deal1"]["at"].as_str().unwrap());
    assert_eq!(hex(&at::tally(0)), t["tally"]["at"].as_str().unwrap());
    assert_eq!(
        hex(&at::partials(0, 1)),
        t["partials1"]["at"].as_str().unwrap()
    );
    assert_eq!(hex(&at::poll(0)), v["poll"]["at"].as_str().unwrap());
    let nullifier: Field32 = serde_json::from_value(v["ballot"]["nullifier"].clone()).unwrap();
    assert_eq!(
        hex(&at::ballot(0, &nullifier)),
        v["storedBallot"]["at"].as_str().unwrap()
    );
}

#[test]
fn the_stored_values_read_as_the_runtime_wrote_them() {
    let v = vectors();
    let t = &v["trustee"];
    let council: Council = decode(&t["council"]["value"]);
    let trustees: Vec<String> = t["trustees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        council.trustees.iter().map(|a| hex(a)).collect::<Vec<_>>(),
        trustees
    );
    assert_eq!(council.state, 3, "ready");
    assert!(council.box_keys.iter().all(Option::is_some));
    assert!(council.checked.iter().all(|c| *c));
    let key = council.key.unwrap();

    let d: StoredDeal = decode(&t["deal1"]["value"]);
    assert_eq!(d.commitments.len(), usize::from(council.threshold));
    assert_eq!(d.boxes.len(), council.trustees.len());

    let poll: Poll = decode(&v["poll"]["value"]);
    assert_eq!(poll.council, 0);
    assert_eq!(
        poll.question,
        v["poll"]["question"].as_str().unwrap().as_bytes()
    );
    assert_eq!(poll.key, key);
    assert_eq!(poll.result, Some(vec![1, 0]));

    let tally: Vec<Ciphertext> = decode(&t["tally"]["value"]);
    assert_eq!(tally.len(), poll.options.len());
    let partials: Vec<Partial> = decode(&t["partials1"]["value"]);
    assert_eq!(partials.len(), tally.len());
}

#[test]
fn the_calls_are_the_runtimes() {
    let v = vectors();
    let t = &v["trustee"];
    let key: Point = serde_json::from_value(t["join"]["boxKey"].clone()).unwrap();
    let proof: SchnorrProof = serde_json::from_value(t["join"]["proof"].clone()).unwrap();
    let mut join_call = vec![PALLET, calls::JOIN];
    (0u32, key, proof).encode_to(&mut join_call);
    assert_eq!(hex(&join_call), t["join"]["call"].as_str().unwrap());

    let partials: Vec<Partial> = serde_json::from_value(t["decrypt"]["partials"].clone()).unwrap();
    let counts: Vec<u64> = serde_json::from_value(t["decrypt"]["counts"].clone()).unwrap();
    let mut decrypt_call = vec![PALLET, calls::DECRYPT];
    (0u32, partials, Some(counts)).encode_to(&mut decrypt_call);
    assert_eq!(hex(&decrypt_call), t["decrypt"]["call"].as_str().unwrap());
}

/// A chain in memory.
struct Memory {
    store: RefCell<BTreeMap<Vec<u8>, Vec<u8>>>,
}

impl Memory {
    fn put(&self, key: Vec<u8>, value: &impl Encode) {
        self.store.borrow_mut().insert(key, value.encode());
    }

    fn council(&self, c: u32) -> Council {
        Council::decode(&mut self.store.borrow()[&at::council(c)].as_slice()).unwrap()
    }
}

impl Chain for Memory {
    fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Fail> {
        Ok(self.store.borrow().get(key).cloned())
    }

    fn genesis(&self) -> Result<[u8; 32], Fail> {
        Ok([42; 32])
    }
}

#[test]
fn a_council_from_joining_to_counting() {
    const C: u32 = 7;
    let mut rng = StdRng::seed_from_u64(35);
    let chain = Memory {
        store: RefCell::default(),
    };
    let ctx = trustee::council_context(&[42; 32], C);
    let accounts: Vec<[u8; 32]> = (1..=5u8).map(|i| [i; 32]).collect();
    chain.put(
        at::council(C),
        &Council {
            trustees: accounts.clone(),
            threshold: 3,
            box_keys: vec![None; 5],
            dealt: vec![false; 5],
            checked: vec![false; 5],
            state: 0,
            key: None,
        },
    );
    assert_eq!(index_of(&chain, C, &[3; 32]).unwrap(), 3);
    assert!(index_of(&chain, C, &[9; 32]).is_err());

    // 1. box keys: the chain checks each proof
    let mut secrets = Vec::new();
    let mut council = chain.council(C);
    for j in 1..=5u16 {
        let (s, call) = join(&chain, C, j, &mut rng).unwrap();
        let (c, key, proof): (u32, Point, SchnorrProof) = args(&call, calls::JOIN);
        assert_eq!(c, C);
        trustee::verify_box_key(&ctx, j, &key, &proof).unwrap();
        assert_eq!(s.box_secret.decode().unwrap() * G, key.decode().unwrap());
        council.box_keys[usize::from(j) - 1] = Some(key);
        secrets.push(s);
    }
    chain.put(at::council(C), &council);
    assert!(
        deal(&chain, &secrets[0], &mut rng).is_err(),
        "not yet the step of dealing"
    );

    // 2. deals: the chain checks their shape and proof, keeps them
    council.state = 1;
    chain.put(at::council(C), &council);
    for s in &secrets {
        let (c, d): (u32, Deal) = args(&deal(&chain, s, &mut rng).unwrap(), calls::DEAL);
        assert_eq!(c, C);
        trustee::verify_deal(&ctx, s.index, 3, 5, &d).unwrap();
        chain.put(
            at::deal(C, s.index),
            &StoredDeal {
                commitments: d.commitments,
                boxes: d.boxes,
            },
        );
    }
    assert!(
        check(&chain, &secrets[0]).is_err(),
        "not yet the step of checking"
    );

    // 3. checks: each share matches the public share the chain computes
    council.state = 2;
    chain.put(at::council(C), &council);
    let deals: Vec<Vec<Point>> = (1..=5u16)
        .map(|i| {
            StoredDeal::decode(&mut chain.store.borrow()[&at::deal(C, i)].as_slice())
                .unwrap()
                .commitments
        })
        .collect();
    let views: Vec<&[Point]> = deals.iter().map(Vec::as_slice).collect();
    for s in &mut secrets {
        let (checked, call) = check(&chain, s).unwrap();
        assert_eq!(args::<(u32, bool)>(&call, calls::CHECK), (C, true));
        let share = checked.share.unwrap().decode().unwrap();
        assert_eq!(
            Point::of(&(share * G)),
            trustee::share_key(&views, s.index).unwrap()
        );
        *s = checked;
    }

    // a dealer who sealed trustee 4's box for trustee 5: the complaint
    let mut bad =
        StoredDeal::decode(&mut chain.store.borrow()[&at::deal(C, 2)].as_slice()).unwrap();
    let good = bad.clone();
    bad.boxes.swap(3, 4);
    chain.put(at::deal(C, 2), &bad);
    let (complained, call) = check(&chain, &secrets[3]).unwrap();
    assert_eq!(args::<(u32, bool)>(&call, calls::CHECK), (C, false));
    assert_eq!(complained.share, None);
    chain.put(at::deal(C, 2), &good);

    // 4. a closed poll with three ballots: 2 × Yes, 1 × No
    let key = trustee::election_key(&views).unwrap();
    council.state = 3;
    council.key = Some(key);
    chain.put(at::council(C), &council);
    let k = key.decode().unwrap();
    let tally: Vec<Ciphertext> = [2u64, 1, 0]
        .iter()
        .map(|m| Pair::encrypt(&k, *m, &Scalar::random(&mut rng)).wire())
        .collect();
    let scope = Field32([5; 32]);
    let poll = Poll {
        council: C,
        question: b"Sundays?".to_vec(),
        options: vec![b"Yes".to_vec(), b"No".to_vec(), b"Later".to_vec()],
        min: 1,
        max: 1,
        opens: 0,
        closes: 60,
        root: Field32([0; 32]),
        census_size: 3,
        census_version: 1,
        scope,
        key,
        voters: 3,
        result: None,
    };
    chain.put(at::poll(1), &poll);
    chain.put(at::tally(1), &tally);
    for (j, expect) in [(1u16, None), (3, None), (5, Some(vec![2, 1, 0]))] {
        let s = &secrets[usize::from(j) - 1];
        let (call, counts) = count(&chain, s, 1, &mut rng).unwrap();
        assert_eq!(counts, expect);
        let (p, partials, claimed): (u32, Vec<Partial>, Option<Vec<u64>>) =
            args(&call, calls::DECRYPT);
        assert_eq!((p, claimed), (1, expect));
        let share = trustee::share_key(&views, j).unwrap();
        trustee::verify_partials(&scope.0, j, &share, &tally, &partials).unwrap();
        chain.put(at::partials(1, j), &partials);
    }
    let by: Vec<(u16, Vec<Partial>)> = [1u16, 3, 5]
        .iter()
        .map(|j| {
            (
                *j,
                Vec::<Partial>::decode(&mut chain.store.borrow()[&at::partials(1, *j)].as_slice())
                    .unwrap(),
            )
        })
        .collect();
    let views: Vec<(u16, &[Partial])> = by.iter().map(|(j, p)| (*j, p.as_slice())).collect();
    trustee::check_counts(&trustee::decrypted(&tally, &views, 3).unwrap(), &[2, 1, 0]).unwrap();

    // a poll nobody voted in: no decryption, zeros
    chain.put(
        at::poll(2),
        &Poll {
            voters: 0,
            ..poll.clone()
        },
    );
    let (call, counts) = count(&chain, &secrets[0], 2, &mut rng).unwrap();
    assert_eq!(counts, Some(vec![0, 0, 0]));
    let (_, partials, _): (u32, Vec<Partial>, Option<Vec<u64>>) = args(&call, calls::DECRYPT);
    assert!(partials.is_empty());

    // another council's poll: refused
    chain.put(
        at::poll(3),
        &Poll {
            council: C + 1,
            ..poll
        },
    );
    assert!(count(&chain, &secrets[0], 3, &mut rng).is_err());
}

#[test]
fn the_secrets_file_round_trips() {
    let mut rng = StdRng::seed_from_u64(1);
    let chain = Memory {
        store: RefCell::default(),
    };
    let (s, _) = join(&chain, 0, 2, &mut rng).unwrap();
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(
        serde_json::from_str::<capita_trustee::Secrets>(&text).unwrap(),
        s
    );
}
