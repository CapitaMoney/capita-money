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
//! | `POST /v1/document/start`, `…/moves`, `…/finish` | the document check from a checked phone (ADR 0024); `helper` names the phone's own account when it checks somebody else (ADR 0022), `child` a child checked by its parent, without a face check (ADR 0052); the face check on the phone or here by `ondevice.policy` (ADR 0038) |
//! | `POST /v1/vouched/start`, `…/finish` | the check of somebody without any document, on a helper's phone (ADR 0195): face only, the steps from `/v1/document/moves`; the chain wants the word of the helper and of others besides |
//! | `POST /v1/didit/start`, `…/result`, `…/done` | the backup check at Didit (ADR 0059): opens it and answers the address to go to; asks how it ended and answers with a claim (202 while it runs); the phone has its claim |
//! | `POST /v1/email/start`, `…/confirm` | the e-mail step (ADR 0181), before there is an account: sends a code to `to` and answers the session; the code of the mail |
//! | `POST /v1/before` | the answer to „Did you have a Capita account before?“, asked (409 `ask-before`) when a finished check fits another account already (ADR 0051); answers with a claim |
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
//!   "signature": "0x…",
//!   "nameCard": "0x…" }
//! ```
//!
//! `call` is `credential.requestMove` when the person holds another
//! account (a lost key); `from` then names it. `born` is the date of birth
//! a document check read (`null` without one): the ledger issues money by
//! age (ADR 0026). `nameCard` is not for the chain: the name for the chat,
//! signed for this account, which only the phone keeps (ADR 0032).
//!
//! The service is meant to stand behind a web server that speaks TLS. It
//! writes no personal data to its log. Reading and writing, and the limits
//! on slow callers, are `capita-http` (ADR 0040).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use capita_core::types::Date as Born;
use capita_face::embed::Print;
use capita_face::live::Step;
use capita_face::outcome::{print_from_bytes, Outcome};
use capita_http::{Lane, Refused, Response, Rule, Server};
use capita_mrtd::digests::GroupDigests;
use capita_person_key::canonical::Date;
use capita_person_key::KeyService;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::checks::{unescape, Challenger, Stated};
use crate::config::ChatPlace;
use crate::didit::{Didit, No, Signed, Why};
use crate::document::{Checked, ChipData, DocumentCheck, DocumentRefusal, FaceAnswer, Nonces};
use crate::email::EmailCheck;
use crate::issue::{child_account, Action, Issued, Person, Refusal, Request, Service, VIA_PARENT};
use crate::ondevice::{Policy, CHALLENGE_SECS};
use crate::phone::PhoneProof;
use crate::relay::Relay;
use crate::state_id::{Kind, StateId, Unfit};
use crate::store::Store;
use crate::vouched::{self, born_line, Helpers};
use crate::{hex, unhex_n};

/// Longest request body read, in bytes.
const MAX_BODY: usize = 16 * 1024;

/// The same for a wallet's answer: a credential with its certificates.
const WALLET_MAX_BODY: usize = 128 * 1024;
/// How long a person has to come back from Challenger, in seconds.
const SESSION_SECS: u64 = 3 * 3_600;
/// Longest request of a document check: chip data and frames, in base64.
const DOCUMENT_MAX_BODY: usize = 16 * 1024 * 1024;
/// How long a document check may take from start to finish, in seconds:
/// holding a document to the phone may take a while, and a failed face
/// check may be tried again (`ondevice.tries`); each challenge holds
/// [`CHALLENGE_SECS`].
pub const DOCUMENT_SECS: u64 = 15 * 60;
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
    /// A parent checks their child (ADR 0052): whose child, and which.
    #[serde(default)]
    pub child: Option<Child>,
}

/// Which child: `account` must be the one these two make
/// ([`crate::issue::child_account`]).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Child {
    /// The family: the first account the parent had, 32 bytes in
    /// hexadecimal (`family.familyOf` on the chain).
    pub family: String,
    /// What tells the children of the family apart: 16 random bytes the
    /// parent's phone drew, in hexadecimal; the same at every renewal
    /// (`family.ofFamily` on the chain).
    pub mark: String,
}

struct Session {
    account: [u8; 32],
    /// A parent checks their child.
    child: bool,
    /// Somebody without a document, with the date of birth they state.
    vouched: Option<Born>,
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
    /// Whether it counts already as one of the account's checks of the day.
    counted: bool,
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
    chat: Option<ChatPlace>,
    works: Option<String>,
    document: Option<DocumentCheck>,
    helpers: Option<Helpers>,
    didit: Option<Didit>,
    state_id: Option<StateId>,
    email: Option<EmailCheck>,
    documents: Mutex<BTreeMap<String, DocumentSession>>,
    relay: Mutex<Relay>,
    /// Finished checks that wait for the person's answer
    /// ([`Refusal::AskBefore`]), by a random name, with the time.
    asked: Mutex<BTreeMap<String, (Passed, u64)>>,
    /// The day, and how many document checks of an account came to their
    /// end on it.
    checks_today: Mutex<(u64, BTreeMap<[u8; 32], u32>)>,
}

/// What the three addresses of the backup check accept.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiditWord {
    /// Whom it is about; the same each time.
    ask: Ask,
    /// `start`: why the own check does not do.
    #[serde(default)]
    why: Option<Why>,
    /// `start`: the word of the account.
    #[serde(default)]
    signed: Option<Signed>,
    /// `result`, `done`: the name `start` answered.
    #[serde(default)]
    check: Option<String>,
    /// `result`: „Did you have a Capita account before?“, asked before.
    #[serde(default)]
    before: Option<bool>,
}

/// What `POST /v1/state-id/start` and `…/result` accept.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateWord {
    /// Whom it is about; the same both times.
    ask: Ask,
    /// `start`: which way.
    #[serde(default)]
    way: Option<Kind>,
    /// `start`: the word of the account.
    #[serde(default)]
    signed: Option<Signed>,
    /// `result`: the name `start` answered.
    #[serde(default)]
    check: Option<String>,
    /// `result`: the word the browser came back with.
    #[serde(default)]
    word: Option<String>,
    /// `result`: „Did you have a Capita account before?“, if known.
    #[serde(default)]
    before: Option<bool>,
}

/// What `POST /v1/email/start` accepts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmailStart {
    /// The address as it was typed.
    to: String,
    /// The language of the mail.
    lang: String,
}

/// What `POST /v1/email/confirm` accepts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmailConfirm {
    /// What `start` answered.
    session: String,
    /// The code of the mail.
    code: String,
}

/// A check that passed, with or without a document.
#[derive(Clone)]
enum Passed {
    Document(Box<Request>),
    Vouched(Box<vouched::Ask>),
}

impl Passed {
    fn before(&mut self) -> &mut Option<bool> {
        match self {
            Self::Document(request) => &mut request.before,
            Self::Vouched(ask) => &mut ask.before,
        }
    }
}

impl From<Request> for Passed {
    fn from(request: Request) -> Self {
        Self::Document(Box::new(request))
    }
}

impl From<vouched::Ask> for Passed {
    fn from(ask: vouched::Ask) -> Self {
        Self::Vouched(Box::new(ask))
    }
}

/// What `POST /v1/vouched/start` accepts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VouchedStart {
    /// The account of the person, 32 bytes in hexadecimal.
    account: String,
    /// The account of the helper whose phone this is.
    helper: String,
    /// The date of birth the person states, `YYYY-MM-DD`.
    born: String,
    /// A ticket that pays for the verification.
    #[serde(default)]
    ticket: Option<String>,
}

/// What `POST /v1/vouched/finish` accepts, binary parts in base64.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VouchedFinish {
    /// The session `start` answered.
    session: String,
    /// The outcome of the face check on the phone (13 bytes).
    outcome: String,
    /// The print of the first straight picture (512 bytes).
    print: String,
    /// The phone check (ADR 0024).
    phone: PhoneJson,
    /// The word of the helper's account for this very check
    /// ([`vouched::helper_tag`]).
    signed: Signed,
}

/// What `POST /v1/before` accepts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Before {
    /// The name the question came with.
    question: String,
    /// „Did you have a Capita account before?“
    before: bool,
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
    /// The face print of the chip photo (512 bytes,
    /// `capita_face::outcome::print_to_bytes`): face check on the phone,
    /// only when the service does face dedup (`faceDedup` of `/v1/info`).
    #[serde(default)]
    pub print: Option<String>,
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
        Refusal::Held { .. }
        | Refusal::HeldNamesake { .. }
        | Refusal::AskBefore
        | Refusal::DoubleAccount => 409,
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
        "nameCard": issued.name_card.as_ref().map(|card| format!("0x{}", hex(card))),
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
            chat: None,
            works: None,
            document: None,
            helpers: None,
            didit: None,
            state_id: None,
            email: None,
            documents: Mutex::new(BTreeMap::new()),
            relay: Mutex::new(Relay::default()),
            asked: Mutex::new(BTreeMap::new()),
            checks_today: Mutex::new((0, BTreeMap::new())),
        }
    }

    /// Runs `f` with the service (the command line, tests); `None` if it
    /// is unavailable.
    pub fn with_service<R>(&self, f: impl FnOnce(&Service<K, S>) -> R) -> Option<R> {
        self.service.lock().ok().map(|service| f(&service))
    }

    /// The same, for what the board decides while the service runs.
    pub fn with_service_mut<R>(&self, f: impl FnOnce(&mut Service<K, S>) -> R) -> Option<R> {
        self.service.lock().ok().map(|mut service| f(&mut service))
    }

    /// The service with the document check (chip + face) as well.
    #[must_use]
    pub fn with_document(mut self, document: DocumentCheck) -> Self {
        self.document = Some(document);
        self
    }

    /// The service tells the apps where the chat is.
    #[must_use]
    pub fn with_chat(mut self, chat: Option<ChatPlace>) -> Self {
        self.chat = chat;
        self
    }

    /// The service tells the apps where works are checked.
    #[must_use]
    pub fn with_works(mut self, works: Option<String>) -> Self {
        self.works = works;
        self
    }

    /// The service with the backup check at Didit as well.
    #[must_use]
    pub fn with_didit(mut self, didit: Didit) -> Self {
        self.didit = Some(didit);
        self
    }

    /// The service with the e-mail step as well.
    #[must_use]
    pub fn with_email(mut self, email: EmailCheck) -> Self {
        self.email = Some(email);
        self
    }

    /// `POST /v1/email/start` and `…/confirm`: nothing about the address
    /// goes back, nor into the log.
    fn email(&self, body: &[u8], start: bool, now: u64) -> Answer {
        let Some(email) = &self.email else {
            return refuse(404, "off", "this service confirms no e-mail address");
        };
        let done = if start {
            let Ok(word) = serde_json::from_slice::<EmailStart>(body) else {
                return refuse(400, "request", "to and lang are needed");
            };
            email.start(&word.to, &word.lang, now).map(|sent| {
                // `code` is null unless the mail is only played.
                json!({ "session": sent.session, "minutes": sent.minutes, "code": sent.code })
            })
        } else {
            let Ok(word) = serde_json::from_slice::<EmailConfirm>(body) else {
                return refuse(400, "request", "session and code are needed");
            };
            email
                .confirm(&word.session, &word.code, now)
                .map(|_| json!({}))
        };
        done.map_or_else(no_mail, |answer| (200, answer))
    }

    /// The backup check, if the service has it.
    #[must_use]
    pub const fn didit(&self) -> Option<&Didit> {
        self.didit.as_ref()
    }

    /// `GET /v1/info`.
    pub fn info(&self) -> Answer {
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
        if self.helpers.is_some() {
            checks.push("vouched");
        }
        if self.didit.is_some() {
            checks.push("didit");
        }
        if let Some(ids) = &self.state_id {
            checks.extend(ids.ways());
        }
        if self.email.is_some() {
            checks.push("email");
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
                "renewSeconds": settings.rules.renew_window,
                // Face dedup (rule 33): the app asks for consent to keeping
                // the face print before the document check (GDPR Art. 9).
                "faceDedup": settings.rules.face_dedup,
                // Children (ADR 0052): who is checked by a parent.
                "children": {
                    "level": settings.rules.child_level,
                    "ownCheckFromAge": settings.rules.own_check_from_age,
                    "parentCheckUntilAge": settings.rules.parent_check_until_age,
                },
                "checks": checks,
                "phones": phones.unwrap_or_default(),
                // The face check of the document check (ADR 0038): where it
                // runs and the rule values the app checks with first.
                "faceCheck": face.unwrap_or(Value::Null),
                // Where the chat's relays and mailbox are (ADR 0070); null:
                // this service names none.
                "chat": self.chat.clone(),
                // Where a seller's phone brings its works to be checked (ADR
                // 0151); null: nowhere yet.
                "works": self.works.clone(),
                "handover": true,
            }),
        )
    }

    /// The service for people without a document too, checked by these
    /// helpers (ADR 0195).
    #[must_use]
    pub fn with_helpers(mut self, helpers: Helpers) -> Self {
        self.helpers = Some(helpers);
        self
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

    fn issue(&self, passed: impl Into<Passed>, now: u64) -> Answer {
        let mut passed = passed.into();
        let Ok(mut service) = self.service.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        // Kept only for the one question the service may have to ask.
        let again = passed.before().is_none().then(|| passed.clone());
        let issued = match passed {
            Passed::Document(request) => service.issue(*request, now),
            Passed::Vouched(ask) => service.issue_vouched(*ask, now),
        };
        let why = match issued {
            Ok(issued) => return (200, call_json(&issued)),
            Err(why) => why,
        };
        drop(service);
        match (why, again) {
            (Refusal::AskBefore, Some(passed)) => self.ask_before(passed, now),
            (why, _) => refusal(&why),
        }
    }

    /// Keeps a finished check until the person answered whether they had an
    /// account before (ADR 0051).
    fn ask_before(&self, passed: Passed, now: u64) -> Answer {
        let mut random = [0u8; 16];
        if getrandom::fill(&mut random).is_err() {
            return refuse(500, "system", "no random numbers");
        }
        let question = hex(&random);
        let Ok(mut asked) = self.asked.lock() else {
            return refuse(500, "system", "service unavailable");
        };
        asked.retain(|_, (_, at)| now.saturating_sub(*at) < DOCUMENT_SECS);
        if asked.len() >= MAX_SESSIONS {
            return refuse(503, "busy", "too many open checks, try later");
        }
        asked.insert(question.clone(), (passed, now));
        let (status, mut answer) = refusal(&Refusal::AskBefore);
        if let Some(fields) = answer.as_object_mut() {
            fields.insert("question".into(), json!(question));
            fields.insert("validSeconds".into(), json!(DOCUMENT_SECS));
        }
        (status, answer)
    }

    fn before(&self, body: &[u8], now: u64) -> Answer {
        let word: Before = match serde_json::from_slice(body) {
            Ok(word) => word,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let kept = match self.asked.lock() {
            Ok(mut asked) => asked.remove(&word.question),
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        let Some((mut passed, _)) = kept.filter(|(_, at)| now.saturating_sub(*at) < DOCUMENT_SECS)
        else {
            return refuse(410, "expired", "this check is not open (any more)");
        };
        *passed.before() = Some(word.before);
        self.issue(passed, now)
    }

    /// Whether `account` has no document check left today
    /// (`verification.sessions_per_day`).
    fn no_check_left(&self, account: &[u8; 32], now: u64) -> bool {
        let limit = match self.service.lock() {
            Ok(service) => service.settings().rules.sessions_per_day,
            Err(_) => return true,
        };
        let Ok(today) = self.checks_today.lock() else {
            return true;
        };
        limit > 0
            && today.0 == now / 86_400
            && today.1.get(account).is_some_and(|count| *count >= limit)
    }

    /// Counts a check a genuine phone brought to its end. Not at the start:
    /// anybody may start one in the name of any account, and would else use
    /// up a stranger's checks.
    fn count_check(&self, account: [u8; 32], now: u64) {
        if let Ok(mut today) = self.checks_today.lock() {
            if today.0 != now / 86_400 {
                *today = (now / 86_400, BTreeMap::new());
            }
            let count = today.1.entry(account).or_default();
            *count = count.saturating_add(1);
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
                check: None,
                account,
                person,
                proof: if ask.child.is_some() {
                    VIA_PARENT
                } else {
                    "test"
                }
                .into(),
                former,
                ticket: ask.ticket,
                helper: None,
                face: None,
                before: None,
                child: ask.child.is_some(),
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
        if ask.child.is_some() {
            return refuse(400, "request", "child: this check reads no document");
        }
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
                child: false,
                vouched: None,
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
                check: None,
                account: session.account,
                person,
                proof: "challenger".into(),
                former: session.former,
                ticket: session.ticket,
                helper: None,
                face: None,
                before: None,
                child: false,
            },
            now,
        )
    }

    /// With the checks by a state's identity.
    #[must_use]
    pub fn with_state_id(mut self, ids: StateId) -> Self {
        self.state_id = Some(ids);
        self
    }

    /// `POST /v1/state-id/start`, `…/result` (ADR 0103).
    fn state_step(&self, body: &[u8], start: bool, now: u64) -> Answer {
        let Some(ids) = &self.state_id else {
            return refuse(404, "not-found", "no such check");
        };
        let word: StateWord = match serde_json::from_slice(body) {
            Ok(word) => word,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let account = match unhex_n::<32>(&word.ask.account) {
            Some(account) if word.ask.child.is_none() && word.ask.helper.is_none() => account,
            Some(_) => {
                return refuse(
                    400,
                    "request",
                    "this check is for the person themselves: no child, no helper",
                )
            }
            None => return refuse(400, "request", "account: 32 bytes in hexadecimal"),
        };
        if self.no_check_left(&account, now) {
            return checks_today();
        }
        match (
            start,
            word.way,
            word.signed,
            word.check.zip(word.before),
            word.word,
        ) {
            (true, Some(way), Some(signed), None, None) => {
                let (audience, unpaid) = match self.service.lock() {
                    Ok(service) => (
                        service.settings().audience.0,
                        service.paid(word.ask.ticket.clone()).err(),
                    ),
                    Err(_) => return refuse(500, "system", "service unavailable"),
                };
                if !signed.says(
                    crate::state_id::START_TAG,
                    &account,
                    &audience,
                    &ids.sites(),
                    now,
                ) {
                    return refuse(403, "signature", "not signed by this account just now");
                }
                if let Some(why) = unpaid {
                    return refusal(&why);
                }
                match ids.start(account, way, now) {
                    Ok((check, url)) => (200, json!({ "check": check, "url": url })),
                    Err(why) => unfit(&why),
                }
            }
            (false, None, None, Some((check, before)), Some(shown)) => {
                let former = match self.former(&word.ask) {
                    Ok(former) => former,
                    Err(answer) => return answer,
                };
                match ids.result(&check, &account, &shown, now) {
                    Ok((way, person)) => {
                        let answer = self.issue(
                            Request {
                                account,
                                person,
                                proof: way.proof().into(),
                                former,
                                ticket: word.ask.ticket,
                                helper: None,
                                face: None,
                                before: Some(before),
                                child: false,
                                check: Some(check),
                            },
                            now,
                        );
                        if answer.0 == 200 {
                            self.count_check(account, now);
                        }
                        answer
                    }
                    Err(why) => unfit(&why),
                }
            }
            _ => refuse(
                400,
                "request",
                "start: ask, way, signed; result: ask, check, word, before",
            ),
        }
    }

    /// What wallets, the `AusweisApp` and browsers ask for: no JSON of the
    /// app's. `None`: another address.
    fn state_page(&self, method: &str, target: &str, body: &[u8], now: u64) -> Option<Response> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let (place, id) = path.rsplit_once('/')?;
        let place = place.strip_prefix("/v1/")?;
        let missing = || Response::new(404, "");
        let form = |text: &str, name: &str| {
            text.split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(n, _)| *n == name)
                .map(|(_, value)| unescape(value))
        };
        let own = std::str::from_utf8(body).unwrap_or_default();
        let page = match (method, place) {
            ("GET" | "POST", "wallet/question") => {
                let nonce = form(own, "wallet_nonce").filter(|n| n.len() <= 512);
                let ids = self.state_id.as_ref()?;
                ids.question(id, nonce.as_deref(), now)
                    .map_or_else(missing, |text| {
                        Response::new(200, text)
                            .header("content-type", "application/oauth-authz-req+jwt")
                    })
            }
            ("POST", "wallet/answer") => {
                let sealed = form(own, "response");
                if sealed.is_none() && form(own, "error").is_none() {
                    return Some(Response::new(400, ""));
                }
                let ids = self.state_id.as_ref()?;
                ids.answer(id, sealed.as_deref(), now).map_or_else(
                    || Response::json(400, &json!({ "error": "invalid_request" })),
                    |to| Response::json(200, &json!({ "redirect_uri": to.0 })),
                )
            }
            ("GET", "eid/token") => match self.state_id.as_ref()?.token(id, now) {
                Ok(Some(text)) => {
                    Response::new(200, text).header("content-type", "text/xml; charset=utf-8")
                }
                Ok(None) => missing(),
                Err(why) => {
                    eprintln!("capita-issuer: {why:?}");
                    Response::new(503, "")
                }
            },
            ("GET", "eid/back") => {
                let fine = form(query, "ResultMajor").is_some_and(|major| major == "ok");
                match self.state_id.as_ref()?.back(id, fine, now) {
                    Ok(Some(to)) => Response::go_to(&to.0),
                    Ok(None) => missing(),
                    Err(why) => {
                        eprintln!("capita-issuer: {why:?}");
                        Response::new(503, "Bitte diese Seite gleich noch einmal laden. / Please load this page again in a moment.")
                            .header("content-type", "text/plain; charset=utf-8")
                    }
                }
            }
            _ => return None,
        };
        Some(page.header("cache-control", "no-store"))
    }

    /// `POST /v1/didit/start`, `…/result`, `…/done` (ADR 0059).
    fn didit_step(&self, step: &str, body: &[u8], now: u64) -> Answer {
        let Some(didit) = &self.didit else {
            return refuse(404, "not-found", "no such check");
        };
        let word: DiditWord = match serde_json::from_slice(body) {
            Ok(word) => word,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let account = match unhex_n::<32>(&word.ask.account) {
            Some(account) if word.ask.child.is_none() && word.ask.helper.is_none() => account,
            Some(_) => {
                return refuse(
                    400,
                    "request",
                    "this check is for the person themselves: no child, no helper",
                )
            }
            None => return refuse(400, "request", "account: 32 bytes in hexadecimal"),
        };
        let name = hex(&account);
        let (contact, audience, unpaid) = match self.service.lock() {
            Ok(service) => (
                service.contact().to_owned(),
                service.settings().audience.0,
                service.paid(word.ask.ticket.clone()).err(),
            ),
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        match (step, word.check, word.why.zip(word.signed), word.before) {
            ("start", None, Some((why, signed)), None) => {
                if !signed.by(&account, &audience, didit.sites(), now) {
                    return refuse(403, "signature", "not signed by this account just now");
                }
                if let Some(why) = unpaid {
                    return refusal(&why);
                }
                match didit.start(&name, why, now) {
                    Ok((check, url)) => (200, json!({ "check": check, "url": url })),
                    Err(no) => didit_no(&no, &contact),
                }
            }
            ("result", Some(check), None, Some(before)) => {
                let former = match self.former(&word.ask) {
                    Ok(former) => former,
                    Err(answer) => return answer,
                };
                match didit.result(&check, &name, now) {
                    Ok(person) => self.issue(
                        Request {
                            account,
                            person,
                            proof: crate::didit::PROOF.into(),
                            former,
                            ticket: word.ask.ticket,
                            helper: None,
                            face: None,
                            before: Some(before),
                            child: false,
                            check: Some(check),
                        },
                        now,
                    ),
                    Err(no) => didit_no(&no, &contact),
                }
            }
            ("done", Some(check), None, None) => match didit.done(&check, &name) {
                Ok(()) => (200, json!({})),
                Err(no) => didit_no(&no, &contact),
            },
            _ => refuse(
                400,
                "request",
                "start: ask, why, signed; result: ask, check, before; done: ask, check",
            ),
        }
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
        let helper = match helper_of(&ask, &account) {
            Ok(helper) => helper,
            Err(answer) => return answer,
        };
        self.open_session(
            Session {
                account,
                child: ask.child.is_some(),
                vouched: None,
                former,
                ticket: ask.ticket,
                helper,
                opened: now,
            },
            now,
        )
    }

    /// Opens a session of the document check, or of the check of somebody
    /// without one.
    fn open_session(&self, base: Session, now: u64) -> Answer {
        if self.no_check_left(&base.account, now) {
            return checks_today();
        }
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
                base,
                phone_nonce,
                chip_nonce,
                challenge: None,
                tries: 0,
                counted: false,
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
        if session.base.child {
            return refuse(409, "session", "no face check for a child: finish at once");
        }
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

    /// Takes an open session out of the list, with the steps asked for:
    /// none for a child, whose passport is read without a face check.
    /// `vouched`: which of the two kinds of session it must be.
    fn take_session(
        &self,
        id: &str,
        vouched: bool,
        now: u64,
    ) -> Result<(DocumentSession, Vec<Step>), Answer> {
        let session = match self.documents.lock() {
            Ok(mut sessions) => sessions.remove(id),
            Err(_) => return Err(refuse(500, "system", "service unavailable")),
        };
        let Some(session) = session.filter(|s| now.saturating_sub(s.base.opened) < DOCUMENT_SECS)
        else {
            return Err(refuse(
                404,
                "session",
                "unknown or used session; start again",
            ));
        };
        if session.base.vouched.is_some() != vouched {
            self.keep(id.to_owned(), session);
            return Err(refuse(
                409,
                "session",
                "this session is for the other kind of check",
            ));
        }
        let steps = match &session.challenge {
            _ if session.base.child => Vec::new(),
            Some((steps, issued)) if now.saturating_sub(*issued) <= CHALLENGE_SECS => steps.clone(),
            Some(_) => {
                self.put_back(id.to_owned(), session);
                return Err(refuse(
                    409,
                    "challenge",
                    "the steps were asked for too long ago; ask for new ones",
                ));
            }
            None => {
                self.put_back(id.to_owned(), session);
                return Err(refuse(409, "session", "ask for the steps first"));
            }
        };
        Ok((session, steps))
    }

    /// The answer to a check that did not pass: the session stays open for
    /// another try where one helps.
    fn not_passed(
        &self,
        why: &DocumentRefusal,
        id: &str,
        session: DocumentSession,
        tries: u8,
    ) -> Answer {
        match why {
            DocumentRefusal::Face(words) => {
                let left = tries.saturating_sub(session.tries);
                if left > 0 {
                    self.put_back(id.to_owned(), session);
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
                // Didit looks at documents: no way for somebody without one.
                if session.base.vouched.is_some() {
                    return (
                        422,
                        json!({
                            "error": "face",
                            "message": format!("{words} – no try left in this session: start again later"),
                            "retry": false,
                        }),
                    );
                }
                (
                    422,
                    json!({
                        "error": "face",
                        "message": format!("{words} – no try left in this session: verify with Didit"),
                        "retry": false,
                        "didit": true,
                    }),
                )
            }
            DocumentRefusal::Request(_) => {
                self.keep(id.to_owned(), session);
                refuse(400, why.code(), &why.message())
            }
            DocumentRefusal::Spot(_) => refuse(409, why.code(), &why.message()),
            _ => refuse(422, why.code(), &why.message()),
        }
    }

    fn vouched_start(&self, body: &[u8], now: u64) -> Answer {
        let (Some(_), Some(helpers)) = (&self.document, &self.helpers) else {
            return refuse(404, "not-found", "no such check");
        };
        let start: VouchedStart = match serde_json::from_slice(body) {
            Ok(start) => start,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let (Some(account), Some(helper)) =
            (unhex_n::<32>(&start.account), unhex_n::<32>(&start.helper))
        else {
            return refuse(400, "request", "account, helper: 32 bytes in hexadecimal");
        };
        if helper == account {
            return refuse(400, "request", "nobody is their own helper");
        }
        if !helpers.has(&helper) {
            return refuse(403, "not-a-helper", "this account is no helper here");
        }
        let born = Date::parse(&start.born)
            .ok()
            .and_then(|day| Born::new(day.year(), day.month(), day.day()).ok());
        let Some(born) = born else {
            return refuse(400, "request", "born: YYYY-MM-DD");
        };
        self.open_session(
            Session {
                account,
                child: false,
                vouched: Some(born),
                former: None,
                ticket: start.ticket,
                helper: Some(hex(&helper)),
                opened: now,
            },
            now,
        )
    }

    fn vouched_finish(&self, body: &[u8], now: u64) -> Answer {
        let (Some(document), Some(helpers)) = (&self.document, &self.helpers) else {
            return refuse(404, "not-found", "no such check");
        };
        let finish: VouchedFinish = match serde_json::from_slice(body) {
            Ok(finish) => finish,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let outcome = unbase64(&finish.outcome)
            .as_deref()
            .and_then(Outcome::from_bytes);
        let print = unbase64(&finish.print)
            .as_deref()
            .and_then(print_from_bytes);
        let (Some(outcome), Some(print), Some(phone)) = (outcome, print, finish.phone.decode())
        else {
            return refuse(400, "request", "outcome, print, phone: base64");
        };
        let audience = match self.service.lock() {
            Ok(service) => service.settings().audience.0,
            Err(_) => return refuse(500, "system", "service unavailable"),
        };
        let (mut session, steps) = match self.take_session(&finish.session, true, now) {
            Ok(taken) => taken,
            Err(answer) => return answer,
        };
        let helper = session.base.helper.as_deref().and_then(unhex_n::<32>);
        let signed = helper.is_some_and(|helper| {
            helpers.signed(&finish.signed, &helper, &finish.session, &audience, now)
        });
        let (Some(born), Some(helper), true) =
            (session.base.vouched, session.base.helper.clone(), signed)
        else {
            self.keep(finish.session, session);
            return refuse(403, "not-a-helper", "the word of the helper is missing");
        };
        let nonces = Nonces {
            session: &finish.session,
            phone: &session.phone_nonce,
            chip: &session.chip_nonce,
        };
        let line = born_line(born);
        let finished =
            document.finish_vouched(&nonces, &steps, &line, &outcome, &print, &phone, now);
        if counts(&finished) && !session.counted {
            session.counted = true;
            self.count_check(session.base.account, now);
        }
        if let Err(why) = finished {
            return self.not_passed(&why, &finish.session, session, document.rules().tries);
        }
        self.issue(
            vouched::Ask {
                account: session.base.account,
                born,
                print,
                helper,
                ticket: session.base.ticket,
                before: None,
            },
            now,
        )
    }

    fn document_finish(&self, body: &[u8], now: u64) -> Answer {
        let Some(document) = &self.document else {
            return refuse(404, "not-found", "no such check");
        };
        let finish: Finish = match serde_json::from_slice(body) {
            Ok(finish) => finish,
            Err(e) => return refuse(400, "request", &e.to_string()),
        };
        let (mut session, steps) = match self.take_session(&finish.session, false, now) {
            Ok(taken) => taken,
            Err(answer) => return answer,
        };
        let parsed = match parse_finish(&finish) {
            Ok(parsed) => parsed,
            Err(answer) => {
                self.keep(finish.session.clone(), session);
                return answer;
            }
        };
        let nonces = Nonces {
            session: &finish.session,
            phone: &session.phone_nonce,
            chip: &session.chip_nonce,
        };
        let finished = run(document, &nonces, session.base.child, &steps, &parsed, now);
        if counts(&finished) && !session.counted {
            session.counted = true;
            self.count_check(session.base.account, now);
        }
        let checked = match finished {
            Ok(checked) => checked,
            Err(why) => {
                return self.not_passed(&why, &finish.session, session, document.rules().tries)
            }
        };
        self.issue(
            request(session.base, checked, document.rules().policy, None),
            now,
        )
    }

    /// Judges a check that came through the front desk (ADR 0056): the same
    /// checks in the same order as [`App::document_finish`], as of the
    /// moment `arrived` the desk stamped. Answers what the phone would have
    /// been answered; 5xx: not judged, try again later.
    #[must_use]
    pub fn queued(&self, check: &Queued<'_>, now: u64) -> Answer {
        let Some(document) = &self.document else {
            return refuse(503, "system", "no document check");
        };
        let (ask, account) = match parse(check.ask.as_bytes()) {
            Ok(parsed) => parsed,
            Err(answer) => return answer,
        };
        let former = match self.former(&ask) {
            Ok(former) => former,
            Err(answer) => return answer,
        };
        let helper = match helper_of(&ask, &account) {
            Ok(helper) => helper,
            Err(answer) => return answer,
        };
        if self.no_check_left(&account, now) {
            return checks_today();
        }
        let parsed = match parse_finish(check.finish) {
            Ok(parsed) => parsed,
            Err(answer) => return answer,
        };
        let base = Session {
            account,
            child: ask.child.is_some(),
            vouched: None,
            former,
            ticket: ask.ticket,
            helper,
            opened: check.arrived,
        };
        // The desk chose the steps: as many as the rules ask for, or none count.
        if !base.child && !document.rules().asks(check.steps) {
            return refuse(409, "session", "the steps of the face check are missing");
        }
        let finished = run(
            document,
            &check.nonces,
            base.child,
            check.steps,
            &parsed,
            check.arrived,
        );
        let checked = match finished {
            Ok(checked) => checked,
            Err(DocumentRefusal::System(e)) => return refuse(503, "system", &e),
            Err(why) => {
                if counts::<Checked>(&Err(why.clone())) {
                    self.count_check(account, now);
                }
                let retry = matches!(why, DocumentRefusal::Face(_));
                return (
                    422,
                    json!({ "error": why.code(), "message": why.message(), "retry": retry }),
                );
            }
        };
        let answer = self.issue(
            Request {
                check: Some(check.nonces.session.to_owned()),
                ..request(base, checked, document.rules().policy, Some(check.before))
            },
            now,
        );
        // A judgement that has to be made again does not use up a check.
        if answer.0 < 500 {
            self.count_check(account, now);
        }
        answer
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
            ("POST", "/v1/vouched/start") => self.vouched_start(body, now),
            ("POST", "/v1/vouched/finish") => self.vouched_finish(body, now),
            ("POST", "/v1/didit/start") => self.didit_step("start", body, now),
            ("POST", "/v1/didit/result") => self.didit_step("result", body, now),
            ("POST", "/v1/didit/done") => self.didit_step("done", body, now),
            ("POST", "/v1/state-id/start") => self.state_step(body, true, now),
            ("POST", "/v1/state-id/result") => self.state_step(body, false, now),
            ("POST", "/v1/email/start") => self.email(body, true, now),
            ("POST", "/v1/email/confirm") => self.email(body, false, now),
            ("POST", "/v1/before") => self.before(body, now),
            ("POST", "/v1/relay/put") => self.relay(body, now, true),
            ("POST", "/v1/relay/take") => self.relay(body, now, false),
            _ => refuse(404, "not-found", "no such address"),
        }
    }
}

/// A check that came through the front desk, unsealed (ADR 0056).
pub struct Queued<'a> {
    /// The session and its nonces, as the desk signed them.
    pub nonces: Nonces<'a>,
    /// The steps the desk asked for; none for a child's passport.
    pub steps: &'a [Step],
    /// What would have been sent to `POST /v1/document/start`, word for word.
    pub ask: &'a str,
    /// What would have been sent to `POST /v1/document/finish`.
    pub finish: &'a Finish,
    /// The person's answer to „Did you have a Capita account before?“,
    /// asked before sending: nobody waits for a question here.
    pub before: bool,
    /// When the desk took it in.
    pub arrived: u64,
}

/// Runs the check itself: phone, chip, face. Without a face check only for a
/// child, and for a child only without: the kind of session decides, not
/// what was sent.
fn run(
    document: &DocumentCheck,
    nonces: &Nonces<'_>,
    child: bool,
    steps: &[Step],
    parsed: &Parsed,
    now: u64,
) -> Result<Checked, DocumentRefusal> {
    let (chip, phone) = (&parsed.chip, &parsed.phone);
    match (&parsed.face, child) {
        (Face::None(dg2), true) => {
            document
                .finish_child(nonces, chip, dg2, phone, now)
                .map(|person| Checked {
                    person,
                    print: None,
                })
        }
        (Face::Phone(dg2, outcome, print), false) => {
            let print = print.as_deref();
            let answer = FaceAnswer::Phone {
                dg2,
                outcome,
                print,
            };
            document.finish(nonces, steps, chip, &answer, phone, now)
        }
        (Face::Frames(dg2, frames), false) => {
            let answer = FaceAnswer::Frames { dg2, frames };
            document.finish(nonces, steps, chip, &answer, phone, now)
        }
        (Face::None(_), false) => Err(DocumentRefusal::Request(FACE_NEEDED.into())),
        (_, true) => Err(DocumentRefusal::Request(
            "a child's passport is read without a face check: send dg2Digests alone".into(),
        )),
    }
}

/// Whether a genuine phone brought the check to its end, so that it counts
/// as one of the account's checks of the day.
const fn counts<T>(finished: &Result<T, DocumentRefusal>) -> bool {
    !matches!(
        finished,
        Err(DocumentRefusal::Request(_) | DocumentRefusal::Phone(_) | DocumentRefusal::System(_))
    )
}

/// The request for a claim after a passed check.
fn request(base: Session, checked: Checked, policy: Policy, before: Option<bool>) -> Request {
    let proof = match (&base.helper, policy) {
        _ if base.child => VIA_PARENT,
        (Some(_), _) => "via-helper",
        (None, Policy::Phone) => "document-phone",
        (None, Policy::Server) => "document-chip",
    };
    Request {
        account: base.account,
        person: checked.person,
        proof: proof.into(),
        former: base.former,
        ticket: base.ticket,
        helper: base.helper,
        face: checked.print,
        before,
        child: base.child,
        check: None,
    }
}

/// The helper whose phone runs the check for somebody else (ADR 0022).
fn helper_of(ask: &Ask, account: &[u8; 32]) -> Result<Option<String>, Answer> {
    match ask.helper.as_deref().map(unhex_n::<32>) {
        None => Ok(None),
        Some(None) => Err(refuse(400, "request", "helper: 32 bytes in hexadecimal")),
        Some(_) if ask.child.is_some() => Err(refuse(
            400,
            "request",
            "a child is checked by its parent, not by a helper",
        )),
        Some(Some(helper)) if helper == *account => Ok(None),
        Some(Some(helper)) => Ok(Some(hex(&helper))),
    }
}

/// What the app is told when a state's identity brings nothing.
fn unfit(why: &Unfit) -> Answer {
    let (status, code, words) = match why {
        Unfit::Binding => (404, "not-found", "no such check, or it is over"),
        Unfit::Broken(what) => (422, "state-id", *what),
        Unfit::Issuer => (422, "state-id", "not signed by a state known here"),
        Unfit::Kind => (422, "state-id", "not the personal data of a state"),
        Unfit::Missing => (422, "state-id", "name or date of birth is missing"),
        Unfit::Expired => (422, "expired", "the document has expired"),
        Unfit::Revoked => (422, "revoked", "the document does not count any more"),
        Unfit::Declined => (409, "declined", "broken off"),
        Unfit::Birthday => (422, "board", "the date of birth is not a whole one"),
        Unfit::Letters => (422, "board", "the name is not in Latin letters"),
        Unfit::Later(why) => {
            eprintln!("capita-issuer: {why}");
            (503, "later", "not now, please try again")
        }
    };
    refuse(status, code, words)
}

/// What the app is told when there is no result from Didit.
fn didit_no(no: &No, contact: &str) -> Answer {
    let person = |what: &str| {
        refuse(
            409,
            "board",
            &format!("{what}: a person has to look at the document; please contact {contact}"),
        )
    };
    match no {
        No::Open => refuse(
            409,
            "didit-open",
            "a check is open already; it ends by itself after two hours",
        ),
        No::Waiting => (202, json!({ "state": "waiting" })),
        No::Review => (202, json!({ "state": "review" })),
        No::Year => person("this account had its backup checks for the year"),
        No::Board(why) => person(why),
        No::Month => refuse(
            503,
            "didit-full",
            "the backup checks of this month are used up; please try again later",
        ),
        No::Unknown => refuse(404, "check", "no such check"),
        No::Over => refuse(410, "expired", "this check is over; please start again"),
        No::Declined => refuse(422, "didit", "the document or the face was not accepted"),
        No::Expired => refuse(422, "expired", "the document has expired"),
        No::Later(why) => {
            eprintln!("capita-issuer: {why}");
            refuse(
                502,
                "check",
                "the backup check cannot be reached now; please try again later",
            )
        }
    }
}

/// Why the e-mail step does not go on.
fn no_mail(why: crate::email::No) -> Answer {
    use crate::email::No as Mail;
    let (status, message) = match why {
        Mail::Unreadable => (422, "that is not an e-mail address"),
        Mail::WrongCode => (422, "that is not the code of the mail"),
        Mail::Over => (410, "this code does not count any more"),
        Mail::Wait => (429, "a mail went out a moment ago"),
        Mail::TooMany => (429, "this address had its mails for today"),
        Mail::NotSent => (503, "the mail could not be sent, try later"),
    };
    refuse(status, why.code(), message)
}

fn checks_today() -> Answer {
    refuse(
        429,
        "checks-today",
        "this account had its document checks for today; try again tomorrow",
    )
}

/// What a finish request without the right face part is told.
const FACE_NEEDED: &str =
    "either dg2Digests and outcome (face check on the phone) or dg2 and frames (face check here)";

/// The face part of a finish request, decoded.
enum Face {
    /// No face check: DG2's hashes alone (a child's passport).
    None(GroupDigests),
    Phone(GroupDigests, Outcome, Option<Box<Print>>),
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
            let print = match &finish.print {
                Some(text) => Some(Box::new(
                    unbase64(text)
                        .as_deref()
                        .and_then(print_from_bytes)
                        .ok_or_else(|| {
                            bad("print: 512 bytes in base64, a face print of length 1 (capita_face::outcome)")
                        })?,
                )),
                None => None,
            };
            let digests = unbase64(digests)
                .as_deref()
                .and_then(GroupDigests::from_bytes)
                .ok_or_else(|| bad("dg2Digests: 192 bytes in base64"))?;
            let outcome = unbase64(outcome)
                .as_deref()
                .and_then(Outcome::from_bytes)
                .ok_or_else(|| bad("outcome: 13 bytes in base64 (capita_face::outcome)"))?;
            Face::Phone(digests, outcome, print)
        }
        (Some(dg2), false, None, None) if finish.print.is_none() => {
            let dg2 = unbase64(dg2).ok_or_else(|| bad("dg2: base64"))?;
            let frames = finish
                .frames
                .iter()
                .map(|f| unbase64(f))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("frames: base64 pictures"))?;
            Face::Frames(dg2, frames)
        }
        (None, true, Some(digests), None) if finish.print.is_none() => Face::None(
            unbase64(digests)
                .as_deref()
                .and_then(GroupDigests::from_bytes)
                .ok_or_else(|| bad("dg2Digests: 192 bytes in base64"))?,
        ),
        _ => return Err(bad(FACE_NEEDED)),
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
    if let Some(child) = &ask.child {
        let family = unhex_n::<32>(&child.family)
            .ok_or_else(|| refuse(400, "request", "child.family: 32 bytes in hexadecimal"))?;
        let mark = unhex_n::<16>(&child.mark)
            .ok_or_else(|| refuse(400, "request", "child.mark: 16 bytes in hexadecimal"))?;
        // A claim of a child must never fit an account that has a key.
        if account != child_account(&family, &mark) {
            return Err(refuse(
                400,
                "request",
                "account: not the account of this child of this family",
            ));
        }
    }
    Ok((ask, account))
}

/// Seconds since the Unix epoch.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The same with the headers that let the app call the service from its own
/// origin (app.capitamoney.com, the Android shell): no cookies, no
/// credentials, so any origin.
fn with_cors(response: Response) -> Response {
    response
        .header("access-control-allow-origin", "*")
        .header("access-control-allow-methods", "GET, POST, OPTIONS")
        .header("access-control-allow-headers", "content-type")
        .header("access-control-max-age", "600")
}

fn answered((status, answer): Answer) -> Response {
    with_cors(Response::json(status, &answer))
}

impl<K, S> capita_http::Service for App<K, S>
where
    K: KeyService + Send,
    S: Store + Send,
{
    fn rule(_method: &str, target: &str) -> Rule {
        let path = target.split('?').next().unwrap_or_default();
        let body_limit = if path == "/v1/document/finish" {
            DOCUMENT_MAX_BODY
        } else if path.starts_with("/v1/wallet/answer/") {
            WALLET_MAX_BODY
        } else {
            MAX_BODY
        };
        let lane = match path {
            // these ask Challenger, a mail server or the key holders, or compute for long
            "/v1/document/finish"
            | "/v1/vouched/finish"
            | "/v1/challenger/start"
            | "/v1/challenger/callback"
            | "/v1/before"
            | "/v1/email/start"
            | "/v1/didit/start"
            | "/v1/didit/result"
            | "/v1/didit/done"
            | "/v1/state-id/result"
            | "/v1/test-check" => Lane::Outside,
            // these ask the states' lists or the eID server
            path if path.starts_with("/v1/wallet/answer/") || path.starts_with("/v1/eid/") => {
                Lane::Outside
            }
            _ => Lane::Own,
        };
        Rule { body_limit, lane }
    }

    fn refusal(why: Refused) -> Response {
        answered(refuse(why.status(), "request", why.message()))
    }

    fn answer(&self, request: capita_http::Request) -> Response {
        if request.method == "OPTIONS" {
            return with_cors(Response::new(204, ""));
        }
        // Path without query: a query may hold a code.
        let path = request.path();
        if let Some(file) = self.model_file(&request.method, &request.target) {
            let response = file
                .and_then(|file| std::fs::File::open(file).ok())
                .and_then(|file| Response::file(file).ok())
                .map(|response| {
                    with_cors(
                        response
                            .header("content-type", "application/octet-stream")
                            .header("cache-control", "public, max-age=31536000, immutable"),
                    )
                })
                .unwrap_or_else(|| answered(refuse(404, "not-found", "no such model")));
            eprintln!("{} {path} {}", request.method, response.status());
            return response;
        }
        if let Some(page) = self.state_page(&request.method, &request.target, &request.body, now())
        {
            eprintln!("{} {} {}", request.method, told(path), page.status());
            return page;
        }
        let (status, answer) = self.handle(&request.method, &request.target, &request.body, now());
        eprintln!("{} {} {status}", request.method, told(path));
        answered((status, answer))
    }
}

/// A path as the log shows it: behind these two stands a secret of a check,
/// whoever asks and however.
fn told(path: &str) -> &str {
    ["/v1/wallet/", "/v1/eid/"]
        .into_iter()
        .find(|place| path.starts_with(place))
        .unwrap_or(path)
}

/// Listens on `listen` and answers requests until the process ends.
pub fn serve<K, S>(app: &App<K, S>, listen: &str) -> Result<(), String>
where
    K: KeyService + Send,
    S: Store + Send,
{
    let server = Server::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
    eprintln!("capita-issuer: listening on {listen}");
    server.serve(app).map_err(|e| format!("{listen}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::told;

    #[test]
    fn the_log_never_shows_the_secret_of_a_check() {
        for path in [
            "/v1/wallet/answer/SECRET",
            "/v1/eid/back/SECRET/",
            "/v1/eid/SECRET",
        ] {
            assert!(!told(path).contains("SECRET"), "{path}");
        }
        assert_eq!(told("/v1/status"), "/v1/status");
    }
}
