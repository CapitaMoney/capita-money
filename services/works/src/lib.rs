// Capita Money – capita-works-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The copyright check (rules 27 and 28, ADR 0058).
//!
//! ```text
//! seller's app ── offer(SHA-256) ──► ledger: case 17
//! seller's app ── the file, case 17 ──► this service
//!                      reads case 17 from the ledger: right file? still open?
//!                      prints of the file ◄─► prints of every earlier work
//! this service ── signed finding ──► ledger: registered, or held for a look
//! ```
//!
//! It needs no account of the seller and asks for none: the case on the
//! ledger says who offers the file. What it keeps are prints, never a file.
//! Who a work belongs to it asks the ledger each time.

#![forbid(unsafe_code)]

pub mod chain;
pub mod check;
pub mod config;
pub mod http;
pub mod outside;
pub mod reader;
pub mod store;

/// Bytes as lower-case hexadecimal text.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hexadecimal text, with or without `0x`, as bytes.
#[must_use]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    let digits: Option<Vec<u8>> = text
        .strip_prefix("0x")
        .unwrap_or(text)
        .chars()
        .map(|c| c.to_digit(16).and_then(|d| u8::try_from(d).ok()))
        .collect();
    let digits = digits?;
    let pairs = digits.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return None;
    }
    pairs
        .map(|pair| match pair {
            [high, low] => Some((high << 4) | low),
            _ => None,
        })
        .collect()
}

/// Exactly `N` bytes in hexadecimal.
#[must_use]
pub fn unhex_n<const N: usize>(text: &str) -> Option<[u8; N]> {
    unhex(text)?.try_into().ok()
}
