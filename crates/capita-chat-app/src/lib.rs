// SPDX-License-Identifier: AGPL-3.0-only
//! # capita-chat-app
//!
//! The verified chat as one phone runs it (ADR 0070, on ADR 0032 and 0039):
//! everything between the network (`capita-chat-net`) and the screens, the
//! same code on every platform and in the tests.
//!
//! - [`code`]: the **code** a member shows (QR or text) to be found: account,
//!   chat key and mailbox. No list of members anywhere.
//! - [`book`]: what the phone keeps: its keys, whom it knows, what still has
//!   to be sent.
//! - [`chat`]: asking („may we write to each other?"), accepting, writing,
//!   reading, over a restart and with the phone offline.
//!
//! - [`ratings`]: „helpful", „bullying": kept here, handed in as numbers
//!   without names.
//!
//! Three rules hold everywhere here:
//!
//! 1. **Keep first, then send or confirm.** A key used once must never be
//!    used again after a crash, and a letter confirmed must not be lost: so
//!    every step is kept ([`chat::Keep`]) before a letter leaves or the
//!    sender hears „taken". A step that could not be kept is undone.
//! 2. **Unknown is not no.** Can the chain not be read, a letter waits; it is
//!    neither shown nor dropped.
//! 3. **Nobody writes to somebody who did not say yes.** A stranger can only
//!    ask, once; the answer „no" is not told to them. Who is not verified
//!    asks only with an invitation (ADR 0110).

#![forbid(unsafe_code)]

pub mod book;
pub mod chat;
pub mod code;
pub mod ratings;
pub mod rooms;

pub use chat::{Chat, ChatRules, Keep, Refused, Save};
pub use code::{Code, RoomCode};
