// SPDX-License-Identifier: AGPL-3.0-only
//! The EU wallet and the German online identity card (ADR 0103) against
//! made-up states: their certificates, a wallet and an eID server made here.
//! Nothing speaks to a real one.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use capita_credential::types::{Audience, IssuerId};
use capita_http::Server;
use capita_issuer::didit::challenge;
use capita_issuer::hex;
use capita_issuer::http::App;
use capita_issuer::issue::{Payment, Person, Rules, Service, Settings};
use capita_issuer::state_id::card::{Card, Send_};
use capita_issuer::state_id::keys::{
    b64, coordinates, from_jwk, jws, p256, sign_es256, thumbprint, to_jwk, unb64, Anchors, Use,
};
use capita_issuer::state_id::status::{value, Fetch};
use capita_issuer::state_id::wallet::{agreed, Asker};
use capita_issuer::state_id::xml::{signed as soap, verified, Element};
use capita_issuer::state_id::{
    mdoc, seconds, utc, Claims, Coming, Kind, StateId, Unfit, DOCTYPE, OPEN_SECS, START_TAG, VCT,
};
use capita_issuer::store::MemoryStore;
use capita_keys::encoding::account_of;
use capita_keys::types::DeviceKey;
use capita_person_key::canonical::{name_birthdate, Date, Name};
use capita_person_key::LocalKey;
use capita_rulefile::RuleSet;
use ciborium::Value as Cbor;
use ed25519_dalek::{Signer, SigningKey};
use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::derive::Deriver;
use openssl::ec::EcKey;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::symm::{encrypt_aead, Cipher};
use openssl::x509::extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage};
use openssl::x509::{X509NameBuilder, X509};
use serde_json::{json, Value};

const NOW: u64 = 1_798_000_000; // December 2026
const DAY: u64 = 86_400;
const HERE: &str = "https://id.example";
const APP: &str = "https://app.example/";
const LIST: &str = "https://state.example/list/1";
const ME: [u8; 32] = [9; 32];

// ---- certificates ----

fn certificate(
    name: &str,
    key: &PKey<Private>,
    by: Option<(&X509, &PKey<Private>)>,
    from: u64,
    until: u64,
) -> X509 {
    certificate_for(name, key, by, from, until, |_| {})
}

/// `more`: what else stands in it.
fn certificate_for(
    name: &str,
    key: &PKey<Private>,
    by: Option<(&X509, &PKey<Private>)>,
    from: u64,
    until: u64,
    more: impl Fn(&mut openssl::x509::X509Builder),
) -> X509 {
    let mut subject = X509NameBuilder::new().unwrap();
    subject.append_entry_by_text("C", "ZZ").unwrap();
    subject.append_entry_by_text("CN", name).unwrap();
    let subject = subject.build();
    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let serial = BigNum::from_u32(4711).unwrap().to_asn1_integer().unwrap();
    builder.set_serial_number(&serial).unwrap();
    builder.set_subject_name(&subject).unwrap();
    builder
        .set_issuer_name(by.map_or(&*subject, |(c, _)| c.subject_name()))
        .unwrap();
    let time = |at: u64| Asn1Time::from_unix(i64::try_from(at).unwrap()).unwrap();
    builder.set_not_before(&time(from)).unwrap();
    builder.set_not_after(&time(until)).unwrap();
    builder.set_pubkey(key).unwrap();
    if by.is_none() {
        builder
            .append_extension(BasicConstraints::new().critical().ca().build().unwrap())
            .unwrap();
        builder
            .append_extension(KeyUsage::new().critical().key_cert_sign().build().unwrap())
            .unwrap();
    }
    more(&mut builder);
    builder
        .sign(by.map_or(key, |(_, k)| k), MessageDigest::sha256())
        .unwrap();
    builder.build()
}

fn ec() -> EcKey<Private> {
    EcKey::generate(p256().unwrap().as_ref()).unwrap()
}
fn pkey(key: &EcKey<Private>) -> PKey<Private> {
    PKey::from_ec_key(key.clone()).unwrap()
}

/// A state: its root, and what signs its citizens' data.
struct Land {
    root: X509,
    key: EcKey<Private>,
    chain: Vec<Vec<u8>>,
}

impl Land {
    fn new() -> Self {
        Self::until(NOW + 100 * DAY)
    }
    fn until(until: u64) -> Self {
        Self::with(until, |_| {})
    }
    fn with(until: u64, more: impl Fn(&mut openssl::x509::X509Builder)) -> Self {
        let (top, key) = (ec(), ec());
        let root = certificate("Root", &pkey(&top), None, NOW - DAY, NOW + 900 * DAY);
        let signer = certificate_for(
            "PID",
            &pkey(&key),
            Some((&root, &pkey(&top))),
            NOW - DAY,
            until,
            more,
        );
        Self {
            root,
            key,
            chain: vec![signer.to_der().unwrap()],
        }
    }
    fn x5c(&self) -> Vec<String> {
        self.chain.iter().map(|c| STANDARD.encode(c)).collect()
    }
}

// ---- a wallet ----

/// What goes into a credential and how the wallet shows it; each test bends
/// one part.
#[derive(Clone)]
struct Shape {
    family: String,
    given: String,
    born: String,
    kind: String,
    from: u64,
    until: u64,
    status: Option<Value>,
    /// The wallet signs with a key of its own instead of the named one.
    other_key: bool,
    /// Says another random number.
    nonce: Option<String>,
    client: Option<String>,
    at: u64,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            family: "García López".into(),
            given: "María".into(),
            born: "1990-05-12".into(),
            kind: VCT.into(),
            from: NOW - DAY,
            until: NOW + 10 * DAY,
            status: Some(place(4)),
            other_key: false,
            nonce: None,
            client: None,
            at: NOW,
        }
    }
}

fn disclosure(name: &str, value: &Value) -> (String, String) {
    let text = b64(json!(["c2FsdA", name, value]).to_string().as_bytes());
    let digest = b64(&openssl::sha::sha256(text.as_bytes()));
    (text, digest)
}

/// The credential as text, with what the wallet adds. `change`: bends the
/// signed text before the state signs it.
fn as_text(
    land: &Land,
    shape: &Shape,
    question: &Value,
    change: impl Fn(&mut Value, &mut Vec<String>),
) -> String {
    let holder = ec();
    let parts = [
        disclosure("family_name", &json!(shape.family)),
        disclosure("given_name", &json!(shape.given)),
        disclosure("birthdate", &json!(shape.born)),
    ];
    let mut shown: Vec<String> = parts.iter().map(|(t, _)| t.clone()).collect();
    let mut digests: Vec<&String> = parts.iter().map(|(_, d)| d).collect();
    // A statement the wallet keeps to itself.
    let (_, hidden) = disclosure("sex", &json!(2));
    digests.push(&hidden);
    let mut payload = json!({
        "vct": shape.kind, "iss": "https://state.example", "nbf": shape.from, "exp": shape.until,
        "cnf": { "jwk": to_jwk(&holder).unwrap() }, "_sd_alg": "sha-256", "_sd": digests,
    });
    if let Some(status) = &shape.status {
        payload["status"] = status.clone();
    }
    change(&mut payload, &mut shown);
    let head = json!({ "alg": "ES256", "typ": "dc+sd-jwt", "x5c": land.x5c() });
    let issued = jws(&land.key, &head, &payload).unwrap();
    let before = format!("{issued}~{}~", shown.join("~"));
    let own = json!({
        "iat": shape.at,
        "aud": shape.client.clone().unwrap_or_else(|| question["client_id"].as_str().unwrap().into()),
        "nonce": shape.nonce.clone().unwrap_or_else(|| question["nonce"].as_str().unwrap().into()),
        "sd_hash": b64(&openssl::sha::sha256(before.as_bytes())),
    });
    let key = if shape.other_key { ec() } else { holder };
    let word = jws(&key, &json!({ "alg": "ES256", "typ": "kb+jwt" }), &own).unwrap();
    format!("{before}{word}")
}

fn cbor(value: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).unwrap();
    out
}
fn map(entries: Vec<(&str, Cbor)>) -> Cbor {
    Cbor::Map(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn embedded(value: &Cbor) -> Cbor {
    Cbor::Tag(24, Box::new(Cbor::Bytes(cbor(value))))
}
fn cose(key: &EcKey<Private>, open: Cbor, payload: &[u8], inside: bool) -> Cbor {
    let head = cbor(&Cbor::Map(vec![(1.into(), (-7).into())]));
    let covered = cbor(&Cbor::Array(vec![
        "Signature1".into(),
        Cbor::Bytes(head.clone()),
        Cbor::Bytes(vec![]),
        Cbor::Bytes(payload.to_vec()),
    ]));
    Cbor::Array(vec![
        Cbor::Bytes(head),
        open,
        if inside {
            Cbor::Bytes(payload.to_vec())
        } else {
            Cbor::Null
        },
        Cbor::Bytes(sign_es256(key, &covered).unwrap()),
    ])
}

/// The credential as an mdoc. `swap`: shows another family name than the
/// state signed.
fn as_binary(land: &Land, shape: &Shape, question: &Value, swap: bool) -> Vec<u8> {
    let holder = ec();
    let item = |number: u64, name: &str, value: Cbor| {
        embedded(&map(vec![
            ("digestID", number.into()),
            ("random", Cbor::Bytes(vec![7; 32])),
            ("elementIdentifier", name.into()),
            ("elementValue", value),
        ]))
    };
    let day = Cbor::Tag(1004, Box::new(shape.born.as_str().into()));
    let mut items = vec![
        item(0, "family_name", shape.family.as_str().into()),
        item(1, "given_name", shape.given.as_str().into()),
        item(2, "birth_date", day),
    ];
    let digests: Vec<(Cbor, Cbor)> = items
        .iter()
        .enumerate()
        .map(|(n, i)| {
            let hash = openssl::sha::sha256(&cbor(i)).to_vec();
            ((n as u64).into(), Cbor::Bytes(hash))
        })
        .collect();
    if swap {
        items[0] = item(0, "family_name", "Somebody Else".into());
    }
    let (x, y) = coordinates(holder.public_key()).unwrap();
    let time = |at: u64| Cbor::Tag(0, Box::new(utc(at).into()));
    let mut list = vec![
        ("version", "1.0".into()),
        ("digestAlgorithm", "SHA-256".into()),
        ("valueDigests", map(vec![(DOCTYPE, Cbor::Map(digests))])),
        (
            "deviceKeyInfo",
            map(vec![(
                "deviceKey",
                Cbor::Map(vec![
                    (1.into(), 2.into()),
                    ((-1).into(), 1.into()),
                    ((-2).into(), Cbor::Bytes(x)),
                    ((-3).into(), Cbor::Bytes(y)),
                ]),
            )]),
        ),
        (
            "docType",
            if shape.kind == VCT { DOCTYPE } else { "other" }.into(),
        ),
        (
            "validityInfo",
            map(vec![
                ("signed", time(shape.from)),
                ("validFrom", time(shape.from)),
                ("validUntil", time(shape.until)),
            ]),
        ),
    ];
    if let Some(status) = &shape.status {
        list.push(("status", Cbor::serialized(status).unwrap()));
    }
    let list = cbor(&embedded(&map(list)));
    let open = Cbor::Map(vec![(33.into(), Cbor::Bytes(land.chain[0].clone()))]);
    let names = embedded(&Cbor::Map(vec![]));
    let text = |name: &str| question[name].as_str().unwrap().to_owned();
    let transcript = mdoc::transcript(
        &shape.client.clone().unwrap_or_else(|| text("client_id")),
        &shape.nonce.clone().unwrap_or_else(|| text("nonce")),
        &thumbprint(&question["client_metadata"]["jwks"]["keys"][0]).unwrap(),
        &text("response_uri"),
    )
    .unwrap();
    let said = mdoc::device_bytes(transcript, DOCTYPE, &names).unwrap();
    let key = if shape.other_key { ec() } else { holder };
    cbor(&map(vec![
        ("version", "1.0".into()),
        (
            "documents",
            Cbor::Array(vec![map(vec![
                ("docType", DOCTYPE.into()),
                (
                    "issuerSigned",
                    map(vec![
                        ("nameSpaces", map(vec![(DOCTYPE, Cbor::Array(items))])),
                        ("issuerAuth", cose(&land.key, open, &list, true)),
                    ]),
                ),
                (
                    "deviceSigned",
                    map(vec![
                        ("nameSpaces", names),
                        (
                            "deviceAuth",
                            map(vec![(
                                "deviceSignature",
                                cose(&key, Cbor::Map(vec![]), &said, false),
                            )]),
                        ),
                    ]),
                ),
            ])]),
        ),
        ("status", 0.into()),
    ]))
}

/// Encrypts the answer for the key in the question.
fn seal(question: &Value, answer: &Value) -> String {
    let jwk = &question["client_metadata"]["jwks"]["keys"][0];
    let own = ec();
    let head = json!({ "alg": "ECDH-ES", "enc": "A256GCM", "kid": jwk["kid"], "epk": to_jwk(&own).unwrap() });
    let head = b64(head.to_string().as_bytes());
    let mine = pkey(&own);
    let theirs = PKey::from_ec_key(from_jwk(jwk).unwrap()).unwrap();
    let mut deriver = Deriver::new(&mine).unwrap();
    deriver.set_peer(&theirs).unwrap();
    let key = agreed(&deriver.derive_to_vec().unwrap(), "A256GCM", b"", b"", 32).unwrap();
    let mut tag = [0u8; 16];
    let text = encrypt_aead(
        Cipher::aes_256_gcm(),
        &key,
        Some(&[3; 12]),
        head.as_bytes(),
        answer.to_string().as_bytes(),
        &mut tag,
    )
    .unwrap();
    format!("{head}..{}.{}.{}", b64(&[3; 12]), b64(&text), b64(&tag))
}

fn shown(question: &Value, name: &str, credential: &str) -> String {
    seal(
        question,
        &json!({ "state": question["state"], "vp_token": { name: [credential] } }),
    )
}

/// The list of revoked credentials: number 5 is on it.
fn list(land: &Land, now: u64) -> String {
    use std::io::Write as _;
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(&[0b0010_0000, 0]).unwrap();
    let head = json!({ "alg": "ES256", "typ": "statuslist+jwt", "x5c": land.x5c() });
    let body = json!({
        "sub": LIST, "iat": now - 60, "exp": now + 3600, "ttl": 3600,
        "status_list": { "bits": 1, "lst": b64(&packed.finish().unwrap()) },
    });
    jws(&land.key, &head, &body).unwrap()
}
fn place(index: u64) -> Value {
    json!({ "status_list": { "idx": index, "uri": LIST } })
}

fn asker(land: &Land, fetch: Fetch) -> Asker {
    let key = pkey(&ec());
    let own = certificate("Capita", &key, None, NOW - DAY, NOW + 900 * DAY);
    let purposes = ["1.2.3.4".to_owned()];
    let anchors = Anchors::new(vec![land.root.clone()])
        .unwrap()
        .for_purposes(&purposes, &purposes);
    Asker::new(HERE, &[own], &key, anchors, fetch).unwrap()
}
fn wallets(land: &Land) -> StateId {
    wallets_at(land, NOW)
}
fn wallets_at(land: &Land, now: u64) -> StateId {
    let text = list(land, now);
    let fetch: Fetch = Box::new(move |address| {
        assert_eq!(address, LIST);
        Ok(text.clone())
    });
    StateId::new(Some((asker(land, fetch), APP.into())), None)
}

/// Opens a check and fetches the question as a wallet does.
fn ask(ids: &StateId, now: u64) -> (String, String, Value) {
    let (check, link) = ids.start(ME, Kind::Wallet, now).unwrap();
    assert!(
        link.starts_with("openid4vp://?client_id=x509_hash%3A"),
        "{link}"
    );
    let path = link
        .split("question%2F")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_owned();
    let text = ids.question(&path, Some("abc"), now).unwrap();
    let question: Value =
        serde_json::from_slice(&unb64(text.split('.').nth(1).unwrap()).unwrap()).unwrap();
    (check, path, question)
}
fn word(to: &str) -> String {
    to.split("#state-id=").nth(1).unwrap().to_owned()
}
/// The whole way of one credential shown.
fn brings(ids: &StateId, make: impl Fn(&Value) -> (&'static str, String)) -> Result<Person, Unfit> {
    let (check, path, question) = ask(ids, NOW);
    let (name, credential) = make(&question);
    let to = ids
        .answer(&path, Some(&shown(&question, name, &credential)), NOW)
        .unwrap();
    ids.result(&check, &ME, &word(&to.0), NOW).map(|(_, p)| p)
}
fn text(land: &Land, shape: &Shape) -> Result<Person, Unfit> {
    brings(&wallets(land), |q| {
        ("pid-text", as_text(land, shape, q, |_, _| {}))
    })
}
fn binary(land: &Land, shape: &Shape) -> Result<Person, Unfit> {
    brings(&wallets(land), |q| {
        ("pid-binary", b64(&as_binary(land, shape, q, false)))
    })
}
fn bent(land: &Land, change: impl Fn(&mut Value, &mut Vec<String>)) -> Result<Person, Unfit> {
    brings(&wallets(land), |q| {
        ("pid-text", as_text(land, &Shape::default(), q, &change))
    })
}

fn same_as_passport(person: &Person) {
    let Person::NameBirthdate { name, born, .. } = person else {
        panic!("name and date of birth expected");
    };
    let passport = Name {
        family: "GARCIA<LOPEZ".into(),
        given: "MARIA".into(),
    };
    assert_eq!(
        name_birthdate(name, *born).unwrap(),
        name_birthdate(&passport, Date::parse("1990-05-12").unwrap()).unwrap()
    );
}

// ---- the wallet ----

#[test]
fn both_forms_give_the_same_person_as_the_passport() {
    let land = Land::new();
    same_as_passport(&text(&land, &Shape::default()).unwrap());
    same_as_passport(&binary(&land, &Shape::default()).unwrap());
}

#[test]
fn the_question_asks_for_three_statements_and_no_more() {
    let land = Land::new();
    let (_, path, question) = ask(&wallets(&land), NOW);
    assert_eq!(
        question["response_uri"],
        format!("{HERE}/v1/wallet/answer/{path}")
    );
    assert_eq!(question["wallet_nonce"], "abc");
    let credentials = question["dcql_query"]["credentials"].as_array().unwrap();
    for (credential, last) in credentials.iter().zip(["birthdate", "birth_date"]) {
        let names: Vec<&str> = credential["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                c["path"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(names, ["family_name", "given_name", last]);
    }
}

#[test]
fn what_no_state_known_here_signed_counts_for_nothing() {
    let (land, other) = (Land::new(), Land::new());
    let ids = wallets(&land);
    let strange = brings(&ids, |q| {
        ("pid-text", as_text(&other, &Shape::default(), q, |_, _| {}))
    });
    assert_eq!(strange, Err(Unfit::Issuer));
    let strange = brings(&ids, |q| {
        (
            "pid-binary",
            b64(&as_binary(&other, &Shape::default(), q, false)),
        )
    });
    assert_eq!(strange, Err(Unfit::Issuer));
    // the state's own signer, but its certificate has run out
    let old = Land::until(NOW - 1);
    assert_eq!(text(&old, &Shape::default()), Err(Unfit::Issuer));
    assert_eq!(binary(&old, &Shape::default()), Err(Unfit::Issuer));
}

#[test]
fn a_word_of_another_device_or_for_another_question_counts_for_nothing() {
    let land = Land::new();
    let shapes = [
        Shape {
            other_key: true,
            ..Shape::default()
        },
        Shape {
            nonce: Some("old".into()),
            ..Shape::default()
        },
        Shape {
            client: Some("x509_hash:other".into()),
            ..Shape::default()
        },
    ];
    for shape in shapes {
        assert_eq!(text(&land, &shape), Err(Unfit::Binding));
        assert_eq!(binary(&land, &shape), Err(Unfit::Binding));
    }
    for at in [NOW - 3600, NOW + 3600] {
        let shape = Shape {
            at,
            ..Shape::default()
        };
        assert_eq!(text(&land, &shape), Err(Unfit::Binding));
    }
}

#[test]
fn only_personal_data_only_while_it_holds() {
    let land = Land::new();
    let other = Shape {
        kind: "urn:eudi:diploma:1".into(),
        ..Shape::default()
    };
    let over = Shape {
        until: NOW,
        ..Shape::default()
    };
    let early = Shape {
        from: NOW + DAY,
        ..Shape::default()
    };
    for (shape, why) in [
        (other, Unfit::Kind),
        (over, Unfit::Expired),
        (early, Unfit::Expired),
    ] {
        assert_eq!(text(&land, &shape), Err(why.clone()));
        assert_eq!(binary(&land, &shape), Err(why));
    }
}

#[test]
fn names_and_dates_that_make_another_person_go_to_a_person() {
    let land = Land::new();
    let greek = Shape {
        family: "Παπαδόπουλος".into(),
        ..Shape::default()
    };
    let half = Shape {
        born: "1990".into(),
        ..Shape::default()
    };
    for (shape, why) in [(greek, Unfit::Letters), (half, Unfit::Birthday)] {
        assert_eq!(text(&land, &shape), Err(why.clone()));
        assert_eq!(binary(&land, &shape), Err(why));
    }
}

#[test]
fn a_taken_back_credential_does_not_count() {
    let land = Land::new();
    let at = |index| Shape {
        status: Some(place(index)),
        ..Shape::default()
    };
    same_as_passport(&text(&land, &at(4)).unwrap());
    same_as_passport(&binary(&land, &at(4)).unwrap());
    assert_eq!(text(&land, &at(5)), Err(Unfit::Revoked));
    assert_eq!(binary(&land, &at(5)), Err(Unfit::Revoked));
    // beyond the end of the list; a way of revoking nobody here knows
    let unknown = Shape {
        status: Some(json!({ "other": 1 })),
        ..Shape::default()
    };
    for shape in [at(1_000), unknown] {
        assert!(matches!(text(&land, &shape), Err(Unfit::Broken(_))));
    }
}

#[test]
fn without_a_good_list_the_answer_is_not_now() {
    let (land, other) = (Land::new(), Land::new());
    let shape = Shape {
        status: Some(place(4)),
        ..Shape::default()
    };
    let lists: [Result<String, String>; 3] = [
        Err("away".into()),
        Ok(list(&other, NOW)),
        Ok(list(&land, NOW - DAY)),
    ];
    for one in lists {
        let fetch: Fetch = Box::new(move |_| one.clone());
        let ids = StateId::new(Some((asker(&land, fetch), APP.into())), None);
        let said = brings(&ids, |q| ("pid-text", as_text(&land, &shape, q, |_, _| {})));
        assert!(matches!(said, Err(Unfit::Later(_))), "{said:?}");
    }
}

#[test]
fn an_unreadable_list_can_be_read_later() {
    let land = Land::new();
    let state = Arc::new(Mutex::new(Err("away".to_owned())));
    let now_state = Arc::clone(&state);
    let fetch: Fetch = Box::new(move |_| now_state.lock().unwrap().clone());
    let ids = StateId::new(Some((asker(&land, fetch), APP.into())), None);
    for (index, end) in [(4, None), (5, Some(Unfit::Revoked))] {
        *state.lock().unwrap() = Err("away".to_owned());
        let shape = Shape {
            status: Some(place(index)),
            ..Shape::default()
        };
        let (check, path, question) = ask(&ids, NOW);
        let one = as_text(&land, &shape, &question, |_, _| {});
        let to = ids
            .answer(&path, Some(&shown(&question, "pid-text", &one)), NOW)
            .unwrap();
        let result = || ids.result(&check, &ME, &word(&to.0), NOW).map(|_| ());
        assert!(matches!(result(), Err(Unfit::Later(_))));
        assert_eq!(ids.result(&check, &ME, "x", NOW), Err(Unfit::Binding));
        *state.lock().unwrap() = Ok(list(&land, NOW));
        for _ in 0..2 {
            assert_eq!(result().err(), end);
        }
    }
}

#[test]
fn without_a_word_on_revocation_only_a_short_life_counts() {
    let land = Land::new();
    let lives = |from, until| Shape {
        status: None,
        from,
        until,
        ..Shape::default()
    };
    let short = lives(NOW - DAY / 2, NOW + DAY / 2);
    same_as_passport(&text(&land, &short).unwrap());
    same_as_passport(&binary(&land, &short).unwrap());
    let long = lives(NOW - DAY / 2, NOW + DAY);
    assert!(matches!(text(&land, &long), Err(Unfit::Broken(_))));
    assert!(matches!(binary(&land, &long), Err(Unfit::Broken(_))));
    // no end, no beginning
    for gone in ["exp", "nbf"] {
        let said = brings(&wallets(&land), |q| {
            let bend = |p: &mut Value, _: &mut Vec<String>| {
                p.as_object_mut().unwrap().remove(gone);
            };
            ("pid-text", as_text(&land, &short, q, bend))
        });
        assert!(matches!(said, Err(Unfit::Broken(_))), "{gone}: {said:?}");
    }
}

#[test]
fn a_certificate_for_something_else_makes_no_people() {
    type More = fn(&mut openssl::x509::X509Builder);
    let purpose: [(&str, More, bool); 6] = [
        (
            "may sign",
            |b| {
                b.append_extension(
                    KeyUsage::new()
                        .critical()
                        .digital_signature()
                        .build()
                        .unwrap(),
                )
                .unwrap()
            },
            true,
        ),
        (
            "agrees on keys",
            |b| {
                b.append_extension(KeyUsage::new().critical().key_agreement().build().unwrap())
                    .unwrap()
            },
            false,
        ),
        (
            "web server",
            |b| {
                b.append_extension(ExtendedKeyUsage::new().server_auth().build().unwrap())
                    .unwrap()
            },
            false,
        ),
        (
            "driving licences",
            |b| {
                b.append_extension(
                    ExtendedKeyUsage::new()
                        .other("1.0.18013.5.1.2")
                        .build()
                        .unwrap(),
                )
                .unwrap()
            },
            false,
        ),
        (
            "another state office",
            |b| {
                b.append_extension(BasicConstraints::new().critical().ca().build().unwrap())
                    .unwrap()
            },
            false,
        ),
        (
            "personal data",
            |b| {
                b.append_extension(ExtendedKeyUsage::new().other("1.2.3.4").build().unwrap())
                    .unwrap()
            },
            true,
        ),
    ];
    for (name, more, good) in purpose {
        let land = Land::with(NOW + 100 * DAY, more);
        for said in [
            text(&land, &Shape::default()),
            binary(&land, &Shape::default()),
        ] {
            if good {
                same_as_passport(&said.unwrap());
            } else {
                assert_eq!(said, Err(Unfit::Issuer), "{name}");
            }
        }
    }
    // whoever signs people does not sign lists by that, and the other way
    let land = Land::with(NOW + 100 * DAY, |b| {
        let one = ExtendedKeyUsage::new().other("1.2.3.4").build().unwrap();
        b.append_extension(one).unwrap();
    });
    let anchors = |person: &[String], list: &[String]| {
        Anchors::new(vec![land.root.clone()])
            .unwrap()
            .for_purposes(person, list)
    };
    let own = ["1.2.3.4".to_owned()];
    let signs = |a: &Anchors, what| a.signer(&land.chain, what, NOW).is_some();
    assert!(signs(&anchors(&own, &[]), Use::Person));
    assert!(!signs(&anchors(&own, &[]), Use::List));
    assert!(signs(&anchors(&[], &own), Use::List));
    assert!(!signs(&anchors(&[], &own), Use::Person));
}

#[test]
fn open_checks_are_forgotten_and_nobody_is_kept_out() {
    let land = Land::new();
    let ids = wallets(&land).at_most(100);
    // whoever fills the table loses their own oldest ones
    let account = |n: u32| {
        let mut a = [0u8; 32];
        a[..4].copy_from_slice(&n.to_be_bytes());
        a
    };
    for n in 0..100 {
        ids.start(account(n), Kind::Wallet, NOW + u64::from(n > 0))
            .unwrap();
    }
    assert_eq!(ids.count(NOW + 1), 100);
    assert!(ids.start(ME, Kind::Wallet, NOW + 2).is_ok());
    assert_eq!(ids.count(NOW + 2), 100);
    assert_eq!(ids.count(NOW + OPEN_SECS), 100, "the first one went");
    assert_eq!(ids.count(NOW + OPEN_SECS + 2), 0);
    // broken-off ones do not hold a place either, good ones do
    let ids = wallets(&land).at_most(1);
    let (_, path, _) = ask(&ids, NOW);
    assert!(ids.answer(&path, None, NOW).is_some());
    let (_, path, question) = {
        ids.start(account(1), Kind::Wallet, NOW).unwrap();
        ask(&ids, NOW)
    };
    let good = as_text(&land, &Shape::default(), &question, |_, _| {});
    let good = shown(&question, "pid-text", &good);
    assert!(ids.answer(&path, Some(&good), NOW).is_some());
    let full = ids.start(account(1), Kind::Wallet, NOW);
    assert!(matches!(full, Err(Unfit::Later(_))));
}

#[test]
fn statements_are_only_what_the_state_signed() {
    let land = Land::new();
    // one more statement, shown but not signed
    let (extra, _) = disclosure("birthdate", &json!("2001-01-01"));
    let more = bent(&land, |_, shown| shown.push(extra.clone()));
    assert!(matches!(more, Err(Unfit::Broken(_))));
    // the same hash twice
    let twice = bent(&land, |signed, _| {
        let first = signed["_sd"][0].clone();
        signed["_sd"].as_array_mut().unwrap().push(first);
    });
    assert!(matches!(twice, Err(Unfit::Broken(_))));
    // a statement that also stands in the open
    let double = bent(&land, |signed, _| signed["birthdate"] = json!("2001-01-01"));
    assert!(matches!(double, Err(Unfit::Broken(_))));
    // the end of its time hidden: the wallet could leave it out
    let (end, digest) = disclosure("exp", &json!(NOW + DAY));
    let hidden = bent(&land, |signed, shown| {
        signed.as_object_mut().unwrap().remove("exp");
        signed["_sd"].as_array_mut().unwrap().push(json!(digest));
        shown.push(end.clone());
    });
    assert!(matches!(hidden, Err(Unfit::Broken(_))));
    // a name kept back
    let missing = bent(&land, |_, shown| {
        shown.pop();
    });
    assert_eq!(missing, Err(Unfit::Missing));
    // another kind of hash
    let hash = bent(&land, |signed, _| signed["_sd_alg"] = json!("md5"));
    assert!(matches!(hash, Err(Unfit::Broken(_))));
    // binary: another name put in
    let swapped = brings(&wallets(&land), |q| {
        (
            "pid-binary",
            b64(&as_binary(&land, &Shape::default(), q, true)),
        )
    });
    assert!(matches!(swapped, Err(Unfit::Broken(_))));
}

#[test]
fn nested_statements_and_other_names_of_the_kind_are_read() {
    let land = Land::new();
    let (street, inner) = disclosure("street", &json!("Calle 1"));
    let fine = bent(&land, |signed, shown| {
        signed["address"] = json!({ "_sd": [inner] });
        signed["vct"] = json!("urn:eudi:pid:es:1");
        signed["aka_vcts"] = json!([VCT]);
        shown.push(street.clone());
    });
    same_as_passport(&fine.unwrap());
}

#[test]
fn one_answer_counts_and_only_for_whoever_gets_the_word() {
    let land = Land::new();
    let ids = wallets(&land);
    let (check, path, question) = ask(&ids, NOW);
    // rubbish does not end the check
    assert!(ids.answer(&path, Some("a.b.c.d.e"), NOW).is_none());
    let good = as_text(&land, &Shape::default(), &question, |_, _| {});
    let sealed = shown(&question, "pid-text", &good);
    // nothing before the wallet answered, whatever word is shown
    assert_eq!(ids.result(&check, &ME, "", NOW), Err(Unfit::Binding));
    let to = ids.answer(&path, Some(&sealed), NOW).unwrap();
    assert!(to.0.starts_with("https://app.example/#state-id="));
    // the same answer again, the question again
    assert!(ids.answer(&path, Some(&sealed), NOW).is_none());
    assert!(ids.question(&path, None, NOW).is_none());
    // whoever opened the check but does not have the word gets nothing
    for (account, shown) in [(ME, "0".repeat(64)), (ME, path), ([8; 32], word(&to.0))] {
        assert_eq!(
            ids.result(&check, &account, &shown, NOW),
            Err(Unfit::Binding)
        );
    }
    // with it: as often as it takes to arrive, until the time is over
    for _ in 0..2 {
        assert!(ids.result(&check, &ME, &word(&to.0), NOW).is_ok());
    }
    assert_eq!(
        ids.result(&check, &ME, &word(&to.0), NOW + OPEN_SECS),
        Err(Unfit::Binding)
    );
}

#[test]
fn an_answer_to_one_question_does_not_fit_another() {
    let land = Land::new();
    let ids = wallets(&land);
    let (_, _, first) = ask(&ids, NOW);
    let good = as_text(&land, &Shape::default(), &first, |_, _| {});
    // the same account opens a new check: the old one is over
    let (_, path, second) = ask(&ids, NOW);
    assert!(ids
        .answer(&path, Some(&shown(&first, "pid-text", &good)), NOW)
        .is_none());
    // sealed for the new one, but signed for the old one
    let (check, path, second) = {
        let _ = second;
        ask(&ids, NOW)
    };
    let to = ids
        .answer(&path, Some(&shown(&second, "pid-text", &good)), NOW)
        .unwrap();
    assert_eq!(
        ids.result(&check, &ME, &word(&to.0), NOW),
        Err(Unfit::Binding)
    );
}

#[test]
fn a_no_in_the_wallet_ends_the_check() {
    let land = Land::new();
    let ids = wallets(&land);
    let (check, path, _) = ask(&ids, NOW);
    let to = ids.answer(&path, None, NOW).unwrap();
    assert_eq!(
        ids.result(&check, &ME, &word(&to.0), NOW),
        Err(Unfit::Declined)
    );
}

#[test]
fn a_name_that_stands_twice_is_refused() {
    let land = Land::new();
    let ids = wallets(&land);
    let said = brings(&ids, |q| {
        let good = as_binary(&land, &Shape::default(), q, false);
        let mut all: Cbor = ciborium::from_reader(good.as_slice()).unwrap();
        all.as_map_mut()
            .unwrap()
            .push(("more".into(), map(vec![("a", 1.into()), ("a", 2.into())])));
        ("pid-binary", b64(&cbor(&all)))
    });
    assert_eq!(said, Err(Unfit::Broken("binary data")));
}

#[test]
fn the_phones_signature_covers_what_the_specification_says() {
    // OpenID4VP 1.0, B.2.6.1, its own example.
    let thumb = capita_issuer::unhex_n::<32>(
        "4283ec927ae0f208daaa2d026a814f2b22dca52cf85ffa8f3f8626c6bd669047",
    )
    .unwrap();
    let made = mdoc::transcript(
        "x509_san_dns:example.com",
        "exc7gBkxjx1rdc9udRrveKvSsJIq80avlXeLHhGwqtA",
        &thumb,
        "https://example.com/response",
    )
    .unwrap();
    let handover = &made.as_array().unwrap()[2];
    assert_eq!(
        hex(handover.as_array().unwrap()[1].as_bytes().unwrap()),
        "048bc053c00442af9b8eed494cefdd9d95240d254b046b11b68013722aad38ac"
    );
}

#[test]
fn small_things() {
    // Token Status List, 4.1, its own example: bits 1, entries 1001 1101 …
    let bytes = [0xb9, 0xa3];
    let read: Vec<u8> = (0..16).map(|i| value(&bytes, 1, i).unwrap()).collect();
    assert_eq!(read, [1, 0, 0, 1, 1, 1, 0, 1, 1, 1, 0, 0, 0, 1, 0, 1]);
    assert_eq!(value(&[0xc9, 0x44], 2, 3), Some(3));
    assert_eq!(value(&bytes, 1, 16), None);
    // RFC 7518, appendix C: the agreed key
    let shared: Vec<u8> = vec![
        158, 86, 217, 29, 129, 113, 53, 211, 114, 131, 66, 131, 191, 132, 38, 156, 251, 49, 110,
        163, 218, 128, 106, 72, 246, 218, 167, 121, 140, 254, 144, 196,
    ];
    let key = agreed(&shared, "A128GCM", b"Alice", b"Bob", 16).unwrap();
    assert_eq!(b64(&key), "VqqN6vgjbSBcIijNcacQGg");
    for at in [0, 951_782_399, 951_782_400, 951_868_800, NOW, 4_102_444_799] {
        assert_eq!(seconds(&utc(at)), Some(at), "{}", utc(at));
    }
    assert_eq!(utc(NOW), "2026-12-23T04:26:40Z");
    assert_eq!(seconds("2026-12-23T04:26:40+01:00"), None);
}

// ---- the card ----

/// What the made-up eID server does.
#[derive(Default)]
struct Office {
    /// Answers "not yet" so often.
    waits: u32,
    /// Says no with this word.
    says: Option<&'static str>,
    born: Option<&'static str>,
    counts: Vec<String>,
    asked: Vec<String>,
}

struct Desk {
    ids: StateId,
    office: Arc<Mutex<Office>>,
}

fn rsa() -> PKey<Private> {
    PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap()
}

const EID: &str = "http://bsi.bund.de/eID/";

fn office_says(office: &mut Office, body: &Element) -> String {
    let result = |good: bool, minor: &str| {
        let major = if good { "ok" } else { "error" };
        let minor = if minor.is_empty() {
            String::new()
        } else {
            format!("<ResultMinor>http://www.bsi.bund.de/eid/server/2.0/resultminor/{minor}</ResultMinor>")
        };
        format!(
            r#"<dss:Result xmlns:dss="urn:oasis:names:tc:dss:1.0:core:schema"><ResultMajor>http://www.bsi.bund.de/ecard/api/1.1/resultmajor#{major}</ResultMajor>{minor}</dss:Result>"#
        )
    };
    if let Some(question) = body.child(EID, "useIDRequest") {
        let wanted = question.child(EID, "UseOperations").unwrap();
        office.asked = wanted.children().map(|e| e.name.clone()).collect();
        return format!(
            r#"<eid:useIDResponse xmlns:eid="{EID}"><eid:Session><eid:ID>s-1</eid:ID></eid:Session><eid:eCardServerAddress>https://office.example/paos?a=1&amp;b=2</eid:eCardServerAddress><eid:PSK><eid:ID>k-1</eid:ID><eid:Key>c0ffee</eid:Key></eid:PSK>{}</eid:useIDResponse>"#,
            result(true, "")
        );
    }
    let question = body.child(EID, "getResultRequest").unwrap();
    let session = question.child(EID, "Session").unwrap();
    assert_eq!(session.child(EID, "ID").unwrap().text().unwrap(), "s-1");
    let count = question.child(EID, "RequestCounter").unwrap();
    office.counts.push(count.text().unwrap());
    let inside = if office.waits > 0 {
        office.waits -= 1;
        result(false, "getResult#noResultYet")
    } else if let Some(minor) = office.says {
        result(false, minor)
    } else {
        format!(
            "<eid:PersonalData><eid:GivenNames>María</eid:GivenNames><eid:FamilyNames>García López</eid:FamilyNames><eid:DateOfBirth><eid:DateString>{}</eid:DateString></eid:DateOfBirth></eid:PersonalData>{}",
            office.born.unwrap_or("19900512"),
            result(true, "")
        )
    };
    format!(r#"<eid:getResultResponse xmlns:eid="{EID}">{inside}</eid:getResultResponse>"#)
}

/// `forge`: what happens to the office's answer on the way.
fn desk(forge: impl Fn(String) -> String + Send + Sync + 'static) -> Desk {
    let (own, theirs) = (rsa(), rsa());
    let from = NOW - DAY;
    let own_cert = certificate("Capita, e.V.", &own, None, from, NOW + DAY);
    let their_cert = certificate("Office", &theirs, None, from, NOW + DAY);
    let office = Arc::new(Mutex::new(Office::default()));
    let known = own_cert.public_key().unwrap();
    let serving = Arc::clone(&office);
    let send: Send_ = Box::new(move |message| {
        assert!(message.contains(r"<ds:X509IssuerName>CN=Capita\, e.V.,C=ZZ</ds:X509IssuerName>"));
        let body = verified(message, &known).unwrap();
        let answer = office_says(&mut serving.lock().unwrap(), &body);
        Ok(forge(
            soap(&answer, &utc(NOW), &utc(NOW + 60), &theirs, "").unwrap(),
        ))
    });
    let card = Card::new(send, &own_cert, own, &their_cert, None, 7).unwrap();
    Desk {
        ids: StateId::new(None, Some((card, HERE.into(), APP.into()))),
        office,
    }
}

impl Desk {
    /// Opens a check and fetches the token as the `AusweisApp` does;
    /// answers check, token path, token.
    fn token(&self, now: u64) -> (String, String, String) {
        let (check, link) = self.ids.start(ME, Kind::CardPhone, now).unwrap();
        assert!(link.starts_with("eid://127.0.0.1:24727/eID-Client?tcTokenURL=https%3A%2F%2F"));
        let path = link.split("token%2F").nth(1).unwrap().to_owned();
        let token = self.ids.token(&path, now).unwrap().unwrap();
        (check, path, token)
    }
    fn returns(&self, token: &str, fine: bool) -> String {
        word(&self.comes_back(token, fine).unwrap().unwrap().0)
    }
    fn comes_back(&self, token: &str, fine: bool) -> Result<Option<Coming>, Unfit> {
        let back = Element::read(token)
            .unwrap()
            .child("", "RefreshAddress")
            .unwrap()
            .text()
            .unwrap();
        let back = back
            .strip_prefix("https://id.example/v1/eid/back/")
            .unwrap();
        self.ids.back(back, fine, NOW)
    }
    fn ends(&self) -> Result<Person, Unfit> {
        let (check, _, token) = self.token(NOW);
        let word = word(&self.comes_back(&token, true)?.unwrap().0);
        self.ids.result(&check, &ME, &word, NOW).map(|(_, p)| p)
    }
}

#[test]
fn the_card_gives_the_same_person_as_the_passport() {
    let desk = desk(|a| a);
    let (check, path, token) = desk.token(NOW);
    let read = Element::read(&token).unwrap();
    let part = |name: &str| read.child("", name).unwrap().text().unwrap();
    assert_eq!(part("ServerAddress"), "https://office.example/paos?a=1&b=2");
    assert_eq!(part("SessionIdentifier"), "k-1");
    assert!(token.contains("<PSK>c0ffee</PSK>"));
    // the token is handed out once
    assert_eq!(desk.ids.token(&path, NOW), Ok(None));
    // the way back is not the way of the token
    assert!(desk.ids.back(&path, true, NOW).unwrap().is_none());
    let word = desk.returns(&token, true);
    let (kind, person) = desk.ids.result(&check, &ME, &word, NOW).unwrap();
    assert_eq!(kind.proof(), "eid");
    same_as_passport(&person);
    // asked again, the office is not
    assert!(desk.ids.result(&check, &ME, &word, NOW).is_ok());
    // the browser comes back once
    assert_eq!(desk.comes_back(&token, true), Ok(None));
    let office = desk.office.lock().unwrap();
    assert_eq!(office.counts, ["1"]);
    assert_eq!(office.asked, ["GivenNames", "FamilyNames", "DateOfBirth"]);
}

#[test]
fn whoever_only_opened_the_check_gets_nothing_of_the_card() {
    let desk = desk(|a| a);
    let (check, path, _) = desk.token(NOW);
    for shown in ["", path.as_str(), check.as_str()] {
        assert_eq!(
            desk.ids.result(&check, &ME, shown, NOW),
            Err(Unfit::Binding)
        );
    }
    assert!(desk.office.lock().unwrap().counts.is_empty());
}

#[test]
fn whoever_only_fetched_the_token_ends_the_check() {
    let desk = desk(|a| a);
    // No card was read yet: the word given out opens nothing, later either.
    desk.office.lock().unwrap().waits = 1;
    let (check, _, token) = desk.token(NOW);
    let word = desk.returns(&token, true);
    for _ in 0..2 {
        assert_eq!(
            desk.ids.result(&check, &ME, &word, NOW),
            Err(Unfit::Declined)
        );
    }
    assert_eq!(desk.comes_back(&token, true), Ok(None));
}

#[test]
fn when_the_office_is_away_one_may_come_again() {
    let away = Arc::new(Mutex::new(true));
    let now_away = Arc::clone(&away);
    let desk = desk(move |a| {
        if *now_away.lock().unwrap() {
            String::new()
        } else {
            a
        }
    });
    let (check, link) = desk.ids.start(ME, Kind::CardPhone, NOW).unwrap();
    let path = link.split("token%2F").nth(1).unwrap();
    assert!(matches!(desk.ids.token(path, NOW), Err(Unfit::Later(_))));
    *away.lock().unwrap() = false;
    let token = desk.ids.token(path, NOW).unwrap().unwrap();
    *away.lock().unwrap() = true;
    assert!(matches!(
        desk.comes_back(&token, true),
        Err(Unfit::Later(_))
    ));
    *away.lock().unwrap() = false;
    let word = desk.returns(&token, true);
    assert!(desk.ids.result(&check, &ME, &word, NOW).is_ok());
}

#[test]
fn a_day_has_only_so_many_sessions_at_the_office() {
    let desk = desk(|a| a);
    for _ in 0..7 {
        desk.token(NOW);
    }
    let (_, link) = desk.ids.start(ME, Kind::CardPhone, NOW).unwrap();
    let path = link.split("token%2F").nth(1).unwrap();
    assert!(matches!(desk.ids.token(path, NOW), Err(Unfit::Later(_))));
    let (_, link) = desk.ids.start(ME, Kind::CardPhone, NOW + DAY).unwrap();
    let path = link.split("token%2F").nth(1).unwrap();
    assert!(desk.ids.token(path, NOW + DAY).unwrap().is_some());
}

#[test]
fn how_a_card_says_no() {
    let office = desk(|a| a);
    for (says, why) in [
        ("getResult#deniedDocument", Unfit::Revoked),
        ("getResult#invalidDocument", Unfit::Revoked),
        ("getResult#invalidSession", Unfit::Declined),
    ] {
        office.office.lock().unwrap().says = Some(says);
        assert_eq!(office.ends(), Err(why));
    }
    office.office.lock().unwrap().says = None;
    for born in ["1990    ", "199005  ", "19901332"] {
        office.office.lock().unwrap().born = Some(born);
        assert_eq!(office.ends(), Err(Unfit::Birthday), "{born}");
    }
    // broken off in the AusweisApp
    let (check, _, token) = office.token(NOW);
    let word = office.returns(&token, false);
    assert_eq!(
        office.ids.result(&check, &ME, &word, NOW),
        Err(Unfit::Declined)
    );
}

#[test]
fn an_answer_the_office_did_not_sign_counts_for_nothing() {
    let changed = desk(|a| a.replace("s-1", "s-2"));
    let (_, link) = changed.ids.start(ME, Kind::CardComputer, NOW).unwrap();
    assert!(link.starts_with("http://127.0.0.1:24727/"));
    let path = link.split("token%2F").nth(1).unwrap();
    assert!(matches!(changed.ids.token(path, NOW), Err(Unfit::Later(_))));

    // The signed body put aside, a forged one in its place.
    let wrapped = desk(|a| {
        let start = a.find("<soapenv:Body").unwrap();
        let end = a.find("</soapenv:Envelope>").unwrap();
        let real = &a[start..end];
        let forged = real.replace("María", "Eva");
        if real == forged {
            return a;
        }
        let same_name = a.replacen(
            "</soapenv:Header>",
            &format!("<x>{real}</x></soapenv:Header>"),
            1,
        );
        let start = same_name.rfind("<soapenv:Body").unwrap();
        format!("{}{forged}</soapenv:Envelope>", &same_name[..start])
    });
    assert!(matches!(wrapped.ends(), Err(Unfit::Later(_))));

    // The same with another name for the forged body.
    let renamed = desk(|a| {
        let start = a.find("<soapenv:Body").unwrap();
        let end = a.find("</soapenv:Envelope>").unwrap();
        let real = a[start..end].to_owned();
        if !real.contains("María") {
            return a;
        }
        let forged = real
            .replace("María", "Eva")
            .replace(r#""body""#, r#""evil""#);
        let head = a[..start].replacen("</soapenv:Header>", &format!("{real}</soapenv:Header>"), 1);
        format!("{head}{forged}</soapenv:Envelope>")
    });
    assert!(matches!(renamed.ends(), Err(Unfit::Later(_))));
}

// ---- XML ----

#[test]
fn the_canonical_text_is_the_one_of_libxml2() {
    // tests/data/c14n.xml, written by `xmllint --exc-c14n`.
    let before = include_str!("data/c14n.xml");
    let after = include_str!("data/c14n.canonical.xml");
    assert_eq!(
        Element::read(before).unwrap().canonical(&[]),
        after.trim_end_matches('\n')
    );
}

#[test]
fn xml_that_has_no_place_in_a_message() {
    let deep = format!("{}{}", "<a>".repeat(100), "</a>".repeat(100));
    for text in [
        "",
        "<a>",
        "<a/><b/>",
        "<a/>text",
        "<p:a/>",
        "<a x='1' x='2'/>",
        "<a xmlns:p='u' xmlns:q='u' p:x='1' q:x='2'/>",
        "<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;</a>",
        "<a>&e;</a>",
        "<?go now?><a/>",
        &deep,
    ] {
        assert_eq!(Element::read(text), None, "{text}");
    }
}

// ---- through the service ----

type TestApp = App<LocalKey, MemoryStore>;

fn app(ids: StateId) -> TestApp {
    let set =
        RuleSet::from_toml(&std::fs::read_to_string("../../rules/alpha.toml").unwrap()).unwrap();
    assert!(
        !set.verification.state_id.value,
        "off until the owner says so"
    );
    let settings = Settings {
        audience: Audience([7; 32]),
        issuer: IssuerId(0),
        rules: Rules::from_set(&set, None).unwrap(),
        payment: Payment::Off,
        allow_name_change: true,
    };
    let key = LocalKey::from_secret(&[1; 32]).unwrap();
    let service = Service::new(settings, key, vec![], &[2; 32], MemoryStore::default());
    App::new(service, false, None).with_state_id(ids)
}
fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}
fn device(n: u8) -> DeviceKey {
    DeviceKey::Ed25519(key(n).verifying_key().to_bytes())
}
fn wish(by: u8, whom: u8, at: u64) -> Value {
    let account = account_of(&device(whom));
    let said = challenge(START_TAG, &[7; 32], &account, at);
    json!({
        "ask": { "account": hex(&account) }, "way": "wallet",
        "signed": {
            "key": hex(&device(by).to_bytes()), "at": at,
            "signature": hex(&key(by).sign(&said).to_bytes()),
        },
    })
}
fn post(url: &str, body: &str, kind: &str) -> (u16, String) {
    let sent = ureq::post(url).set("content-type", kind).send_string(body);
    match sent {
        Ok(a) | Err(ureq::Error::Status(_, a)) => (a.status(), a.into_string().unwrap()),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn a_claim_by_way_of_the_wallet_over_http() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let land = Land::new();
    // The made-up certificates hold around NOW; only meaningful then.
    let holds = (NOW - DAY..NOW + 90 * DAY).contains(&now);
    let server = Server::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let app = app(wallets_at(&land, now));
    std::thread::spawn(move || server.serve(&app));
    let json = |path: &str, body: &Value| {
        let (status, text) = post(
            &format!("{base}{path}"),
            &body.to_string(),
            "application/json",
        );
        (status, serde_json::from_str::<Value>(&text).unwrap())
    };

    let (status, _) = json("/v1/state-id/start", &wish(2, 1, now));
    assert_eq!(status, 403, "nobody asks in the name of somebody else");
    let (status, _) = json("/v1/state-id/start", &wish(1, 1, now - 3600));
    assert_eq!(status, 403);
    let (status, opened) = json("/v1/state-id/start", &wish(1, 1, now));
    assert_eq!(status, 200, "{opened}");
    let link = opened["url"].as_str().unwrap();
    let path = link
        .split("question%2F")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    let form = "application/x-www-form-urlencoded";

    let (status, text) = post(
        &format!("{base}/v1/wallet/question/{path}"),
        "wallet_nonce=a%2Bb",
        form,
    );
    assert_eq!(status, 200);
    let question: Value =
        serde_json::from_slice(&unb64(text.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(question["wallet_nonce"], "a+b");
    let shape = Shape {
        at: now,
        from: now - DAY,
        until: now + DAY,
        ..Shape::default()
    };
    let sealed = shown(
        &question,
        "pid-text",
        &as_text(&land, &shape, &question, |_, _| {}),
    );
    let answer = format!("{base}/v1/wallet/answer/{path}");
    assert_eq!(post(&answer, "nothing=1", form).0, 400);
    assert_eq!(post(&answer, "response=rubbish", form).0, 400);
    let (status, text) = post(&answer, &format!("response={sealed}"), form);
    assert_eq!(status, 200);
    let to: Value = serde_json::from_str(&text).unwrap();
    let shown = word(to["redirect_uri"].as_str().unwrap());

    let me = json!({ "account": hex(&account_of(&device(1))) });
    let ask =
        |word: &str| json!({ "ask": me, "check": opened["check"], "word": word, "before": false });
    assert_eq!(json("/v1/state-id/result", &ask("no")).0, 404);
    // the question about a former account belongs to it
    let mut short = ask(&shown);
    short.as_object_mut().unwrap().remove("before");
    assert_eq!(json("/v1/state-id/result", &short).0, 400);
    let (status, claim) = json("/v1/state-id/result", &ask(&shown));
    if holds {
        assert_eq!(status, 200, "{claim}");
        assert!(
            claim["claim"].is_string() || claim["signature"].is_string(),
            "{claim}"
        );
    }
    assert_eq!(post(&format!("{base}/v1/eid/token/x"), "", form).0, 404);
}

#[test]
fn a_person_reads_like_from_every_other_check() {
    let claims = Claims {
        family: " Müller-Lüdenscheidt ".into(),
        given: "Jürgen O’Neil".into(),
        born: "1950-01-01".into(),
        status: None,
        lives: None,
    };
    assert!(claims.person().is_ok());
}
