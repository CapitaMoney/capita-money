// Capita Money – tool of a key holder
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The key file: 32 random bytes in hexadecimal, readable for its owner
//! only. One key per person; it never leaves their computer.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

/// Makes a key in a new file and returns its public half.
///
/// # Errors
/// The file exists already, or cannot be written.
pub fn make(path: &Path) -> Result<String, String> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| {
            writeln!(f, "{}", capita_signers::hex(&seed))?;
            f.sync_all()
        })
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(capita_signers::public(&seed))
}

/// Reads a key.
///
/// # Errors
/// No key, or others on this computer can read it.
pub fn read(path: &Path) -> Result<[u8; 32], String> {
    let place = path.display();
    let about = fs::metadata(path).map_err(|e| format!("{place}: {e}"))?;
    if about.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "others on this computer can read {place}: chmod 600 {place}"
        ));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{place}: {e}"))?;
    capita_signers::unhex::<32>(text.trim())
        .ok_or_else(|| format!("{place} is no key of this program"))
}
