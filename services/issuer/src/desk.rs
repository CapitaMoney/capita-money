// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The front desk (ADR 0056): verifications arrive while this service's own
//! computer is off, or stands at home where nobody can reach it.
//!
//! The desk (`services/desk`, a few PHP files on ordinary webspace) hands out
//! signed tickets with fresh nonces and signed steps, takes one sealed packet
//! per ticket, stamps the moment it arrived and keeps it. This side
//!
//! 1. fetches what waits ([`Desk::round`]) – it calls the desk, never the
//!    other way round;
//! 2. opens it ([`Desk::open`]): only the key here can. Signature and time of
//!    ticket, steps and stamp are checked again;
//! 3. judges it as if it had come straight from the phone
//!    ([`crate::http::App::queued`]), as of the stamped moment;
//! 4. leaves the answer, sealed for that one phone, and the desk deletes the
//!    packet.
//!
//! **What the desk can and cannot do.** It holds sealed bytes: no name, no
//! document, no account number. It cannot change a packet, make one, or read
//! an answer. If somebody takes it over, they can lose packets, pick the
//! nonces and steps, and stamp a wrong time – the phone's own signature over
//! all of it is still needed. They cannot pass off a key of their own as this
//! service's: the app checks the desk's word ([`Desk::word`]) against the key
//! the ledger lists for this service.
//!
//! **Used once.** The ticket's session names the packet; the first judgement
//! is written to the journal before the answer leaves, and a second packet
//! of the same session is never judged. The same packet again (the answer got
//! lost on the way) gets the same answer again.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use capita_face::live::Step;
use capita_person_key::KeyService;
use capita_rulefile::RuleSet;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hpke_rs::prelude::*;
use hpke_rs::rustcrypto::HpkeRustCrypto;
use openssl::symm::{encrypt_aead, Cipher};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::document::Nonces;
use crate::http::{Answer, App, Finish, Queued, DOCUMENT_SECS};
use crate::ondevice::CHALLENGE_SECS;
use crate::store::Store;
use crate::{hex, unhex, unhex_n};

/// What a ticket's signature covers before its text.
pub const TICKET_TAG: &str = "capita/desk/ticket/v1\n";
/// The same for the steps of a face check.
pub const STEPS_TAG: &str = "capita/desk/steps/v1\n";
/// The same for the arrival stamp.
pub const STAMP_TAG: &str = "capita/desk/stamp/v1\n";
/// The same for a call of the identity service to its desk.
pub const CALL_TAG: &str = "capita/desk/call/v1\n";
/// The same for the identity service's word the desk hands on.
pub const WORD_TAG: &str = "capita/desk/word/v1\n";
/// What the hash of the request for a session begins with.
pub const ASK_TAG: &str = "capita/desk/ask/v1\n";
/// HPKE `info` of a packet.
pub const PACKET_INFO: &[u8] = b"capita/desk/packet/v1";
/// HPKE export label of the key that seals the answer.
pub const ANSWER_LABEL: &[u8] = b"capita/desk/answer/v1";
/// An answer is filled up to a multiple of this many bytes, so that its
/// length does not tell a yes from a no.
const ANSWER_BLOCK: usize = 2048;
/// Longest answer, in bytes. A claim is far shorter; ten of these fit into
/// one call to the desk, so no packet can stop the queue with its answer.
const MAX_ANSWER: usize = 8 * 1024;
/// Most sessions the journal remembers. More can only come from a desk that
/// is no longer itself: nothing is judged then, and the disk stays free.
const JOURNAL_MOST: usize = 20_000;
/// How far the clocks of desk and service may differ, in seconds.
const CLOCKS: u64 = 300;
/// How long past `verification.queue_wait` a packet is still judged: the
/// desk deletes on its next call, not on the second. The journal remembers
/// sessions for longer than that.
const GRACE: u64 = 86_400;
/// Largest reply of the desk read, in bytes.
const MAX_REPLY: u64 = 16 * 1024 * 1024;

const KEM: HpkeKem = HpkeKem::DhKemP256;
type HpkeKem = hpke_rs::hpke_types::KemAlgorithm;

fn hpke() -> Hpke<HpkeRustCrypto> {
    Hpke::new(
        HpkeMode::Base,
        KEM,
        hpke_rs::hpke_types::KdfAlgorithm::HkdfSha256,
        hpke_rs::hpke_types::AeadAlgorithm::Aes256Gcm,
    )
}

/// `[desk]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeskConfig {
    /// The desk's address, for example `https://id.example.org/`.
    pub url: String,
    /// The desk's public key (`GET /v1/desk/key` shows it),
    /// 32 bytes in hexadecimal.
    pub key: String,
    /// 32 random bytes in hexadecimal: the key packets are sealed to comes
    /// from them. Only on this computer.
    pub seal_seed_file: PathBuf,
    /// 32 random bytes in hexadecimal: the key this service's calls to the
    /// desk are signed with.
    pub call_seed_file: PathBuf,
    /// What was judged, one line per session.
    pub journal: PathBuf,
    /// Seconds between two calls.
    #[serde(default = "every")]
    pub every_secs: u64,
}

const fn every() -> u64 {
    60
}

/// The rule values of the queue (`verification.queue_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueRules {
    /// How long a packet waits, in seconds.
    pub wait: u64,
    /// How long an answer waits, in seconds.
    pub answer_kept: u64,
    /// Most packets waiting.
    pub most: u32,
    /// Most packets of one address a day; 0 = no limit.
    pub per_address: u32,
}

impl QueueRules {
    /// The values of a (checked) rules file.
    #[must_use]
    pub fn from_set(set: &RuleSet) -> Self {
        let v = &set.verification;
        Self {
            wait: v.queue_wait.value.0.secs(),
            answer_kept: v.queue_answer_kept.value.0.secs(),
            most: v.queue_most.value,
            per_address: v.queue_per_address.value,
        }
    }
}

/// A text and the signature over its tag and itself. The text is passed on
/// word for word: nothing has to be written the same way twice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    /// JSON.
    pub text: String,
    /// Ed25519, hexadecimal.
    pub signature: String,
}

impl Signed {
    /// Signs `value`.
    #[must_use]
    pub fn new(tag: &str, value: &Value, key: &SigningKey) -> Self {
        let text = value.to_string();
        let signature = key.sign(format!("{tag}{text}").as_bytes()).to_bytes();
        Self {
            text,
            signature: hex(&signature),
        }
    }

    /// The text, if `key` signed it under `tag`.
    fn read<T: DeserializeOwned>(&self, tag: &str, key: &VerifyingKey) -> Result<T, String> {
        let signature = unhex_n::<64>(&self.signature).ok_or("signature: 64 bytes")?;
        key.verify_strict(
            format!("{tag}{}", self.text).as_bytes(),
            &Signature::from_bytes(&signature),
        )
        .map_err(|_| "not signed by the desk".to_owned())?;
        serde_json::from_str(&self.text).map_err(|e| e.to_string())
    }
}

/// What the desk signs at the start of a check.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    session: String,
    /// The phone check's nonce, base64.
    nonce: String,
    /// The chip's nonce, base64.
    #[serde(rename = "chipNonce")]
    chip_nonce: String,
    /// [`ask_hash`] of the request, hexadecimal: which account it is for is
    /// fixed from the start, and the phone's signature covers the session –
    /// but the desk does not learn it.
    ask: String,
    at: u64,
}

/// What the desk signs when the phone asks for steps.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Steps {
    session: String,
    /// Words joined by `,`.
    steps: String,
    at: u64,
}

/// What the desk signs when a packet arrives.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    session: String,
    /// SHA-256 of the sealed bytes, hexadecimal.
    packet: String,
    at: u64,
}

/// One packet as the desk keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    /// The session, as in the ticket: names the file.
    pub session: String,
    /// The ticket.
    pub ticket: Signed,
    /// The steps; none for a child's passport.
    #[serde(default)]
    pub steps: Option<Signed>,
    /// The packet, base64: the encapsulated key (65 bytes) and the sealed
    /// text.
    pub sealed: String,
    /// The arrival stamp.
    pub stamp: Signed,
}

/// The inside of a packet.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inside {
    /// The request for a session, word for word (`POST /v1/document/start`).
    ask: String,
    /// 32 random bytes, hexadecimal: without them nobody can test account
    /// numbers against the ticket's hash.
    blind: String,
    /// The finished check (`POST /v1/document/finish`).
    finish: Finish,
    /// „Did you have a Capita account before?“, asked before sending.
    before: bool,
}

/// The hash of the request a ticket is for.
#[must_use]
pub fn ask_hash(blind: &str, ask: &str) -> String {
    hex(&Sha256::digest(format!("{ASK_TAG}{blind}\n{ask}")))
}

/// An opened packet.
struct Opened {
    ticket: Ticket,
    phone_nonce: [u8; 32],
    chip_nonce: [u8; 8],
    steps: Vec<Step>,
    arrived: u64,
    inside: Inside,
}

/// Why a packet is not judged.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Closed {
    /// It cannot be opened: nobody to answer.
    Sealed(String),
    /// It could be opened, but does not stand: the key for the answer, and
    /// the answer.
    Answer([u8; 32], String),
}

/// One judged session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Judged {
    session: String,
    /// SHA-256 of the packet as it came: the same one gets the same answer.
    packet: String,
    at: u64,
    /// The sealed answer; none if the packet could not be opened.
    answer: Option<String>,
}

/// What was judged: a file, one line per session, synced before an answer
/// leaves.
struct Journal {
    path: PathBuf,
    keep: u64,
    file: File,
    judged: BTreeMap<String, Judged>,
}

impl Journal {
    /// Opens the journal and drops the lines older than `keep` seconds.
    fn open(path: &Path, keep: u64, now: u64) -> Result<Self, String> {
        let problem = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut judged = BTreeMap::new();
        match std::fs::read(path) {
            Ok(bytes) => {
                // A last line without its end was cut off by a power failure
                // before any answer left: that session is judged again.
                let whole = bytes.iter().rposition(|b| *b == b'\n');
                let whole = whole.map_or(0, |at| at.saturating_add(1));
                let bytes = bytes.get(..whole).unwrap_or_default();
                for (number, line) in bytes.split(|b| *b == b'\n').enumerate() {
                    if line.trim_ascii().is_empty() {
                        continue;
                    }
                    let entry: Judged = serde_json::from_slice(line).map_err(|e| {
                        format!("{}, line {}: {e}", path.display(), number.saturating_add(1))
                    })?;
                    if now.saturating_sub(entry.at) <= keep {
                        judged.insert(entry.session.clone(), entry);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(problem(e)),
        }
        // The shortened list replaces the old one in one step.
        let mut new = path.as_os_str().to_owned();
        new.push(".new");
        let new = PathBuf::from(new);
        let mut text = String::new();
        for entry in judged.values() {
            text.push_str(&serde_json::to_string(entry).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        let mut file = File::create(&new).map_err(problem)?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::rename(&new, path))
            .map_err(problem)?;
        let file = OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(problem)?;
        Ok(Self {
            path: path.to_owned(),
            keep,
            file,
            judged,
        })
    }

    /// Makes room, or says that there is none.
    fn tidy(&mut self, now: u64) -> Result<(), String> {
        if self.judged.len() < JOURNAL_MOST {
            return Ok(());
        }
        *self = Self::open(&self.path, self.keep, now)?;
        if self.judged.len() < JOURNAL_MOST {
            return Ok(());
        }
        Err("journal: too many sessions for one desk – is it still ours?".into())
    }

    fn write(&mut self, entry: Judged) -> Result<(), String> {
        let mut line = serde_json::to_string(&entry).map_err(|e| e.to_string())?;
        line.push('\n');
        let before = self.file.metadata().map_err(|e| format!("journal: {e}"))?;
        if let Err(e) = self
            .file
            .write_all(line.as_bytes())
            .and_then(|()| self.file.sync_data())
        {
            // No half line in front of the next one.
            let _ = self.file.set_len(before.len());
            return Err(format!("journal: {e}"));
        }
        self.judged.insert(entry.session.clone(), entry);
        Ok(())
    }
}

/// What the desk replies to a call.
#[derive(Clone, Debug, Deserialize)]
struct Reply {
    packets: Vec<Envelope>,
}

/// What one round did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Round {
    /// Packets judged.
    pub judged: usize,
    /// Packets left for the next round: the service could not judge them
    /// now (share holders or store out of reach).
    pub left: usize,
}

/// This service's side of its front desk.
pub struct Desk {
    url: String,
    desk: VerifyingKey,
    seal: HpkePrivateKey,
    seal_public: Vec<u8>,
    caller: SigningKey,
    rules: QueueRules,
    journal: Mutex<Journal>,
    agent: ureq::Agent,
    every: Duration,
}

fn seed(path: &Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    unhex(&text)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or_else(|| format!("{}: 32 bytes in hexadecimal", path.display()))
}

impl Desk {
    /// Opens keys and journal.
    ///
    /// # Errors
    /// What could not be read, or an address that is not `https`.
    pub fn open_desk(config: &DeskConfig, rules: QueueRules, now: u64) -> Result<Self, String> {
        let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|own| config.url.starts_with(own));
        if !config.url.starts_with("https://") && !local {
            return Err("desk.url: https only".into());
        }
        let desk = unhex_n::<32>(&config.key)
            .and_then(|key| VerifyingKey::from_bytes(&key).ok())
            .ok_or("desk.key: an Ed25519 public key, 32 bytes in hexadecimal")?;
        let pair = hpke()
            .derive_key_pair(&seed(&config.seal_seed_file)?)
            .map_err(|e| format!("desk.seal_seed_file: {e}"))?;
        let (seal, public) = pair.into_keys();
        let keep = rules.wait.saturating_add(GRACE.saturating_mul(2));
        Ok(Self {
            url: format!("{}/v1/desk/call", config.url.trim_end_matches('/')),
            desk,
            seal,
            seal_public: public.as_slice().to_vec(),
            caller: SigningKey::from_bytes(&seed(&config.call_seed_file)?),
            rules,
            journal: Mutex::new(Journal::open(&config.journal, keep, now)?),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(60))
                .redirects(0)
                .build(),
            every: Duration::from_secs(config.every_secs.max(5)),
        })
    }

    /// The public key packets are sealed to (P-256, uncompressed, 65 bytes).
    #[must_use]
    pub fn seal_key(&self) -> &[u8] {
        &self.seal_public
    }

    /// The public key of this service's calls: `caller` of the desk's
    /// configuration.
    #[must_use]
    pub fn caller_key(&self) -> [u8; 32] {
        self.caller.verifying_key().to_bytes()
    }

    /// What the desk tells the app in this service's name: its settings
    /// (`info`, as `GET /v1/info` answers them), and the queue. Unsigned.
    #[must_use]
    pub fn word(&self, info: &Value, now: u64) -> Value {
        let mut word = info.as_object().cloned().unwrap_or_default();
        // The desk hands on document checks only.
        word.insert("checks".into(), json!(["document"]));
        word.insert(
            "queue".into(),
            json!({
                "key": hex(&self.seal_public),
                "wait": self.rules.wait,
                "answerKept": self.rules.answer_kept,
                "most": self.rules.most,
                "perAddress": self.rules.per_address,
                "sessionSeconds": DOCUMENT_SECS,
                "stepsSeconds": CHALLENGE_SECS,
                // What nobody will fetch any more must not be sent.
                "until": now.saturating_add(self.rules.wait),
            }),
        );
        Value::Object(word)
    }

    /// Checks and opens a packet.
    fn open(&self, envelope: &Envelope, now: u64) -> Result<(Opened, [u8; 32]), Closed> {
        let bad = |why: &str| Closed::Sealed(why.to_owned());
        let sealed = B64
            .decode(&envelope.sealed)
            .map_err(|_| bad("sealed: not base64"))?;
        let ticket: Ticket = envelope
            .ticket
            .read(TICKET_TAG, &self.desk)
            .map_err(|e| bad(&format!("ticket: {e}")))?;
        let stamp: Stamp = envelope
            .stamp
            .read(STAMP_TAG, &self.desk)
            .map_err(|e| bad(&format!("stamp: {e}")))?;
        if ticket.session != envelope.session
            || stamp.session != envelope.session
            || stamp.packet != hex(&Sha256::digest(&sealed))
        {
            return Err(bad("ticket, stamp and packet do not belong together"));
        }
        let (enc, text) = sealed.split_at_checked(65).ok_or_else(|| bad("short"))?;
        let mut context = hpke()
            .setup_receiver(enc, &self.seal, PACKET_INFO, None, None, None)
            .map_err(|e| bad(&format!("not sealed to this service: {e}")))?;
        let answer = context
            .export(ANSWER_LABEL, 32)
            .ok()
            .and_then(|key| <[u8; 32]>::try_from(key).ok())
            .ok_or_else(|| bad("no key for the answer"))?;
        let plain = context
            .open(envelope.ticket.text.as_bytes(), text)
            .map_err(|e| bad(&format!("not sealed to this service: {e}")))?;
        // From here on there is somebody to answer.
        let no = |why: String| Closed::Answer(answer, why);
        let inside: Inside =
            serde_json::from_slice(&plain).map_err(|_| no("the packet cannot be read".into()))?;
        if ticket.ask != ask_hash(&inside.blind, &inside.ask) {
            return Err(no("the ticket is for another request".into()));
        }
        if inside.finish.session != ticket.session {
            return Err(no("the check belongs to another session".into()));
        }
        let within =
            |from: u64, secs: u64| stamp.at >= from && stamp.at.saturating_sub(from) <= secs;
        let steps = match &envelope.steps {
            None => Vec::new(),
            Some(signed) => {
                let steps: Steps = signed
                    .read(STEPS_TAG, &self.desk)
                    .map_err(|e| no(format!("steps: {e}")))?;
                if steps.session != ticket.session || steps.at < ticket.at {
                    return Err(no("the steps belong to another session".into()));
                }
                if !within(steps.at, CHALLENGE_SECS) {
                    return Err(no("the steps were asked for too long ago".into()));
                }
                Step::parse(&steps.steps).ok_or_else(|| no("steps: unknown word".into()))?
            }
        };
        if !within(ticket.at, DOCUMENT_SECS) {
            return Err(no("the check took too long".into()));
        }
        if stamp.at > now.saturating_add(CLOCKS)
            || now.saturating_sub(stamp.at) > self.rules.wait.saturating_add(GRACE)
        {
            return Err(no("the check waited too long".into()));
        }
        let nonce = |text: &str| B64.decode(text).ok();
        let (Some(phone_nonce), Some(chip_nonce)) = (
            nonce(&ticket.nonce).and_then(|n| <[u8; 32]>::try_from(n).ok()),
            nonce(&ticket.chip_nonce).and_then(|n| <[u8; 8]>::try_from(n).ok()),
        ) else {
            return Err(no("ticket: nonces".into()));
        };
        let opened = Opened {
            ticket,
            phone_nonce,
            chip_nonce,
            steps,
            arrived: stamp.at,
            inside,
        };
        Ok((opened, answer))
    }

    /// Judges a packet, once. Answers the sealed answer for the phone
    /// (`None`: it could not be opened).
    ///
    /// # Errors
    /// The service cannot judge now; the packet stays at the desk.
    pub fn judge<K: KeyService, S: Store>(
        &self,
        app: &App<K, S>,
        envelope: &Envelope,
        now: u64,
    ) -> Result<Option<String>, String> {
        let mut journal = self.journal.lock().map_err(|_| "journal unavailable")?;
        let packet = hex(&Sha256::digest(envelope.sealed.as_bytes()));
        if let Some(known) = journal.judged.get(&envelope.session) {
            // The desk takes one packet per session. A second one means the
            // desk is broken or not itself: nothing is judged, nobody told.
            return Ok(known.answer.clone().filter(|_| known.packet == packet));
        }
        journal.tidy(now)?;
        let answer = match self.open(envelope, now) {
            Err(Closed::Sealed(why)) => {
                eprintln!("capita-issuer: desk: packet dropped: {why}");
                None
            }
            Err(Closed::Answer(key, why)) => Some(seal_answer(
                &key,
                &envelope.session,
                &(
                    422,
                    json!({ "error": "desk", "message": why, "retry": true }),
                ),
            )?),
            Ok((opened, key)) => {
                let judged = app.queued(
                    &Queued {
                        nonces: Nonces {
                            session: &opened.ticket.session,
                            phone: &opened.phone_nonce,
                            chip: &opened.chip_nonce,
                        },
                        steps: &opened.steps,
                        ask: &opened.inside.ask,
                        finish: &opened.inside.finish,
                        before: opened.inside.before,
                        arrived: opened.arrived,
                    },
                    now,
                );
                if judged.0 >= 500 {
                    let why = judged.1.get("message").and_then(Value::as_str);
                    return Err(why.unwrap_or("system").to_owned());
                }
                Some(seal_answer(&key, &envelope.session, &judged)?)
            }
        };
        journal.write(Judged {
            session: envelope.session.clone(),
            packet,
            at: now,
            answer: answer.clone(),
        })?;
        Ok(answer)
    }

    /// One call to the desk: leaves the word and the answers, takes the
    /// packets waiting but those named in `skip`.
    fn call(
        &self,
        word: Option<&Signed>,
        answers: &[(String, Option<String>)],
        skip: &[String],
        now: u64,
    ) -> Result<Vec<Envelope>, String> {
        let call = Signed::new(
            CALL_TAG,
            &json!({
                // A call to one desk means nothing to another.
                "desk": hex(self.desk.as_bytes()),
                "at": now,
                "word": word,
                "answers": answers.iter().map(|(session, sealed)| json!({
                    "session": session, "sealed": sealed,
                })).collect::<Vec<_>>(),
                "skip": skip,
            }),
            &self.caller,
        );
        let response = match self.agent.post(&self.url).send_json(&call) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => {
                let mut text = String::new();
                let _ = response.into_reader().take(500).read_to_string(&mut text);
                return Err(format!("desk answered {code}: {}", text.escape_debug()));
            }
            Err(e) => return Err(format!("desk: {e}")),
        };
        let mut body = Vec::new();
        response
            .into_reader()
            .take(MAX_REPLY)
            .read_to_end(&mut body)
            .map_err(|e| format!("desk: {e}"))?;
        serde_json::from_slice::<Reply>(&body)
            .map(|reply| reply.packets)
            .map_err(|e| format!("desk: {e}"))
    }

    /// Fetches and judges until nothing waits that can be judged now.
    ///
    /// # Errors
    /// The desk cannot be reached or does not understand.
    pub fn round<K: KeyService, S: Store>(
        &self,
        app: &App<K, S>,
        now: impl Fn() -> u64,
    ) -> Result<Round, String> {
        let (status, info) = app.info();
        if status != 200 {
            return Err("service unavailable".into());
        }
        let word = app
            .with_service(|service| service.sign_word(&self.word(&info, now())))
            .ok_or("service unavailable")?;
        let mut done = Round::default();
        let (mut answers, mut skip) = (Vec::new(), Vec::new());
        let mut first = Some(&word);
        loop {
            let packets = self.call(first.take(), &answers, &skip, now())?;
            answers.clear();
            if packets.is_empty() {
                return Ok(done);
            }
            for envelope in &packets {
                match self.judge(app, envelope, now()) {
                    Ok(answer) => {
                        done.judged = done.judged.saturating_add(1);
                        answers.push((envelope.session.clone(), answer));
                    }
                    Err(why) => {
                        eprintln!("capita-issuer: desk: judged later: {why}");
                        done.left = done.left.saturating_add(1);
                        skip.push(envelope.session.clone());
                    }
                }
            }
        }
    }

    /// Rounds until the process ends.
    pub fn run<K: KeyService, S: Store>(&self, app: &App<K, S>) -> ! {
        let mut before = None;
        loop {
            let round = self.round(app, crate::http::now);
            match &round {
                Ok(r) if r.judged > 0 => eprintln!("capita-issuer: desk: {} judged", r.judged),
                Err(why) if before.as_ref() != Some(why) => {
                    eprintln!("capita-issuer: desk: {why}");
                }
                _ => {}
            }
            before = round.err();
            std::thread::sleep(self.every);
        }
    }
}

/// Seals an answer for the phone that made the packet: AES-256-GCM under the
/// key both sides exported from the packet's own encryption (RFC 9180 §9.8),
/// a fresh nonce in front, the tag at the end, the session bound in.
fn seal_answer(key: &[u8; 32], session: &str, answer: &Answer) -> Result<String, String> {
    let text = |status: u16, body: &Value| json!({ "status": status, "body": body }).to_string();
    let mut plain = text(answer.0, &answer.1).into_bytes();
    if plain.len() > MAX_ANSWER {
        // Only a refusal that repeats what was sent gets this long.
        let short = json!({ "error": "request", "message": "the check cannot be read" });
        plain = text(422, &short).into_bytes();
    }
    let full = plain.len().div_ceil(ANSWER_BLOCK).max(1);
    plain.resize(full.saturating_mul(ANSWER_BLOCK), b' ');
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|_| "no random numbers".to_owned())?;
    let mut tag = [0u8; 16];
    let sealed = encrypt_aead(
        Cipher::aes_256_gcm(),
        key,
        Some(&nonce),
        session.as_bytes(),
        &plain,
        &mut tag,
    )
    .map_err(|e| format!("seal: {e}"))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    out.extend_from_slice(&tag);
    Ok(B64.encode(out))
}
