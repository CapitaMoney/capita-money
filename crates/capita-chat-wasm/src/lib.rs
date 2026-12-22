// SPDX-License-Identifier: AGPL-3.0-only
//! The verified chat in the app (ADR 0070): [`capita_chat_app`] over iroh,
//! with doors for JavaScript. The app gives two functions – one that reads
//! a value of the chain, one that keeps entries in the phone's own store –
//! and gets back one object, [`phone::ChatPhone`].
//!
//! [`texts::TextReader`] is the other door: signed texts from peers
//! (ADR 0055), apart from the chat.
//!
//! Keys, ids and accounts go through the doors as hex, lists as JSON.
//! Errors carry a `code` the app has words for (`app/features/chat`).

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub mod phone;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub mod texts;
