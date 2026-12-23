// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The backup check: Didit, a company that checks documents by camera
//! (rule 26, `docs/adr/0059-didit-backup.md`), for people the own check
//! cannot serve – no chip, no NFC, no checked phone, three failed tries.
//!
//! 1. `POST /v1/didit/start` – this service opens a session at Didit and
//!    answers the address the person goes to.
//! 2. The person shows document and face there.
//! 3. `POST /v1/didit/result` – this service asks Didit how it ended, takes
//!    name and date of birth, makes the person key and signs the claim like
//!    after every other check.
//! 4. `POST /v1/didit/done` – the phone has its claim: the session is
//!    deleted at Didit; without that word by itself a day later.
//!
//! Didit is never told which account asks, and the app is never believed
//! about a result. Didit does not call this service: a machine at home need
//! not be reachable, and nobody can bring forged results.
//!
//! Kept here ([`Entry`]): account, day, why, how it ended. No name, no
//! date of birth, no document.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use capita_keys::check::verify_proof;
use capita_keys::encoding::{account_of, blake2_256, sha256};
use capita_keys::types::{DeviceKey, PasskeyProof, Proof};
use capita_person_key::canonical::{Date, Name};
use capita_person_key::translit::letters;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::issue::{Dalek, Person};
use crate::{unhex, unhex_n};

/// The kind of proof a claim by way of Didit is remembered with.
pub const PROOF: &str = "didit";
/// Before the bytes an account signs to open a check.
pub const START_TAG: &[u8] = b"capita/didit-start/v1";
/// How old such a signature may be, in seconds.
pub const START_SECS: u64 = 300;
/// How long a person has for the check at Didit, in seconds.
pub const OPEN_SECS: u64 = 2 * 3_600;
/// How long a finished check stays at Didit for a phone that lost its
/// answer, in seconds.
pub const KEEP_SECS: u64 = 86_400;
/// How long a check a person at Didit's console looks at stays there.
pub const REVIEW_SECS: u64 = 14 * 86_400;
/// Two questions about one check are at least so far apart.
pub const LOOK_SECS: u64 = 3;
const MONTH: u64 = 30 * 86_400;
const YEAR: u64 = 365 * 86_400;
/// Largest answer read.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;

/// `[checks.didit]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiditConfig {
    /// Base address, without a slash at the end.
    #[serde(default = "default_url")]
    pub url: String,
    /// File with the key of the application (rights: write, read and delete
    /// sessions).
    pub api_key_file: PathBuf,
    /// The workflow made in Didit's console: document, liveness, face match.
    pub workflow_id: String,
    /// The sites whose passkeys may ask (`https://…`, no slash at the end).
    #[serde(default)]
    pub sites: Vec<String>,
    /// Where Didit sends the person afterwards, if anywhere.
    #[serde(default)]
    pub callback: Option<String>,
    /// Most checks in thirty days, all people together: the cap on the bill.
    pub monthly_checks: usize,
    /// The file the service remembers its Didit checks in.
    pub store: PathBuf,
}

fn default_url() -> String {
    "https://verification.didit.me".into()
}

/// Why the own check does not do (verification table V2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// The face check failed as often as it may.
    Tries,
    /// The phone does not pass the phone check.
    NoCheckedPhone,
    /// No phone with NFC.
    NoNfc,
    /// The photo on the chip cannot be read (German identity cards).
    ChipPhoto,
    /// The document has no chip.
    NoChip,
}

/// How a check stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The person is at it.
    Open,
    /// A person looks at it in Didit's console.
    Review,
    /// Done, for better or worse: it counts and costs.
    Used,
    /// Never done.
    Unused,
}

/// What the service remembers of one check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Its name between phone and service, 16 random bytes in hexadecimal.
    /// Didit knows the check by it, too.
    pub check: String,
    /// The account, hexadecimal.
    pub account: String,
    /// Why the own check did not do.
    pub why: Why,
    /// When it was opened.
    pub opened: u64,
    /// How it stands.
    pub state: State,
    /// Since when.
    pub since: u64,
    /// The session at Didit, until it is deleted there.
    pub session: Option<String>,
    /// Where the person goes, while this process runs. Not kept: whoever
    /// has it can do the check.
    #[serde(skip)]
    pub url: Option<String>,
}

/// The checks at Didit: one JSON object per line, the last line about a
/// check counts.
#[derive(Debug, Default)]
pub struct Entries {
    all: BTreeMap<String, Entry>,
    file: Option<File>,
    /// Locked as long as this lives: a second service with the same file
    /// would renew it under the first one.
    _lock: Option<File>,
}

impl Entries {
    /// Opens the file and writes it anew without what no limit needs any
    /// more. A last line cut off by a power cut is dropped.
    ///
    /// # Errors
    /// If the file cannot be used.
    pub fn open(path: &Path, now: u64) -> Result<Self, String> {
        let problem = |e: std::io::Error| format!("{}: {e}", path.display());
        let beside = |end: &str| {
            let mut name = path.to_owned().into_os_string();
            name.push(end);
            PathBuf::from(name)
        };
        let lock = File::create(beside(".lock")).map_err(problem)?;
        lock.try_lock()
            .map_err(|e| format!("{}: another service uses it: {e}", path.display()))?;
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(problem(e)),
        };
        let whole = text.rfind('\n').map_or("", |end| &text[..end]);
        let mut all = BTreeMap::new();
        for line in whole.lines().filter(|line| !line.trim().is_empty()) {
            let mut entry: Entry =
                serde_json::from_str(line).map_err(|e| format!("{}: {e}", path.display()))?;
            // Stopped before Didit answered: nobody has its address.
            if entry.state == State::Open && entry.session.is_none() {
                entry.state = State::Unused;
            }
            all.insert(entry.check.clone(), entry);
        }
        all.retain(|_, e: &mut Entry| e.session.is_some() || now.saturating_sub(e.opened) < YEAR);
        let fresh = beside(".new");
        let mut file = File::create(&fresh).map_err(problem)?;
        for entry in all.values() {
            file.write_all(&line(entry)?).map_err(problem)?;
        }
        file.sync_all().map_err(problem)?;
        std::fs::rename(&fresh, path).map_err(problem)?;
        let file = OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(problem)?;
        Ok(Self {
            all,
            file: Some(file),
            _lock: Some(lock),
        })
    }

    fn put(&mut self, entry: Entry) -> Result<(), String> {
        if let Some(file) = &mut self.file {
            let line = line(&entry)?;
            let before = file.metadata().map_err(|e| e.to_string())?.len();
            if let Err(e) = file.write_all(&line).and_then(|()| file.sync_data()) {
                // Half a line in the middle would stop the next start.
                let _ = file.set_len(before);
                return Err(e.to_string());
            }
        }
        self.all.insert(entry.check.clone(), entry);
        Ok(())
    }

    /// Every check remembered.
    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.all.values()
    }

    /// The check `account` is at now.
    fn open_of(&self, account: &str, now: u64) -> Option<&Entry> {
        self.iter().find(|e| {
            e.account == account
                && e.state == State::Open
                && now.saturating_sub(e.opened) <= OPEN_SECS
        })
    }

    /// Checks of `account` in the last 365 days that count.
    fn of_account(&self, account: &str, now: u64) -> usize {
        self.iter()
            .filter(|e| e.account == account && now.saturating_sub(e.opened) < YEAR)
            .filter(|e| e.state != State::Unused)
            .count()
    }

    /// Checks of all people in the last thirty days that cost, or may.
    fn of_month(&self, now: u64) -> usize {
        self.iter()
            .filter(|e| now.saturating_sub(e.opened) < MONTH && e.state != State::Unused)
            .count()
    }
}

fn line(entry: &Entry) -> Result<Vec<u8>, String> {
    let mut line = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
    line.push(b'\n');
    Ok(line)
}

/// The word of an account that it wants a check: nobody uses up the checks
/// of a stranger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    /// The first key of the account, the one its number is made of
    /// ([`DeviceKey::to_bytes`], hexadecimal).
    pub key: String,
    /// When it was signed, seconds since 1970.
    pub at: u64,
    /// 64 bytes in hexadecimal.
    pub signature: String,
    /// For a passkey: what the authenticator said, hexadecimal.
    #[serde(default)]
    pub authenticator_data: Option<String>,
    /// For a passkey: what the browser said, hexadecimal.
    #[serde(default)]
    pub client_data_json: Option<String>,
}

/// What the key signs: BLAKE2b-256 of [`START_TAG`], chain, account, time.
#[must_use]
pub fn start_challenge(audience: &[u8; 32], account: &[u8; 32], at: u64) -> [u8; 32] {
    challenge(START_TAG, audience, account, at)
}

/// The same for another check, which has a tag of its own.
#[must_use]
pub fn challenge(tag: &[u8], audience: &[u8; 32], account: &[u8; 32], at: u64) -> [u8; 32] {
    let mut bytes = tag.to_vec();
    bytes.extend_from_slice(audience);
    bytes.extend_from_slice(account);
    bytes.extend_from_slice(&at.to_le_bytes());
    blake2_256(&bytes)
}

impl Signed {
    /// Whether `account` itself said so just now.
    #[must_use]
    pub fn by(&self, account: &[u8; 32], audience: &[u8; 32], sites: &[String], now: u64) -> bool {
        self.says(START_TAG, account, audience, sites, now)
    }

    /// The same for another check with a `tag` of its own.
    #[must_use]
    pub fn says(
        &self,
        tag: &[u8],
        account: &[u8; 32],
        audience: &[u8; 32],
        sites: &[String],
        now: u64,
    ) -> bool {
        self.check(tag, account, audience, sites, now).is_some()
    }

    fn check(
        &self,
        tag: &[u8],
        account: &[u8; 32],
        audience: &[u8; 32],
        sites: &[String],
        now: u64,
    ) -> Option<()> {
        if now.abs_diff(self.at) > START_SECS {
            return None;
        }
        let bytes = unhex(&self.key)?;
        let (kind, public) = bytes.split_first()?;
        let signature = unhex_n::<64>(&self.signature)?;
        let (key, proof) = match kind {
            0 => (
                DeviceKey::Ed25519(public.try_into().ok()?),
                Proof::Ed25519(signature),
            ),
            1 => (
                DeviceKey::Passkey(public.try_into().ok()?),
                Proof::Passkey(PasskeyProof {
                    authenticator_data: unhex(self.authenticator_data.as_deref()?)?,
                    client_data_json: unhex(self.client_data_json.as_deref()?)?,
                    signature,
                }),
            ),
            2 => (
                DeviceKey::Hardware(public.try_into().ok()?),
                Proof::Hardware(signature),
            ),
            _ => return None,
        };
        if account_of(&key) != *account {
            return None;
        }
        let parties: Vec<[u8; 32]> = sites
            .iter()
            .filter_map(|site| site.strip_prefix("https://"))
            .map(|host| sha256(host.as_bytes()))
            .collect();
        let challenge = challenge(tag, audience, account, self.at);
        verify_proof::<Dalek>(&key, &challenge, &proof, &parties, |origin| {
            sites.iter().any(|site| site.as_bytes() == origin)
        })
        .ok()
    }
}

/// Why there is no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum No {
    /// This account had its checks at Didit for the year.
    Year,
    /// The checks of the month are used up.
    Month,
    /// No such check, or not of this account.
    Unknown,
    /// One check is open already, and its address is no longer known here.
    Open,
    /// Not finished yet.
    Waiting,
    /// A person looks at it.
    Review,
    /// Given up, or too late.
    Over,
    /// Didit says no.
    Declined,
    /// The document has expired.
    Expired,
    /// A person of the association has to look at the document.
    Board(&'static str),
    /// Didit cannot be reached, or answers what it should not.
    Later(String),
}

/// The client of Didit, and what it remembers.
pub struct Didit {
    config: DiditConfig,
    key: String,
    per_year: usize,
    agent: ureq::Agent,
    entries: std::sync::Mutex<Entries>,
    looked: std::sync::Mutex<BTreeMap<String, u64>>,
}

/// What Didit was asked and answered.
enum Reply {
    Is(Value),
    /// No such session (any more).
    Gone,
}

impl Didit {
    /// `per_year`: `verification.didit_per_year` of the rules.
    #[must_use]
    pub fn new(config: DiditConfig, key: String, per_year: u32, entries: Entries) -> Self {
        Self {
            config,
            key,
            per_year: usize::try_from(per_year).unwrap_or(usize::MAX),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(20))
                .redirects(0)
                .build(),
            entries: std::sync::Mutex::new(entries),
            looked: std::sync::Mutex::default(),
        }
    }

    /// From its configuration.
    ///
    /// # Errors
    /// A file that cannot be read or is empty.
    pub fn load(config: &DiditConfig, per_year: u32, now: u64) -> Result<Self, String> {
        let path = &config.api_key_file;
        let key = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let key = key.trim().to_owned();
        if key.is_empty() || config.workflow_id.is_empty() {
            return Err("checks.didit: the key file or workflow_id is empty".into());
        }
        let entries = Entries::open(&config.store, now)?;
        Ok(Self::new(config.clone(), key, per_year, entries))
    }

    /// The sites whose passkeys may ask.
    #[must_use]
    pub fn sites(&self) -> &[String] {
        &self.config.sites
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Entries> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What it remembers (the operator's figures, tests).
    pub fn with_entries<R>(&self, f: impl FnOnce(&Entries) -> R) -> R {
        f(&self.entries())
    }

    fn ask(&self, method: &str, path: &str, body: Option<Value>) -> Result<Reply, No> {
        let request = self
            .agent
            .request(method, &format!("{}{path}", self.config.url))
            .set("x-api-key", &self.key);
        let answer = match body {
            Some(body) => request.send_json(body),
            None => request.call(),
        };
        let answer = match answer {
            Ok(answer) if answer.status() < 300 => answer,
            Ok(answer) => return Err(No::Later(format!("didit: {}", answer.status()))),
            Err(ureq::Error::Status(404, _)) => return Ok(Reply::Gone),
            Err(ureq::Error::Status(status, _)) => {
                return Err(No::Later(format!("didit: {status}")))
            }
            Err(ureq::Error::Transport(e)) => {
                return Err(No::Later(format!("didit: {}", e.kind())))
            }
        };
        let mut text = Vec::new();
        answer
            .into_reader()
            .take(MAX_ANSWER)
            .read_to_end(&mut text)
            .map_err(|e| No::Later(format!("didit: {e}")))?;
        if text.is_empty() {
            return Ok(Reply::Is(Value::Null));
        }
        serde_json::from_slice(&text)
            .map(Reply::Is)
            .map_err(|_| No::Later("didit: no JSON".into()))
    }

    /// Opens a check for `account`. Answers its name and the address the
    /// person goes to. One at a time: asked again, it answers the open one.
    ///
    /// # Errors
    /// [`No::Open`], [`No::Year`], [`No::Month`], [`No::Later`].
    pub fn start(&self, account: &str, why: Why, now: u64) -> Result<(String, String), No> {
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).map_err(|_| No::Later("no random numbers".into()))?;
        let mut entry = Entry {
            check: crate::hex(&random),
            account: account.to_owned(),
            why,
            opened: now,
            state: State::Open,
            since: now,
            session: None,
            url: None,
        };
        {
            // Counted before Didit is asked: two at once do not both get
            // the last place.
            let mut entries = self.entries();
            if let Some(open) = entries.open_of(account, now) {
                let url = open.url.clone().ok_or(No::Open)?;
                return Ok((open.check.clone(), url));
            }
            if entries.of_account(account, now) >= self.per_year {
                return Err(No::Year);
            }
            if entries.of_month(now) >= self.config.monthly_checks {
                return Err(No::Month);
            }
            entries.put(entry.clone()).map_err(No::Later)?;
        }
        let mut body = json!({
            "workflow_id": self.config.workflow_id,
            // Didit learns this random name, never the account.
            "vendor_data": entry.check,
            "session_expiration_time": OPEN_SECS,
        });
        if let (Some(fields), Some(callback)) = (body.as_object_mut(), &self.config.callback) {
            fields.insert("callback".into(), json!(callback));
        }
        let opened = self
            .ask("POST", "/v3/session/", Some(body))
            .and_then(|reply| match reply {
                Reply::Is(v) => Ok((word(&v, "session_id")?, word(&v, "url")?)),
                Reply::Gone => Err(No::Later("didit: 404".into())),
            })
            .and_then(|(session, url)| {
                // Both come from outside: one goes into addresses, the
                // other in front of the person.
                let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
                if session.is_empty() || !session.chars().all(plain) || !url.starts_with("https://")
                {
                    return Err(No::Later("didit: not a session".into()));
                }
                Ok((session, url))
            });
        match opened {
            Ok((session, url)) => {
                entry.session = Some(session);
                entry.url = Some(url.clone());
                self.entries().put(entry.clone()).map_err(No::Later)?;
                Ok((entry.check, url))
            }
            Err(why) => {
                entry.state = State::Unused;
                self.entries().put(entry).map_err(No::Later)?;
                Err(why)
            }
        }
    }

    /// How a check of `account` ended: the person it established.
    ///
    /// The same question again gives the same answer until the phone said
    /// it has its claim ([`Didit::done`]), so a lost answer costs nothing.
    ///
    /// # Errors
    /// See [`No`].
    pub fn result(&self, check: &str, account: &str, now: u64) -> Result<Person, No> {
        let entry = self.entry(check, account)?;
        {
            let mut looked = self
                .looked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            looked.retain(|_, at| now.saturating_sub(*at) < LOOK_SECS);
            if looked.contains_key(check) {
                return Err(No::Waiting);
            }
            looked.insert(check.to_owned(), now);
        }
        let result = self.look(&entry, now);
        // Nothing more to fetch: gone at Didit at once.
        if matches!(result, Err(No::Declined | No::Over | No::Expired)) {
            self.delete(check);
        }
        result
    }

    /// The phone has its claim, or gave up: deletes the check at Didit.
    ///
    /// # Errors
    /// [`No::Unknown`]; [`No::Waiting`] while the person is still at it.
    pub fn done(&self, check: &str, account: &str) -> Result<(), No> {
        match self.entry(check, account)?.state {
            State::Open | State::Review => Err(No::Waiting),
            State::Used | State::Unused => {
                self.delete(check);
                Ok(())
            }
        }
    }

    /// Deletes at Didit what nobody fetches any more. Called every hour.
    pub fn sweep(&self, now: u64) {
        let kept: Vec<Entry> = self
            .entries()
            .iter()
            .filter(|e| e.session.is_some())
            .cloned()
            .collect();
        for entry in kept {
            let mut entry = entry;
            let running = matches!(entry.state, State::Open | State::Review);
            if running && now.saturating_sub(entry.opened) > OPEN_SECS {
                // Finished meanwhile, or given up? It decides what counts.
                let _ = self.look(&entry, now);
                match self.entry(&entry.check, &entry.account) {
                    Ok(now_is) => entry = now_is,
                    Err(_) => continue,
                }
            }
            let age = now.saturating_sub(entry.since);
            let over = match entry.state {
                State::Unused => true,
                State::Used => age > KEEP_SECS,
                State::Review => age > REVIEW_SECS,
                State::Open => now.saturating_sub(entry.opened) > OPEN_SECS + KEEP_SECS,
            };
            if over {
                if running && entry.state == State::Open {
                    self.set(&entry.check, State::Unused, now);
                }
                self.delete(&entry.check);
            }
        }
    }

    fn entry(&self, check: &str, account: &str) -> Result<Entry, No> {
        self.entries()
            .all
            .get(check)
            .filter(|e| e.account == account)
            .cloned()
            .ok_or(No::Unknown)
    }

    fn set(&self, check: &str, state: State, now: u64) {
        let mut entries = self.entries();
        // What was used stays used: it cost money, and a session deleted
        // since must not give it back.
        let Some(entry) = entries
            .all
            .get(check)
            .filter(|e| e.state != state && e.state != State::Used)
        else {
            return;
        };
        let entry = Entry {
            state,
            since: now,
            ..entry.clone()
        };
        if let Err(e) = entries.put(entry) {
            eprintln!("capita-issuer: didit store: {e}");
        }
    }

    /// Asks Didit about a check, and remembers how it stands.
    fn look(&self, entry: &Entry, now: u64) -> Result<Person, No> {
        let Some(session) = &entry.session else {
            return Err(No::Over);
        };
        let path = format!("/v3/session/{session}/decision/");
        let Reply::Is(decision) = self.ask("GET", &path, None)? else {
            self.set(&entry.check, State::Unused, now);
            return Err(No::Over);
        };
        for (field, ours) in [
            ("session_id", session),
            ("vendor_data", &entry.check),
            ("workflow_id", &self.config.workflow_id),
        ] {
            if word(&decision, field)? != *ours {
                return Err(No::Later(format!("didit: another {field}")));
            }
        }
        let status = word(&decision, "status")?;
        let (state, result) = match status.as_str() {
            "Not Started" | "In Progress" | "Awaiting User" | "Resubmitted" => {
                return Err(No::Waiting)
            }
            "In Review" => (State::Review, Err(No::Review)),
            "Approved" => (State::Used, person(&decision, now)),
            "Declined" => (State::Used, Err(No::Declined)),
            "Expired" | "Abandoned" | "Kyc Expired" => (State::Unused, Err(No::Over)),
            _ => return Err(No::Later("didit: unknown status".into())),
        };
        self.set(&entry.check, state, now);
        result
    }

    /// Deletes a session at Didit; what fails is tried again by the next
    /// [`Didit::sweep`].
    fn delete(&self, check: &str) {
        let Some(session) = self
            .entries()
            .all
            .get(check)
            .and_then(|e| e.session.clone())
        else {
            return;
        };
        match self.ask("DELETE", &format!("/v3/session/{session}/delete/"), None) {
            Ok(_) => {
                let mut entries = self.entries();
                if let Some(entry) = entries.all.get(check).cloned() {
                    let gone = Entry {
                        session: None,
                        ..entry
                    };
                    if let Err(e) = entries.put(gone) {
                        eprintln!("capita-issuer: didit store: {e}");
                    }
                }
            }
            Err(No::Later(e)) => eprintln!("capita-issuer: not deleted yet: {e}"),
            Err(_) => {}
        }
    }
}

fn word(value: &Value, field: &str) -> Result<String, No> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| No::Later(format!("didit: no {field}")))
}

/// The parts of one kind in a decision, all of them approved and at least
/// one: a workflow without liveness or face match counts for nothing.
fn approved<'a>(decision: &'a Value, kind: &str) -> Result<&'a [Value], No> {
    let parts = decision
        .get(kind)
        .and_then(Value::as_array)
        .filter(|parts| !parts.is_empty())
        .ok_or_else(|| No::Later(format!("didit: the workflow has no {kind}")))?;
    let good = |part: &Value| part.get("status").and_then(Value::as_str) == Some("Approved");
    if parts.iter().all(good) {
        Ok(parts)
    } else {
        Err(No::Board("a part of the check was not approved"))
    }
}

/// Documents that count (verification table T2).
const DOCUMENTS: [&str; 4] = [
    "Passport",
    "Identity Card",
    "Residence Permit",
    "Driver's License",
];

/// Name and date of birth out of an approved decision; nothing else of it
/// is looked at twice or kept.
///
/// # Errors
/// [`No::Expired`], [`No::Board`]; [`No::Later`] for a workflow that does
/// not check document, liveness and face.
pub fn person(decision: &Value, now: u64) -> Result<Person, No> {
    approved(decision, "liveness_checks")?;
    approved(decision, "face_matches")?;
    let [document] = approved(decision, "id_verifications")? else {
        return Err(No::Board("more than one document"));
    };
    let text = |field: &str| {
        document
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    if text("verification_method") != Some("document") {
        return Err(No::Later(
            "didit: the workflow does not check a document".into(),
        ));
    }
    if !text("document_type").is_some_and(|kind| DOCUMENTS.contains(&kind)) {
        return Err(No::Board("this kind of document does not count"));
    }
    let today = Date::from_days_since_epoch(now / 86_400)
        .ok_or_else(|| No::Later("clock outside the calendar".into()))?;
    let date = |field: &str| {
        text(field)
            .map(|day| Date::parse(day).map_err(|_| No::Board("a date cannot be read")))
            .transpose()
    };
    match date("expiration_date")? {
        Some(end) if end < today => return Err(No::Expired),
        Some(_) => {}
        // Some driving licences and cards of old people never expire.
        None if text("document_type") != Some("Passport") => {}
        None => return Err(No::Board("a passport without an end")),
    }
    let born = date("date_of_birth")?
        .filter(|born| *born <= today)
        .ok_or(No::Board("no date of birth"))?;
    let name = |field: &str| {
        // The person key is made of Latin letters, as passports print them.
        // A letter that has none would be left out without a word, and the
        // same person would get another key from a passport.
        text(field)
            .and_then(latin)
            .ok_or(No::Board("the name is not in Latin letters"))
    };
    Ok(Person::NameBirthdate {
        name: Name {
            family: name("last_name")?,
            given: name("first_name")?,
        },
        born,
        place_of_birth: None,
    })
}

/// A name, if every letter of it has a Latin form. A letter without one
/// would be left out silently and make another person key than the passport.
#[must_use]
pub fn latin(name: &str) -> Option<String> {
    let name = name.trim();
    let good = name
        .chars()
        .all(|c| letters(c).is_some() || matches!(c, ' ' | '-' | '\'' | '’' | '.'));
    (good && !name.is_empty()).then(|| name.to_owned())
}
