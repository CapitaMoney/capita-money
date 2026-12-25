// Capita Money – capita-signers
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The list of a new version of the programs, signed by several people who
//! each built it themselves (ADR 0102). `hosting/build.sh` writes it without
//! signatures, `tools/holder` adds one, `tools/host` counts them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{counting, hex, sign, unhex, Signed};

/// Stands before the list in what is signed.
pub const TAG: &str = "capita/release/v1\n";
/// Stands before what names the newest version on the chain (ADR 0172).
pub const NEWEST_TAG: &str = "capita/newest/v1\n";
/// Where the chain keeps it: storage key of `Versions.Current`. A test of the
/// runtime holds the two together.
pub const NEWEST_PLACE: &str = "0x51ccde2f2a9eb4cb527d8bb8b30bee6f4b4ef51261dd3c448e5ad5ab41626d6d";
/// The list's file, beside the packages.
pub const FILE: &str = "capita-release.json";

/// One version of the programs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Kind of list; only 1 is known.
    pub v: u32,
    /// Its version, for people.
    pub version: String,
    /// Rises with every version: a lower one is older.
    pub number: u64,
    /// The commit it was built from.
    pub commit: String,
    /// File → SHA-256 in hexadecimal.
    pub files: BTreeMap<String, String>,
}

/// The file: the list as text – signed byte for byte – and who signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedList {
    /// A [`List`] as JSON text.
    pub list: String,
    /// The signatures.
    #[serde(default)]
    pub signatures: Vec<Signed>,
    /// The same people's signatures on the number and the hash of the list
    /// ([`newest_text`]): with them anybody can name it on the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub newest: Vec<Signed>,
}

/// What the chain says about the newest version (ADR 0172).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Newest {
    /// Its number.
    pub number: u64,
    /// SHA-256 of the text of its list.
    pub list: [u8; 32],
    /// Unix seconds: since when it stands there.
    pub since: u64,
}

impl Newest {
    /// From the hexadecimal text a node answers with.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let bytes: [u8; 48] = unhex(text.strip_prefix("0x")?)?;
        let (number, rest) = bytes.split_first_chunk::<8>()?;
        let (list, since) = rest.split_first_chunk::<32>()?;
        Some(Self {
            number: u64::from_le_bytes(*number),
            list: *list,
            since: u64::from_le_bytes(since.try_into().ok()?),
        })
    }
}

/// What is signed to name version `number` as the newest one. The chain
/// builds the same text (`pallet_capita_versions::Newest::text`).
#[must_use]
pub fn newest_text(number: u64, list: &[u8; 32]) -> String {
    format!("{NEWEST_TAG}{}", newest_body(number, list))
}

fn newest_body(number: u64, list: &[u8; 32]) -> String {
    format!("{number}\n{}", hex(list))
}

impl SignedList {
    /// Reads the file, without judging it.
    ///
    /// # Errors
    /// Not such a file.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|_| "this is no list of a version".to_owned())
    }

    /// The list, without judging who signed it.
    ///
    /// # Errors
    /// Not such a list.
    pub fn unproven(&self) -> Result<List, String> {
        let list: List = serde_json::from_str(&self.list)
            .map_err(|_| "this is no list of a version".to_owned())?;
        if list.v != 1 {
            return Err("this list is of a newer kind".into());
        }
        Ok(list)
    }

    /// The list, if `needed` different people of `trusted` signed it.
    ///
    /// # Errors
    /// Too few did, or nobody is trusted yet.
    pub fn proven(&self, trusted: &[[u8; 32]], needed: u32) -> Result<List, String> {
        let have = counting(TAG, &self.list, &self.signatures, trusted).len();
        if needed == 0 || have < usize::try_from(needed).unwrap_or(usize::MAX) {
            return Err(format!(
                "signed by {have} of the people the rules name, {needed} are needed"
            ));
        }
        self.unproven()
    }

    /// SHA-256 of the list's text: how the chain names it.
    #[must_use]
    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.list.as_bytes()).into()
    }

    /// The signatures that name this version on the chain, if `needed`
    /// different people of `trusted` gave them: exactly so many, by key.
    ///
    /// # Errors
    /// Not such a list, or too few did.
    #[allow(clippy::type_complexity)]
    pub fn naming(
        &self,
        trusted: &[[u8; 32]],
        needed: u32,
    ) -> Result<(u64, Vec<([u8; 32], [u8; 64])>), String> {
        let number = self.unproven()?.number;
        let body = newest_body(number, &self.hash());
        let needed = usize::try_from(needed).unwrap_or(usize::MAX);
        let mut have: Vec<_> = counting(NEWEST_TAG, &body, &self.newest, trusted)
            .iter()
            .filter_map(|s| Some((unhex(&s.key)?, unhex(&s.sig)?)))
            .collect();
        if needed == 0 || have.len() < needed {
            return Err(format!(
                "signed for the chain by {} of the people the rules name, {needed} are needed",
                have.len()
            ));
        }
        have.truncate(needed);
        have.sort_unstable();
        Ok((number, have))
    }

    /// Drops signatures that are not valid, and a second one with the same
    /// key: they would count for nothing and take up the room of others.
    pub fn keep_valid(&mut self) {
        keep(TAG, &self.list, &mut self.signatures);
        match self.unproven() {
            Ok(list) => {
                let body = newest_body(list.number, &self.hash());
                keep(NEWEST_TAG, &body, &mut self.newest);
            }
            Err(_) => self.newest.clear(),
        }
    }

    /// Adds a signature to the list and to its number; a second one with the
    /// same key replaces the first.
    ///
    /// # Errors
    /// Not such a list.
    pub fn add(&mut self, seed: &[u8; 32]) -> Result<(), String> {
        let body = newest_body(self.unproven()?.number, &self.hash());
        for (tag, text, all) in [
            (TAG, &self.list, &mut self.signatures),
            (NEWEST_TAG, &body, &mut self.newest),
        ] {
            let mine = sign(seed, tag, text);
            all.retain(|s| s.key != mine.key);
            all.push(mine);
        }
        Ok(())
    }
}

/// Keeps what is valid on `text`, once per key.
fn keep(tag: &str, text: &str, signatures: &mut Vec<Signed>) {
    let mut seen: Vec<String> = Vec::new();
    signatures.retain(|s| {
        let good = unhex::<32>(&s.key).is_some_and(|key| {
            !seen.contains(&s.key)
                && !counting(tag, text, std::slice::from_ref(s), &[key]).is_empty()
        });
        if good {
            seen.push(s.key.clone());
        }
        good
    });
}
