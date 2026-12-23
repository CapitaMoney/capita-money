// Capita Money – hosting kit
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The hosting kit (ADR 0100): one program with which a member runs services
//! of Capita Money at home – install, update, check, back up, remove.
//!
//! - [`services`]: what can be hosted, and the system unit each one gets;
//! - [`machine`]: the only place that touches the computer: files, users,
//!   systemd. With another root folder (`--root`) nothing outside it changes;
//! - [`package`]: the package as built by `hosting/build.sh`: every file by
//!   its hash;
//! - [`install`]: versions side by side, switched by one link, back at once
//!   when the new one does not run;
//! - [`check`]: what a member wants to know, in plain words;
//! - [`release`]: a newer version, signed by several people.
//! - [`backup`]: what cannot be made again, sealed with a passphrase.
//!
//! The services never run as root, each has a user of its own, and nothing
//! listens to the outside unless the member asked for it.

pub mod backup;
pub mod check;
pub mod install;
pub mod machine;
pub mod package;
pub mod release;
pub mod services;
pub mod writer;
