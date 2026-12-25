// Capita Money – capita-safe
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

//! # capita-safe
//!
//! Files of strangers, looked at without opening them in a program that
//! could be harmed (`docs/adr/0160-formats-of-goods.md`). Bytes in, a yes or
//! a plain reason out: no disk, no network, no clock, and little that has to
//! be built, so that every host and every phone can run it.
//!
//! | part | what it knows |
//! |---|---|
//! | [`gate`] | the whole question: what a file is, and whether it can do harm |
//! | [`forbidden`] | files known by their hash |
//! | [`zipped`] | archives with limits: size, count, names |
//! | [`xml`] | XML without its dangers, read and written anew |
//! | [`office`] | letters and tables (DOCX, XLSX, ODT, ODS): no macros, nothing from outside |
//! | [`drawn`] | what the pages of a PDF are drawn with |
//! | [`svg`] | drawings that only draw |
//! | [`music`] | sheet music that only plays |
//! | [`mp3`] | the frames of an MP3 |
//! | [`film`] | films and sound (MP4, MOV, M4A), read and written anew |
//! | [`subtitles`] | subtitles (SRT, WebVTT) |
//! | [`boxes`] | the boxes of an MP4 |
//! | [`pdf`] | pages without scripts, programs, hidden files |
//! | [`epub`] | e-books that are only read |
//! | [`table`] | tables of plain text (CSV) that calculate nothing |

#![forbid(unsafe_code)]

pub mod boxes;
pub mod drawn;
pub mod epub;
pub mod film;
pub mod forbidden;
mod formula;
pub mod gate;
pub mod mp3;
pub mod music;
pub mod office;
pub mod pdf;
pub mod subtitles;
pub mod svg;
pub mod table;
pub mod xml;
pub mod zipped;

use std::borrow::Cow;
use std::fmt;

/// Why a file is not taken, for the one who brought it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// A short name that never changes: the app has its own words for it.
    pub code: &'static str,
    /// The reason in plain English.
    pub words: Cow<'static, str>,
}

impl Refusal {
    /// A reason with its name.
    pub fn new(code: &'static str, words: impl Into<Cow<'static, str>>) -> Self {
        Self {
            code,
            words: words.into(),
        }
    }

    /// The file is broken or was changed to break its reader.
    pub fn damaged(what: impl fmt::Display) -> Self {
        Self::new("damaged", format!("the file is damaged: {what}"))
    }

    /// More than a file of this kind ever needs.
    pub fn too_much(what: impl fmt::Display) -> Self {
        Self::new("too-much", format!("too much in one file: {what}"))
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Refusal {}

/// The number in the four bytes at `at`, highest first.
#[must_use]
pub fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    let piece = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(piece.try_into().ok()?))
}

/// The number in the eight bytes at `at`, highest first.
#[must_use]
pub fn be64(bytes: &[u8], at: usize) -> Option<u64> {
    let piece = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_be_bytes(piece.try_into().ok()?))
}

/// The number in the two bytes at `at`, highest first.
#[must_use]
pub fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    let piece = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(piece.try_into().ok()?))
}

/// The number in the four bytes at `at`, lowest first.
#[must_use]
pub fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    let piece = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(piece.try_into().ok()?))
}

/// The number in the two bytes at `at`, lowest first.
#[must_use]
pub fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    let piece = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(piece.try_into().ok()?))
}

/// A length as an index; what no index can hold is beyond every file.
#[must_use]
pub fn index(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// A length as a number.
#[must_use]
pub fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Words of a stranger's file inside a message: short, and without signs
/// that steer a screen or have no shape.
#[must_use]
pub fn quoted(name: &str) -> String {
    let mut out: String = name
        .chars()
        .take(60)
        .map(|c| {
            let plain = c.is_alphanumeric() || (c.is_ascii() && !c.is_ascii_control());
            if plain {
                c
            } else {
                '\u{b7}'
            }
        })
        .collect();
    if name.chars().nth(60).is_some() {
        out.push('\u{2026}');
    }
    out
}

/// Where a link may lead that somebody has to click: the web (then its
/// host), a mail address, a place in the file itself.
pub(crate) fn link(to: &str) -> Result<Option<String>, Refusal> {
    let to = to.trim();
    if to.is_empty() || to.starts_with('#') {
        return Ok(None);
    }
    let small = to.to_ascii_lowercase();
    if small.starts_with("mailto:") {
        return Ok(None);
    }
    let rest = small
        .strip_prefix("https://")
        .or_else(|| small.strip_prefix("http://"))
        .ok_or_else(|| {
            Refusal::new(
                "odd-link",
                format!(
                    "a link leads neither to a web page nor to a mail address: {}",
                    quoted(to)
                ),
            )
        })?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // what a browser reads in another way: `https://bad\@good/` is „bad"
    let good = host.starts_with(|c: char| c.is_alphanumeric() || c == '[')
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'));
    if !good || to.contains(|c: char| c.is_control() || c == '\\') {
        return Err(Refusal::new(
            "odd-link",
            format!("a link is written in an odd way: {}", quoted(to)),
        ));
    }
    Ok(Some(quoted(host)))
}

/// `true` if the name leads to another piece of the same file. Browsers pass
/// over ends of lines and tabs in an address, and over empty signs around it.
pub(crate) fn is_inside(to: &str) -> bool {
    let read: String = to
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let read = read.trim_matches(|c: char| c <= ' ');
    !read.contains([':', '\\', '\0']) && !read.starts_with("//")
}
