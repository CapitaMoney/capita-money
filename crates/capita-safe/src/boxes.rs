// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The boxes of an MP4 (ISO base media, QuickTime): each has a length, a
//! name of four letters and something in it, often more boxes.

use crate::{be32, be64, count, index, Refusal};

/// The name of a box.
pub type Name = [u8; 4];

/// One box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boxed<'a> {
    /// Its name.
    pub name: Name,
    /// What is in it.
    pub inside: &'a [u8],
    /// Where what is in it begins, counted from the beginning of the row.
    pub at: usize,
}

/// Most boxes in one row.
const MOST: usize = 10_000;

/// A row of boxes that fills `bytes` from the beginning to the end.
///
/// # Errors
/// A box that is longer than what holds it, or bytes left over.
pub fn row(bytes: &[u8]) -> Result<Vec<Boxed<'_>>, Refusal> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let rest = bytes.get(at..).unwrap_or_default();
        // old films end a row with an empty number
        if rest.len() < 8 && rest.iter().all(|b| *b == 0) {
            break;
        }
        let wrong = || Refusal::damaged("a box of the film is longer than the film");
        let size = be32(rest, 0).ok_or_else(wrong)?;
        let name: Name = rest
            .get(4..8)
            .and_then(|n| n.try_into().ok())
            .ok_or_else(wrong)?;
        let (head, size) = match size {
            // to the end
            0 => (8, count(rest.len())),
            1 => (16, be64(rest, 8).ok_or_else(wrong)?),
            n => (8, u64::from(n)),
        };
        let size = index(size);
        let inside = rest.get(head..size).ok_or_else(wrong)?;
        out.push(Boxed {
            name,
            inside,
            at: at.saturating_add(head),
        });
        if out.len() > MOST {
            return Err(Refusal::too_much("boxes in a film"));
        }
        at = at.saturating_add(size);
    }
    Ok(out)
}

/// The first box of this name.
#[must_use]
pub fn find<'a>(row: &[Boxed<'a>], name: &Name) -> Option<Boxed<'a>> {
    row.iter().find(|b| b.name == *name).copied()
}

/// Writes a box.
#[must_use]
pub fn boxed(name: &Name, inside: &[&[u8]]) -> Vec<u8> {
    let len = inside
        .iter()
        .fold(8usize, |sum, i| sum.saturating_add(i.len()));
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&u32::try_from(len).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(name);
    for i in inside {
        out.extend_from_slice(i);
    }
    out
}
