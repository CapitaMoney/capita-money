// Capita Money – tool of a key holder
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! What one of several key holders needs (rule 43): make a key, see what
//! the others propose, agree or not (ADR 0101), and sign a new version
//! after building it oneself (ADR 0102).
//!
//! - [`chain`]: the holders' part of the chain – what is stored, and the
//!   transactions. The runtime has a test with the same bytes
//!   (`the_holders_tool_speaks_the_language_of_the_chain`).
//! - [`keys`]: the key file.
//! - [`release`]: the signed list of a new version.

#![forbid(unsafe_code)]

pub mod chain;
pub mod keys;
pub mod release;
