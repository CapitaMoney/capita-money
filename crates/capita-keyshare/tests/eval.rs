// Capita Money – capita-keyshare tests: using the shared key – same person
// keys as one service with the secret, cheating holders left out, the
// holders' gate.
// SPDX-License-Identifier: AGPL-3.0-only

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

mod common;

use std::collections::BTreeMap;

use capita_keyshare::eval::{random32, scalar_of_local_secret};
use capita_keyshare::{Ask, Deal, Gate, KeyRecord, Refused, ThresholdKey};
use capita_person_key::{namesake_tag, person_key, KeyError, KeyService, LocalKey};
use common::{ceremony, parties, session, LocalHolders, Party as P};
use ed25519_dalek::SigningKey;

const CLIENT: [u8; 32] = [42; 32];

fn no_cheat(_: u16, _: &mut Deal) {}

fn client_key() -> [u8; 32] {
    SigningKey::from_bytes(&CLIENT).verifying_key().to_bytes()
}

fn three_of_five(tag: u8) -> (Vec<P>, common::Outcome) {
    let holders = parties(&[1, 2, 3, 4, 5], tag);
    let s = session(3, &holders, None, 3);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &no_cheat, &[], u64::from(tag)).unwrap();
    (holders, out)
}

fn ignore(_: &capita_keyshare::BadAnswer) {}

/// The alpha's one secret, handed to five holders: every person key stays.
fn migrated(secret: &[u8]) -> (KeyRecord, BTreeMap<u16, capita_keyshare::KeyShare>) {
    let k = scalar_of_local_secret(secret).unwrap();
    let alpha = P::new(1, 200);
    let (whole, whole_share) = KeyRecord::whole(&k, &alpha.secret, "http://alpha");
    whole.check().unwrap();
    let holders = parties(&[1, 2, 3, 4, 5], 201);
    let s = session(3, &holders, Some(whole), 4);
    let out = ceremony(
        &s,
        &[(&alpha, Some(&whole_share))],
        &holders,
        &no_cheat,
        &[],
        6,
    )
    .unwrap();
    (out.record, out.shares)
}

#[test]
fn the_alpha_secret_handed_to_holders_gives_the_same_person_keys() {
    let secret = b"a secret of the alpha with 32 bytes or more ...";
    let local = LocalKey::from_secret(secret).unwrap();
    let (record, shares) = migrated(secret);
    let holders = LocalHolders::new(shares, record.clone(), client_key());
    let shared = ThresholdKey::new(record, &CLIENT, holders, ignore).unwrap();
    for data in [
        &b"\x01MUSTERMANN<<ERIKA\x001964-08-12"[..],
        b"x",
        &[0u8; 300],
    ] {
        assert_eq!(
            shared.evaluate(data).unwrap(),
            local.evaluate(data).unwrap()
        );
    }
    let canonical = b"\x01MUSTERMANN<<<<<<<<<<<<<<<ERIKA<<<<<<<19640812";
    for counter in 0..4 {
        assert_eq!(
            person_key(&shared, canonical, counter).unwrap(),
            person_key(&local, canonical, counter).unwrap()
        );
    }
    assert_eq!(
        namesake_tag(&shared, canonical, "BERLIN").unwrap(),
        namesake_tag(&local, canonical, "BERLIN").unwrap()
    );
}

#[test]
fn a_new_key_agrees_with_one_service_holding_its_secret() {
    let (_, out) = three_of_five(30);
    let v: Vec<_> = out.shares.values().collect();
    let k = common::rebuild(&[v[0], v[1], v[2]]);
    let local = voprf::OprfServer::<voprf::Ristretto255>::new_with_key(k.as_bytes()).unwrap();
    let holders = LocalHolders::new(out.shares, out.record.clone(), client_key());
    let shared = ThresholdKey::new(out.record, &CLIENT, holders, ignore).unwrap();
    let input = b"some canonical data";
    let want = local.evaluate(input).unwrap();
    assert_eq!(&shared.evaluate(input).unwrap()[..], &want[..]);
}

#[test]
fn cheating_or_silent_holders_are_left_out_while_three_answer() {
    let (_, out) = three_of_five(31);
    let reference = {
        let holders = LocalHolders::new(
            out.shares
                .iter()
                .map(|(i, s)| {
                    (
                        *i,
                        capita_keyshare::KeyShare::from_hex(*i, &s.to_hex()).unwrap(),
                    )
                })
                .collect(),
            out.record.clone(),
            client_key(),
        );
        ThresholdKey::new(out.record.clone(), &CLIENT, holders, ignore)
            .unwrap()
            .evaluate(b"input")
            .unwrap()
    };
    static BAD: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    fn note(b: &capita_keyshare::BadAnswer) {
        BAD.lock().unwrap().push(b.holder);
    }
    let mut holders = LocalHolders::new(out.shares, out.record.clone(), client_key());
    holders.bad = vec![2];
    holders.silent = vec![4];
    let shared = ThresholdKey::new(out.record.clone(), &CLIENT, holders, note).unwrap();
    assert_eq!(shared.evaluate(b"input").unwrap(), reference);
    assert_eq!(*BAD.lock().unwrap(), vec![2]);
}

#[test]
fn fewer_than_three_good_answers_give_no_key() {
    let (_, out) = three_of_five(32);
    let mut holders = LocalHolders::new(out.shares, out.record.clone(), client_key());
    holders.bad = vec![1, 5];
    holders.silent = vec![3];
    let shared = ThresholdKey::new(out.record, &CLIENT, holders, ignore).unwrap();
    assert_eq!(shared.evaluate(b"input"), Err(KeyError::Service));
}

#[test]
fn holders_answer_only_clients_on_their_list() {
    let (_, out) = three_of_five(33);
    let holders = LocalHolders::new(out.shares, out.record.clone(), [7; 32]);
    let shared = ThresholdKey::new(out.record, &CLIENT, holders, ignore).unwrap();
    assert_eq!(shared.evaluate(b"input"), Err(KeyError::Service));
}

#[test]
fn the_gate_refuses_strangers_forgeries_old_asks_replays_and_too_many() {
    let (_, out) = three_of_five(34);
    let id = out.record.key_id();
    let client = SigningKey::from_bytes(&CLIENT);
    let mut clients = BTreeMap::new();
    clients.insert(client_key(), "issuer".to_owned());
    let mut gate = Gate::new(clients, 5, 300);
    let b = capita_keyshare::group::bytes(&capita_keyshare::group::base(
        &curve25519_dalek::scalar::Scalar::from(9u64),
    ));
    let mut r = common::rng(3);
    let now = 1_800_000_000;
    let ask = Ask::new(&client, id, now, vec![b; 2], &mut r);
    gate.admit(&ask, &id, now + 10).unwrap();
    assert_eq!(gate.admit(&ask, &id, now + 10), Err(Refused::Replayed));
    let stranger = Ask::new(&SigningKey::from_bytes(&[1; 32]), id, now, vec![b], &mut r);
    assert_eq!(gate.admit(&stranger, &id, now), Err(Refused::UnknownClient));
    let mut forged = Ask::new(&client, id, now, vec![b], &mut r);
    forged.blinded.push(b);
    assert_eq!(gate.admit(&forged, &id, now), Err(Refused::Signature));
    let old = Ask::new(&client, id, now - 301, vec![b], &mut r);
    assert_eq!(gate.admit(&old, &id, now), Err(Refused::Stale));
    let other = Ask::new(&client, [9; 16], now, vec![b], &mut r);
    assert_eq!(gate.admit(&other, &id, now), Err(Refused::WrongKey));
    let empty = Ask::new(&client, id, now, vec![], &mut r);
    assert_eq!(gate.admit(&empty, &id, now), Err(Refused::Malformed));
    let three = Ask::new(&client, id, now, vec![b; 3], &mut r);
    gate.admit(&three, &id, now).unwrap();
    // 2 + 3 = 5 used; one more is over the day's number
    let one = Ask::new(&client, id, now, vec![b], &mut r);
    assert_eq!(gate.admit(&one, &id, now), Err(Refused::OverQuota));
    // the next day counts afresh
    let tomorrow = now + 86_400;
    let one = Ask::new(&client, id, tomorrow, vec![b], &mut r);
    gate.admit(&one, &id, tomorrow).unwrap();
}

#[test]
fn an_answer_proves_its_share_and_nothing_else() {
    let (_, out) = three_of_five(35);
    let client = SigningKey::from_bytes(&CLIENT);
    let b = capita_keyshare::group::bytes(&capita_keyshare::group::base(
        &curve25519_dalek::scalar::Scalar::from(11u64),
    ));
    let ask = Ask::new(
        &client,
        out.record.key_id(),
        1,
        vec![b],
        &mut common::rng(1),
    );
    let share1 = out.shares.get(&1).unwrap();
    let a = capita_keyshare::answer(share1, &out.record, &ask, &mut common::rng(2)).unwrap();
    // claimed by holder 2: its public share does not fit the proof
    let mut stolen = a.clone();
    stolen.holder = 2;
    let res = capita_keyshare::combine(&out.record, &[b], &[stolen]).unwrap_err();
    assert_eq!(res.bad[0].why, "proof does not fit its public share");
    // the same answer twice counts once
    let res = capita_keyshare::combine(&out.record, &[b], &[a.clone(), a]).unwrap_err();
    assert_eq!(res.bad[0].why, "answered twice");
    // an input that is no point
    let ask = Ask::new(
        &client,
        out.record.key_id(),
        1,
        vec![[0; 32]],
        &mut common::rng(1),
    );
    assert_eq!(
        capita_keyshare::answer(share1, &out.record, &ask, &mut common::rng(2)),
        Err(Refused::Malformed)
    );
    // a share of another key
    let (_, other) = three_of_five(36);
    let b_ask = Ask::new(
        &client,
        out.record.key_id(),
        1,
        vec![b],
        &mut common::rng(1),
    );
    let ask = b_ask;
    assert_eq!(
        capita_keyshare::answer(
            other.shares.get(&1).unwrap(),
            &out.record,
            &ask,
            &mut common::rng(2)
        ),
        Err(Refused::WrongKey)
    );
}

#[test]
fn a_local_secret_shorter_than_32_bytes_is_refused() {
    assert_eq!(
        scalar_of_local_secret(&[1; 31]).err(),
        Some(KeyError::Secret)
    );
    assert_ne!(random32(), random32());
}
