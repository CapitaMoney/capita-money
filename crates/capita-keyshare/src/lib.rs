// Capita Money – capita-keyshare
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

//! # capita-keyshare
//!
//! The secret of the person key, shared among several share holders so
//! that none of them holds it and none of them learns what is asked
//! (`docs/adr/0038-on-device-verification.md`; ADR 0013, way c).
//!
//! - [`dkg`]: the share holders make the key together – deal, complain,
//!   blame – or hand an existing key on to new holders without changing it
//!   (also from the one secret of an identity service, ADR 0013 a). The
//!   result is a public [`KeyRecord`] and one [`KeyShare`] per holder.
//! - [`eval`]: an identity service asks with a blinded input; each holder
//!   answers with its share and a proof; the service checks the proofs,
//!   leaves out cheaters and combines `t` answers. [`ThresholdKey`] is the
//!   `capita_person_key::KeyService` of a shared key: the person keys are
//!   the same as with one service holding the secret.
//!
//! Group: ristretto255 (as RFC 9497's OPRF(ristretto255, SHA-512)).
//! No network, no files, no clock but the one [`ThresholdKey`] stamps its
//! asks with: the share-holder service (`services/keyshare`) does those.

#![forbid(unsafe_code)]
// Group arithmetic is modular: it never overflows. The few integer
// operations of this crate are checked or saturating.
#![allow(clippy::arithmetic_side_effects)]

extern crate alloc;

pub mod dkg;
pub mod eval;
pub mod group;
pub mod holder;
pub mod proof;
pub mod wire;

pub use dkg::{
    open, quorum, resolve, share_of, Blame, Complaint, Deal, DkgError, KeyRecord, KeyShare, Opened,
    Party, Resolution, Session, Why,
};
pub use eval::{
    answer, combine, Answer, Ask, BadAnswer, Combined, Gate, Holders, NotEnough, Refused,
    ThresholdKey,
};
pub use holder::{Holder, HolderSecret};
