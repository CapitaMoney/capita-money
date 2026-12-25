// Capita Money – tool of a key holder
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Signing a new version. A signature says: "I built these files myself
//! from the published code, and got the same." So it is given only beside
//! the files: every one on the list must be there with the listed hash.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use capita_signers::release::{List, SignedList, FILE};
use capita_signers::{hex, unhex};
use sha2::{Digest as _, Sha256};

/// The list in `folder` (`hosting/dist/<version>`), after checking every
/// file on it, to be read before signing. `theirs`: a list others have
/// signed already; it must be the same.
///
/// # Errors
/// A file is missing or another one, the lists differ, or the build is only
/// a trial.
pub fn look(folder: &Path, theirs: Option<&Path>) -> Result<List, String> {
    checked(folder, theirs).map(|(list, _)| list)
}

fn checked(folder: &Path, theirs: Option<&Path>) -> Result<(List, SignedList), String> {
    let mut signed = read(&folder.join(FILE))?;
    let list = signed.unproven()?;
    if list.files.is_empty() {
        return Err("the list names no file".into());
    }
    if list.version.ends_with("-tried") {
        return Err("a trial build from an unfinished folder: not signed. Build a commit".into());
    }
    for (name, hash) in &list.files {
        if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
            return Err(format!("the list names a file elsewhere: {name}"));
        }
        if &sha256(&folder.join(name))? != hash {
            return Err(format!("{name} is not the file on the list: not signed"));
        }
    }
    if let Some(path) = theirs {
        let other = read(path)?;
        if other.list != signed.list {
            return Err(
                "the others signed another list than you built: do not sign; find out why first"
                    .into(),
            );
        }
        signed.signatures.extend(other.signatures);
        signed.newest.extend(other.newest);
    }
    signed.keep_valid();
    Ok((list, signed))
}

/// Signs what [`look`] showed. The others' signatures are kept as far as
/// they are valid; answers the list and how many there are now.
///
/// # Errors
/// As [`look`]; the file cannot be written.
pub fn sign(
    seed: &[u8; 32],
    folder: &Path,
    theirs: Option<&Path>,
) -> Result<(List, usize), String> {
    let mine = folder.join(FILE);
    let (list, mut signed) = checked(folder, theirs)?;
    signed.add(seed)?;
    let text = serde_json::to_string_pretty(&signed).map_err(|e| e.to_string())?;
    // Beside it first, then in its place: never half a list.
    let beside = folder.join(format!("{FILE}.new"));
    fs::write(&beside, format!("{text}\n"))
        .and_then(|()| fs::rename(&beside, &mine))
        .map_err(|e| format!("{}: {e}", mine.display()))?;
    Ok((list, signed.signatures.len()))
}

/// The transaction that names the version of `folder` on the chain. Everybody
/// can send it: the signatures in the list decide.
///
/// # Errors
/// No such list, the rules name nobody who signs, or too few have signed.
pub fn naming(folder: &Path, rules: &capita_rulefile::RuleSet) -> Result<(u64, Vec<u8>), String> {
    let signed = read(&folder.join(FILE))?;
    let trusted: Vec<[u8; 32]> = rules
        .release
        .signers
        .value
        .iter()
        .filter_map(|k| unhex(k))
        .collect();
    if trusted.is_empty() {
        return Err("the rules name nobody yet who signs versions".into());
    }
    let (number, signatures) = signed.naming(&trusted, rules.release.needed.value)?;
    Ok((
        number,
        crate::chain::name_version(number, &signed.hash(), &signatures),
    ))
}

fn read(path: &Path) -> Result<SignedList, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    SignedList::parse(&text)
}

fn sha256(path: &Path) -> Result<String, String> {
    let mut hash = Sha256::new();
    File::open(path)
        .and_then(|mut f| io::copy(&mut f, &mut hash))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(hex(&hash.finalize()))
}
