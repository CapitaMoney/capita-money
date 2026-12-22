// SPDX-License-Identifier: AGPL-3.0-only
//! The face check on the phone (ADR 0038), end to end through the HTTP
//! interface: a test phone with an attested key (its own test root), the
//! test chip of Utopia (`crates/capita-mrtd/tests/fixtures/proof`), the
//! outcome signed in request digest v2. No photo and no frame reaches the
//! service; a failed try may be repeated up to `ondevice.tries`.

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

use capita_face::embed::{Print, DIM};
use capita_face::live::Step;
use capita_issuer::dedup::{DedupKey, Entry, FaceStore, MemoryFaceStore};
use capita_issuer::document::{DocumentCheck, NO_FACE_CHECK};
use capita_issuer::issue::child_account;
use capita_issuer::ondevice::{FaceRules, Models};
use capita_issuer::phone::{PhoneCheck, PhoneConfig};
use capita_issuer::store::Store;
use capita_mrtd::pa::TrustList;
use openssl::nid::Nid;
use openssl::x509::X509;
use serde_json::{json, Value};

use common::*;

const ACCOUNT: &str = "0101010101010101010101010101010101010101010101010101010101010101";

#[test]
fn a_phone_that_checked_the_face_itself_is_verified_without_sending_the_photo() {
    let maker = Maker::new();
    let set = rule_set(&|s| s);
    let app = app(&maker, &set, "ondevice-pass");
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    let face = &info["faceCheck"];
    assert_eq!(face["policy"], "phone");
    assert_eq!(face["tries"], 3);
    assert_eq!(face["blink"], true);
    assert!((face["samePerson"].as_f64().unwrap() - 0.363).abs() < 1e-6);
    assert!((face["depthMin"].as_f64().unwrap() - 0.04).abs() < 1e-6);
    assert_eq!(face["models"][1]["sha256"], capita_face::RECOGNISER_SHA256);

    let phone = start(&app, &maker, ACCOUNT);
    let (status, m, steps) = steps(&app, &phone);
    assert_eq!(status, 200, "{m}");
    assert_eq!(steps.len(), 3, "two movements and a blink: {m}");
    assert_eq!(m["triesLeft"], 2);
    let good = passing(&steps);
    let (status, claim) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps, &good, &good, DG2),
    );
    assert_eq!(status, 200, "{claim}");
    assert_eq!(claim["call"], "credential.present");
    assert_eq!(claim["claim"]["born"], "1974-08-12");
    // the session is used up
    let (status, _) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps, &good, &good, DG2),
    );
    assert_eq!(status, 404);
}

#[test]
fn the_proof_kind_says_the_phone_checked() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-proof");
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good = passing(&steps);
    let (status, claim) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps, &good, &good, DG2),
    );
    assert_eq!(status, 200, "{claim}");
    let entry = app
        .with_service(|s| s.store().by_account(ACCOUNT))
        .flatten()
        .unwrap();
    assert_eq!(entry.proof, "document-phone");
}

#[test]
fn a_failed_try_may_be_repeated_then_didit_is_offered() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-retry");
    let phone = start(&app, &maker, ACCOUNT);
    for left in [2u64, 1] {
        let (status, m, steps) = steps(&app, &phone);
        assert_eq!(status, 200, "{m}");
        let mut weak = passing(&steps);
        weak.likeness = Some(0.2);
        let (status, answer) = post(
            &app,
            "/v1/document/finish",
            &finish(&phone, &steps, &weak, &weak, DG2),
        );
        assert_eq!(status, 422, "{answer}");
        assert_eq!(answer["error"], "face");
        assert_eq!(answer["retry"], true);
        assert_eq!(answer["triesLeft"], left);
        // without new steps the session asks for them
        let (status, _) = post(
            &app,
            "/v1/document/finish",
            &finish(&phone, &steps, &weak, &weak, DG2),
        );
        assert_eq!(status, 409);
    }
    // the third try fails too: no try left, Didit
    let (_, _, steps3) = steps(&app, &phone);
    let mut flat = passing(&steps3);
    flat.depth = Some(0.01);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps3, &flat, &flat, DG2),
    );
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["retry"], false);
    assert_eq!(answer["didit"], true);
    // a session has three challenges at most
    let phone = start(&app, &maker, ACCOUNT);
    for _ in 0..3 {
        assert_eq!(steps(&app, &phone).0, 200);
    }
    let (status, m, _) = steps(&app, &phone);
    assert_eq!(status, 429, "{m}");
    assert_eq!(m["didit"], true);
}

#[test]
fn an_account_has_five_checks_a_day_counted_by_genuine_phones_only() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-limit");
    let ask = json!({ "account": ACCOUNT });
    // sessions anybody opens in the name of the account cost it nothing
    for _ in 0..20 {
        assert_eq!(post(&app, "/v1/document/start", &ask).0, 200);
    }
    let failing = |steps: &[Step]| {
        let mut weak = passing(steps);
        weak.likeness = Some(0.2);
        weak
    };
    for check in 0..5 {
        let phone = start(&app, &maker, ACCOUNT);
        // two tries of one session count once
        for _ in 0..2 {
            let (_, _, steps) = steps(&app, &phone);
            let weak = failing(&steps);
            let body = finish(&phone, &steps, &weak, &weak, DG2);
            assert_eq!(post(&app, "/v1/document/finish", &body).0, 422, "{check}");
        }
    }
    let (status, no) = post(&app, "/v1/document/start", &ask);
    assert_eq!((status, no["error"].as_str()), (429, Some("checks-today")));
    // another account, and the same one tomorrow
    let other = json!({ "account": "02".repeat(32) });
    assert_eq!(post(&app, "/v1/document/start", &other).0, 200);
    let body = ask.to_string();
    let tomorrow = app.handle("POST", "/v1/document/start", body.as_bytes(), NOW + 86_400);
    assert_eq!(tomorrow.0, 200);
}

/// An ICAO master list with `certificates`, as CMS signed data.
fn master_list(certificates: &[X509]) -> Vec<u8> {
    let oid = |last: u8| tlv(&[0x06], &[0x2a, last]);
    let certificates: Vec<Vec<u8>> = certificates.iter().map(|c| c.to_der().unwrap()).collect();
    let content = seq(&[int(0), set(&certificates)]);
    let signed = seq(&[int(3), set(&[]), seq(&[oid(1), ctx(0, octets(&content))])]);
    seq(&[oid(2), ctx(0, signed)])
}

#[test]
fn a_new_list_of_countries_replaces_the_old_one_only_if_it_is_whole() {
    use capita_issuer::trust::{age, replace, Replaced};
    let d = dir("trust-list");
    let countries: Vec<X509> = (0..6)
        .map(|i| {
            let (name, key) = (format!("C{i}"), ec_key(Nid::X9_62_PRIME256V1));
            cert(&name, &key, &name, &key, None)
        })
        .collect();
    let file = |name: &str, bytes: &[u8]| {
        std::fs::write(d.join(name), bytes).unwrap();
        d.join(name)
    };
    let current = d.join("csca.ml");
    let four = file("four.ml", &master_list(&countries[..4]));
    // the first list, then a longer one
    assert_eq!(replace(&current, &four), Ok(Replaced { before: 0, now: 4 }));
    let six = file("six.ml", &master_list(&countries));
    assert_eq!(replace(&current, &six), Ok(Replaced { before: 4, now: 6 }));
    // a list that lost most countries, an empty one, no list at all, a
    // page of the web server, a file of another kind: the old one stays
    let two = file("two.ml", &master_list(&countries[..2]));
    let none = file("none.ml", &master_list(&[]));
    let page = file("page.ml", b"<html>404</html>");
    let pem = file("one.pem", &countries[0].to_pem().unwrap());
    for bad in [&two, &none, &page, &pem, &d.join("missing.ml")] {
        assert!(replace(&current, bad).is_err(), "{}", bad.display());
    }
    assert_eq!(
        std::fs::read(&current).unwrap(),
        std::fs::read(&six).unwrap()
    );
    // a folder of certificates is not renewed by the job
    assert!(replace(&d, &six).is_err());
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(40 * 86_400);
    assert_eq!(age(&current, later).unwrap().as_secs() / 86_400, 40);
    assert_eq!(age(&d, later).unwrap().as_secs() / 86_400, 40);
}

#[test]
fn a_retry_after_a_failure_can_still_pass() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-second");
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, first) = steps(&app, &phone);
    let mut no_blink = passing(&first);
    no_blink.blink_seen = false;
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &first, &no_blink, &no_blink, DG2),
    );
    assert_eq!(status, 422, "{answer}");
    assert!(answer["message"].as_str().unwrap().contains("closed eyes"));
    let (_, _, second) = steps(&app, &phone);
    let good = passing(&second);
    // the old challenge's result no longer counts; the steps are drawn, now
    // and then the same ones come twice and the old result fits them
    if second != first {
        let (status, answer) = post(
            &app,
            "/v1/document/finish",
            &finish(&phone, &first, &passing(&first), &passing(&first), DG2),
        );
        assert_ne!(status, 200, "{answer}");
    }
    // that cost the session (a bad signature is final); a new session passes
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good2 = passing(&steps);
    let (status, claim) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps, &good2, &good2, DG2),
    );
    assert_eq!(status, 200, "{claim} {good:?}");
}

#[test]
fn what_the_phone_did_not_sign_or_the_chip_did_not_hold_is_refused() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-refuse");
    // an outcome changed after signing
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps1) = steps(&app, &phone);
    let mut weak = passing(&steps1);
    weak.likeness = Some(0.1);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps1, &weak, &passing(&steps1), DG2),
    );
    assert_eq!((status, answer["error"].as_str()), (422, Some("phone")));
    // the hashes of another photo, signed: the chip does not hold it
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps2) = steps(&app, &phone);
    let good = passing(&steps2);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps2, &good, &good, b"another photo"),
    );
    assert_eq!(
        (status, answer["error"].as_str()),
        (422, Some("chip")),
        "{answer}"
    );
    // another phone maker's key
    let stranger = Maker::new();
    let mut phone = start(&app, &maker, ACCOUNT);
    let (key, chain) = stranger.phone(&phone.nonce);
    phone.key = key;
    phone.chain = chain;
    let (_, _, steps3) = steps(&app, &phone);
    let good = passing(&steps3);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps3, &good, &good, DG2),
    );
    assert_eq!((status, answer["error"].as_str()), (422, Some("phone")));
}

#[test]
fn the_photo_never_comes_here_and_requests_must_be_whole() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-shape");
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good = passing(&steps);
    let base = finish(&phone, &steps, &good, &good, DG2);
    let mut with_photo = base.clone();
    with_photo["dg2"] = json!(b64(DG2));
    let mut server_shape = base.clone();
    server_shape["dg2"] = json!(b64(DG2));
    server_shape["frames"] = json!([b64(b"frame")]);
    server_shape.as_object_mut().unwrap().remove("dg2Digests");
    server_shape.as_object_mut().unwrap().remove("outcome");
    let mut short = base.clone();
    short["outcome"] = json!(b64(&[1, 0, 4]));
    let mut no_outcome = base.clone();
    no_outcome.as_object_mut().unwrap().remove("outcome");
    for (body, status) in [
        (&with_photo, 400),
        (&server_shape, 400),
        (&short, 400),
        (&no_outcome, 400),
    ] {
        let (got, answer) = post(&app, "/v1/document/finish", body);
        assert_eq!(got, status, "{answer}");
    }
    // none of these used the session up
    let (status, claim) = post(&app, "/v1/document/finish", &base);
    assert_eq!(status, 200, "{claim}");
}

#[test]
fn the_models_are_served_by_name_only() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-models");
    let file = |m: &str, t: &str| app.model_file(m, t);
    assert!(file(
        "GET",
        &format!("/v1/face-models/{}", capita_face::DETECTOR_FILE)
    )
    .unwrap()
    .unwrap()
    .ends_with(capita_face::DETECTOR_FILE));
    assert_eq!(file("GET", "/v1/face-models/../secrets/seed"), Some(None));
    assert_eq!(file("GET", "/v1/face-models/"), Some(None));
    assert_eq!(
        file(
            "POST",
            &format!("/v1/face-models/{}", capita_face::RECOGNISER_FILE)
        ),
        Some(None)
    );
    assert_eq!(file("GET", "/v1/info"), None);
}

#[test]
fn the_server_policy_refuses_the_phone_shape() {
    let maker = Maker::new();
    let set = rule_set(&|s| {
        s.replace(
            "[ondevice.policy]\nvalue = \"phone\"",
            "[ondevice.policy]\nvalue = \"server\"",
        )
    });
    // the server path needs the models loaded
    let d = dir("ondevice-server");
    let built = DocumentCheck::assemble(
        TrustList::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("{FIXTURES}/proof/csca.pem")),
        )
        .unwrap(),
        PhoneCheck::load(&PhoneConfig {
            android_roots: {
                std::fs::write(d.join("root.pem"), maker.root_pem()).unwrap();
                d.join("root.pem")
            },
            android_revoked: None,
            packages: vec![PACKAGE.into()],
            signers: vec![capita_issuer::hex(&SIGNER)],
            boot_keys: vec![],
            strongbox_only: false,
            apple_root: None,
            apple_app_ids: vec![],
            apple_development: false,
        })
        .unwrap(),
        FaceRules::from_set(&set),
        Models::pinned(&d).unwrap(),
        None,
    );
    assert!(built.is_err());
}

#[test]
fn spot_checks_are_drawn_one_in_the_rules_number_and_only_counted_for_now() {
    use capita_issuer::ondevice::{NoAdapter, Spot, SpotCheck};
    let mut rules = FaceRules::from_set(&rule_set(&|s| s));
    // switched off by the owner; the hook stays
    assert_eq!(rules.spot_check_one_in, 0);
    rules.spot_check_one_in = 50;
    let drawn = (0..20_000).filter(|_| rules.draw().unwrap()).count();
    // 400 expected; far outside 250 … 560 would be a broken draw
    assert!((250..560).contains(&drawn), "{drawn}");
    rules.spot_check_one_in = 0;
    assert!((0..1000).all(|_| !rules.draw().unwrap()));
    rules.spot_check_one_in = 1;
    assert!((0..1000).all(|_| rules.draw().unwrap()));
    let hook = NoAdapter::default();
    assert_eq!(hook.after(true), Spot::Go);
    assert_eq!(hook.after(false), Spot::Go);
    assert_eq!(hook.counts(), (2, 1));
}

#[test]
fn challenges_follow_the_rules() {
    let rules = FaceRules::from_set(&rule_set(&|s| {
        s.replace("[ondevice.moves]\nvalue = 2", "[ondevice.moves]\nvalue = 4")
            .replace(
                "[ondevice.blink]\nvalue = true",
                "[ondevice.blink]\nvalue = false",
            )
            .replace(
                "[ondevice.passive]\nvalue = \"depth\"",
                "[ondevice.passive]\nvalue = \"off\"",
            )
    }));
    assert_eq!(rules.settings.depth_min, None);
    for _ in 0..50 {
        let steps = rules.challenge().unwrap();
        assert_eq!(steps.len(), 4);
        assert!(!steps.contains(&Step::Blink));
    }
}

fn dedup_on(s: String) -> String {
    s.replacen(
        "[identity.face_dedup]\nvalue = false",
        "[identity.face_dedup]\nvalue = true",
        1,
    )
}

/// The chip fixture's person: born 1974-08-12.
fn born() -> capita_person_key::canonical::Date {
    capita_person_key::canonical::Date::parse("1974-08-12").unwrap()
}

#[test]
fn with_face_dedup_on_the_phone_sends_the_signed_face_print_and_never_the_photo() {
    let maker = Maker::new();
    let set = rule_set(&|s| dedup_on(s));
    assert_eq!(
        set.ondevice.policy.value,
        capita_rulefile::FacePolicy::Phone
    );
    let app = app(&maker, &set, "ondevice-dedup");
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert_eq!(info["faceDedup"], true);
    assert_eq!(info["faceCheck"]["policy"], "phone");

    let mine = unit_print(0, 1);
    let other = unit_print(1, 0);
    // a print the phone did not sign: refused like a changed outcome
    for (signed, what) in [(Some(&mine), "print changed"), (None, "print not signed")] {
        let phone = start(&app, &maker, ACCOUNT);
        let (_, _, steps) = steps(&app, &phone);
        let good = passing(&steps);
        let (status, answer) = post(
            &app,
            "/v1/document/finish",
            &finish_with_print(&phone, &steps, &good, &good, DG2, signed, Some(&other)),
        );
        assert_eq!(
            (status, answer["error"].as_str()),
            (422, Some("phone")),
            "{what}: {answer}"
        );
    }
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good = passing(&steps);
    let not_unit = Print([0.5; DIM]);
    for (body, what) in [
        // no print: dedup could not compare
        (finish(&phone, &steps, &good, &good, DG2), "no print"),
        // not a print of the recogniser
        (
            finish_with_print(
                &phone,
                &steps,
                &good,
                &good,
                DG2,
                Some(&not_unit),
                Some(&not_unit),
            ),
            "print of another length",
        ),
    ] {
        let (got, answer) = post(&app, "/v1/document/finish", &body);
        assert_eq!(got, 400, "{what}: {answer}");
    }
    // the photo itself is still refused
    let mut with_photo =
        finish_with_print(&phone, &steps, &good, &good, DG2, Some(&mine), Some(&mine));
    with_photo["dg2"] = json!(b64(DG2));
    assert_eq!(post(&app, "/v1/document/finish", &with_photo).0, 400);
    // signed and sent: verified, and the print is kept sealed for dedup
    let (status, claim) = post(
        &app,
        "/v1/document/finish",
        &finish_with_print(&phone, &steps, &good, &good, DG2, Some(&mine), Some(&mine)),
    );
    assert_eq!(status, 200, "{claim}");
    let key = DedupKey::from_secret(&FACES).unwrap();
    let group = key.group(born()).unwrap();
    let kept = app
        .with_service(|s| s.dedup().unwrap().store().group(&group).unwrap())
        .unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        key.open(&kept[0].person, &group, &kept[0].print).unwrap(),
        mine
    );
}

#[test]
fn a_face_print_from_the_phone_that_matches_another_person_holds_the_verification() {
    let maker = Maker::new();
    let set = rule_set(&|s| dedup_on(s));
    // somebody else of the same birthday, with nearly the same face
    let key = DedupKey::from_secret(&FACES).unwrap();
    let group = key.group(born()).unwrap();
    let someone = "ab".repeat(32);
    let near = {
        let mut p = [0f32; DIM];
        p[0] = 0.64;
        p[1] = 0.768;
        Print(p)
    };
    let mut faces = MemoryFaceStore::default();
    faces
        .put(
            &group,
            Entry {
                person: someone,
                print: key.seal(&"ab".repeat(32), &group, &near).unwrap(),
                at: NOW - 86_400,
            },
            None,
        )
        .unwrap();
    let app = app_with_faces(&maker, &set, "ondevice-dedup-held", faces);
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good = passing(&steps);
    let mine = unit_print(0, 1);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish_with_print(&phone, &steps, &good, &good, DG2, Some(&mine), Some(&mine)),
    );
    assert_eq!(status, 409, "{answer}");
    assert_eq!(answer["error"], "held", "{answer}");
    let cases = app
        .with_service(|s| s.dedup().unwrap().store().cases().unwrap())
        .unwrap();
    assert_eq!(cases.len(), 1);
}

#[test]
fn with_face_dedup_off_the_phone_sends_no_face_print() {
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&|s| s), "ondevice-no-print");
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert_eq!(info["faceDedup"], false);
    let phone = start(&app, &maker, ACCOUNT);
    let (_, _, steps) = steps(&app, &phone);
    let good = passing(&steps);
    let mine = unit_print(0, 1);
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish_with_print(&phone, &steps, &good, &good, DG2, Some(&mine), Some(&mine)),
    );
    assert_eq!(status, 400, "{answer}");
    let (status, claim) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &steps, &good, &good, DG2),
    );
    assert_eq!(status, 200, "{claim}");
}

/// A child's passport on the phone of a parent (ADR 0052). The test document
/// names somebody of 36: the rules of this test call that a child.
#[test]
fn a_parent_checks_a_childs_passport_without_a_face_check() {
    let grown = |value: &'static str| {
        move |s: String| {
            s.replace(
                "[children.own_check_from_age]\nvalue = 14",
                &format!("[children.own_check_from_age]\nvalue = {value}"),
            )
            .replace(
                "[children.parent_check_until_age]\nvalue = 18",
                "[children.parent_check_until_age]\nvalue = 60",
            )
        }
    };
    let maker = Maker::new();
    let app = app(&maker, &rule_set(&grown("40")), "ondevice-child");
    let (_, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert_eq!(
        info["children"],
        json!({ "level": 1, "ownCheckFromAge": 40, "parentCheckUntilAge": 60 })
    );
    let family = [3u8; 32];
    let kid = capita_issuer::hex(&child_account(&family, &[0; 16]));
    let ask = |account: &str, mark: u8, helper: Option<&str>| {
        json!({ "account": account, "helper": helper,
                "child": { "family": capita_issuer::hex(&family), "mark": capita_issuer::hex(&[mark; 16]) } })
    };
    // Only for the account of that child: no key may ever get a claim
    // without a face check.
    for (account, mark) in [(ACCOUNT, 0), (kid.as_str(), 1)] {
        let (status, _) = post(&app, "/v1/document/start", &ask(account, mark, None));
        assert_eq!(status, 400);
    }
    let (status, _) = post(&app, "/v1/document/start", &ask(&kid, 0, Some(ACCOUNT)));
    assert_eq!(status, 400);
    let open = |body: &Value| {
        let (status, s) = post(&app, "/v1/document/start", body);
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
    };
    let without_face = |phone: &Phone| {
        let mut body = finish(phone, &[], &NO_FACE_CHECK, &NO_FACE_CHECK, DG2);
        body.as_object_mut().unwrap().remove("outcome");
        body
    };
    let phone = open(&ask(&kid, 0, None));
    // there are no steps to film
    let (status, m, _) = steps(&app, &phone);
    assert_eq!(status, 409, "{m}");
    // a face check in the session of a child is refused, and costs nothing
    let good = passing(&[]);
    let (status, a) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &[], &good, &good, DG2),
    );
    assert_eq!(status, 400, "{a}");
    let (status, claim) = post(&app, "/v1/document/finish", &without_face(&phone));
    assert_eq!(status, 200, "{claim}");
    assert_eq!(claim["claim"]["level"], 1);
    assert_eq!(claim["claim"]["subject"], format!("0x{kid}"));
    let entry = app
        .with_service(|s| s.store().by_account(&kid))
        .flatten()
        .unwrap();
    assert_eq!(entry.proof, "via-parent");

    // The way around it: an ordinary session never ends without the face
    // check, with or without the steps asked for.
    let phone = open(&json!({ "account": ACCOUNT }));
    let (status, _) = post(&app, "/v1/document/finish", &without_face(&phone));
    assert_eq!(status, 409);
    let _ = steps(&app, &phone);
    let (status, a) = post(&app, "/v1/document/finish", &without_face(&phone));
    assert_eq!((status, a["error"].as_str()), (400, Some("request")), "{a}");

    // Somebody old enough is not checked by a parent.
    let app = self::app(&maker, &rule_set(&grown("30")), "ondevice-no-child");
    let (_, s) = post(&app, "/v1/document/start", &ask(&kid, 0, None));
    let nonce: [u8; 32] = unb64(s["nonce"].as_str().unwrap()).try_into().unwrap();
    let (key, chain) = maker.phone(&nonce);
    let phone = Phone {
        session: s["session"].as_str().unwrap().to_owned(),
        nonce,
        chip_nonce: unb64(s["chipNonce"].as_str().unwrap()),
        key,
        chain,
    };
    let (status, a) = post(&app, "/v1/document/finish", &without_face(&phone));
    assert_eq!(
        (status, a["error"].as_str()),
        (422, Some("needs-own-check"))
    );
}
