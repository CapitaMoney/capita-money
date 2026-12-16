// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! The interface for apps: JSON over HTTP.
//!
//! | request | what it does |
//! |---|---|
//! | `GET /v1/info` | which host, which basis, which checks, the public key |
//! | `POST /v1/test-check` | test chains only: believes the data sent, answers with a claim |
//! | `POST /v1/challenger/start` | opens a check by code; answers with the address to send the person to |
//! | `GET /v1/challenger/callback` | where Challenger sends the person back; answers with a claim |
//! | `POST /v1/document/start`, `…/moves`, `…/finish` | the document check from a checked phone (ADR 0024); `helper` names the phone's own account when it checks somebody else (ADR 0022); the face check on the phone or here by `ondevice.policy` (ADR 0038) |
//! | `GET /v1/face-models/<file>` | the two pinned face models, for the app's check on the phone (ADR 0038) |
//! | `POST /v1/relay/put`, `POST /v1/relay/take` | the hand-over box between two devices (ADR 0025) |
//!
//! A claim comes as the call the app sends to the chain – the app shows
//! none of it to the person:
//!
//! ```json
//! { "call": "credential.present",
//!   "from": null,
//!   "claim": { "issuer": 0, "serial": "0x…", "subject": "0x…", "subjectRef": "0x…",
//!              "replaces": null, "level": 1, "born": "1990-05-17",
//!              "issuedAt": 1800000000, "expiresAt": 1831536000 },
//!   "signature": "0x…" }
//! ```
//!
//! `call` is `credential.requestMove` when the person holds another
//! account (a lost key); `from` then names it. `born` is the date of birth
//! a document check read (`null` without one): the ledger issues money by
//! age (ADR 0026).
//!
//! The service is meant to stand behind a web server that speaks TLS. It
//! writes no personal data to its log.

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use capita_face::live::Step;
use capita_face::outcome::Outcome;
use capita_mrtd::digests::GroupDigests;
use capita_person_key::KeyService;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::checks::{unescape, Challenger, Stated};
use crate::document::{ChipData, DocumentCheck, DocumentRefusal, FaceAnswer, Nonces};
use crate::issue::{Action, Issued, Person, Refusal, Request, Service};
use crate::ondevice::{Policy, CHALLENGE_SECS};
use crate::phone::PhoneProof;
use crate::relay::Relay;
use crate::store::Store;
use crate::{hex, unhex_n};

/// Longest request body read, in bytes.
const MAX_BODY: u64 = 16 * 1024;
/// How long a person has to come back from Challenger, in seconds.
const SESSION_SECS: u64 = 3 * 3_600;
/// Longest request of a document check: chip data and frames, in base64.
const DOCUMENT_MAX_BODY: u64 = 16 * 1024 * 1024;
/// How long a document check may take from start to finish, in seconds:
/// holding a document to the phone may take a while, and a failed face
/// check may be tried again (`ondevice.tries`); each challenge holds
/// [`CHALLENGE_SECS`].
const DOCUMENT_SECS: u64 = 15 * 60;
/// Most checks by code open at a time.
const MAX_SESSIONS: usize = 10_000;

/// What `POST /v1/test-check` and `POST /v1/challenger/start` accept.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    /// The account to verify, 32 bytes in hexadecimal.
    pub account: String,
    /// What the person states (test check only).
    #[serde(default)]
    pub person: Option<Stated>,
    /// What the person was known as before, if the name changed.
    #[serde(default)]
    pub former: Option<Stated>,
    /// A ticket that pays for the verification.
    #[serde(default)]
    pub ticket: Option<String>,
    /// The account of the phone that runs the check for somebody else
    /// (helper mode, ADR 0022); absent or equal to `account` on one's own
    /// phone.
    #[serde(default)]
    pub helper: Option<String>,
}

struct Session {
    account: [u8; 32],
    former: Option<Person>,
    ticket: Option<String>,
    helper: Option<String>,
    opened: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RelayWord {
    #[serde(rename = "box")]
    name: String,
    slot: String,
    #[serde(default)]
    data: Option<String>,
}

/// A document check under way (ADR 0024): the session, its nonces, the
/// face challenge once asked for (with the time it was), and how many
/// challenges it had.
struct DocumentSession {
    base: Session,
    phone_nonce: [u8; 32],
    chip_nonce: [u8; 8],
    challenge: Option<(Vec<Step>, u64)>,
    tries: u8,
}

/// The service with its network side.
pub struct App<K: KeyService, S: Store> {
    service: Mutex<Service<K, S>>,
    test_check: bool,
    challenger: Option<Challenger>,
    sessions: Mutex<BTreeMap<String, Session>>,
    document: Option<DocumentCheck>,
    documents: Mutex<BTreeMap<String, DocumentSession>>,
    relay: Mutex<Relay>,
}

/// What `POST /v1/document/finish` accepts, in base64: the chip data and
/// either – face check on the phone (`ondevice.policy` = `phone`) – DG2's
/// hashes and the outcome, or – face check here – DG2 and the frames
/// (frames may be `data:` addresses).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    /// The session `POST /v1/document/start` answered.
    pub session: String,
    /// EF.SOD.
    pub sod: String,
    /// DG1.
    pub dg1: String,
    /// DG2 (the photo): face check here only.
    #[serde(default)]
    pub dg2: Option<String>,
    /// DG2 under SHA-1, SHA-224, SHA-256, SHA-384, SHA-512 (192 bytes):
    /// face check on the phone.
    #[serde(default, rename = "dg2Digests")]
    pub dg2_digests: Option<String>,
    /// The outcome of the check on the phone (13 bytes,
    /// `capita_face::outcome`).
    #[serde(default)]
    pub outcome: Option<String>,
    /// DG14, if the chip has it.
    #[serde(default)]
    pub dg14: Option<String>,
    /// DG15, if the chip has it.
    #[serde(default)]
    pub dg15: Option<String>,
    /// The chip's signature of the chip nonce (active authentication), if
    /// it has DG15.
    #[serde(default)]
    pub active: Option<String>,
    /// Whether the phone ran chip authentication successfully.
    #[serde(default, rename = "chipAuthenticated")]
    pub chip_authenticated: bool,
    /// JPEG or PNG pictures – straight, the steps, straight again: face
    /// check here only.
    #[serde(default)]
    pub frames: Vec<String>,
    /// The phone check (ADR 0024).
    pub phone: PhoneJson,
}

/// The phone check as the app sends it, in base64.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum PhoneJson {
    /// Android key attestation: the session key's chain (key first) and
    /// its signature over the request digest.
    #[serde(rename = "android")]
    Android {
        /// The certificate chain, DER in base64.
        chain: Vec<String>,
        /// ECDSA signature (DER) over the request digest.
        signature: String,
    },
    /// Apple App Attest: a fresh key, its attestation, its assertion.
    #[serde(rename = "apple")]
    Apple {
        /// SHA-256 of the key's public point.
        #[serde(rename = "keyId")]
        key_id: String,
        /// The attestation object.
        attestation: String,
        /// The assertion over the request digest.
        assertion: String,
    },
}

impl PhoneJson {
    fn decode(&self) -> Option<PhoneProof> {
        match self {
            Self::Android { chain, signature } => Some(PhoneProof::Android {
                chain: chain
                    .iter()
                    .map(|c| unbase64(c))
                    .collect::<Option<Vec<_>>>()?,
                signature: unbase64(signature)?,
            }),
            Self::Apple {
                key_id,
                attestation,
                assertion,
            } => Some(PhoneProof::Apple {
                key_id: unbase64(key_id)?,
                attestation: unbase64(attestation)?,
                assertion: unbase64(assertion)?,
            }),
        }
    }
}

/// What `POST /v1/document/moves` accepts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moves {
    /// The session `POST /v1/document/start` answered.
    pub session: String,
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let data = text.split_once("base64,").map_or(text, |(_, d)| d);
    base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()
}

/// An answer: HTTP status and JSON body.
pub type Answer = (u16, Value);

fn refuse(status: u16, code: &str, message: &str) -> Answer {
    (status, json!({ "error": code, "message": message }))
}

fn refusal(refusal: &Refusal) -> Answer {
    let status = match refusal {
        Refusal::Store(_) | Refusal::System(_) | Refusal::Key(_) => 500,
        Refusal::NotPaid => 402,
        Refusal::Held { .. } | Refusal::DoubleAccount => 409,
        _ => 422,
    };
    refuse(status, refusal.code(), &refusal.to_string())
}

/// A claim as the call an app sends to the chain.
#[must_use]
pub fn call_json(issued: &Issued) -> Value {
    let claim = &issued.claim;
    let (call, from) = match issued.action {
        Action::Present => ("credential.present", Value::Null),
        Action::Move { from } => ("credential.requestMove", json!(format!("0x{}", hex(&from)))),
    };
    json!({
        "call": call,
        "from": from,
        "claim": {
            "issuer": claim.issuer.0,
            "serial": format!("0x{}", hex(&claim.serial.0)),
            "subject": format!("0x{}", hex(&claim.subject.0)),
            "subjectRef": format!("0x{}", hex(&claim.subject_ref.0)),
            "replaces": claim.replaces.map(|key| format!("0x{}", hex(&key.0))),
            "level": claim.level.0,
            "residence": Value::Null,
            "born": claim.born.map(|born| {
                format!("{:04}-{:02}-{:02}", born.year(), born.month(), born.day())
            }),
            "attributes": [],
            "issuedAt": claim.issued_at.secs(),
            "expiresAt": claim.expires_at.map(capita_core::types::Timestamp::secs),
        },
        "signature": format!("0x{}", hex(&issued.signature)),
    })
}

impl<K: KeyService, S: Store> App<K, S> {
    /// The service, with the checks it offers.
    pub fn new(service: Service<K, S>, test_check: bool, challenger: Option<Challenger>) -> Self {
        Self {
            service: Mutex::new(service),
            test_check,
            challenger,
            sessions: Mutex::new(BTreeMap::new()),
            document: None,
            documents: Mutex::new(BTreeMap::new()),
            relay: Mutex::new(Relay::default()),
        }
    }

    /// Runs `f` with the service (the command line, tests); `None` if it
    /// is unavailable.
    pub fn with_service<R>(&self, f: impl FnOnce(&Service<K, S>) -> R) -> Option<R> {
        self.service.lock().ok().map(|service| f(&service))
    }

    /// The service with the document check (chip + face) as well.
    #[must_use]
    pub fn with_document(mut self, document: DocumentCheck) -> Self {
        self.document = Some(document);
        self
    }

    fn info(&self) -> Answer {
        let Ok(service) = self.service.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        let settings = service.settings();
        let mut checks = Vec::new();
        if self.test_check {
            checks.push("test");
        }
        if self.challenger.is_some() {
            checks.push("challenger");
        }
        let phones = self.document.as_ref().map(DocumentCheck::phones);
        if self.document.is_some() {
            checks.push("document");
        }
        let face = self.document.as_ref().map(|d| {
            let r = d.rules();
            let s = &r.settings;
            json!({
                "policy": r.policy.as_str(),
                "samePerson": s.same_person,
                "moves": s.moves,
                "blink": s.blink,
                "blinkShare": s.blink_share,
                "depthMin": s.depth_min,
                "tries": r.tries,
                "frames": [s.frames.0, s.frames.1],
                "validSeconds": CHALLENGE_SECS,
                "models": d.models().list().iter().map(|(file, sha256, bytes)| json!({
                    "file": file,
                    "sha256": sha256,
                    "bytes": bytes,
                    "url": format!("/v1/face-models/{file}"),
                })).collect::<Vec<_>>(),
                "spotCheck": d.spot_check(),
            })
        });
        (
            200,
            json!({
                "audience": format!("0x{}", hex(&settings.audience.0)),
                "issuer": settings.issuer.0,
                "publicKey": { "Ed25519": format!("0x{}", hex(&service.public_key())) },
                "basis": settings.rules.basis.as_str(),
                "minimumAge": settings.rules.minimum_age,
                "level": settings.rules.level,
                "validitySeconds": settings.rules.validity,
                // Face dedup (rule 33): the app asks for consent to keeping
                // the face print before the document check (GDPR Art. 9).
                "faceDedup": settings.rules.face_dedup,
                "checks": checks,
                "phones": phones.unwrap_or_default(),
                // The face check of the document check (ADR 0038): where it
                // runs and the rule values the app checks with first.
                "faceCheck": face.unwrap_or(Value::Null),
                "handover": true,
            }),
        )
    }

    fn former(&self, ask: &Ask) -> Result<Option<Person>, Answer> {
        let Ok(service) = self.service.lock() else {
            return Err(refuse(500, "system", "service unavailable"));
        };
        let basis = service.settings().rules.basis;
        ask.former
            .as_ref()
            .map(|stated| stated.person(basis))
            .transpose()
            .map_err(|e| refuse(400, "request", &format!("former: {e}")))
    }

    fn issue(&self, request: Request, now: u64) -> Answer {
        let Ok(mut service) = self.service.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        match service.issue(request, now) {
            Ok(issued) => (200, call_json(&issued)),
            Err(why) => refusal(&why),
        }
    }

    fn test_check(&self, body: &[u8], now: u64) -> Answer {
        if !self.test_check {
            return refuse(404, "not-found", "no such check");
        }
        let (ask, account) = match parse(body) {
            Ok(parsed) => parsed,
            Err(answer) => return answer,
        };
        let basis = match self.service.lock() {
            Ok(service) => service.settings().rules.basis,
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        let person = match ask.person.as_ref().map(|stated| stated.person(basis)) {
            Some(Ok(person)) => person,
            Some(Err(e)) => return refuse(400, "request", &e),
            None => return refuse(400, "request", "person is needed"),
        };
        let former = match self.former(&ask) {
            Ok(former) => former,
            Err(answer) => return answer,
        };
        self.issue(
            Request {
                account,
                person,
                proof: "test".into(),
                former,
                ticket: ask.ticket,
                helper: None,
                face: None,
            },
            now,
        )
    }

    fn challenger_start(&self, body: &[u8], now: u64) -> Answer {
        let Some(challenger) = &self.challenger else {
            return refuse(404, "not-found", "no such check");
        };
        let (ask, account) = match parse(body) {
            Ok(parsed) => parsed,
            Err(answer) => return answer,
        };
        let former = match self.former(&ask) {
            Ok(former) => former,
            Err(answer) => return answer,
        };
        let mut random = [0u8; 16];
        if getrandom::fill(&mut random).is_err() {
            return refuse(500, "system", "no random numbers");
        }
        let state = hex(&random);
        let url = match challenger.start(&state) {
            Ok(url) => url,
            Err(e) => return refuse(502, "check", &e),
        };
        let Ok(mut sessions) = self.sessions.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        sessions.retain(|_, s| now.saturating_sub(s.opened) < SESSION_SECS);
        if sessions.len() >= MAX_SESSIONS {
            return refuse(503, "busy", "too many open checks, try later");
        }
        sessions.insert(
            state,
            Session {
                account,
                former,
                ticket: ask.ticket,
                helper: None,
                opened: now,
            },
        );
        (200, json!({ "url": url }))
    }

    fn challenger_callback(&self, query: &str, now: u64) -> Answer {
        let Some(challenger) = &self.challenger else {
            return refuse(404, "not-found", "no such check");
        };
        let value = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| unescape(value))
        };
        let (Some(code), Some(state)) = (value("code"), value("state")) else {
            return refuse(400, "request", "code and state are needed");
        };
        let session = match self.sessions.lock() {
            Ok(mut sessions) => sessions.remove(&state),
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        let Some(session) = session.filter(|s| now.saturating_sub(s.opened) < SESSION_SECS) else {
            return refuse(410, "expired", "this check is not open (any more)");
        };
        let person = match challenger.finish(&code) {
            Ok(person) => person,
            Err(e) => return refuse(502, "check", &e),
        };
        self.issue(
            Request {
                account: session.account,
                person,
                proof: "challenger".into(),
                former: session.former,
                ticket: session.ticket,
                helper: None,
                face: None,
            },
            now,
        )
    }

    fn document_start(&self, body: &[u8], now: u64) -> Answer {
        if self.document.is_none() {
            return refuse(404, "not-found", "no such check");
        }
        let (ask, account) = match parse(body) {
            Ok(parsed) => parsed,
            Err(answer) => return answer,
        };
        let former = match self.former(&ask) {
            Ok(former) => former,
            Err(answer) => return answer,
        };
        let helper = match ask.helper.as_deref().map(unhex_n::<32>) {
            None => None,
            Some(None) => return refuse(400, "request", "helper: 32 bytes in hexadecimal"),
            Some(Some(helper)) if helper == account => None,
            Some(Some(helper)) => Some(hex(&helper)),
        };
        let mut random = [0u8; 56];
        if getrandom::fill(&mut random).is_err() {
            return refuse(500, "system", "no random numbers");
        }
        let (id, nonces) = random.split_at(16);
        let (phone, chip) = nonces.split_at(32);
        let (Ok(phone_nonce), Ok(chip_nonce)) =
            (<[u8; 32]>::try_from(phone), <[u8; 8]>::try_from(chip))
        else {
            return refuse(500, "system", "no random numbers");
        };
        let id = hex(id);
        let Ok(mut sessions) = self.documents.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        sessions.retain(|_, s| now.saturating_sub(s.base.opened) < DOCUMENT_SECS);
        if sessions.len() >= MAX_SESSIONS {
            return refuse(503, "busy", "too many checks open; try again later");
        }
        sessions.insert(
            id.clone(),
            DocumentSession {
                base: Session {
                    account,
                    former,
                    ticket: ask.ticket,
                    helper,
                    opened: now,
                },
                phone_nonce,
                chip_nonce,
                challenge: None,
                tries: 0,
            },
        );
        (
            200,
            json!({
                "session": id,
                "nonce": base64(&phone_nonce),
                "chipNonce": base64(&chip_nonce),
                "validSeconds": DOCUMENT_SECS,
            }),
        )
    }

    fn document_moves(&self, body: &[u8], now: u64) -> Answer {
        let Some(document) = &self.document else {
            return refuse(404, "not-found", "no such check");
        };
        let moves: Moves = match serde_json::from_slice(body) {
            Ok(moves) => moves,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let Ok(mut sessions) = self.documents.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        let Some(session) = sessions
            .get_mut(&moves.session)
            .filter(|s| now.saturating_sub(s.base.opened) < DOCUMENT_SECS)
        else {
            return refuse(404, "session", "unknown or used session; start again");
        };
        let tries = document.rules().tries;
        if session.tries >= tries {
            return (
                429,
                json!({
                    "error": "tries",
                    "message": "no try left in this session: verify with Didit, or start again later",
                    "didit": true,
                }),
            );
        }
        let steps = match document.challenge() {
            Ok(steps) => steps,
            Err(e) => return refuse(500, "system", &e),
        };
        let words: Vec<&str> = steps.iter().map(|s| s.word()).collect();
        session.challenge = Some((steps, now));
        session.tries = session.tries.saturating_add(1);
        (
            200,
            json!({
                "steps": words,
                "moves": words,
                "validSeconds": CHALLENGE_SECS,
                "triesLeft": tries.saturating_sub(session.tries),
            }),
        )
    }

    /// Puts a session back after a try that may be repeated, without its
    /// used challenge.
    fn put_back(&self, id: String, mut session: DocumentSession) {
        session.challenge = None;
        self.keep(id, session);
    }

    /// Puts a session back as it was (a request that could not be read
    /// costs no try).
    fn keep(&self, id: String, session: DocumentSession) {
        if let Ok(mut sessions) = self.documents.lock() {
            sessions.insert(id, session);
        }
    }

    fn document_finish(&self, body: &[u8], now: u64) -> Answer {
        let Some(document) = &self.document else {
            return refuse(404, "not-found", "no such check");
        };
        let finish: Finish = match serde_json::from_slice(body) {
            Ok(finish) => finish,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let session = match self.documents.lock() {
            Ok(mut sessions) => sessions.remove(&finish.session),
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        let Some(session) = session.filter(|s| now.saturating_sub(s.base.opened) < DOCUMENT_SECS)
        else {
            return refuse(404, "session", "unknown or used session; start again");
        };
        let steps = match &session.challenge {
            Some((steps, issued)) if now.saturating_sub(*issued) <= CHALLENGE_SECS => steps.clone(),
            Some(_) => {
                self.put_back(finish.session.clone(), session);
                return refuse(
                    409,
                    "challenge",
                    "the steps were asked for too long ago; ask for new ones",
                );
            }
            None => {
                self.put_back(finish.session.clone(), session);
                return refuse(409, "session", "ask for the steps first");
            }
        };
        let parsed = match parse_finish(&finish) {
            Ok(parsed) => parsed,
            Err(answer) => {
                self.keep(finish.session.clone(), session);
                return answer;
            }
        };
        let answer = match &parsed.face {
            Face::Phone(dg2, outcome) => FaceAnswer::Phone { dg2, outcome },
            Face::Frames(dg2, frames) => FaceAnswer::Frames { dg2, frames },
        };
        let nonces = Nonces {
            session: &finish.session,
            phone: &session.phone_nonce,
            chip: &session.chip_nonce,
        };
        let checked = match document.finish(
            &nonces,
            &steps,
            &parsed.chip,
            &answer,
            &parsed.phone,
            now,
        ) {
            Ok(checked) => checked,
            Err(DocumentRefusal::Face(words)) => {
                let left = document.rules().tries.saturating_sub(session.tries);
                if left > 0 {
                    self.put_back(finish.session.clone(), session);
                    return (
                        422,
                        json!({
                            "error": "face",
                            "message": words,
                            "retry": true,
                            "triesLeft": left,
                        }),
                    );
                }
                return (
                    422,
                    json!({
                        "error": "face",
                        "message": format!("{words} – no try left in this session: verify with Didit"),
                        "retry": false,
                        "didit": true,
                    }),
                );
            }
            Err(why @ DocumentRefusal::Request(_)) => {
                self.keep(finish.session.clone(), session);
                return refuse(400, why.code(), &why.message());
            }
            Err(why @ DocumentRefusal::Spot(_)) => return refuse(409, why.code(), &why.message()),
            Err(why) => return refuse(422, why.code(), &why.message()),
        };
        let proof = match (&session.base.helper, document.rules().policy) {
            (Some(_), _) => "via-helper",
            (None, Policy::Phone) => "document-phone",
            (None, Policy::Server) => "document-chip",
        };
        self.issue(
            Request {
                account: session.base.account,
                person: checked.person,
                proof: proof.into(),
                former: session.base.former,
                ticket: session.base.ticket,
                helper: session.base.helper,
                face: checked.print,
            },
            now,
        )
    }

    /// The file of a face model a request names (`GET
    /// /v1/face-models/<file>`); `None` for any other address or name.
    #[must_use]
    pub fn model_file(&self, method: &str, target: &str) -> Option<Option<std::path::PathBuf>> {
        let path = target.split('?').next()?;
        let name = path.strip_prefix("/v1/face-models/")?;
        if method != "GET" {
            return Some(None);
        }
        Some(self.document.as_ref().and_then(|d| d.models().path(name)))
    }

    fn relay(&self, body: &[u8], now: u64, put: bool) -> Answer {
        let word: RelayWord = match serde_json::from_slice(body) {
            Ok(word) => word,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let Ok(mut relay) = self.relay.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        let done = if put {
            let Some(data) = &word.data else {
                return refuse(400, "request", "data is needed");
            };
            relay
                .put(&word.name, &word.slot, data, now)
                .map(|()| json!({}))
        } else {
            relay
                .take(&word.name, &word.slot, now)
                .map(|data| json!({ "data": data }))
        };
        match done {
            Ok(answer) => (200, answer),
            Err(why) => refuse(
                if why == crate::relay::RelayRefusal::Busy {
                    503
                } else {
                    400
                },
                why.code(),
                why.message(),
            ),
        }
    }

    /// Answers one request. `target` is path and query as sent.
    pub fn handle(&self, method: &str, target: &str, body: &[u8], now: u64) -> Answer {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match (method, path) {
            ("GET", "/v1/info") => self.info(),
            ("POST", "/v1/test-check") => self.test_check(body, now),
            ("POST", "/v1/challenger/start") => self.challenger_start(body, now),
            ("GET", "/v1/challenger/callback") => self.challenger_callback(query, now),
            ("POST", "/v1/document/start") => self.document_start(body, now),
            ("POST", "/v1/document/moves") => self.document_moves(body, now),
            ("POST", "/v1/document/finish") => self.document_finish(body, now),
            ("POST", "/v1/relay/put") => self.relay(body, now, true),
            ("POST", "/v1/relay/take") => self.relay(body, now, false),
            _ => refuse(404, "not-found", "no such address"),
        }
    }
}

/// The face part of a finish request, decoded.
enum Face {
    Phone(GroupDigests, Outcome),
    Frames(Vec<u8>, Vec<Vec<u8>>),
}

/// A finish request, decoded.
struct Parsed {
    chip: ChipData,
    face: Face,
    phone: PhoneProof,
}

fn parse_finish(finish: &Finish) -> Result<Parsed, Answer> {
    let bad = |what: &str| refuse(400, "request", what);
    let (Some(sod), Some(dg1)) = (unbase64(&finish.sod), unbase64(&finish.dg1)) else {
        return Err(bad("chip data: base64"));
    };
    let optional = |field: &Option<String>| match field {
        Some(text) => unbase64(text).map(Some),
        None => Some(None),
    };
    let (Some(dg14), Some(dg15), Some(active)) = (
        optional(&finish.dg14),
        optional(&finish.dg15),
        optional(&finish.active),
    ) else {
        return Err(bad("chip data: base64"));
    };
    let face = match (
        &finish.dg2,
        finish.frames.is_empty(),
        &finish.dg2_digests,
        &finish.outcome,
    ) {
        (None, true, Some(digests), Some(outcome)) => {
            let digests = unbase64(digests)
                .as_deref()
                .and_then(GroupDigests::from_bytes)
                .ok_or_else(|| bad("dg2Digests: 192 bytes in base64"))?;
            let outcome = unbase64(outcome)
                .as_deref()
                .and_then(Outcome::from_bytes)
                .ok_or_else(|| bad("outcome: 13 bytes in base64 (capita_face::outcome)"))?;
            Face::Phone(digests, outcome)
        }
        (Some(dg2), false, None, None) => {
            let dg2 = unbase64(dg2).ok_or_else(|| bad("dg2: base64"))?;
            let frames = finish
                .frames
                .iter()
                .map(|f| unbase64(f))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("frames: base64 pictures"))?;
            Face::Frames(dg2, frames)
        }
        _ => {
            return Err(bad(
                "either dg2Digests and outcome (face check on the phone) or dg2 and frames (face check here)",
            ))
        }
    };
    let phone = finish
        .phone
        .decode()
        .ok_or_else(|| bad("phone check: base64"))?;
    Ok(Parsed {
        chip: ChipData {
            sod,
            dg1,
            dg14,
            dg15,
            active,
            chip_authenticated: finish.chip_authenticated,
        },
        face,
        phone,
    })
}

fn parse(body: &[u8]) -> Result<(Ask, [u8; 32]), Answer> {
    let ask: Ask =
        serde_json::from_slice(body).map_err(|e| refuse(400, "request", &e.to_string()))?;
    let account = unhex_n::<32>(&ask.account)
        .ok_or_else(|| refuse(400, "request", "account: 32 bytes in hexadecimal"))?;
    Ok((ask, account))
}

/// Seconds since the Unix epoch.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Headers that let the app call the service from its own origin.
fn cors() -> Vec<tiny_http::Header> {
    [
        ("Access-Control-Allow-Origin", "*"),
        ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
        ("Access-Control-Allow-Headers", "content-type"),
        ("Access-Control-Max-Age", "600"),
    ]
    .iter()
    .filter_map(|(k, v)| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).ok())
    .collect()
}

/// Listens on `listen` and answers requests until the process ends.
pub fn serve<K, S>(app: &App<K, S>, listen: &str) -> Result<(), String>
where
    K: KeyService + Send,
    S: Store + Send,
{
    let server = tiny_http::Server::http(listen).map_err(|e| format!("{listen}: {e}"))?;
    eprintln!("capita-issuer: listening on {listen}");
    serve_on(app, &server);
    Ok(())
}

/// Answers the requests of `server` until it is unblocked, once per thread.
pub fn serve_on<K, S>(app: &App<K, S>, server: &tiny_http::Server)
where
    K: KeyService + Send,
    S: Store + Send,
{
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Ok(mut request) = server.recv() {
                    let limit = if request.url().starts_with("/v1/document/finish") {
                        DOCUMENT_MAX_BODY
                    } else {
                        MAX_BODY
                    };
                    let mut body = Vec::new();
                    let read = request
                        .as_reader()
                        .take(limit.saturating_add(1))
                        .read_to_end(&mut body);
                    // The app runs on another origin (app.capitamoney.com, the
                    // Android shell): it may call the service; no cookies,
                    // no credentials, so any origin.
                    if request.method() == &tiny_http::Method::Options {
                        let mut response = tiny_http::Response::empty(204);
                        for header in cors() {
                            response.add_header(header);
                        }
                        let _ = request.respond(response);
                        continue;
                    }
                    let method = request.method().as_str().to_owned();
                    if let Some(file) = app.model_file(&method, request.url()) {
                        let path = request.url().split('?').next().unwrap_or_default();
                        let opened = file.and_then(|f| std::fs::File::open(f).ok());
                        eprintln!(
                            "{method} {path} {}",
                            if opened.is_some() { 200 } else { 404 }
                        );
                        let _ = match opened {
                            Some(opened) => {
                                let mut response = tiny_http::Response::from_file(opened);
                                for (k, v) in [
                                    ("Content-Type", "application/octet-stream"),
                                    ("Cache-Control", "public, max-age=31536000, immutable"),
                                ] {
                                    if let Ok(h) =
                                        tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes())
                                    {
                                        response.add_header(h);
                                    }
                                }
                                for header in cors() {
                                    response.add_header(header);
                                }
                                request.respond(response)
                            }
                            None => {
                                let mut response = tiny_http::Response::from_string(
                                    refuse(404, "not-found", "no such model").1.to_string(),
                                )
                                .with_status_code(404);
                                for header in cors() {
                                    response.add_header(header);
                                }
                                request.respond(response)
                            }
                        };
                        continue;
                    }
                    let (status, answer) = match read {
                        Ok(_) if body.len() as u64 > limit => {
                            refuse(413, "request", "request too long")
                        }
                        Ok(_) => {
                            let method = request.method().as_str().to_owned();
                            app.handle(&method, request.url(), &body, now())
                        }
                        Err(_) => refuse(400, "request", "unreadable request"),
                    };
                    // Path without query: a query may hold a code.
                    let path = request.url().split('?').next().unwrap_or_default();
                    eprintln!("{} {path} {status}", request.method());
                    let mut response = tiny_http::Response::from_string(answer.to_string())
                        .with_status_code(status);
                    if let Ok(header) = tiny_http::Header::from_bytes(
                        &b"Content-Type"[..],
                        &b"application/json; charset=utf-8"[..],
                    ) {
                        response.add_header(header);
                    }
                    for header in cors() {
                        response.add_header(header);
                    }
                    let _ = request.respond(response);
                }
            });
        }
    });
}
