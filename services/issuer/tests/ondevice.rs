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

use std::path::{Path, PathBuf};

use base64::Engine;
use capita_credential::types::{Audience, IssuerId};
use capita_face::embed::{Print, DIM};
use capita_face::live::Step;
use capita_face::outcome::{print_to_bytes, request_digest, Outcome, Request as DigestV2};
use capita_issuer::dedup::{Dedup, DedupKey, Entry, FaceStore, MemoryFaceStore};
use capita_issuer::document::{DocumentCheck, NO_FACE_CHECK};
use capita_issuer::http::App;
use capita_issuer::issue::{child_account, Payment, Rules, Service, Settings};
use capita_issuer::ondevice::{FaceRules, Models};
use capita_issuer::phone::{PhoneCheck, PhoneConfig};
use capita_issuer::store::{MemoryStore, Store};
use capita_mrtd::digests::GroupDigests;
use capita_mrtd::pa::TrustList;
use capita_person_key::canonical::Basis;
use capita_person_key::LocalKey;
use capita_rulefile::RuleSet;
use openssl::asn1::{Asn1Integer, Asn1Object, Asn1OctetString, Asn1Time};
use openssl::bn::BigNum;
use openssl::ec::{EcGroup, EcKey};
use openssl::ecdsa::EcdsaSig;
use openssl::hash::{hash, MessageDigest};
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::sign::Signer;
use openssl::x509::{X509Builder, X509Extension, X509NameBuilder, X509};
use serde_json::{json, Value};

const FIXTURES: &str = "../../crates/capita-mrtd/tests/fixtures";
const SOD: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/proof/sod.bin");
const DG1: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/dg1.bin");
const DG2: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/dg2.bin");
const DG14: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/proof/dg14.bin");
const DG15: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/proof/dg15.bin");
const AA_KEY: &[u8] = include_bytes!("../../../crates/capita-mrtd/tests/fixtures/proof/aa.key");
/// 2011-06-01: the test document is valid until 2012-04-15.
const NOW: u64 = 1_306_886_400;
const PACKAGE: &str = "com.capitamoney.app";
const SIGNER: [u8; 32] = [0x5a; 32];

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap()
}

// ------------------------------------------------- a test phone (ADR 0024)

fn tlv(tag: &[u8], content: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    let n = content.len();
    if n < 128 {
        out.push(n as u8);
    } else if n < 256 {
        out.extend_from_slice(&[0x81, n as u8]);
    } else {
        out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(content);
    out
}
fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(&[0x30], &parts.concat())
}
fn set(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(&[0x31], &parts.concat())
}
fn int(n: u64) -> Vec<u8> {
    let mut b: Vec<u8> = n
        .to_be_bytes()
        .into_iter()
        .skip_while(|x| *x == 0)
        .collect();
    if b.first().is_none_or(|x| x & 0x80 != 0) {
        b.insert(0, 0);
    }
    tlv(&[0x02], &b)
}
fn enumerated(n: u64) -> Vec<u8> {
    let mut i = int(n);
    i[0] = 0x0a;
    i
}
fn octets(b: &[u8]) -> Vec<u8> {
    tlv(&[0x04], b)
}
fn ctx(n: u32, inner: Vec<u8>) -> Vec<u8> {
    if n < 31 {
        return tlv(&[0xa0 | n as u8], &inner);
    }
    let mut digits = vec![(n & 0x7f) as u8];
    let mut rest = n >> 7;
    while rest > 0 {
        digits.push(0x80 | (rest & 0x7f) as u8);
        rest >>= 7;
    }
    digits.reverse();
    let mut tag = vec![0xbf];
    tag.extend_from_slice(&digits);
    tlv(&tag, &inner)
}

/// The key description of a phone with a locked, verified system running
/// the app, for the attestation challenge `challenge`.
fn description(challenge: &[u8]) -> Vec<u8> {
    let app_id = seq(&[
        set(&[seq(&[octets(PACKAGE.as_bytes()), int(1)])]),
        set(&[octets(&SIGNER)]),
    ]);
    let trust = seq(&[
        octets(&[7; 32]),
        vec![0x01, 0x01, 0xff],
        enumerated(0),
        octets(&[0; 32]),
    ]);
    let hardware = seq(&[
        ctx(1, set(&[int(2)])),
        ctx(2, int(3)),
        ctx(3, int(256)),
        ctx(5, set(&[int(4)])),
        ctx(10, int(1)),
        ctx(702, int(0)),
        ctx(704, trust),
        ctx(706, int(202_610)),
    ]);
    seq(&[
        int(300),
        enumerated(1),
        int(300),
        enumerated(1),
        octets(challenge),
        octets(b""),
        seq(&[ctx(709, octets(&app_id))]),
        hardware,
    ])
}

fn ec_key(nid: Nid) -> PKey<Private> {
    PKey::from_ec_key(EcKey::generate(&EcGroup::from_curve_name(nid).unwrap()).unwrap()).unwrap()
}

fn cert(
    cn: &str,
    key: &PKey<Private>,
    issuer: &str,
    issuer_key: &PKey<Private>,
    extension: Option<Vec<u8>>,
) -> X509 {
    let name = |cn: &str| {
        let mut n = X509NameBuilder::new().unwrap();
        n.append_entry_by_text("CN", cn).unwrap();
        n.build()
    };
    let mut b = X509Builder::new().unwrap();
    b.set_version(2).unwrap();
    let serial: Asn1Integer = BigNum::from_u32(7).unwrap().to_asn1_integer().unwrap();
    b.set_serial_number(&serial).unwrap();
    b.set_subject_name(&name(cn)).unwrap();
    b.set_issuer_name(&name(issuer)).unwrap();
    b.set_pubkey(key).unwrap();
    b.set_not_before(&Asn1Time::from_unix(0).unwrap()).unwrap();
    b.set_not_after(&Asn1Time::from_unix(4_000_000_000).unwrap())
        .unwrap();
    if let Some(der) = extension {
        let oid = Asn1Object::from_str("1.3.6.1.4.1.11129.2.1.17").unwrap();
        let value = Asn1OctetString::new_from_bytes(&der).unwrap();
        b.append_extension(X509Extension::new_from_der(&oid, false, &value).unwrap())
            .unwrap();
    }
    b.sign(issuer_key, MessageDigest::sha256()).unwrap();
    b.build()
}

/// A phone maker's root, and the phones it vouches for.
struct Maker {
    root: PKey<Private>,
    intermediate: PKey<Private>,
}

impl Maker {
    fn new() -> Self {
        Self {
            root: ec_key(Nid::SECP384R1),
            intermediate: ec_key(Nid::X9_62_PRIME256V1),
        }
    }
    fn root_pem(&self) -> Vec<u8> {
        cert("root", &self.root, "root", &self.root, None)
            .to_pem()
            .unwrap()
    }
    /// A session key attested for `challenge`, and its chain.
    fn phone(&self, challenge: &[u8]) -> (PKey<Private>, Vec<Vec<u8>>) {
        let session = ec_key(Nid::X9_62_PRIME256V1);
        let leaf = cert(
            "Android Keystore Key",
            &session,
            "phone chip",
            &self.intermediate,
            Some(description(challenge)),
        );
        let middle = cert("phone chip", &self.intermediate, "root", &self.root, None);
        let root = cert("root", &self.root, "root", &self.root, None);
        (
            session,
            vec![
                leaf.to_der().unwrap(),
                middle.to_der().unwrap(),
                root.to_der().unwrap(),
            ],
        )
    }
}

fn sign(key: &PKey<Private>, message: &[u8]) -> Vec<u8> {
    Signer::new(MessageDigest::sha256(), key)
        .unwrap()
        .sign_oneshot_to_vec(message)
        .unwrap()
}

/// What the test chip answers to `nonce` (active authentication).
fn chip_answer(nonce: &[u8]) -> Vec<u8> {
    let key = EcKey::private_key_from_pem(AA_KEY).unwrap();
    let digest = hash(MessageDigest::sha256(), nonce).unwrap();
    let sig = EcdsaSig::sign(&digest, &key).unwrap();
    let mut out = sig.r().to_vec_padded(32).unwrap();
    out.extend_from_slice(&sig.s().to_vec_padded(32).unwrap());
    out
}

// ------------------------------------------------- the service

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rule_set(edit: &dyn Fn(String) -> String) -> RuleSet {
    RuleSet::from_toml(&edit(include_str!("../../../rules/alpha.toml").to_owned())).unwrap()
}

fn app(maker: &Maker, set: &RuleSet, name: &str) -> App<LocalKey, MemoryStore> {
    app_with_faces(maker, set, name, MemoryFaceStore::default())
}

/// The app; with face dedup on in `set`, over the face store `faces`.
fn app_with_faces(
    maker: &Maker,
    set: &RuleSet,
    name: &str,
    faces: MemoryFaceStore,
) -> App<LocalKey, MemoryStore> {
    let d = dir(name);
    std::fs::write(d.join("root.pem"), maker.root_pem()).unwrap();
    let phone = PhoneCheck::load(&PhoneConfig {
        android_roots: d.join("root.pem"),
        android_revoked: None,
        packages: vec![PACKAGE.into()],
        signers: vec![capita_issuer::hex(&SIGNER)],
        boot_keys: vec![],
        strongbox_only: false,
        apple_root: None,
        apple_app_ids: vec![],
        apple_development: false,
    })
    .unwrap();
    let trust = TrustList::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("{FIXTURES}/proof/csca.pem")),
    )
    .unwrap();
    let check = DocumentCheck::assemble(
        trust,
        phone,
        FaceRules::from_set(set),
        Models::pinned(&d).unwrap(),
        None,
    )
    .unwrap();
    let settings = Settings {
        audience: Audience([7; 32]),
        issuer: IssuerId(0),
        rules: Rules {
            basis: Basis::NameBirthdate,
            minimum_age: 0,
            validity: 365 * 86_400,
            claim_min: 0,
            renew_window: 0,
            sessions_per_day: set.verification.sessions_per_day.value,
            level: 2,
            face_dedup: set.identity.face_dedup.value,
            child_level: set.children.level.value,
            own_check_from_age: set.children.own_check_from_age.value,
            parent_check_until_age: set.children.parent_check_until_age.value,
        },
        payment: Payment::Off,
        allow_name_change: false,
    };
    let mut service = Service::new(
        settings,
        LocalKey::from_secret(&[1; 32]).unwrap(),
        vec![],
        &[2; 32],
        MemoryStore::default(),
    );
    if set.identity.face_dedup.value {
        service = service.with_dedup(
            Dedup::new(
                DedupKey::from_secret(&FACES).unwrap(),
                Box::new(faces),
                0.5,
                "board@example.org".into(),
            )
            .unwrap(),
        );
    }
    App::new(service, false, None).with_document(check)
}

/// The face store's secret of the tests.
const FACES: [u8; 32] = [9; 32];

/// A face print of length 1 pointing between axes `a` and `b`.
fn unit_print(a: usize, b: usize) -> Print {
    let mut p = [0f32; DIM];
    p[a] = 0.6;
    p[b] = 0.8;
    Print(p)
}

fn post(app: &App<LocalKey, MemoryStore>, path: &str, body: &Value) -> (u16, Value) {
    app.handle("POST", path, body.to_string().as_bytes(), NOW)
}

/// A session of the phone: its nonces and its attested key.
struct Phone {
    session: String,
    nonce: [u8; 32],
    chip_nonce: Vec<u8>,
    key: PKey<Private>,
    chain: Vec<Vec<u8>>,
}

fn start(app: &App<LocalKey, MemoryStore>, maker: &Maker, account: &str) -> Phone {
    let (status, s) = post(app, "/v1/document/start", &json!({ "account": account }));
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

fn steps(app: &App<LocalKey, MemoryStore>, phone: &Phone) -> (u16, Value, Vec<Step>) {
    let (status, m) = post(
        app,
        "/v1/document/moves",
        &json!({ "session": phone.session }),
    );
    let words: Vec<String> = m["steps"]
        .as_array()
        .map(|a| a.iter().map(|w| w.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    let steps = Step::parse(&words.join(",")).unwrap_or_default();
    (status, m, steps)
}

/// A good outcome for `steps`.
fn passing(steps: &[Step]) -> Outcome {
    Outcome {
        frames: 24,
        fault: 0,
        likeness: Some(0.71),
        depth: Some(0.2),
        blink_seen: steps.contains(&Step::Blink),
    }
}

/// The finish request: what is signed is `signed`, what is sent `sent`.
fn finish(phone: &Phone, steps: &[Step], signed: &Outcome, sent: &Outcome, dg2: &[u8]) -> Value {
    finish_with_print(phone, steps, signed, sent, dg2, None, None)
}

/// The finish request with a face print (face dedup): `signed_print` is
/// covered by the signature, `sent_print` is sent.
fn finish_with_print(
    phone: &Phone,
    steps: &[Step],
    signed: &Outcome,
    sent: &Outcome,
    dg2: &[u8],
    signed_print: Option<&Print>,
    sent_print: Option<&Print>,
) -> Value {
    let active = chip_answer(&phone.chip_nonce);
    let digests = GroupDigests::of(dg2);
    let detector: [u8; 32] = capita_issuer::unhex_n(capita_face::DETECTOR_SHA256).unwrap();
    let recogniser: [u8; 32] = capita_issuer::unhex_n(capita_face::RECOGNISER_SHA256).unwrap();
    let digest = request_digest(&DigestV2 {
        nonce: &phone.nonce,
        session: &phone.session,
        sod: SOD,
        dg1: DG1,
        dg14: Some(DG14),
        dg15: Some(DG15),
        active: Some(&active),
        chip_authenticated: true,
        dg2: &digests,
        steps,
        detector: &detector,
        recogniser: &recogniser,
        outcome: signed,
        print: signed_print,
    });
    let mut body = json!({
        "session": phone.session,
        "sod": b64(SOD),
        "dg1": b64(DG1),
        "dg14": b64(DG14),
        "dg15": b64(DG15),
        "active": b64(&active),
        "chipAuthenticated": true,
        "dg2Digests": b64(&digests.to_bytes()),
        "outcome": b64(&sent.to_bytes()),
        "phone": {
            "kind": "android",
            "chain": phone.chain.iter().map(|c| b64(c)).collect::<Vec<_>>(),
            "signature": b64(&sign(&phone.key, &digest)),
        },
    });
    if let Some(print) = sent_print {
        body["print"] = json!(b64(&print_to_bytes(print)));
    }
    body
}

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
    // the old challenge's result no longer counts
    let (status, answer) = post(
        &app,
        "/v1/document/finish",
        &finish(&phone, &first, &passing(&first), &passing(&first), DG2),
    );
    assert_ne!(status, 200, "{answer}");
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
