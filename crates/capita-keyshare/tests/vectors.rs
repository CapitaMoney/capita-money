// Capita Money – capita-keyshare test vectors: RFC 9497's own vector
// computed by three of five share holders, and fixed ceremonies whose
// results are kept in `tests/vectors/` (CAPITA_WRITE_VECTORS=1 writes them).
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

use capita_keyshare::eval::{derive_scalar, scalar_of_local_secret};
use capita_keyshare::group::bytes;
use capita_keyshare::wire::{hex, unhex, unhex_n};
use capita_keyshare::{combine, Ask, Deal, KeyRecord};
use capita_person_key::{person_key, KeyService, LocalKey};
use common::{ceremony, parties, session, LocalHolders, Party as P};
use serde_json::{json, Value};

fn no_cheat(_: u16, _: &mut Deal) {}
fn ignore(_: &capita_keyshare::BadAnswer) {}

/// RFC 9497, A.1.1 (OPRF(ristretto255, SHA-512), mode 0), test vector 1.
const SEED: &str = "a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3";
const KEY_INFO: &str = "74657374206b6579";
const SK: &str = "5ebcea5ee37023ccb9fc2d2019f9d7737be85591ae8652ffa9ef0f4d37063b0e";
const BLIND: &str = "64d37aed22a27f5191de1c1d69fadb899d8862b58eb4220029e036ec4c1f6706";
const BLINDED: &str = "609a0ae68c15a3cf6903766461307e5c8bb2f95e7e6550e1ffa2dc99e412803c";
const EVALUATED: &str = "7ec6578ae5120958eb2db1745758ff379e77cb64fe77b0b2d8cc917ea0869c7e";
const OUTPUT: &str = "527759c3d9366f277d8c6020418d96bb393ba2afb20ff90df23fb7708264e2f3ab9135e3bd69955851de4b1f9fe8a0973396719b7912ba9ee8aa7d0b5e24bcf6";

#[test]
fn rfc_9497_vector_by_three_of_five_holders() {
    let k = derive_scalar(&unhex(SEED).unwrap(), &unhex(KEY_INFO).unwrap()).unwrap();
    assert_eq!(hex(k.as_bytes()), SK);
    let alpha = P::new(1, 210);
    let (whole, share) = KeyRecord::whole(&k, &alpha.secret, "");
    let holders = parties(&[1, 2, 3, 4, 5], 211);
    let s = session(3, &holders, Some(whole), 11);
    let out = ceremony(&s, &[(&alpha, Some(&share))], &holders, &no_cheat, &[], 12).unwrap();
    let blinded: [u8; 32] = unhex_n(BLINDED).unwrap();
    let client = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
    let ask = Ask::new(
        &client,
        out.record.key_id(),
        0,
        vec![blinded],
        &mut common::rng(1),
    );
    for chosen in [[2u16, 4, 5], [1, 2, 3], [3, 4, 5]] {
        let answers: Vec<_> = chosen
            .iter()
            .map(|i| {
                capita_keyshare::answer(
                    out.shares.get(i).unwrap(),
                    &out.record,
                    &ask,
                    &mut common::rng(2),
                )
                .unwrap()
            })
            .collect();
        let z = combine(&out.record, &[blinded], &answers).unwrap().elements[0];
        assert_eq!(hex(&bytes(&z)), EVALUATED);
        let blind = curve25519_dalek::scalar::Scalar::from_canonical_bytes(unhex_n(BLIND).unwrap())
            .unwrap();
        let client =
            voprf::OprfClient::<voprf::Ristretto255>::deterministic_blind_unchecked(&[0], blind)
                .unwrap();
        assert_eq!(hex(&client.message.serialize()), BLINDED);
        let element =
            voprf::EvaluationElement::<voprf::Ristretto255>::deserialize(&bytes(&z)).unwrap();
        let output = client.state.finalize(&[0], &element).unwrap();
        assert_eq!(hex(&output), OUTPUT);
    }
}

fn check_or_write(name: &str, value: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/vectors")
        .join(name);
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{}: missing; CAPITA_WRITE_VECTORS=1", path.display()));
    assert_eq!(
        kept, text,
        "{name} changed: the ceremony computes something else now"
    );
}

#[test]
fn a_fixed_new_key_of_three_of_five() {
    let holders = parties(&[1, 2, 3, 4, 5], 220);
    let s = session(3, &holders, None, 21);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &no_cheat, &[], 22).unwrap();
    let shares: Vec<Value> = out
        .shares
        .values()
        .map(|sh| json!({ "index": sh.index, "share": sh.to_hex().as_str() }))
        .collect();
    let seeds: Vec<Value> = holders
        .iter()
        .map(|p| json!({ "index": p.index, "seed": hex(&p.seed) }))
        .collect();
    check_or_write(
        "new-3-of-5.json",
        &json!({
            "about": "A key made by five holders, 3 needed. Holder seeds and the ChaCha20 seed 22 of the test fix every draw; shares are test secrets.",
            "holders": seeds,
            "session": s,
            "record": out.record,
            "shares": shares,
        }),
    );
}

#[test]
fn the_alpha_secret_handed_on_keeps_a_known_person_key() {
    let secret = [0x5au8; 32];
    let canonical = b"\x01MUSTERMANN<<<<<<<<<<<<<<<ERIKA<<<<<<<19640812";
    let local = LocalKey::from_secret(&secret).unwrap();
    let want = person_key(&local, canonical, 0).unwrap();
    let k = scalar_of_local_secret(&secret).unwrap();
    let alpha = P::new(1, 230);
    let (whole, share) = KeyRecord::whole(&k, &alpha.secret, "");
    let holders = parties(&[1, 2, 3, 4, 5], 231);
    let s = session(3, &holders, Some(whole), 31);
    let out = ceremony(&s, &[(&alpha, Some(&share))], &holders, &no_cheat, &[], 32).unwrap();
    let client = [9u8; 32];
    let pk = ed25519_dalek::SigningKey::from_bytes(&client)
        .verifying_key()
        .to_bytes();
    let record = out.record.clone();
    let shared = capita_keyshare::ThresholdKey::new(
        record,
        &client,
        LocalHolders::new(out.shares, out.record.clone(), pk),
        ignore,
    )
    .unwrap();
    assert_eq!(person_key(&shared, canonical, 0).unwrap(), want);
    assert_eq!(
        shared.evaluate(canonical).unwrap(),
        local.evaluate(canonical).unwrap()
    );
    check_or_write(
        "alpha-handed-on.json",
        &json!({
            "about": "The alpha's one secret (ADR 0013 a) handed to five holders, 3 needed: the person key stays.",
            "secret": hex(&secret),
            "scalar": hex(k.as_bytes()),
            "canonical": hex(canonical),
            "personKey": hex(&want),
            "key": hex(&out.record.key),
        }),
    );
}
