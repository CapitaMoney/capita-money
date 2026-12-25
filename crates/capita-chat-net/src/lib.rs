// Capita Money – capita-chat-net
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

//! # capita-chat-net
//!
//! The network of the verified chat of [Capita Money](https://capitamoney.com)
//! (`docs/adr/0039-chat-network.md`, stage 3 of ADR 0032). The formats and
//! checks are in `capita-chat`; this crate moves them between devices.
//!
//! - [`transport`]: **one swappable trait** for everything the chat needs
//!   from a network – dial a key, accept, byte streams, gossip topics. iroh
//!   is the first implementation ([`iroh_net`], feature `iroh`); an
//!   in-memory one ([`memory`]) runs the tests; libp2p is the named fallback
//!   (interface only, see [`transport`]).
//! - [`check`]: what every node checks about a peer: the chat certificate
//!   on the chain and the reach card that binds the peer's network key to
//!   it.
//! - [`hello`]: the first words on every connection: both sides show who
//!   they are. No request is served to a key that is no Capita account.
//! - [`node`]: a device: sends sealed letters directly or, when the
//!   receiver is offline, to its mailbox; takes letters; fetches its mail.
//! - [`forum`]: public forum posts over gossip, checked by every reader;
//!   catch-up from forum keepers.
//! - [`host`]: an always-on device that keeps mailboxes and forums for
//!   others (alpha: the owner's mini server; later member devices, rule 31).
//!   Sees ciphertext and who sends to whom, never content.
//! - [`files`]: large files in pieces, from hosts and from other devices
//!   (ADR 0130).
//! - [`bridge`]: a network that runs elsewhere – in the native part of the
//!   phone app – used from the web view (ADR 0150).
//! - [`live`]: the chain read while the chat runs, by a mailbox from its
//!   node, by the app from its light client (feature `chain`).
//! - [`wire`]: the requests and answers as bytes.

#![forbid(unsafe_code)]

pub mod bridge;
pub mod check;
pub mod content;
pub mod error;
pub mod files;
pub mod forum;
pub mod hello;
pub mod host;
#[cfg(feature = "iroh")]
pub mod iroh_net;
#[cfg(feature = "chain")]
pub mod live;
pub mod memory;
pub mod node;
#[cfg(all(feature = "fs", not(target_family = "wasm")))]
pub mod store_fs;
pub mod transport;
pub mod wire;

pub use check::{Checker, Clock};
pub use error::{NetError, Refusal};
pub use transport::{Connection, NetKey, Public, Transport};

/// The protocol name of the chat on every transport (QUIC ALPN with iroh).
pub const CHAT_ALPN: &[u8] = b"capita/chat/1";
/// The protocol name of forum gossip.
pub const GOSSIP_ALPN: &[u8] = b"capita/forum-gossip/1";

/// The protocol name of public texts ([`content`]).
pub const CONTENT_ALPN: &[u8] = b"capita/content/1";

/// The protocol name of the market's offers (`capita-market`).
pub const MARKET_ALPN: &[u8] = b"capita/market/1";

/// The protocol name of large files ([`files`]).
pub const FILES_ALPN: &[u8] = b"capita/files/1";

/// Seconds in a day.
pub(crate) const DAY_SECS: u64 = 86_400;
