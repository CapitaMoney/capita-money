// Capita Money – capita-signers
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The list of a new version of the programs, signed by several people who
//! each built it themselves (ADR 0102). `hosting/build.sh` writes it without
//! signatures, `tools/holder` adds one, `tools/host` counts them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{counting, sign, unhex, Signed};

/// Stands before the list in what is signed.
pub const TAG: &str = "capita/release/v1\n";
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

    /// Drops signatures that are not valid, and a second one with the same
    /// key: they would count for nothing and take up the room of others.
    pub fn keep_valid(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        let list = &self.list;
        self.signatures.retain(|s| {
            let good = unhex::<32>(&s.key).is_some_and(|key| {
                !seen.contains(&s.key)
                    && !counting(TAG, list, std::slice::from_ref(s), &[key]).is_empty()
            });
            if good {
                seen.push(s.key.clone());
            }
            good
        });
    }

    /// Adds a signature; a second one with the same key replaces the first.
    pub fn add(&mut self, seed: &[u8; 32]) {
        let mine = sign(seed, TAG, &self.list);
        self.signatures.retain(|s| s.key != mine.key);
        self.signatures.push(mine);
    }
}
