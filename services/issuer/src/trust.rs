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

//! The list of the countries' signing certificates, renewed every month
//! (ADR 0051).
//!
//! `services/issuer/deploy/` fetches the ICAO master list the German BSI
//! publishes; [`replace`] puts it in place only if it is readable and not
//! suddenly much shorter than the one in use, so that a broken download can
//! never lock people out. [`age`] says how old the list in use is.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use capita_mrtd::pa::TrustList;

/// What [`replace`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replaced {
    /// Certificates in the list before; zero if there was none.
    pub before: usize,
    /// Certificates in the list now.
    pub now: usize,
}

/// Puts the master list `new` in the place of `current`
/// (`[checks.document] trust`, a master list). Refused: a file that is no
/// master list, an empty one, and one with less than half the certificates
/// of the list in use.
///
/// # Errors
/// Why the list in use stays.
pub fn replace(current: &Path, new: &Path) -> Result<Replaced, String> {
    if current.is_dir() || !is_master_list(current) {
        return Err(format!(
            "{}: [checks.document] trust must name a master list (.ml) to be renewed",
            current.display()
        ));
    }
    if !is_master_list(new) {
        return Err(format!("{}: not a master list (.ml)", new.display()));
    }
    let now = TrustList::load(new)
        .map_err(|e| format!("{}: {e}", new.display()))?
        .len();
    let before = if current.exists() {
        TrustList::load(current)
            .map_err(|e| format!("{}: {e}", current.display()))?
            .len()
    } else {
        0
    };
    if now == 0 || now < before / 2 {
        return Err(format!(
            "{}: {now} certificates instead of {before}; the list in use stays",
            new.display()
        ));
    }
    // Written beside it, then renamed: the service never reads half a list.
    let mut beside = current.to_owned().into_os_string();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let problem = |e: std::io::Error| format!("{}: {e}", current.display());
    std::fs::copy(new, &beside).map_err(problem)?;
    std::fs::File::open(&beside)
        .and_then(|file| file.sync_all())
        .map_err(problem)?;
    std::fs::rename(&beside, current).map_err(problem)?;
    Ok(Replaced { before, now })
}

fn is_master_list(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ml"))
}

/// How old the list is: since its newest file was written.
///
/// # Errors
/// It cannot be read.
pub fn age(list: &Path, now: SystemTime) -> Result<Duration, String> {
    let problem = |e: std::io::Error| format!("{}: {e}", list.display());
    let written = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified());
    let newest = if list.is_dir() {
        std::fs::read_dir(list)
            .map_err(problem)?
            .filter_map(Result::ok)
            .filter_map(|entry| written(&entry.path()).ok())
            .max()
            .ok_or_else(|| format!("{}: empty", list.display()))?
    } else {
        written(list).map_err(problem)?
    };
    Ok(now.duration_since(newest).unwrap_or_default())
}
