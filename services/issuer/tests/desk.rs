// SPDX-License-Identifier: AGPL-3.0-only
//! The front desk (ADR 0056): a check made while the identity service was
//! off. First with a desk played by the test – every way a packet can be
//! wrong –, then through the real one (`services/desk`, PHP), and the
//! vectors the app's side is tested with.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};

use capita_face::live::Step;
use capita_issuer::desk::{
    ask_hash, Desk, DeskConfig, Envelope, QueueRules, Signed, ANSWER_LABEL, PACKET_INFO, STAMP_TAG,
    STEPS_TAG, TICKET_TAG, WORD_TAG,
};
use capita_issuer::store::Store;
use capita_issuer::{hex, unhex};
use common::*;
use ed25519_dalek::{Signature, SigningKey, VerifyingKey};
use hpke_rs::hpke_types::{AeadAlgorithm, KdfAlgorithm, KemAlgorithm};
use hpke_rs::prelude::*;
use hpke_rs::rustcrypto::HpkeRustCrypto;
use openssl::symm::{decrypt_aead, Cipher};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const ACCOUNT: &str = "0101010101010101010101010101010101010101010101010101010101010101";
const OTHER: &str = "0202020202020202020202020202020202020202020202020202020202020202";
const BLIND: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const SESSION: &str = "00112233445566778899aabbccddeeff";
const DAY: u64 = 86_400;

fn rules() -> QueueRules {
    QueueRules {
        wait: 7 * DAY,
        answer_kept: 30 * DAY,
        most: 500,
        per_address: 20,
    }
}

/// The identity service's side, for the desk with the key `desk` at `url`.
fn open(name: &str, url: &str, desk: &str, now: u64) -> Desk {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-desk"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("seal"), "44".repeat(32)).unwrap();
    std::fs::write(folder.join("call"), "55".repeat(32)).unwrap();
    Desk::open_desk(
        &DeskConfig {
            url: url.into(),
            key: desk.into(),
            seal_seed_file: folder.join("seal"),
            call_seed_file: folder.join("call"),
            journal: folder.join("journal"),
            every_secs: 60,
        },
        rules(),
        now,
    )
    .unwrap()
}

fn fresh(name: &str, url: &str, desk: &str) -> Desk {
    let _ = std::fs::remove_dir_all(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-desk")),
    );
    open(name, url, desk, NOW)
}

/// Seals as the phone does; answers the packet and the key of the answer.
fn seal(to: &[u8], ticket: &str, inside: &Value) -> (Vec<u8>, [u8; 32]) {
    let mut hpke = Hpke::<HpkeRustCrypto>::new(
        HpkeMode::Base,
        KemAlgorithm::DhKemP256,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::Aes256Gcm,
    );
    let (mut packet, mut context) = hpke
        .setup_sender(
            &HpkePublicKey::new(to.to_vec()),
            PACKET_INFO,
            None,
            None,
            None,
        )
        .unwrap();
    let key = context
        .export(ANSWER_LABEL, 32)
        .unwrap()
        .try_into()
        .unwrap();
    packet.extend(
        context
            .seal(ticket.as_bytes(), inside.to_string().as_bytes())
            .unwrap(),
    );
    (packet, key)
}

/// Opens an answer as the phone does.
fn unseal(key: &[u8; 32], session: &str, sealed: &str) -> (u64, Value) {
    let bytes = unb64(sealed);
    let (nonce, rest) = bytes.split_at(12);
    let (body, tag) = rest.split_at(rest.len() - 16);
    let plain = decrypt_aead(
        Cipher::aes_256_gcm(),
        key,
        Some(nonce),
        session.as_bytes(),
        body,
        tag,
    )
    .unwrap();
    assert_eq!(plain.len() % 2048, 0, "the length tells nothing");
    let answer: Value = serde_json::from_slice(&plain).unwrap();
    (answer["status"].as_u64().unwrap(), answer["body"].clone())
}

/// A desk played by the test, and how the one check through it went.
struct Play {
    key: SigningKey,
    /// Seconds from the ticket to the steps, and from the steps to arrival.
    steps_after: u64,
    packet_after: u64,
    /// The account the ticket's hash is for.
    ticket_for: &'static str,
    session: &'static str,
    /// Another packet's bytes under this packet's stamp.
    stamp_other: bool,
    likeness: f32,
    /// The steps the desk signs; the phone does the usual three.
    steps: Option<&'static str>,
}

impl Default for Play {
    fn default() -> Self {
        Self {
            key: SigningKey::from_bytes(&[6; 32]),
            steps_after: 60,
            packet_after: 30,
            ticket_for: ACCOUNT,
            session: SESSION,
            stamp_other: false,
            likeness: 0.71,
            steps: Some("left,blink,up"),
        }
    }
}

impl Play {
    fn public(&self) -> String {
        hex(self.key.verifying_key().as_bytes())
    }

    /// A whole check of [`ACCOUNT`], begun at `at`.
    fn check(&self, maker: &Maker, to: &[u8], at: u64) -> (Envelope, [u8; 32]) {
        let nonce = [9u8; 32];
        let (key, chain) = maker.phone(&nonce);
        let phone = Phone {
            session: self.session.into(),
            nonce,
            chip_nonce: vec![8; 8],
            key,
            chain,
        };
        let ask = |account: &str| json!({ "account": account }).to_string();
        let ticket = Signed::new(
            TICKET_TAG,
            &json!({
                "session": self.session, "nonce": b64(&nonce), "chipNonce": b64(&[8; 8]),
                "ask": ask_hash(BLIND, &ask(self.ticket_for)), "at": at,
            }),
            &self.key,
        );
        let steps = Step::parse("left,blink,up").unwrap();
        let asked = self.steps.map(|steps| {
            Signed::new(
                STEPS_TAG,
                &json!({ "session": self.session, "steps": steps, "at": at + self.steps_after }),
                &self.key,
            )
        });
        let mut outcome = passing(&steps);
        outcome.likeness = Some(self.likeness);
        let inside = json!({
            "ask": ask(ACCOUNT), "blind": BLIND, "before": false,
            "finish": finish(&phone, &steps, &outcome, &outcome, DG2),
        });
        let (sealed, answer) = seal(to, &ticket.text, &inside);
        let stamped: &[u8] = if self.stamp_other { b"other" } else { &sealed };
        let stamp = Signed::new(
            STAMP_TAG,
            &json!({
                "session": self.session, "packet": hex(&Sha256::digest(stamped)),
                "at": at + self.steps_after + self.packet_after,
            }),
            &self.key,
        );
        let envelope = Envelope {
            session: self.session.into(),
            ticket,
            steps: asked,
            sealed: b64(&sealed),
            stamp,
        };
        (envelope, answer)
    }
}

const NOWHERE: &str = "http://127.0.0.1:1/";

#[test]
fn a_check_made_while_the_service_was_off_is_judged_later_and_once() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-pass");
    let play = Play::default();
    let desk = fresh("pass", NOWHERE, &play.public());
    // sent at midnight, judged ten hours later
    let (envelope, key) = play.check(&maker, desk.seal_key(), NOW - 36_000);
    let sealed = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
    let (status, claim) = unseal(&key, SESSION, &sealed);
    assert_eq!(status, 200, "{claim}");
    assert_eq!(claim["call"], "credential.present");
    assert_eq!(claim["claim"]["subject"], format!("0x{ACCOUNT}"));
    assert_eq!(claim["claim"]["born"], "1974-08-12");
    let kept = app
        .with_service(|s| s.store().by_account(ACCOUNT))
        .flatten()
        .unwrap();
    assert_eq!(kept.proof, "document-phone");

    // the answer got lost: the same packet gets the very same answer
    assert_eq!(
        desk.judge(&app, &envelope, NOW + 60).unwrap().as_deref(),
        Some(sealed.as_str())
    );
    // another packet of the same session is never judged – also not after
    // the service started again
    let (second, _) = play.check(&maker, desk.seal_key(), NOW - 36_000);
    assert_eq!(desk.judge(&app, &second, NOW).unwrap(), None);
    drop(desk);
    let desk = open("pass", NOWHERE, &play.public(), NOW + DAY);
    assert_eq!(desk.judge(&app, &second, NOW).unwrap(), None);
    assert_eq!(desk.judge(&app, &envelope, NOW).unwrap(), Some(sealed));
    // the journal forgets only what is far too old to be judged at all
    drop(desk);
    let desk = open("pass", NOWHERE, &play.public(), NOW + 10 * DAY);
    let late = desk
        .judge(&app, &envelope, NOW + 10 * DAY)
        .unwrap()
        .unwrap();
    assert_eq!(unseal(&key, SESSION, &late).1["error"], "desk");
}

#[test]
fn what_does_not_belong_together_is_refused() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-refuse");
    let good = Play::default();
    let refused = |name: &str, play: &Play, at: u64| {
        let desk = fresh(&format!("refuse-{name}"), NOWHERE, &good.public());
        let (envelope, key) = play.check(&maker, desk.seal_key(), at);
        desk.judge(&app, &envelope, NOW)
            .unwrap()
            .map(|sealed| unseal(&key, SESSION, &sealed))
    };
    // answered: what a person's own phone could cause
    for (name, play, at, words) in [
        (
            "slow",
            Play {
                packet_after: 181,
                ..Play::default()
            },
            NOW - 1000,
            "steps were asked for too long ago",
        ),
        (
            "long",
            Play {
                steps_after: 890,
                ..Play::default()
            },
            NOW - 1000,
            "took too long",
        ),
        ("old", Play::default(), NOW - 9 * DAY, "waited too long"),
        ("future", Play::default(), NOW + 900, "waited too long"),
        (
            "account",
            Play {
                ticket_for: OTHER,
                ..Play::default()
            },
            NOW - 1000,
            "for another request",
        ),
    ] {
        let (status, body) = refused(name, &play, at).unwrap();
        assert_eq!(status, 422, "{name}");
        assert_eq!(body["error"], "desk", "{name}");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains(words), "{name}: {message}");
    }
    // dropped: what only a broken or foreign desk could hand over
    let foreign = Play {
        key: SigningKey::from_bytes(&[7; 32]),
        ..Play::default()
    };
    assert_eq!(refused("foreign", &foreign, NOW - 1000), None);
    let swapped = Play {
        stamp_other: true,
        ..Play::default()
    };
    assert_eq!(refused("swapped", &swapped, NOW - 1000), None);
    // sealed to somebody else
    let desk = fresh("refuse-key", NOWHERE, &good.public());
    let mine = Hpke::<HpkeRustCrypto>::new(
        HpkeMode::Base,
        KemAlgorithm::DhKemP256,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::Aes256Gcm,
    )
    .derive_key_pair(&[1; 32])
    .unwrap();
    let (envelope, _) = good.check(&maker, mine.public_key().as_slice(), NOW - 1000);
    assert_eq!(desk.judge(&app, &envelope, NOW).unwrap(), None);
    // nobody was verified by any of it
    assert_eq!(
        app.with_service(|s| s.store().by_account(ACCOUNT)),
        Some(None)
    );
}

#[test]
fn the_same_checks_decide_and_a_failed_face_may_try_again() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-face");
    let play = Play {
        likeness: 0.2,
        ..Play::default()
    };
    let desk = fresh("face", NOWHERE, &play.public());
    let (envelope, key) = play.check(&maker, desk.seal_key(), NOW - 1000);
    let sealed = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
    let (status, body) = unseal(&key, SESSION, &sealed);
    assert_eq!((status, &body["error"]), (422, &json!("face")));
    assert_eq!(body["retry"], true);
    // a phone nobody vouches for
    let stranger = Maker::new();
    let play = Play {
        session: "ffeeddccbbaa99887766554433221100",
        ..Play::default()
    };
    let (envelope, key) = play.check(&stranger, desk.seal_key(), NOW - 1000);
    let sealed = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
    assert_eq!(unseal(&key, play.session, &sealed).1["error"], "phone");
}

#[test]
fn a_check_without_the_steps_the_rules_ask_for_is_refused() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-steps");
    for steps in [
        None,
        Some("left"),
        Some("left,up"),
        Some("left,blink,up,down"),
    ] {
        let play = Play {
            steps,
            ..Play::default()
        };
        let desk = fresh("steps", NOWHERE, &play.public());
        let (envelope, key) = play.check(&maker, desk.seal_key(), NOW - 1000);
        let sealed = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
        let (status, body) = unseal(&key, SESSION, &sealed);
        assert_eq!(
            (status, &body["error"]),
            (409, &json!("session")),
            "{steps:?}"
        );
    }
}

/// The desk gives an old packet a new ticket, long after the journal forgot
/// the session: it does not open, the ticket is bound into it.
#[test]
fn an_old_packet_does_not_open_under_a_new_ticket() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-ticket");
    let play = Play::default();
    let desk = fresh("ticket", NOWHERE, &play.public());
    let (old, _) = play.check(&maker, desk.seal_key(), NOW - 20 * DAY);
    let (new, _) = play.check(&maker, desk.seal_key(), NOW - 1000);
    let stamp = Signed::new(
        STAMP_TAG,
        &json!({
            "session": SESSION, "packet": hex(&Sha256::digest(unb64(&old.sealed))),
            "at": NOW - 910,
        }),
        &play.key,
    );
    let again = Envelope {
        sealed: old.sealed,
        stamp,
        ..new
    };
    assert_eq!(desk.judge(&app, &again, NOW).unwrap(), None);
}

/// A packet that makes the service repeat a long text gets a short answer:
/// ten of them must fit into one call to the desk.
#[test]
fn no_packet_gets_a_long_answer() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-long");
    let play = Play::default();
    let long = "x".repeat(100_000);
    let asks = json!({ long.clone(): 1 }).to_string();
    for (name, ask, inside) in [
        ("field", String::new(), json!({ long.clone(): 1 })),
        (
            "ask",
            asks.clone(),
            json!({ "ask": asks, "blind": BLIND, "before": false, "finish": {} }),
        ),
    ] {
        let desk = fresh(&format!("long-{name}"), NOWHERE, &play.public());
        let (mut envelope, _) = play.check(&maker, desk.seal_key(), NOW - 1000);
        let mut inside = inside;
        if name == "ask" {
            let mut ticket: Value = serde_json::from_str(&envelope.ticket.text).unwrap();
            ticket["ask"] = json!(ask_hash(BLIND, &ask));
            envelope.ticket = Signed::new(TICKET_TAG, &ticket, &play.key);
            let b64 = "AQ==";
            inside["finish"] = json!({
                "session": SESSION, "sod": b64, "dg1": b64, "phone": { "kind": "x" },
            });
        }
        let (sealed, key) = seal(desk.seal_key(), &envelope.ticket.text, &inside);
        envelope.stamp = Signed::new(
            STAMP_TAG,
            &json!({ "session": SESSION, "packet": hex(&Sha256::digest(&sealed)), "at": NOW - 910 }),
            &play.key,
        );
        envelope.sealed = b64(&sealed);
        let answer = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
        assert!(answer.len() < 12_000, "{name}: {}", answer.len());
        let (status, body) = unseal(&key, SESSION, &answer);
        assert!((400..500).contains(&status), "{name}: {body}");
    }
}

/// The power fails after the claim was written down and before the journal
/// was: judged again, the same check gets its answer, a paid one too.
#[test]
fn a_power_cut_costs_nobody_the_answer() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-power");
    let play = Play::default();
    let desk = fresh("power", NOWHERE, &play.public());
    let (envelope, key) = play.check(&maker, desk.seal_key(), NOW - 1000);
    let first = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
    drop(desk);
    // half a line is all that reached the disk
    let journal = Path::new(env!("CARGO_TARGET_TMPDIR")).join("power-desk/journal");
    let text = std::fs::read_to_string(&journal).unwrap();
    std::fs::write(&journal, &text[..text.len() / 2]).unwrap();
    let desk = open("power", NOWHERE, &play.public(), NOW + 60);
    let second = desk.judge(&app, &envelope, NOW + 60).unwrap().unwrap();
    let (a, b) = (
        unseal(&key, SESSION, &first),
        unseal(&key, SESSION, &second),
    );
    assert_eq!((a.0, b.0), (200, 200), "{b:?}");
    assert_eq!(a.1["call"], b.1["call"]);
    assert_eq!(a.1["claim"]["subjectRef"], b.1["claim"]["subjectRef"]);
    // and what it wrote then is whole again
    drop(desk);
    let desk = open("power", NOWHERE, &play.public(), NOW + 120);
    assert_eq!(
        desk.judge(&app, &envelope, NOW + 120).unwrap(),
        Some(second)
    );
}

#[test]
fn what_cannot_be_judged_now_stays_and_does_not_use_up_the_session() {
    let maker = Maker::new();
    let set = rule_set(&|s| s);
    let play = Play::default();
    let desk = fresh("later", NOWHERE, &play.public());
    let (envelope, key) = play.check(&maker, desk.seal_key(), NOW - 1000);
    // no document check loaded: as good as out of order
    let broken = without_document(&set);
    assert!(desk.judge(&broken, &envelope, NOW).is_err());
    let app = app(&maker, &set, "desk-later");
    let sealed = desk.judge(&app, &envelope, NOW).unwrap().unwrap();
    assert_eq!(unseal(&key, SESSION, &sealed).0, 200);
}

#[test]
fn the_services_word_is_signed_with_the_key_the_ledger_lists() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-word");
    let desk = fresh("word", NOWHERE, &Play::default().public());
    let word = desk.word(&app.info().1, NOW);
    assert_eq!(word["checks"], json!(["document"]));
    assert_eq!(word["queue"]["key"], hex(desk.seal_key()));
    assert_eq!(word["queue"]["until"], NOW + 7 * DAY);
    let (signed, public) = app
        .with_service(|s| (s.sign_word(&word), s.public_key()))
        .unwrap();
    let signature = Signature::from_bytes(&unhex(&signed.signature).unwrap().try_into().unwrap());
    let key = VerifyingKey::from_bytes(&public).unwrap();
    key.verify_strict(format!("{WORD_TAG}{}", signed.text).as_bytes(), &signature)
        .unwrap();
}

// ---------------------------------------------------------------- the real desk

/// The PHP desk on a free port; ends with the test.
struct Php {
    child: Child,
    url: String,
}

impl Drop for Php {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts `services/desk`; `None` where there is no PHP (never in CI).
fn php(name: &str, caller: &str, models: &str) -> Option<Php> {
    let program = std::env::var("CAPITA_PHP").unwrap_or_else(|_| "php".into());
    let found = Command::new(&program)
        .arg("-v")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        assert!(std::env::var_os("CI").is_none(), "CI has PHP");
        eprintln!("no PHP here: the front desk itself is not tested (CAPITA_PHP names one)");
        return None;
    }
    let folder = dir(name);
    let config = folder.join("config.php");
    std::fs::write(
        &config,
        format!(
            "<?php return ['data' => '{0}/data', 'caller' => '{caller}', 'models' => '{models}'];",
            folder.display()
        ),
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../desk")
        .canonicalize()
        .unwrap();
    let child = Command::new(&program)
        .args(["-S", &format!("127.0.0.1:{port}"), "-t"])
        .arg(&root)
        .arg(root.join("index.php"))
        .env("CAPITA_DESK_CONFIG", &config)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let php = Php {
        child,
        url: format!("http://127.0.0.1:{port}"),
    };
    for _ in 0..200 {
        if ureq::get(&format!("{}/v1/desk/key", php.url))
            .call()
            .is_ok()
        {
            return Some(php);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("the front desk did not start");
}

fn ask(url: &str, path: &str, body: &Value) -> (u16, Value) {
    match ureq::post(&format!("{url}{path}")).send_json(body) {
        Ok(r) | Err(ureq::Error::Status(_, r)) => {
            (r.status(), r.into_json().unwrap_or(Value::Null))
        }
        Err(e) => panic!("{path}: {e}"),
    }
}

fn get(url: &str, path: &str) -> (u16, Value) {
    match ureq::get(&format!("{url}{path}")).call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => {
            (r.status(), r.into_json().unwrap_or(Value::Null))
        }
        Err(e) => panic!("{path}: {e}"),
    }
}

/// The test document is long expired by the clock the PHP desk goes by, so
/// here the whole way ends in the answer "expired" – judged by the service,
/// sealed, fetched and opened by the phone.
#[test]
fn a_check_goes_through_the_real_desk_and_its_answer_comes_back() {
    let caller = hex(SigningKey::from_bytes(&[0x55; 32])
        .verifying_key()
        .as_bytes());
    let Some(php) = php("desk-of-php", &caller, "/nowhere") else {
        return;
    };
    let url = &php.url;
    let now = capita_issuer::http::now;
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "desk-php");
    let (_, key) = get(url, "/v1/desk/key");
    let _ = std::fs::remove_dir_all(Path::new(env!("CARGO_TARGET_TMPDIR")).join("real-desk"));
    let desk = open("real", url, key["key"].as_str().unwrap(), now());

    // before the service ever called, the desk is closed
    assert_eq!(get(url, "/v1/info").0, 503);
    assert_eq!(ask(url, "/v1/desk/start", &json!({ "ask": "00" })).0, 503);
    let round = desk.round(&app, now).unwrap();
    assert_eq!((round.judged, round.left), (0, 0));

    // the phone reads the service's word and checks who signed it
    let (status, info) = get(url, "/v1/info");
    assert_eq!(status, 200, "{info}");
    let public = app.with_service(|s| s.public_key()).unwrap();
    let text = info["signed"]["text"].as_str().unwrap();
    let signature = unhex(info["signed"]["signature"].as_str().unwrap()).unwrap();
    VerifyingKey::from_bytes(&public)
        .unwrap()
        .verify_strict(
            format!("{WORD_TAG}{text}").as_bytes(),
            &Signature::from_bytes(&signature.try_into().unwrap()),
        )
        .unwrap();
    let word: Value = serde_json::from_str(text).unwrap();
    let to = unhex(word["queue"]["key"].as_str().unwrap()).unwrap();

    // ticket, steps, packet
    let request = json!({ "account": ACCOUNT }).to_string();
    let hash = ask_hash(BLIND, &request);
    let (status, start) = ask(url, "/v1/desk/start", &json!({ "ask": hash }));
    assert_eq!(status, 200, "{start}");
    assert!(!start.to_string().contains(ACCOUNT));
    let session = start["session"].as_str().unwrap().to_owned();
    let nonce: [u8; 32] = unb64(start["nonce"].as_str().unwrap()).try_into().unwrap();
    let (key, chain) = maker.phone(&nonce);
    let phone = Phone {
        session: session.clone(),
        nonce,
        chip_nonce: unb64(start["chipNonce"].as_str().unwrap()),
        key,
        chain,
    };
    let ticket = &start["ticket"];
    let mut asked = Value::Null;
    for _ in 0..12 {
        asked = ask(url, "/v1/desk/moves", &json!({ "ticket": ticket })).1;
        let words: Vec<&str> = asked["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap())
            .collect();
        assert_eq!(words.len(), 3);
        assert_eq!(words.iter().filter(|w| **w == "blink").count(), 1);
        let turns: Vec<_> = words.iter().filter(|w| **w != "blink").collect();
        assert_ne!(turns[0], turns[1]);
        assert!(Step::parse(&words.join(",")).is_some());
    }
    let words: Vec<&str> = asked["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    let steps = Step::parse(&words.join(",")).unwrap();
    let good = passing(&steps);
    let inside = json!({
        "ask": request, "blind": BLIND, "before": false,
        "finish": finish(&phone, &steps, &good, &good, DG2),
    });
    let (sealed, answer_key) = seal(&to, ticket["text"].as_str().unwrap(), &inside);
    let put = json!({ "ticket": ticket, "steps": asked["signed"], "sealed": b64(&sealed) });
    // a changed ticket is no ticket
    let mut forged = put.clone();
    forged["ticket"]["text"] = json!(ticket["text"].as_str().unwrap().replace(&session, SESSION));
    assert_eq!(ask(url, "/v1/desk/put", &forged).0, 403);
    let (status, taken) = ask(url, "/v1/desk/put", &put);
    assert_eq!(status, 200, "{taken}");
    assert_eq!(
        ask(url, "/v1/desk/put", &put).0,
        409,
        "one packet per ticket"
    );
    let fetch = json!({ "session": session });
    assert_eq!(ask(url, "/v1/desk/answer", &fetch).1["state"], "waiting");

    // nobody but the service fetches
    let stranger = Signed::new(
        capita_issuer::desk::CALL_TAG,
        &json!({ "desk": "", "at": now(), "word": null, "answers": [], "skip": [] }),
        &SigningKey::from_bytes(&[1; 32]),
    );
    let (status, _) = ask(
        url,
        "/v1/desk/call",
        &serde_json::to_value(stranger).unwrap(),
    );
    assert_eq!(status, 403);
    let round = desk.round(&app, now).unwrap();
    assert_eq!((round.judged, round.left), (1, 0));

    // the packet is gone, the answer is there and only the phone can read it
    let (_, done) = ask(url, "/v1/desk/answer", &fetch);
    assert_eq!(done["state"], "done");
    let (status, body) = unseal(&answer_key, &session, done["sealed"].as_str().unwrap());
    assert_eq!((status, &body["error"]), (422, &json!("expired")), "{body}");
    let bye = json!({ "session": session, "done": true });
    assert_eq!(ask(url, "/v1/desk/answer", &bye).1["state"], "done");
    assert_eq!(ask(url, "/v1/desk/answer", &fetch).1["state"], "gone");
    // sent once more within its fifteen minutes: taken in, never judged
    assert_eq!(ask(url, "/v1/desk/put", &put).0, 200);
    let round = desk.round(&app, now).unwrap();
    assert_eq!((round.judged, round.left), (1, 0));

    // the hand-over box between two devices
    let word = json!({ "box": SESSION, "slot": "claim", "data": "{}" });
    assert_eq!(ask(url, "/v1/relay/put", &word), (200, json!({})));
    let take = json!({ "box": SESSION, "slot": "claim" });
    assert_eq!(ask(url, "/v1/relay/take", &take).1["data"], "{}");
    assert_eq!(ask(url, "/v1/relay/take", &take).1["data"], Value::Null);
    let line = json!({ "box": format!("{SESSION}\n"), "slot": "claim", "data": "{}" });
    assert_eq!(ask(url, "/v1/relay/put", &line).0, 400);
    let long = json!({ "box": SESSION, "slot": "claim", "data": "x".repeat(5000) });
    assert_eq!(ask(url, "/v1/relay/put", &long).0, 400);

    // one connection may leave twenty checks a day; two are counted already
    for n in 0..19 {
        let (_, start) = ask(url, "/v1/desk/start", &json!({ "ask": hash }));
        let packet = json!({ "ticket": start["ticket"], "steps": null, "sealed": b64(&[n; 100]) });
        let status = ask(url, "/v1/desk/put", &packet).0;
        assert_eq!(status, if n < 18 { 200 } else { 429 }, "{n}");
    }
    let round = desk.round(&app, now).unwrap();
    assert_eq!((round.judged, round.left), (18, 0), "junk is cleared away");
}

// ---------------------------------------------------------------- vectors for the app

/// What the app seals with a fixed key is opened here, and what is answered
/// here is opened there. `app/tests/desk-vectors.json`, written by
/// `CAPITA_WRITE_VECTORS=1 node --test app/tests/desk.test.mjs`.
#[test]
fn the_apps_packets_are_opened() {
    let v: Value =
        serde_json::from_str(include_str!("../../../app/tests/desk-vectors.json")).unwrap();
    let text = |name: &str| v[name].as_str().unwrap();
    let desk = fresh("vectors", NOWHERE, &Play::default().public());
    assert_eq!(hex(desk.seal_key()), text("sealKey"));
    let hpke = Hpke::<HpkeRustCrypto>::new(
        HpkeMode::Base,
        KemAlgorithm::DhKemP256,
        KdfAlgorithm::HkdfSha256,
        AeadAlgorithm::Aes256Gcm,
    );
    let pair = hpke.derive_key_pair(&[0x44; 32]).unwrap();
    let packet = unb64(text("sealed"));
    let (enc, body) = packet.split_at(65);
    let mut context = hpke
        .setup_receiver(enc, pair.private_key(), PACKET_INFO, None, None, None)
        .unwrap();
    assert_eq!(
        hex(&context.export(ANSWER_LABEL, 32).unwrap()),
        text("answerKey")
    );
    let plain = context.open(text("ticket").as_bytes(), body).unwrap();
    assert_eq!(String::from_utf8(plain).unwrap().trim_end(), text("plain"));
    assert_eq!(ask_hash(text("blind"), text("ask")), text("askHash"));
    let key: [u8; 32] = unhex(text("answerKey")).unwrap().try_into().unwrap();
    let (status, body) = unseal(&key, text("session"), text("answer"));
    assert_eq!(
        (status, body),
        (200, json!({ "call": "credential.present" }))
    );
}
