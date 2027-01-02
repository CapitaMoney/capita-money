// Capita Money – capita-trustee
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee tool against what the runtime writes (`vectors.json`, from
//! `a_secret_poll_on_the_test_chain`) and through a whole council on a
//! chain kept in memory.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_ballot::elgamal::Pair;
use capita_ballot::proofs::SchnorrProof;
use capita_ballot::trustee::{self, Deal, Partial};
use capita_ballot::wire::{Ciphertext, Field32, Point, Scalar32};
use capita_trustee::{
    answer, at, calls, check, close, count, deal, hex, index_of, join, share, state, status, unhex,
    Chain, Complaint, Council, Fail, Fault, Poll, Secrets, StoredDeal, PALLET,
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
    assert_eq!(
        hex(&at::complaints(0, 4)),
        t["complaints4"]["at"].as_str().unwrap()
    );
    assert_eq!(
        hex(&at::share_key(0, 2)),
        t["shareKey2"]["at"].as_str().unwrap()
    );
    assert_eq!(hex(&at::now()), v["now"]["at"].as_str().unwrap());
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
    assert_eq!(council.state, state::READY);
    assert!(council.box_keys.iter().all(Option::is_some));
    assert!(council.checked.iter().all(|c| *c));
    assert!(council.out.iter().all(Option::is_none));
    assert!(council.step_ends > 0);
    let key = council.key.unwrap();

    // trustee 2 complained against dealer 4; dealer 4 answered
    let list: Vec<Complaint> = decode(&t["complaints4"]["value"]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].by, 2);
    let revealed = list[0].answer.unwrap();
    let d4: StoredDeal = decode(&t["deal4"]["value"]);
    trustee::verify_answer(&d4.commitments, 2, &revealed).unwrap();
    let _: Point = decode(&t["shareKey2"]["value"]);
    let now: u64 = decode(&v["now"]["value"]);
    assert!(now > 0);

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

    let complaints: Vec<u16> = serde_json::from_value(t["check"]["complaints"].clone()).unwrap();
    let mut check_call = vec![PALLET, calls::CHECK];
    (0u32, complaints).encode_to(&mut check_call);
    assert_eq!(hex(&check_call), t["check"]["call"].as_str().unwrap());

    let shares: Vec<(u16, Scalar32)> =
        serde_json::from_value(t["answer"]["shares"].clone()).unwrap();
    let mut answer_call = vec![PALLET, calls::ANSWER];
    (0u32, shares).encode_to(&mut answer_call);
    assert_eq!(hex(&answer_call), t["answer"]["call"].as_str().unwrap());

    let mut close_call = vec![PALLET, calls::CLOSE];
    0u32.encode_to(&mut close_call);
    assert_eq!(hex(&close_call), t["close"]["call"].as_str().unwrap());

    let tally: Vec<Ciphertext> = decode(&t["tally"]["value"]);
    let digest = trustee::tally_digest(&tally);
    let partials: Vec<Partial> = serde_json::from_value(t["decrypt"]["partials"].clone()).unwrap();
    let counts: Vec<u64> = serde_json::from_value(t["decrypt"]["counts"].clone()).unwrap();
    let mut decrypt_call = vec![PALLET, calls::DECRYPT];
    (0u32, digest, partials, Some(counts)).encode_to(&mut decrypt_call);
    assert_eq!(hex(&decrypt_call), t["decrypt"]["call"].as_str().unwrap());
}

/// A chain in memory, with just enough of the pallet's steps.
struct Memory {
    store: RefCell<BTreeMap<Vec<u8>, Vec<u8>>>,
}

const C: u32 = 7;

impl Memory {
    fn new() -> Self {
        Memory {
            store: RefCell::default(),
        }
    }

    fn put(&self, key: Vec<u8>, value: &impl Encode) {
        self.store.borrow_mut().insert(key, value.encode());
    }

    fn take<T: Decode>(&self, key: &[u8]) -> T {
        T::decode(&mut self.store.borrow()[key].as_slice()).unwrap()
    }

    fn council(&self) -> Council {
        self.take(&at::council(C))
    }

    fn set(&self, f: impl FnOnce(&mut Council)) {
        let mut c = self.council();
        f(&mut c);
        self.put(at::council(C), &c);
    }

    fn clock(&self, secs: u64) {
        self.put(at::now(), &(secs * 1000));
    }

    fn complaints(&self, dealer: u16) -> Vec<Complaint> {
        self.store
            .borrow()
            .get(&at::complaints(C, dealer))
            .map(|raw| Vec::<Complaint>::decode(&mut raw.as_slice()).unwrap())
            .unwrap_or_default()
    }

    fn deal_of(&self, dealer: u16) -> StoredDeal {
        self.take(&at::deal(C, dealer))
    }

    /// What `finish` does: key and public shares from the dealers left in.
    fn finish(&self) -> Vec<Vec<Point>> {
        let c = self.council();
        let qual = c.left_in();
        let deals: Vec<Vec<Point>> = qual.iter().map(|i| self.deal_of(*i).commitments).collect();
        let views: Vec<&[Point]> = deals.iter().map(Vec::as_slice).collect();
        for j in &qual {
            self.put(
                at::share_key(C, *j),
                &trustee::share_key(&views, *j).unwrap(),
            );
        }
        let key = trustee::election_key(&views).unwrap();
        self.set(|c| {
            c.key = Some(key);
            c.state = state::READY;
        });
        deals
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

/// Five trustees, three needed, joined and dealt; dealer 2 sealed trustee
/// 4's share for trustee 5 and the other way round.
fn dealt(rng: &mut StdRng) -> (Memory, Vec<Secrets>) {
    let chain = Memory::new();
    let ctx = trustee::council_context(&[42; 32], C);
    let accounts: Vec<[u8; 32]> = (1..=5u8).map(|i| [i; 32]).collect();
    chain.clock(1_000);
    chain.put(
        at::council(C),
        &Council {
            trustees: accounts,
            threshold: 3,
            box_keys: vec![None; 5],
            dealt: vec![false; 5],
            checked: vec![false; 5],
            out: vec![None; 5],
            state: state::JOINING,
            step_ends: 2_000,
            key: None,
        },
    );
    assert_eq!(index_of(&chain, C, &[3; 32]).unwrap(), 3);
    assert!(index_of(&chain, C, &[9; 32]).is_err());

    // 1. box keys: the chain checks each proof
    let mut secrets = Vec::new();
    for j in 1..=5u16 {
        let (s, call) = join(&chain, C, j, rng).unwrap();
        let (c, key, proof): (u32, Point, SchnorrProof) = args(&call, calls::JOIN);
        assert_eq!(c, C);
        trustee::verify_box_key(&ctx, j, &key, &proof).unwrap();
        assert_eq!(s.box_secret.decode().unwrap() * G, key.decode().unwrap());
        chain.set(|c| c.box_keys[usize::from(j) - 1] = Some(key));
        secrets.push(s);
    }
    assert!(
        deal(&chain, &secrets[0], rng).is_err(),
        "not yet the step of dealing"
    );

    // 2. deals: the chain checks their shape and proof, keeps them
    chain.set(|c| c.state = state::DEALING);
    for s in &mut secrets {
        let (kept, call) = deal(&chain, s, rng).unwrap();
        // asked again: the same deal, not a new one
        assert_eq!(deal(&chain, &kept, rng).unwrap().1, call);
        let (c, d): (u32, Deal) = args(&call, calls::DEAL);
        assert_eq!(c, C);
        trustee::verify_deal(&ctx, s.index, 3, 5, &d).unwrap();
        assert_eq!(kept.dealt.len(), 5);
        let mut boxes = d.boxes;
        if s.index == 2 {
            boxes.swap(3, 4);
        }
        chain.put(
            at::deal(C, s.index),
            &StoredDeal {
                commitments: d.commitments,
                boxes,
            },
        );
        chain.set(|c| c.dealt[usize::from(s.index) - 1] = true);
        assert!(deal(&chain, &kept, rng).is_err(), "on the chain already");
        *s = kept;
    }
    assert!(
        check(&chain, &secrets[0]).is_err(),
        "not yet the step of checking"
    );
    chain.set(|c| c.state = state::CHECKING);
    (chain, secrets)
}

/// Step 3 on the chain: each check, its complaints kept.
fn checks(chain: &Memory, secrets: &mut [Secrets]) -> BTreeMap<u16, Vec<u16>> {
    let mut all = BTreeMap::new();
    for s in secrets.iter_mut() {
        if chain.council().fault(s.index).is_some() {
            continue;
        }
        let (checked, call, complaints) = check(chain, s).unwrap();
        assert_eq!(
            args::<(u32, Vec<u16>)>(&call, calls::CHECK),
            (C, complaints.clone())
        );
        for dealer in &complaints {
            let mut list = chain.complaints(*dealer);
            list.push(Complaint {
                by: s.index,
                answer: None,
            });
            chain.put(at::complaints(C, *dealer), &list);
        }
        chain.set(|c| c.checked[usize::from(s.index) - 1] = true);
        assert!(check(chain, &checked).is_err(), "on the chain already");
        *s = checked;
        all.insert(s.index, complaints);
    }
    all
}

/// A closed poll of council `C` with the given counts.
fn closed_poll(chain: &Memory, number: u32, counts: &[u64], rng: &mut StdRng) -> Poll {
    let key = chain.council().key.unwrap();
    let k = key.decode().unwrap();
    let tally: Vec<Ciphertext> = counts
        .iter()
        .map(|m| Pair::encrypt(&k, *m, &Scalar::random(rng)).wire())
        .collect();
    let poll = Poll {
        council: C,
        question: b"Sundays?".to_vec(),
        options: vec![b"Yes".to_vec(), b"No".to_vec(), b"Later".to_vec()],
        min: 1,
        max: 1,
        opens: 0,
        closes: 5_000,
        root: Field32([0; 32]),
        census_size: 3,
        census_version: 1,
        scope: Field32([5; 32]),
        key,
        voters: u32::try_from(counts.iter().sum::<u64>()).unwrap(),
        result: None,
        eligible: 3,
    };
    chain.put(at::poll(number), &poll);
    chain.put(at::tally(number), &tally);
    poll
}

/// Trustees `who` decrypt poll `number`; the last finds `expect`.
fn decrypt_by(
    chain: &Memory,
    secrets: &mut [Secrets],
    number: u32,
    who: &[u16],
    expect: &[u64],
    rng: &mut StdRng,
) {
    let poll: Poll = chain.take(&at::poll(number));
    let tally: Vec<Ciphertext> = chain.take(&at::tally(number));
    for (k, j) in who.iter().enumerate() {
        let s = &mut secrets[usize::from(*j) - 1];
        let (with_share, call, counts) = count(chain, s, number, rng).unwrap();
        *s = with_share;
        let last = k + 1 == who.len();
        assert_eq!(counts, last.then(|| expect.to_vec()));
        let (p, digest, partials, claimed): (u32, [u8; 32], Vec<Partial>, Option<Vec<u64>>) =
            args(&call, calls::DECRYPT);
        assert_eq!((p, claimed), (number, counts));
        assert_eq!(digest, trustee::tally_digest(&tally));
        let public: Point = chain.take(&at::share_key(C, *j));
        trustee::verify_partials(&poll.scope.0, *j, &public, &tally, &partials).unwrap();
        chain.put(at::partials(number, *j), &partials);
    }
    let by: Vec<(u16, Vec<Partial>)> = who
        .iter()
        .map(|j| (*j, chain.take::<Vec<Partial>>(&at::partials(number, *j))))
        .collect();
    let views: Vec<(u16, &[Partial])> = by.iter().map(|(j, p)| (*j, p.as_slice())).collect();
    trustee::check_counts(&trustee::decrypted(&tally, &views, 3).unwrap(), expect).unwrap();
}

#[test]
fn a_cheating_dealer_answers_in_public_and_the_council_counts() {
    let mut rng = StdRng::seed_from_u64(35);
    let (chain, mut secrets) = dealt(&mut rng);

    // 3. trustees 4 and 5 find dealer 2's boxes wrong, complain
    let complaints = checks(&chain, &mut secrets);
    assert_eq!(complaints[&4], vec![2]);
    assert_eq!(complaints[&5], vec![2]);
    assert!([1u16, 2, 3].iter().all(|j| complaints[j].is_empty()));
    assert_eq!(
        secrets[3].opened.as_ref().unwrap().len(),
        4,
        "dealer 2's left out"
    );
    assert!(answer(&chain, &secrets[1]).is_err(), "not yet the step");

    // 4. dealer 2 answers both in public; the chain checks each
    chain.set(|c| c.state = state::ANSWERING);
    assert_eq!(answer(&chain, &secrets[0]).unwrap(), None, "none against 1");
    let call = answer(&chain, &secrets[1]).unwrap().unwrap();
    let (c, shares): (u32, Vec<(u16, Scalar32)>) = args(&call, calls::ANSWER);
    assert_eq!(c, C);
    assert_eq!(
        shares.iter().map(|(j, _)| *j).collect::<Vec<_>>(),
        vec![4, 5]
    );
    let d2 = chain.deal_of(2);
    let mut list = chain.complaints(2);
    for (k, (by, s)) in list.iter_mut().zip(&shares) {
        assert_eq!(k.by, *by);
        trustee::verify_answer(&d2.commitments, *by, s).unwrap();
        k.answer = Some(*s);
    }
    chain.put(at::complaints(C, 2), &list);
    assert_eq!(answer(&chain, &secrets[1]).unwrap(), None, "all answered");

    // the key stands with all five; trustee 4 takes dealer 2's share from
    // the answer, and its share matches the chain's public share
    chain.finish();
    let lines = status(&chain, C).unwrap();
    assert!(lines[0].contains("ready"), "{lines:?}");
    assert!(lines[2].contains("complaint by 4: answered"), "{lines:?}");
    for s in &mut secrets {
        let with = share(&chain, s).unwrap();
        assert!(with.share.is_some());
        assert!(
            with.dealt.is_empty() && with.deal.is_none(),
            "dealt shares dropped"
        );
        *s = with;
    }

    // 6. a closed poll with three ballots: 2 × Yes, 1 × No – counted by
    // trustees 1, 4 and 5 (the two who complained among them)
    closed_poll(&chain, 1, &[2, 1, 0], &mut rng);
    chain.clock(4_999);
    assert!(
        count(&chain, &secrets[0], 1, &mut rng).is_err(),
        "still open"
    );
    chain.clock(5_000);
    decrypt_by(&chain, &mut secrets, 1, &[1, 4, 5], &[2, 1, 0], &mut rng);

    // a poll nobody voted in: no decryption, zeros
    let empty = closed_poll(&chain, 2, &[], &mut rng);
    let (_, call, counts) = count(&chain, &secrets[0], 2, &mut rng).unwrap();
    assert_eq!(counts, Some(vec![0, 0, 0]));
    let (_, digest, partials, _): (u32, [u8; 32], Vec<Partial>, Option<Vec<u64>>) =
        args(&call, calls::DECRYPT);
    assert!(partials.is_empty());
    assert_eq!(digest, trustee::tally_digest(&[]));

    // another council's poll, a counted poll: refused
    chain.put(
        at::poll(3),
        &Poll {
            council: C + 1,
            ..empty.clone()
        },
    );
    assert!(count(&chain, &secrets[0], 3, &mut rng).is_err());
    chain.put(
        at::poll(4),
        &Poll {
            result: Some(vec![0, 0, 0]),
            ..empty
        },
    );
    assert!(count(&chain, &secrets[0], 4, &mut rng).is_err());
}

#[test]
fn a_folder_that_does_not_match_the_deal_never_answers() {
    let mut rng = StdRng::seed_from_u64(36);
    let (chain, mut secrets) = dealt(&mut rng);
    checks(&chain, &mut secrets);
    chain.set(|c| c.state = state::ANSWERING);
    // the folder's shares are another deal's (dealt twice, the first sent)
    let mut wrong = secrets[1].clone();
    wrong.dealt.swap(3, 4);
    let e = answer(&chain, &wrong).unwrap_err();
    assert!(e.contains("cheater"), "{e}");
    // and none at all
    wrong.dealt.clear();
    assert!(answer(&chain, &wrong).is_err());
}

#[test]
fn a_dealer_left_out_does_not_count_in_the_share() {
    let mut rng = StdRng::seed_from_u64(37);
    let (chain, mut secrets) = dealt(&mut rng);
    checks(&chain, &mut secrets);
    // dealer 2 answers wrong (or not at all): left out for good
    chain.set(|c| {
        c.state = state::ANSWERING;
        c.out[1] = Some(Fault::WrongAnswer);
    });
    let e = answer(&chain, &secrets[1]).unwrap_err();
    assert!(e.contains("left out"), "{e}");
    let deals = chain.finish();
    assert_eq!(deals.len(), 4);
    assert!(
        share(&chain, &secrets[1]).is_err(),
        "no share for the cheater"
    );
    for j in [1u16, 3, 4, 5] {
        let s = share(&chain, &secrets[usize::from(j) - 1]).unwrap();
        secrets[usize::from(j) - 1] = s;
    }
    let lines = status(&chain, C).unwrap();
    assert!(lines[2].contains("LEFT OUT – answered a complaint with a wrong share"));
    closed_poll(&chain, 1, &[1, 3, 1], &mut rng);
    chain.clock(6_000);
    decrypt_by(&chain, &mut secrets, 1, &[3, 4, 5], &[1, 3, 1], &mut rng);
    assert!(count(&chain, &secrets[1], 1, &mut rng).is_err());
}

#[test]
fn a_false_decryption_later_leaves_the_others_shares_as_they_were() {
    let mut rng = StdRng::seed_from_u64(40);
    let (chain, mut secrets) = dealt(&mut rng);
    checks(&chain, &mut secrets);
    chain.set(|c| c.state = state::ANSWERING);
    let call = answer(&chain, &secrets[1]).unwrap().unwrap();
    let (_, shares): (u32, Vec<(u16, Scalar32)>) = args(&call, calls::ANSWER);
    let mut list = chain.complaints(2);
    for (k, (_, s)) in list.iter_mut().zip(&shares) {
        k.answer = Some(*s);
    }
    chain.put(at::complaints(C, 2), &list);
    chain.finish();
    // trustee 1 sent a false decryption after the key stood: left out, but
    // its deal is still part of the key and of every share
    chain.set(|c| c.out[0] = Some(Fault::WrongDecryption { poll: 0 }));
    assert_eq!(chain.council().qual(), vec![1, 2, 3, 4, 5]);
    assert_eq!(chain.council().left_in(), vec![2, 3, 4, 5]);
    assert!(share(&chain, &secrets[0]).is_err(), "left out");
    for j in [2u16, 3, 4, 5] {
        let s = share(&chain, &secrets[usize::from(j) - 1]).unwrap();
        secrets[usize::from(j) - 1] = s;
    }
    closed_poll(&chain, 1, &[0, 2, 1], &mut rng);
    chain.clock(6_000);
    decrypt_by(&chain, &mut secrets, 1, &[2, 4, 5], &[0, 2, 1], &mut rng);
}

#[test]
fn a_share_off_the_chain_is_never_used() {
    let mut rng = StdRng::seed_from_u64(38);
    let (chain, mut secrets) = dealt(&mut rng);
    checks(&chain, &mut secrets);
    // nobody answered trustee 4's complaint yet the key stands (it cannot
    // on the real chain): trustee 4 has no share from dealer 2
    chain.finish();
    assert!(share(&chain, &secrets[3]).is_err());
    // a share in the folder that is not the chain's public share
    let mut wrong = share(&chain, &secrets[0]).unwrap();
    wrong.share = Some(Scalar32::of(&Scalar::ONE));
    let e = share(&chain, &wrong).unwrap_err();
    assert!(e.contains("public share"), "{e}");
}

#[test]
fn close_waits_for_the_chains_clock() {
    let mut rng = StdRng::seed_from_u64(39);
    let (chain, _) = dealt(&mut rng);
    chain.clock(1_999);
    let e = close(&chain, C).unwrap_err();
    assert!(e.contains("1 s to go"), "{e}");
    chain.clock(2_000);
    assert_eq!(args::<u32>(&close(&chain, C).unwrap(), calls::CLOSE), C);
    chain.finish();
    assert!(close(&chain, C).is_err(), "ready: nothing to close");
}

#[test]
fn the_secrets_file_round_trips() {
    let mut rng = StdRng::seed_from_u64(1);
    let chain = Memory::new();
    let (s, _) = join(&chain, 0, 2, &mut rng).unwrap();
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Secrets>(&text).unwrap(), s);
    assert!(!text.contains("dealt"), "empty parts are not written");
    // a file of the tool before the blame step still reads
    let old = format!(
        r#"{{"council":0,"index":2,"box_secret":{},"share":null}}"#,
        serde_json::to_string(&s.box_secret).unwrap()
    );
    assert_eq!(serde_json::from_str::<Secrets>(&old).unwrap(), s);
}

/// A jury of five (ADR 0196): nothing is opened before the last one has
/// answered; then any three trustees find the counts.
#[test]
fn the_answers_of_a_jury_are_opened_together_and_not_before_all_are_in() {
    use capita_ballot::jury;
    let mut rng = StdRng::seed_from_u64(41);
    let (chain, mut secrets) = dealt(&mut rng);
    checks(&chain, &mut secrets);
    chain.set(|c| c.state = state::ANSWERING);
    let call = answer(&chain, &secrets[1]).unwrap().unwrap();
    let (_, shares): (u32, Vec<(u16, Scalar32)>) = args(&call, calls::ANSWER);
    let mut list = chain.complaints(2);
    for (k, (_, s)) in list.iter_mut().zip(&shares) {
        k.answer = Some(*s);
    }
    chain.put(at::complaints(C, 2), &list);
    chain.finish();
    let key = chain.council().key.unwrap();

    let subject = [vec![0], 7_u64.encode()].concat();
    let scope = jury::scope(&[42; 32], &subject, 300);
    let mut sum = jury::empty(3);
    let mut votes: Vec<([u8; 32], Option<u8>)> = Vec::new();
    for (n, said) in (11_u8..).zip([2_u8, 0, 1, 1, 1]) {
        let case = |votes: &Vec<([u8; 32], Option<u8>)>| {
            let parties = vec![[1_u8; 32], [2; 32]];
            let rest = (6_u32, 400_u32, 500_u32, None::<[u8; 32]>);
            let first = (300_u32, 12_u32, [3_u8; 32], parties, 3_u8, 5_u8, 0_u8);
            (first, votes.clone(), rest)
        };
        // drawn, but silent so far
        let waits = [votes.clone(), vec![([n; 32], None)]].concat();
        chain.put(at::case(&subject), &case(&waits));
        chain.put(at::jury_ballot(&subject), &(C, key, sum.clone()));
        assert!(capita_trustee::jury(&chain, &secrets[0], &subject, &mut rng).is_err());
        votes.push(([n; 32], Some(255)));
        chain.put(at::case(&subject), &case(&votes));
        let juror = [n; 32];
        let context = jury::JuryContext {
            scope,
            key,
            answers: 3,
            juror: &juror,
        };
        let sealed = jury::make::answer(&context, said, &mut rng).unwrap();
        sealed.verify(&context).unwrap();
        sum = jury::add(&sum, &sealed).unwrap();
    }
    chain.put(at::jury_ballot(&subject), &(C, key, sum.clone()));
    let parts: Vec<(u16, Vec<Partial>)> = [1_u16, 4, 5]
        .into_iter()
        .map(|j| {
            let me = &secrets[usize::from(j) - 1];
            let (_, call) = capita_trustee::jury(&chain, me, &subject, &mut rng).unwrap();
            let head = [vec![43, 7], subject.clone()].concat();
            assert_eq!(call[..head.len()], head);
            let parts = Vec::<Partial>::decode(&mut &call[head.len()..]).unwrap();
            let public: Point = chain.take(&at::share_key(C, j));
            trustee::verify_partials(&scope, j, &public, &sum, &parts).unwrap();
            (j, parts)
        })
        .collect();
    let by: Vec<(u16, &[Partial])> = parts.iter().map(|(j, p)| (*j, p.as_slice())).collect();
    assert_eq!(jury::counts(&sum, &by, 3, 5), Ok(vec![1, 3, 1]));

    // another council's jury is none of theirs
    chain.put(at::jury_ballot(&subject), &(C + 1, key, sum));
    assert!(capita_trustee::jury(&chain, &secrets[0], &subject, &mut rng).is_err());
}
