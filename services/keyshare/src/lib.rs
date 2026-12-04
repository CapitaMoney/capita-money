// Capita Money – capita-keyshare-service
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

//! # capita-keyshare-service
//!
//! A share holder of the person key (`docs/adr/0038-on-device-verification.md`,
//! section 6; the arithmetic is `capita-keyshare`).
//!
//! - [`http`]: the holder's service – `POST /v1/evaluate` answers an
//!   identity service on its list with its share, behind the gate (list of
//!   clients, inputs per client and day from the rules, no replays); and, if
//!   turned on, the **board** of a key ceremony.
//! - [`board`]: the board – a relay every party of a ceremony posts to and
//!   reads from. Every post is signed and checked; the first post of a
//!   party per round counts; a round closes at its deadline by the board's
//!   clock, so everybody reads the same posts. The board can withhold
//!   posts, never forge them.
//! - [`ceremony`]: one party's part in making or handing on a key: deal,
//!   complain, blame, confirm.
//! - [`client`]: the HTTP side of identity services ([`client::HttpHolders`])
//!   and of ceremony parties ([`client::HttpBoard`]).
//! - [`config`]: the holder's configuration, its secret files, and the check
//!   of a key record against the rules (`keyshare.*`).
//!
//! What travels is public or blinded: the inputs of an identity service are
//! blinded (a holder learns nothing of a name or a birth date), the answers
//! carry proofs, the board's posts are signed. HTTPS keeps the holders
//! reachable and private from onlookers, not the secret: that never leaves
//! a holder.

#![forbid(unsafe_code)]

pub mod board;
pub mod ceremony;
pub mod client;
pub mod config;
pub mod http;

pub use capita_keyshare::wire::{hex, unhex, unhex_n};

/// Seconds since 1970 by this machine's clock.
#[must_use]
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
