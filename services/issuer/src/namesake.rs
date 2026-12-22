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

//! Namesakes: the board's list (ADR 0051).
//!
//! Two people can share name and birthday, and most chips do not state a
//! place of birth. So before the same data move an account, the person is
//! asked „Did you have a Capita account before?“. Whoever says no – or whose
//! data fit several accounts – waits for a video call with a person of the
//! association; the verdict is kept here, about two accounts: the one that
//! asks and the one the data belong to already.
//!
//! Kept: account numbers, days and verdicts. No name, no date of birth.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use crate::dedup::Verdict;

/// A verification held because its data belong to another account already.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// The account that asks, hexadecimal; the case goes by it.
    pub account: String,
    /// The accounts the same data belong to, hexadecimal.
    pub others: Vec<String>,
    /// When it was opened, in seconds since the Unix epoch.
    pub opened: u64,
}

/// What the board decided about the account that asks and another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    /// The account that asks, hexadecimal.
    pub account: String,
    /// The other account, hexadecimal.
    pub other: String,
    /// One person or two.
    pub verdict: Verdict,
    /// When, in seconds since the Unix epoch.
    pub at: u64,
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Line {
    Held(Case),
    Decided(Decision),
}

/// The board's list of namesakes. It only grows; the last word about two
/// accounts counts.
pub trait Namesakes: Send {
    /// Holds a verification; one already open stays as it is, unless it
    /// names other accounts now.
    ///
    /// # Errors
    /// The list cannot be read or written.
    fn hold(&mut self, account: &str, others: &[String], now: u64) -> Result<(), String>;
    /// The cases nobody decided yet, oldest first.
    ///
    /// # Errors
    /// The list cannot be read.
    fn open_cases(&self) -> Result<Vec<Case>, String>;
    /// Decides the case of `account`: [`Verdict::Same`] with the account
    /// `other` that is this person's – every other one of the case is then
    /// somebody else's – or [`Verdict::Different`] about all of them.
    /// Answers whether there was such a case.
    ///
    /// # Errors
    /// The list cannot be read or written.
    fn decide(&mut self, account: &str, same_as: Option<&str>, now: u64) -> Result<bool, String>;
    /// What was decided about `account` and `other`.
    ///
    /// # Errors
    /// The list cannot be read.
    fn verdict(&self, account: &str, other: &str) -> Result<Option<Verdict>, String>;
}

fn open_cases(lines: &[Line]) -> Vec<Case> {
    let mut open: Vec<Case> = Vec::new();
    for line in lines {
        match line {
            Line::Held(case) => match open.iter_mut().find(|c| c.account == case.account) {
                Some(known) => known.others.clone_from(&case.others),
                None => open.push(case.clone()),
            },
            Line::Decided(d) => {
                if let Some(case) = open.iter_mut().find(|c| c.account == d.account) {
                    case.others.retain(|other| *other != d.other);
                }
                open.retain(|case| !case.others.is_empty());
            }
        }
    }
    open
}

fn verdict(lines: &[Line], account: &str, other: &str) -> Option<Verdict> {
    lines.iter().rev().find_map(|line| match line {
        Line::Decided(d) if d.account == account && d.other == other => Some(d.verdict),
        _ => None,
    })
}

/// The line that holds a case, unless the same one is open already.
fn held(lines: &[Line], account: &str, others: &[String], now: u64) -> Option<Line> {
    let known = open_cases(lines)
        .into_iter()
        .find(|case| case.account == account);
    match known {
        Some(case) if case.others == others => None,
        _ => Some(Line::Held(Case {
            account: account.into(),
            others: others.to_vec(),
            opened: now,
        })),
    }
}

/// The lines of a verdict; none if there is no such case, or `same_as` is
/// not one of its accounts.
fn decided(lines: &[Line], account: &str, same_as: Option<&str>, now: u64) -> Vec<Line> {
    let Some(case) = open_cases(lines)
        .into_iter()
        .find(|case| case.account == account)
        .filter(|case| same_as.is_none_or(|same| case.others.iter().any(|o| o == same)))
    else {
        return Vec::new();
    };
    case.others
        .into_iter()
        .map(|other| {
            Line::Decided(Decision {
                account: account.into(),
                verdict: if same_as == Some(other.as_str()) {
                    Verdict::Same
                } else {
                    Verdict::Different
                },
                other,
                at: now,
            })
        })
        .collect()
}

/// The list in memory: tests, and a service without a file for it.
#[derive(Clone, Debug, Default)]
pub struct MemoryNamesakes(Vec<Line>);

impl Namesakes for MemoryNamesakes {
    fn hold(&mut self, account: &str, others: &[String], now: u64) -> Result<(), String> {
        self.0.extend(held(&self.0, account, others, now));
        Ok(())
    }

    fn open_cases(&self) -> Result<Vec<Case>, String> {
        Ok(open_cases(&self.0))
    }

    fn decide(&mut self, account: &str, same_as: Option<&str>, now: u64) -> Result<bool, String> {
        let lines = decided(&self.0, account, same_as, now);
        let found = !lines.is_empty();
        self.0.extend(lines);
        Ok(found)
    }

    fn verdict(&self, account: &str, other: &str) -> Result<Option<Verdict>, String> {
        Ok(verdict(&self.0, account, other))
    }
}

/// The list in a file, one JSON object per line. It is read anew for every
/// question and only ever appended to under a lock, so that the board's
/// command and the running service see each other's words. Read only when the
/// same data turn up twice: rare.
#[derive(Clone, Debug)]
pub struct FileNamesakes(PathBuf);

impl FileNamesakes {
    /// The list at `path`; a file that is not there is an empty list.
    #[must_use]
    pub fn new(path: &Path) -> Self {
        Self(path.to_owned())
    }

    fn problem(&self, e: impl std::fmt::Display) -> String {
        format!("{}: {e}", self.0.display())
    }

    fn parse(&self, text: &str) -> Result<Vec<Line>, String> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).map_err(|e| self.problem(e)))
            .collect()
    }

    fn lines(&self) -> Result<Vec<Line>, String> {
        match std::fs::read_to_string(&self.0) {
            Ok(text) => self.parse(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(self.problem(e)),
        }
    }

    /// Reads the list, appends what `make` answers, all under the lock.
    fn append(&self, make: impl FnOnce(&[Line]) -> Vec<Line>) -> Result<bool, String> {
        let mut file: File = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.0)
            .map_err(|e| self.problem(e))?;
        file.lock().map_err(|e| self.problem(e))?;
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|e| self.problem(e))?;
        let new = make(&self.parse(&text)?);
        if new.is_empty() {
            return Ok(false);
        }
        let mut out = String::new();
        for line in &new {
            out.push_str(&serde_json::to_string(line).map_err(|e| self.problem(e))?);
            out.push('\n');
        }
        file.write_all(out.as_bytes())
            .and_then(|()| file.sync_data())
            .map_err(|e| self.problem(e))?;
        Ok(true)
    }
}

impl Namesakes for FileNamesakes {
    fn hold(&mut self, account: &str, others: &[String], now: u64) -> Result<(), String> {
        self.append(|lines| held(lines, account, others, now).into_iter().collect())
            .map(|_| ())
    }

    fn open_cases(&self) -> Result<Vec<Case>, String> {
        Ok(open_cases(&self.lines()?))
    }

    fn decide(&mut self, account: &str, same_as: Option<&str>, now: u64) -> Result<bool, String> {
        self.append(|lines| decided(lines, account, same_as, now))
    }

    fn verdict(&self, account: &str, other: &str) -> Result<Option<Verdict>, String> {
        Ok(verdict(&self.lines()?, account, other))
    }
}
