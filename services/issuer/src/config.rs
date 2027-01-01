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

//! The configuration file of the service.
//!
//! What is a rule stands in the rules file (`rules`), not here: what a
//! person key is made from, the minimum age, how long a claim holds. Here
//! stands what belongs to this one service: where it listens, which host
//! it serves, where its secrets and its store are, which checks it offers.
//! `issuer.example.toml` next to this crate shows every setting.
//!
//! Secrets are never written into the configuration: it names files.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use capita_credential::types::{Audience, IssuerId};
use capita_door::types::DoorId;
use capita_keyshare::{BadAnswer, ThresholdKey};
use capita_keyshare_service::client::HttpHolders;
use capita_person_key::{KeyError, KeyService, LocalKey};
use capita_rulefile::RuleSet;
use serde::{Deserialize, Serialize};

use crate::checks::ChallengerConfig;
use crate::dedup::{Dedup, DedupKey, FileFaceStore};
use crate::email::{EmailCheck, PostKind};
use crate::issue::{Payment, Rules, Service, Settings};
use crate::namesake::FileNamesakes;
use crate::store::FileStore;
use crate::unhex;

/// The configuration file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Address and port to listen on, for example `127.0.0.1:8787`.
    pub listen: String,
    /// The rules file.
    pub rules: PathBuf,
    /// The file the service remembers issued claims in.
    pub store: PathBuf,
    /// The board's list of namesakes (ADR 0051); without it a file beside
    /// the store.
    #[serde(default)]
    pub namesakes: Option<PathBuf>,
    /// The host the claims are for.
    pub host: Host,
    /// Where the secrets are.
    pub keys: Keys,
    /// What the claims state.
    pub policy: Policy,
    /// The checks on offer.
    #[serde(default)]
    pub checks: Checks,
    /// How verifications are paid for.
    #[serde(default)]
    pub payment: PaymentConfig,
    /// The front desk (ADR 0056); without it checks are taken directly only.
    #[serde(default)]
    pub desk: Option<crate::desk::DeskConfig>,
    /// Where the chat's relays and mailbox are, for the apps.
    #[serde(default)]
    pub chat: Option<ChatPlace>,
    /// Where the service that checks works is (`services/works`), for the
    /// apps: `https://…`. A seller's phone brings it the files of its works
    /// (ADR 0151).
    #[serde(default)]
    pub works: Option<String>,
}

/// Where the chat is (ADR 0070): only passed on to the apps
/// (`GET /v1/info`). Neither relay nor mailbox can read or fake a message;
/// a mailbox sees which account leaves letters for which phone, and when.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChatPlace {
    /// Relays the phones wait at (`https://…`).
    pub relays: Vec<String>,
    /// The mailbox that keeps letters for phones that are off.
    pub mailbox: ChatMailbox,
    /// Who tells a phone its public address when it makes a video call
    /// (`stun:host:port`, ADR 0072); none: calls work within one network.
    #[serde(default)]
    pub stun: Vec<String>,
}

/// The mailbox of the chat (`capita-chat-mailbox … key` prints both).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMailbox {
    /// Its network key, 32 bytes in hexadecimal.
    pub key: String,
    /// Relays it waits at.
    pub relays: Vec<String>,
}

/// The host the claims are for.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    /// Its audience: the hash of the first block of the chain, 32 bytes in
    /// hexadecimal.
    pub audience: String,
    /// The number of this service on the list of the host.
    pub issuer: u32,
}

/// Where the secrets are. Each file holds hexadecimal text.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    /// The Ed25519 secret the claims are signed with: 32 bytes.
    pub signing_seed_file: PathBuf,
    /// The secret of the person keys, held by this service: at least 32
    /// random bytes. Shared by every service of one realm; whoever has it
    /// can test names. Either this or [`Keys::shared`].
    #[serde(default)]
    pub person_key_secret_file: Option<PathBuf>,
    /// The secret of the person keys shared among share holders (ADR
    /// 0038): nobody holds it. Either this or `person_key_secret_file`.
    #[serde(default)]
    pub shared: Option<SharedKey>,
    /// Secrets of person keys used before, newest first.
    #[serde(default)]
    pub previous_person_key_secret_files: Vec<PathBuf>,
}

/// The person key's secret shared among share holders
/// (`services/keyshare`, ADR 0038).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedKey {
    /// The record of the key (`capita-keyshare ceremony` writes it): the
    /// holders, their addresses, the threshold. Must be what the rules say
    /// (`keyshare.threshold` of `keyshare.holders`).
    pub record_file: PathBuf,
    /// This service's client seed (`capita-keyshare seed`, mode 600); the
    /// holders list its public key (`capita-keyshare client-key`).
    pub client_seed_file: PathBuf,
    /// How long to wait for a holder, in milliseconds.
    #[serde(default = "holder_timeout")]
    pub timeout_ms: u64,
}

const fn holder_timeout() -> u64 {
    3000
}

/// The keyed function of the person keys: the secret here, or shared among
/// share holders.
pub enum PersonKey {
    /// One secret, held by this service (ADR 0013 a).
    Local(LocalKey),
    /// Shared among share holders (ADR 0013 c, ADR 0038).
    Shared(Box<ThresholdKey<HttpHolders>>),
}

impl KeyService for PersonKey {
    fn evaluate(&self, input: &[u8]) -> Result<[u8; 64], KeyError> {
        match self {
            Self::Local(key) => key.evaluate(input),
            Self::Shared(key) => key.evaluate(input),
        }
    }
}

impl PersonKey {
    /// For the log.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Local(_) => "held by this service".into(),
            Self::Shared(key) => format!(
                "shared, {} of {} holders, key {}",
                key.record().threshold,
                key.record().holders.len(),
                crate::hex(&key.record().key_id())
            ),
        }
    }
}

fn holder_left_out(bad: &BadAnswer) {
    eprintln!(
        "capita-issuer: share holder {} left out: {}",
        bad.holder, bad.why
    );
}

/// What the claims state.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// The verification level; without it that of a document check
    /// (`verification.document_level` of the rules file).
    #[serde(default)]
    pub level: Option<u8>,
    /// Where a held person turns to: the Verein board (e-mail or web
    /// address).
    #[serde(default)]
    pub contact: Option<String>,
    /// Whether a person may state a former name to keep the account.
    #[serde(default)]
    pub allow_name_change: bool,
}

/// The checks on offer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checks {
    /// The test check believes whatever it is told. Test chains only.
    #[serde(default)]
    pub test: bool,
    /// GNU Taler Challenger: a code sent by letter, e-mail or text message.
    #[serde(default)]
    pub challenger: Option<ChallengerConfig>,
    /// The document check: chip of a passport or ID card + face (ADR 0021).
    #[serde(default)]
    pub document: Option<crate::document::DocumentConfig>,
    /// The backup check: Didit (rule 26, ADR 0059).
    #[serde(default)]
    pub didit: Option<crate::didit::DiditConfig>,
    /// The EU wallet (ADR 0103).
    #[serde(default)]
    pub wallet: Option<crate::state_id::wallet::WalletConfig>,
    /// The German online identity card (ADR 0103).
    #[serde(default)]
    pub eid: Option<crate::state_id::card::CardConfig>,
    /// The e-mail step (ADR 0181).
    #[serde(default)]
    pub email: Option<crate::email::EmailConfig>,
    /// People without a document (ADR 0195).
    #[serde(default)]
    pub vouched: Option<crate::vouched::VouchedConfig>,
}

/// How verifications are paid for.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentConfig {
    /// A file with one ticket code per line.
    #[serde(default)]
    pub tickets_file: Option<PathBuf>,
    /// Euro doors whose tickets pay a verification (`services/door`).
    /// Without these and without `tickets_file` the service does not check
    /// payment.
    #[serde(default)]
    pub doors: Vec<DoorKey>,
}

/// A euro door whose tickets count.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorKey {
    /// Its number on the list of the host.
    pub id: u32,
    /// Its Ed25519 public key, 32 bytes in hexadecimal.
    pub key: String,
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn secret(path: &Path) -> Result<Vec<u8>, String> {
    unhex(&read(path)?).ok_or_else(|| format!("{}: not hexadecimal", path.display()))
}

impl Config {
    /// Reads a configuration file.
    pub fn load(path: &Path) -> Result<Self, String> {
        toml::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The rules file, read and checked.
    pub fn rule_set(&self) -> Result<RuleSet, String> {
        RuleSet::from_toml(&read(&self.rules)?)
            .map_err(|e| format!("{}: {e}", self.rules.display()))
    }

    /// The person key: the secret file, or the share holders.
    ///
    /// # Errors
    /// Neither or both given, a file that cannot be read, a record that
    /// does not stand or does not fit the rules.
    pub fn person_key(&self, set: &RuleSet) -> Result<PersonKey, String> {
        match (&self.keys.person_key_secret_file, &self.keys.shared) {
            (Some(path), None) => LocalKey::from_secret(&secret(path)?)
                .map(PersonKey::Local)
                .map_err(|_| format!("{}: at least 32 bytes", path.display())),
            (None, Some(shared)) => {
                let record = capita_keyshare_service::config::read_record(&shared.record_file)?;
                capita_keyshare_service::config::fits_rules(&record, set)
                    .map_err(|e| format!("{}: {e}", shared.record_file.display()))?;
                let seed = capita_keyshare_service::config::read_seed(&shared.client_seed_file)?;
                let holders = HttpHolders::new(std::time::Duration::from_millis(shared.timeout_ms));
                ThresholdKey::new(record, &seed, holders, holder_left_out)
                    .map(|key| PersonKey::Shared(Box::new(key)))
                    .map_err(|e| format!("{}: {e}", shared.record_file.display()))
            }
            (Some(_), Some(_)) => {
                Err("keys: person_key_secret_file or [keys.shared], not both".into())
            }
            (None, None) => Err("keys: person_key_secret_file or [keys.shared] is needed".into()),
        }
    }

    /// The e-mail step, if it is on.
    ///
    /// # Errors
    /// Played mails on a service that is not for tests: they prove nothing.
    pub fn email(&self) -> Result<Option<EmailCheck>, String> {
        let Some(email) = &self.checks.email else {
            return Ok(None);
        };
        if email.post == PostKind::Play && !self.checks.test {
            return Err(
                "[checks.email] post = \"play\" sends no mail and proves nothing: only with checks.test = true"
                    .into(),
            );
        }
        Ok(Some(EmailCheck::new(email)))
    }

    /// The board's list of namesakes (ADR 0051): beside the store, unless
    /// named.
    #[must_use]
    pub fn namesakes_file(&self) -> PathBuf {
        self.namesakes.clone().unwrap_or_else(|| {
            let mut name = self.store.clone().into_os_string();
            name.push(".namesakes");
            name.into()
        })
    }

    /// The service this configuration describes: rules read, secrets read,
    /// store opened.
    pub fn service(&self) -> Result<Service<PersonKey, FileStore>, String> {
        let set = self.rule_set()?;
        let rules = Rules::from_set(&set, self.policy.level)?;
        let audience = crate::unhex_n::<32>(&self.host.audience)
            .ok_or("host.audience: 32 bytes in hexadecimal")?;
        let key = |path: &PathBuf| {
            LocalKey::from_secret(&secret(path)?)
                .map(PersonKey::Local)
                .map_err(|_| format!("{}: at least 32 bytes", path.display()))
        };
        let seed = <[u8; 32]>::try_from(secret(&self.keys.signing_seed_file)?)
            .map_err(|_| "keys.signing_seed_file: exactly 32 bytes")?;
        let previous = self
            .keys
            .previous_person_key_secret_files
            .iter()
            .map(key)
            .collect::<Result<Vec<_>, _>>()?;
        let codes = match &self.payment.tickets_file {
            None => BTreeSet::new(),
            Some(path) => read(path)?
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
        };
        let doors = self
            .payment
            .doors
            .iter()
            .map(|door| {
                crate::unhex_n::<32>(&door.key)
                    .map(|key| (DoorId(door.id), key))
                    .ok_or_else(|| {
                        format!("payment.doors {}: key of 32 bytes in hexadecimal", door.id)
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let payment = if self.payment.tickets_file.is_none() && doors.is_empty() {
            Payment::Off
        } else {
            Payment::Tickets { codes, doors }
        };
        let settings = Settings {
            audience: Audience(audience),
            issuer: IssuerId(self.host.issuer),
            rules,
            payment,
            allow_name_change: self.policy.allow_name_change,
        };
        let service = Service::new(
            settings,
            self.person_key(&set)?,
            previous,
            &seed,
            FileStore::open(&self.store)?,
        )
        .with_namesakes(
            Box::new(FileNamesakes::new(&self.namesakes_file())),
            self.policy.contact.clone(),
        );
        let dedup = self.checks.document.as_ref().and_then(|d| d.dedup.as_ref());
        match dedup {
            Some(dedup) => {
                let own = secret(&dedup.key_file)?;
                let same = match &self.keys.person_key_secret_file {
                    Some(path) => own == secret(path)?,
                    None => false,
                };
                if same {
                    return Err(format!(
                        "{}: the face store needs a secret of its own, not the secret of the person keys",
                        dedup.key_file.display()
                    ));
                }
                let key = DedupKey::from_secret(&own)
                    .map_err(|e| format!("{}: {e}", dedup.key_file.display()))?;
                let store = Box::new(FileFaceStore::new(&dedup.store));
                Ok(service.with_dedup(Dedup::new(
                    key,
                    store,
                    same_person(&set),
                    dedup.contact.clone(),
                )?))
            }
            None if rules.face_dedup => Err(
                "identity.face_dedup is on in the rules: [checks.document.dedup] is needed (ADR 0030)"
                    .into(),
            ),
            None => Ok(service),
        }
    }
}

/// Face dedup's likeness from which two chip photos are one person
/// (`identity.face_dedup_same_person`), as the cosine `capita-face` gives.
// A share becomes the floating-point threshold of `capita-face`: an image
// measure, not money.
#[allow(clippy::float_arithmetic, clippy::cast_precision_loss)]
fn same_person(set: &RuleSet) -> f32 {
    set.identity.face_dedup_same_person.value.0.ppm() as f32 / 1_000_000.0
}
