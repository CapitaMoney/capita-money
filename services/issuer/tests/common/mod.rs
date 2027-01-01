// SPDX-License-Identifier: AGPL-3.0-only
//! A test phone with an attested key (its own test root), the test chip of
//! Utopia and an identity service that knows both.

#![allow(
    missing_docs,
    dead_code,
    unreachable_pub,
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
use capita_issuer::dedup::{Dedup, DedupKey, MemoryFaceStore};
use capita_issuer::document::DocumentCheck;
use capita_issuer::http::App;
use capita_issuer::issue::{Payment, Rules, Service, Settings};
use capita_issuer::ondevice::{FaceRules, Models};
use capita_issuer::phone::{PhoneCheck, PhoneConfig};
use capita_issuer::store::MemoryStore;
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

pub const FIXTURES: &str = "../../crates/capita-mrtd/tests/fixtures";
pub const SOD: &[u8] =
    include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/proof/sod.bin");
pub const DG1: &[u8] = include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/dg1.bin");
pub const DG2: &[u8] = include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/dg2.bin");
pub const DG14: &[u8] =
    include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/proof/dg14.bin");
pub const DG15: &[u8] =
    include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/proof/dg15.bin");
pub const AA_KEY: &[u8] =
    include_bytes!("../../../../crates/capita-mrtd/tests/fixtures/proof/aa.key");
/// 2011-06-01: the test document is valid until 2012-04-15.
pub const NOW: u64 = 1_306_886_400;
pub const PACKAGE: &str = "com.capitamoney.app";
pub const SIGNER: [u8; 32] = [0x5a; 32];

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn unb64(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap()
}

// ------------------------------------------------- a test phone (ADR 0024)

pub fn tlv(tag: &[u8], content: &[u8]) -> Vec<u8> {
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
pub fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(&[0x30], &parts.concat())
}
pub fn set(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(&[0x31], &parts.concat())
}
pub fn int(n: u64) -> Vec<u8> {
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
pub fn enumerated(n: u64) -> Vec<u8> {
    let mut i = int(n);
    i[0] = 0x0a;
    i
}
pub fn octets(b: &[u8]) -> Vec<u8> {
    tlv(&[0x04], b)
}
pub fn ctx(n: u32, inner: Vec<u8>) -> Vec<u8> {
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
pub fn description(challenge: &[u8]) -> Vec<u8> {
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

pub fn ec_key(nid: Nid) -> PKey<Private> {
    PKey::from_ec_key(EcKey::generate(&EcGroup::from_curve_name(nid).unwrap()).unwrap()).unwrap()
}

pub fn cert(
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
pub struct Maker {
    pub root: PKey<Private>,
    pub intermediate: PKey<Private>,
}

impl Maker {
    pub fn new() -> Self {
        Self {
            root: ec_key(Nid::SECP384R1),
            intermediate: ec_key(Nid::X9_62_PRIME256V1),
        }
    }
    pub fn root_pem(&self) -> Vec<u8> {
        cert("root", &self.root, "root", &self.root, None)
            .to_pem()
            .unwrap()
    }
    /// A session key attested for `challenge`, and its chain.
    pub fn phone(&self, challenge: &[u8]) -> (PKey<Private>, Vec<Vec<u8>>) {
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

pub fn sign(key: &PKey<Private>, message: &[u8]) -> Vec<u8> {
    Signer::new(MessageDigest::sha256(), key)
        .unwrap()
        .sign_oneshot_to_vec(message)
        .unwrap()
}

/// What the test chip answers to `nonce` (active authentication).
pub fn chip_answer(nonce: &[u8]) -> Vec<u8> {
    let key = EcKey::private_key_from_pem(AA_KEY).unwrap();
    let digest = hash(MessageDigest::sha256(), nonce).unwrap();
    let sig = EcdsaSig::sign(&digest, &key).unwrap();
    let mut out = sig.r().to_vec_padded(32).unwrap();
    out.extend_from_slice(&sig.s().to_vec_padded(32).unwrap());
    out
}

// ------------------------------------------------- the service

pub fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub fn rule_set(edit: &dyn Fn(String) -> String) -> RuleSet {
    RuleSet::from_toml(&edit(
        include_str!("../../../../rules/alpha.toml").to_owned(),
    ))
    .unwrap()
}

pub fn app(maker: &Maker, set: &RuleSet, name: &str) -> App<LocalKey, MemoryStore> {
    app_with_faces(maker, set, name, MemoryFaceStore::default())
}

/// The app; with face dedup on in `set`, over the face store `faces`.
pub fn app_with_faces(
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
            vouching: set.vouching.on.value,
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
pub const FACES: [u8; 32] = [9; 32];

/// A face print of length 1 pointing between axes `a` and `b`.
pub fn unit_print(a: usize, b: usize) -> Print {
    let mut p = [0f32; DIM];
    p[a] = 0.6;
    p[b] = 0.8;
    Print(p)
}

pub fn post(app: &App<LocalKey, MemoryStore>, path: &str, body: &Value) -> (u16, Value) {
    app.handle("POST", path, body.to_string().as_bytes(), NOW)
}

/// A session of the phone: its nonces and its attested key.
pub struct Phone {
    pub session: String,
    pub nonce: [u8; 32],
    pub chip_nonce: Vec<u8>,
    pub key: PKey<Private>,
    pub chain: Vec<Vec<u8>>,
}

pub fn start(app: &App<LocalKey, MemoryStore>, maker: &Maker, account: &str) -> Phone {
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

pub fn steps(app: &App<LocalKey, MemoryStore>, phone: &Phone) -> (u16, Value, Vec<Step>) {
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
pub fn passing(steps: &[Step]) -> Outcome {
    Outcome {
        frames: 24,
        fault: 0,
        likeness: Some(0.71),
        depth: Some(0.2),
        blink_seen: steps.contains(&Step::Blink),
    }
}

/// The finish request: what is signed is `signed`, what is sent `sent`.
pub fn finish(
    phone: &Phone,
    steps: &[Step],
    signed: &Outcome,
    sent: &Outcome,
    dg2: &[u8],
) -> Value {
    finish_with_print(phone, steps, signed, sent, dg2, None, None)
}

/// The finish request with a face print (face dedup): `signed_print` is
/// covered by the signature, `sent_print` is sent.
pub fn finish_with_print(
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

/// The service without the document check.
pub fn without_document(set: &RuleSet) -> App<LocalKey, MemoryStore> {
    let settings = Settings {
        audience: Audience([7; 32]),
        issuer: IssuerId(0),
        rules: Rules::from_set(set, None).unwrap(),
        payment: Payment::Off,
        allow_name_change: false,
    };
    let service = Service::new(
        settings,
        LocalKey::from_secret(&[1; 32]).unwrap(),
        vec![],
        &[2; 32],
        MemoryStore::default(),
    );
    App::new(service, false, None)
}
