// Capita Money – capita-keyshare-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The holder's configuration and files.
//!
//! Secret files (the holder's seed, its share, an identity service's
//! client seed) hold hexadecimal text, are written once (never over an
//! existing file) and must not be readable by others (mode 600).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use capita_keyshare::{Gate, HolderSecret, KeyRecord, KeyShare, Session};
use capita_rulefile::RuleSet;
use serde::Deserialize;
use zeroize::{Zeroize, Zeroizing};

use crate::http::Node;
use crate::unhex_n;

/// How far an ask's time may be from the holder's clock, by default: 5
/// minutes. A technical value.
pub const WINDOW_SECS: u64 = 300;

const fn window() -> u64 {
    WINDOW_SECS
}

/// The configuration of a share holder.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where it listens, e.g. `127.0.0.1:9101`.
    pub listen: String,
    /// Where others reach it (as the session lists it).
    pub url: String,
    /// The rules file (`keyshare.*`).
    pub rules: PathBuf,
    /// The holder's secret seed (`capita-keyshare seed`).
    pub seed_file: PathBuf,
    /// Its share, written by the ceremony; without it the holder only
    /// hosts a board and answers `/v1/info`.
    #[serde(default)]
    pub share_file: Option<PathBuf>,
    /// The record of the key, written by the ceremony.
    #[serde(default)]
    pub record_file: Option<PathBuf>,
    /// Seconds an ask may be off the clock.
    #[serde(default = "window")]
    pub window_seconds: u64,
    /// Whether it hosts the board of key ceremonies.
    #[serde(default)]
    pub board: bool,
    /// The identity services it answers.
    #[serde(default)]
    pub clients: Vec<Client>,
}

/// An identity service a holder answers.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    /// For the log.
    pub name: String,
    /// Its Ed25519 public key, 32 bytes in hexadecimal
    /// (`capita-keyshare client-key`).
    pub key: String,
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Refuses a secret file others may read.
///
/// # Errors
/// If it cannot be read or others may read it.
pub fn private(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{}: a secret readable by others (chmod 600)",
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    Ok(())
}

/// Writes a secret file: never over an existing one, mode 600.
///
/// # Errors
/// If the file exists or cannot be written.
pub fn write_secret(path: &Path, text: &str) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes a public file (a record, a plan): never over an existing one.
///
/// # Errors
/// If the file exists or cannot be written.
pub fn write_public(path: &Path, text: &str) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// 32 secret bytes from a secret file.
///
/// # Errors
/// If the file is readable by others or not 32 bytes in hexadecimal.
pub fn read_seed(path: &Path) -> Result<Zeroizing<[u8; 32]>, String> {
    private(path)?;
    let mut text = read(path)?;
    let seed = unhex_n::<32>(text.trim()).map(Zeroizing::new);
    text.zeroize();
    seed.ok_or_else(|| format!("{}: not 32 bytes in hexadecimal", path.display()))
}

/// A holder's secrets from its seed file.
///
/// # Errors
/// As [`read_seed`].
pub fn read_holder(path: &Path) -> Result<HolderSecret, String> {
    let seed = read_seed(path)?;
    Ok(HolderSecret::from_seed(&seed))
}

/// A share file: `<index> <share in hexadecimal>`.
///
/// # Errors
/// If the file is readable by others or not a share.
pub fn read_share(path: &Path) -> Result<KeyShare, String> {
    private(path)?;
    let mut text = read(path)?;
    let share = text.trim().split_once(' ').and_then(|(index, hex)| {
        let index = index.parse::<u16>().ok()?;
        KeyShare::from_hex(index, hex.trim())
    });
    text.zeroize();
    share.ok_or_else(|| format!("{}: not a share", path.display()))
}

/// Writes a share file (never over an existing one).
///
/// # Errors
/// As [`write_secret`].
pub fn write_share(path: &Path, share: &KeyShare) -> Result<(), String> {
    let text = Zeroizing::new(format!("{} {}\n", share.index, share.to_hex().as_str()));
    write_secret(path, &text)
}

/// A key record, checked.
///
/// # Errors
/// If it cannot be read or does not stand.
pub fn read_record(path: &Path) -> Result<KeyRecord, String> {
    let record: KeyRecord =
        serde_json::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    record
        .check()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(record)
}

/// Whether a record is what the rules say: `keyshare.threshold` of
/// `keyshare.holders`.
///
/// # Errors
/// What differs.
pub fn fits_rules(record: &KeyRecord, set: &RuleSet) -> Result<(), String> {
    let (t, n) = (set.keyshare.threshold.value, set.keyshare.holders.value);
    if record.threshold == t && record.holders.len() == usize::from(n) {
        Ok(())
    } else {
        Err(format!(
            "the key record is {} of {}, the rules say {t} of {n} (keyshare.threshold, keyshare.holders)",
            record.threshold,
            record.holders.len()
        ))
    }
}

/// Whether a session makes a key the rules ask for: `keyshare.threshold`
/// of `keyshare.holders`. Every party checks this before it deals, so a
/// session that hands a key on to fewer holders or a lower threshold is
/// never dealt (ADR 0038).
///
/// # Errors
/// What does not fit.
pub fn session_fits_rules(session: &Session, set: &RuleSet) -> Result<(), String> {
    let (t, n) = (set.keyshare.threshold.value, set.keyshare.holders.value);
    if session.threshold == t && session.holders.len() == usize::from(n) {
        Ok(())
    } else {
        Err(format!(
            "the session makes a key of {} of {}, the rules say {t} of {n} (keyshare.threshold, keyshare.holders)",
            session.threshold,
            session.holders.len()
        ))
    }
}

impl Config {
    /// Reads a configuration file.
    ///
    /// # Errors
    /// If it cannot be read or parsed.
    pub fn load(path: &Path) -> Result<Self, String> {
        toml::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The rules file, read and checked.
    ///
    /// # Errors
    /// If it cannot be read or is not valid.
    pub fn rule_set(&self) -> Result<RuleSet, String> {
        RuleSet::from_toml(&read(&self.rules)?)
            .map_err(|e| format!("{}: {e}", self.rules.display()))
    }

    /// The clients, by public key.
    ///
    /// # Errors
    /// A key that is not 32 bytes in hexadecimal.
    pub fn clients(&self) -> Result<BTreeMap<[u8; 32], String>, String> {
        self.clients
            .iter()
            .map(|c| {
                unhex_n::<32>(&c.key)
                    .map(|key| (key, c.name.clone()))
                    .ok_or_else(|| format!("clients {}: key of 32 bytes in hexadecimal", c.name))
            })
            .collect()
    }

    /// The holder this configuration describes, its share loaded and
    /// checked against the record and the rules.
    ///
    /// # Errors
    /// What is wrong.
    pub fn node(&self) -> Result<Node, String> {
        let me = read_holder(&self.seed_file)?;
        let set = self.rule_set()?;
        let node = Node::new(me, self.url.clone(), self.board);
        match (&self.share_file, &self.record_file) {
            (Some(share), Some(record)) => {
                let share = read_share(share)?;
                let record = read_record(record)?;
                fits_rules(&record, &set)?;
                let gate = Gate::new(
                    self.clients()?,
                    set.keyshare.per_client_per_day.value,
                    self.window_seconds,
                );
                node.put_key(share, record, gate)?;
                Ok(node)
            }
            (None, None) => Ok(node),
            _ => Err("share_file and record_file go together".into()),
        }
    }
}
