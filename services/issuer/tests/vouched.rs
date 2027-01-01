// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! People without any document (ADR 0195), end to end through the HTTP
//! interface: a helper's phone with an attested key films a face; the face
//! alone says whether somebody is there already. No face of a real person is
//! part of these tests.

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

use capita_face::embed::Print;
use capita_face::outcome::{print_to_bytes, request_digest, Request as DigestV2};
use capita_issuer::dedup::{DedupKey, MemoryFaceStore, Verdict};
use capita_issuer::didit::challenge;
use capita_issuer::hex;
use capita_issuer::http::App;
use capita_issuer::store::{MemoryStore, Store};
use capita_issuer::vouched::{helper_tag, Helpers, VouchedConfig, VIA_VOUCHED};
use capita_keys::encoding::account_of;
use capita_keys::types::DeviceKey;
use capita_mrtd::digests::GroupDigests;
use capita_person_key::LocalKey;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

use common::*;

type TestApp = App<LocalKey, MemoryStore>;

const HELPER: u8 = 61;
const ANN: [u8; 32] = [1; 32];
const BEN: [u8; 32] = [2; 32];
const BORN: &str = "1950-03-04";

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn device(n: u8) -> DeviceKey {
    DeviceKey::Ed25519(key(n).verifying_key().to_bytes())
}

fn account(n: u8) -> String {
    hex(&account_of(&device(n)))
}

fn on(s: String) -> String {
    let set = |s: String, key: &str| {
        let off = format!("[{key}]\nvalue = false");
        assert!(s.contains(&off), "{off}");
        s.replacen(&off, &format!("[{key}]\nvalue = true"), 1)
    };
    set(set(s, "identity.face_dedup"), "vouching.on")
}

fn service(maker: &Maker, name: &str) -> TestApp {
    let set = rule_set(&|s| on(s));
    app_with_faces(maker, &set, name, MemoryFaceStore::default()).with_helpers(
        Helpers::load(&VouchedConfig {
            helpers: vec![account(HELPER)],
            sites: vec![],
        })
        .unwrap(),
    )
}

fn open(app: &TestApp, maker: &Maker, who: [u8; 32], born: &str) -> Phone {
    let body = json!({ "account": hex(&who), "helper": account(HELPER), "born": born });
    let (status, s) = post(app, "/v1/vouched/start", &body);
    assert_eq!(status, 200, "{s}");
    let nonce: [u8; 32] = unb64(s["nonce"].as_str().unwrap()).try_into().unwrap();
    let (key, chain) = maker.phone(&nonce);
    Phone {
        session: s["session"].as_str().unwrap().to_owned(),
        nonce,
        chip_nonce: unb64(s["chipNonce"].as_str().unwrap()),
        key,
        chain,
    }
}

/// The word of the account of `by` for the check `session` on the phone of
/// `helper`.
fn word(by: u8, helper: u8, session: &str) -> Value {
    let said = challenge(
        &helper_tag(session),
        &[7; 32],
        &account_of(&device(helper)),
        NOW,
    );
    json!({
        "key": hex(&device(by).to_bytes()), "at": NOW,
        "signature": hex(&key(by).sign(&said).to_bytes()),
    })
}

/// The finish request; the phone signs `line` and `print`.
fn body(app: &TestApp, phone: &Phone, line: &str, print: &Print) -> Value {
    let (status, answer, steps) = steps(app, phone);
    assert_eq!(status, 200, "{answer}");
    let outcome = passing(&steps);
    let detector: [u8; 32] = capita_issuer::unhex_n(capita_face::DETECTOR_SHA256).unwrap();
    let recogniser: [u8; 32] = capita_issuer::unhex_n(capita_face::RECOGNISER_SHA256).unwrap();
    let digest = request_digest(&DigestV2 {
        nonce: &phone.nonce,
        session: &phone.session,
        sod: &[],
        dg1: line.as_bytes(),
        dg14: None,
        dg15: None,
        active: None,
        chip_authenticated: false,
        dg2: &GroupDigests::of(&[]),
        steps: &steps,
        detector: &detector,
        recogniser: &recogniser,
        outcome: &outcome,
        print: Some(print),
    });
    json!({
        "session": phone.session,
        "outcome": b64(&outcome.to_bytes()),
        "print": b64(&print_to_bytes(print)),
        "phone": {
            "kind": "android",
            "chain": phone.chain.iter().map(|c| b64(c)).collect::<Vec<_>>(),
            "signature": b64(&sign(&phone.key, &digest)),
        },
        "signed": word(HELPER, HELPER, &phone.session),
    })
}

/// The whole check of `who`, whose face is `print`.
fn check(app: &TestApp, maker: &Maker, who: [u8; 32], print: &Print) -> (u16, Value) {
    let phone = open(app, maker, who, BORN);
    let body = body(app, &phone, &format!("capita vouched v1 {BORN}"), print);
    post(app, "/v1/vouched/finish", &body)
}

/// A passport check of `who` on their own phone.
fn passport(app: &TestApp, maker: &Maker, who: [u8; 32], print: &Print) -> (u16, Value) {
    let phone = start(app, maker, &hex(&who));
    let (_, _, steps) = steps(app, &phone);
    let good = passing(&steps);
    post(
        app,
        "/v1/document/finish",
        &finish_with_print(&phone, &steps, &good, &good, DG2, Some(print), Some(print)),
    )
}

fn prints_without_a_document(app: &TestApp) -> usize {
    let group = DedupKey::from_secret(&FACES).unwrap();
    let group = group.vouched_group().unwrap();
    app.with_service(|s| s.dedup().unwrap().store().group(&group).unwrap().len())
        .unwrap()
}

#[test]
fn a_person_without_a_document_gets_a_claim_that_says_so() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-claim");
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert!(info["checks"]
        .as_array()
        .unwrap()
        .contains(&json!("vouched")));
    let (status, answer) = check(&app, &maker, ANN, &unit_print(0, 1));
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["call"], "credential.present");
    assert_eq!(answer["claim"]["level"], 1);
    assert_eq!(answer["claim"]["born"], BORN);
    // No name was asked, so no card for the chat.
    assert!(answer["nameCard"].is_null());
    let record = app
        .with_service(|s| s.store().by_account(&hex(&ANN)).unwrap())
        .unwrap();
    assert_eq!(record.proof, VIA_VOUCHED);
    assert_eq!(record.helper, Some(account(HELPER)));
    assert_eq!(prints_without_a_document(&app), 1);
    // A year later: the same face, the same person key.
    let (status, again) = check(&app, &maker, ANN, &unit_print(0, 1));
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["claim"]["subjectRef"], answer["claim"]["subjectRef"]);
    assert_eq!(prints_without_a_document(&app), 1);
    // Another face is not this person.
    let (status, other) = check(&app, &maker, ANN, &unit_print(4, 5));
    assert_eq!(
        (status, other["error"].as_str()),
        (422, Some("account-of-another-person")),
        "{other}"
    );
}

#[test]
fn one_face_gets_one_account() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-one");
    let face = unit_print(0, 1);
    let (_, first) = check(&app, &maker, ANN, &face);
    // The same face under a new account: a lost card, or a second account?
    let (status, asked) = check(&app, &maker, BEN, &face);
    assert_eq!(
        (status, asked["error"].as_str()),
        (409, Some("ask-before")),
        "{asked}"
    );
    let (status, moved) = post(
        &app,
        "/v1/before",
        &json!({ "question": asked["question"], "before": true }),
    );
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["call"], "credential.requestMove");
    assert_eq!(moved["from"], format!("0x{}", hex(&ANN)));
    assert_eq!(moved["claim"]["subjectRef"], first["claim"]["subjectRef"]);
    // Back on the old card: the same person. Whether the account ever moved
    // says the chain, which takes nobody back into an account they left.
    let (status, old) = check(&app, &maker, ANN, &face);
    assert_eq!(status, 200, "{old}");
    assert_eq!(old["claim"]["subjectRef"], first["claim"]["subjectRef"]);
    // It belongs to nobody new.
    let (status, old) = check(&app, &maker, ANN, &unit_print(4, 5));
    assert_eq!(
        (status, old["error"].as_str()),
        (422, Some("account-of-another-person")),
        "{old}"
    );
}

#[test]
fn who_says_there_was_no_account_waits_for_the_board() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-held");
    let face = unit_print(0, 1);
    assert_eq!(check(&app, &maker, ANN, &face).0, 200);
    let no = |asked: Value| {
        let word = json!({ "question": asked["question"], "before": false });
        post(&app, "/v1/before", &word)
    };
    let (status, held) = no(check(&app, &maker, BEN, &face).1);
    assert_eq!(
        (status, held["error"].as_str()),
        (409, Some("held")),
        "{held}"
    );
    // Trying again opens no second case.
    no(check(&app, &maker, BEN, &face).1);
    let cases = app
        .with_service(|s| s.dedup().unwrap().store().cases().unwrap())
        .unwrap();
    assert_eq!(cases.len(), 1);
    let person = app
        .with_service(|s| hex(&s.vouched_key(&BEN).unwrap()))
        .unwrap();
    assert_eq!(cases[0].person, person, "the board finds it by the account");
}

/// The board decides the one open case, as its command does.
fn decide(app: &TestApp, verdict: Verdict) {
    app.with_service_mut(|s| {
        let store = s.dedup_mut().unwrap().store_mut();
        let case = store.cases().unwrap()[0].id.clone();
        store.decide(&case, verdict, None, NOW).unwrap();
    });
}

/// What the service answers to somebody it asked for an account of earlier.
fn says(app: &TestApp, asked: &Value, before: bool) -> (u16, Value) {
    assert_eq!(asked["error"], "ask-before", "{asked}");
    let word = json!({ "question": asked["question"], "before": before });
    post(app, "/v1/before", &word)
}

#[test]
fn twins_pass_after_the_board_and_a_known_double_never() {
    let maker = Maker::new();
    let face = unit_print(0, 1);
    for with_passport in [false, true] {
        let asks = |app: &TestApp| {
            if with_passport {
                passport(app, &maker, BEN, &face)
            } else {
                check(app, &maker, BEN, &face)
            }
        };
        for verdict in [Verdict::Different, Verdict::Same] {
            let app = service(&maker, "vouched-board");
            let (_, twin) = check(&app, &maker, ANN, &face);
            let (_, held) = says(&app, &asks(&app).1, false);
            assert_eq!(held["error"], "held", "{held}");
            decide(&app, verdict);
            let (status, answer) = asks(&app);
            if verdict == Verdict::Same {
                let (status, answer) = says(&app, &answer, false);
                assert_eq!(status, 409, "{answer}");
                continue;
            }
            // Nobody asks the twin any more, so no word of theirs leads to
            // the account of the other one.
            assert_eq!(status, 200, "{answer}");
            assert_eq!(answer["call"], "credential.present");
            assert!(answer["claim"]["replaces"].is_null());
            assert_ne!(answer["claim"]["subjectRef"], twin["claim"]["subjectRef"]);
        }
    }
}

#[test]
fn somebody_with_a_passport_gets_no_second_account_without_it() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-second");
    let face = unit_print(0, 1);
    assert_eq!(passport(&app, &maker, ANN, &face).0, 200);
    // They name another birthday than the passport does.
    let (status, held) = check(&app, &maker, BEN, &face);
    assert_eq!(
        (status, held["error"].as_str()),
        (409, Some("held")),
        "{held}"
    );
    // Nor is the account with the passport renewed without it.
    let (status, answer) = check(&app, &maker, ANN, &face);
    assert_eq!(
        (status, answer["error"].as_str()),
        (422, Some("has-document")),
        "{answer}"
    );
}

#[test]
fn a_document_at_last_takes_over_the_account() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-document");
    let face = unit_print(0, 1);
    let (_, before) = check(&app, &maker, ANN, &face);
    // Somebody else's passport does not.
    let (status, other) = passport(&app, &maker, ANN, &unit_print(4, 5));
    assert_eq!(
        (status, other["error"].as_str()),
        (422, Some("account-of-another-person")),
        "{other}"
    );
    let (status, claim) = passport(&app, &maker, ANN, &face);
    assert_eq!(status, 200, "{claim}");
    assert_eq!(claim["call"], "credential.present");
    assert_eq!(claim["claim"]["level"], 2);
    assert_eq!(claim["claim"]["replaces"], before["claim"]["subjectRef"]);
    assert_eq!(prints_without_a_document(&app), 0);
    let (status, again) = passport(&app, &maker, ANN, &face);
    assert_eq!(status, 200, "{again}");
    // Said every time: the service never learns whether the first claim
    // reached the chain.
    assert_eq!(again["claim"]["replaces"], before["claim"]["subjectRef"]);
}

/// A claim that never reached the chain is no dead end: the next one says
/// the same, for a move, for the document, and back on the old card.
#[test]
fn a_claim_that_got_lost_is_made_out_again() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-lost-claim");
    let face = unit_print(0, 1);
    let (_, first) = check(&app, &maker, ANN, &face);
    let person = &first["claim"]["subjectRef"];
    // A new card, and back to the old one: the same person on both.
    let (_, asked) = check(&app, &maker, BEN, &face);
    assert_eq!(says(&app, &asked, true).1["claim"]["subjectRef"], *person);
    for who in [BEN, ANN, BEN] {
        let (status, again) = check(&app, &maker, who, &face);
        assert_eq!(status, 200, "{again}");
        assert_eq!(again["claim"]["subjectRef"], *person);
    }
    // A document on a third phone, and its claim is lost as well.
    let third = [3; 32];
    let (_, asked) = passport(&app, &maker, third, &face);
    let (_, lost) = says(&app, &asked, true);
    assert_eq!(lost["claim"]["replaces"], *person);
    let (status, again) = passport(&app, &maker, third, &face);
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["claim"]["subjectRef"], lost["claim"]["subjectRef"]);
    assert_eq!(again["claim"]["replaces"], *person);
}

/// Of two who look alike the board names the one it is.
#[test]
fn a_twin_with_a_new_card_gets_their_own_account() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-twin-moves");
    let face = unit_print(0, 1);
    check(&app, &maker, ANN, &face);
    says(&app, &check(&app, &maker, BEN, &face).1, false);
    decide(&app, Verdict::Different);
    let (_, twin) = check(&app, &maker, BEN, &face);
    let person = twin["claim"]["subjectRef"].as_str().unwrap().to_owned();
    // The twin's card is lost; on the new one both fit.
    let third = [3; 32];
    let (_, held) = check(&app, &maker, third, &face);
    assert_eq!(held["error"], "held", "{held}");
    app.with_service_mut(|s| {
        let store = s.dedup_mut().unwrap().store_mut();
        let case = store.cases().unwrap()[0].clone();
        assert_eq!(case.matches.len(), 2);
        let one = person.trim_start_matches("0x");
        // Which one: the board has to say.
        assert!(store.decide(&case.id, Verdict::Same, None, NOW).is_err());
        assert!(store
            .decide(&case.id, Verdict::Same, Some("00"), NOW)
            .is_err());
        store
            .decide(&case.id, Verdict::Same, Some(one), NOW)
            .unwrap()
            .unwrap();
    });
    let (_, asked) = check(&app, &maker, third, &face);
    let (status, moved) = says(&app, &asked, true);
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["call"], "credential.requestMove");
    assert_eq!(moved["claim"]["subjectRef"], person.as_str());
}

#[test]
fn a_document_on_a_phone_of_their_own_takes_over_the_account() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-own-phone");
    let face = unit_print(0, 1);
    let (_, before) = check(&app, &maker, ANN, &face);
    let (status, asked) = passport(&app, &maker, BEN, &face);
    assert_eq!(
        (status, asked["error"].as_str()),
        (409, Some("ask-before")),
        "{asked}"
    );
    let (status, moved) = post(
        &app,
        "/v1/before",
        &json!({ "question": asked["question"], "before": true }),
    );
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["call"], "credential.requestMove");
    assert_eq!(moved["claim"]["replaces"], before["claim"]["subjectRef"]);
    assert_eq!(moved["claim"]["level"], 2);
    assert_eq!(prints_without_a_document(&app), 0);
}

#[test]
fn what_a_helper_or_the_phone_did_not_sign_counts_for_nothing() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-signed");
    let face = unit_print(0, 1);
    let line = format!("capita vouched v1 {BORN}");
    // Another birthday than the phone signed.
    let phone = open(&app, &maker, ANN, "1950-03-05");
    let (status, answer) = post(
        &app,
        "/v1/vouched/finish",
        &body(&app, &phone, &line, &face),
    );
    assert_eq!(
        (status, answer["error"].as_str()),
        (422, Some("phone")),
        "{answer}"
    );
    // Another face than the phone signed.
    let phone = open(&app, &maker, ANN, BORN);
    let mut changed = body(&app, &phone, &line, &face);
    changed["print"] = json!(b64(&print_to_bytes(&unit_print(4, 5))));
    assert_eq!(post(&app, "/v1/vouched/finish", &changed).0, 422);
    // The word of somebody else, or for another check.
    let phone = open(&app, &maker, ANN, BORN);
    let good = body(&app, &phone, &line, &face);
    for signed in [
        word(62, HELPER, &phone.session),
        word(HELPER, HELPER, "another session"),
        word(62, 62, &phone.session),
    ] {
        let mut wrong = good.clone();
        wrong["signed"] = signed;
        let (status, answer) = post(&app, "/v1/vouched/finish", &wrong);
        assert_eq!(
            (status, answer["error"].as_str()),
            (403, Some("not-a-helper")),
            "{answer}"
        );
    }
    // The steps were not used up by that.
    assert_eq!(post(&app, "/v1/vouched/finish", &good).0, 200);
}

#[test]
fn who_may_start_it_and_for_whom() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-start");
    let start = |account: String, helper: String, born: &str| {
        let body = json!({ "account": account, "helper": helper, "born": born });
        post(&app, "/v1/vouched/start", &body)
    };
    assert_eq!(start(hex(&ANN), account(62), BORN).0, 403);
    assert_eq!(start(account(HELPER), account(HELPER), BORN).0, 400);
    assert_eq!(start(hex(&ANN), account(HELPER), "yesterday").0, 400);
    // A child has parents who do it.
    let phone = open(&app, &maker, ANN, "2020-01-01");
    let line = "capita vouched v1 2020-01-01";
    let (status, answer) = post(
        &app,
        "/v1/vouched/finish",
        &body(&app, &phone, line, &unit_print(0, 1)),
    );
    assert_eq!(answer["error"], "needs-parent", "{status} {answer}");
}

#[test]
fn a_session_serves_the_kind_of_check_it_was_opened_for() {
    let maker = Maker::new();
    let app = service(&maker, "vouched-kinds");
    let face = unit_print(0, 1);
    let phone = open(&app, &maker, ANN, BORN);
    let (_, _, drawn) = steps(&app, &phone);
    let good = passing(&drawn);
    let passport = finish_with_print(&phone, &drawn, &good, &good, DG2, Some(&face), Some(&face));
    let (status, answer) = post(&app, "/v1/document/finish", &passport);
    assert_eq!(
        (status, answer["error"].as_str()),
        (409, Some("session")),
        "{answer}"
    );
    let phone = start(&app, &maker, &hex(&ANN));
    let line = format!("capita vouched v1 {BORN}");
    let (status, answer) = post(
        &app,
        "/v1/vouched/finish",
        &body(&app, &phone, &line, &face),
    );
    assert_eq!(
        (status, answer["error"].as_str()),
        (409, Some("session")),
        "{answer}"
    );
}

#[test]
fn switched_off_it_is_not_there() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "vouched-off");
    let body = json!({ "account": hex(&ANN), "helper": account(HELPER), "born": BORN });
    assert_eq!(post(&app, "/v1/vouched/start", &body).0, 404);
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert!(!info["checks"]
        .as_array()
        .unwrap()
        .contains(&json!("vouched")));
}

/// The list of helpers alone switches nothing on.
#[test]
fn helpers_without_the_rule_take_nobody_in() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "vouched-rule-off").with_helpers(
        Helpers::load(&VouchedConfig {
            helpers: vec![account(HELPER)],
            sites: vec![],
        })
        .unwrap(),
    );
    let (status, answer) = check(&app, &maker, ANN, &unit_print(0, 1));
    assert!((400..500).contains(&status), "{status} {answer}");
    assert_eq!(answer["error"], "no-vouching", "{answer}");
}

/// The app signs the same (`app/tests/helper.test.mjs`).
#[test]
fn the_word_of_a_helper_is_the_one_the_app_signs() {
    let word = challenge(
        &helper_tag("0123abcd"),
        &[0xc0; 32],
        &[0x11; 32],
        1_830_000_000,
    );
    let kept: Value = serde_json::from_str(include_str!("helper-word.json")).unwrap();
    assert_eq!(kept["challenge"], hex(&word));
}
