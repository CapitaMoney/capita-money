// Capita Money – capita-ballot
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

//! Fiat–Shamir with Merlin (STROBE): every proof's challenge hashes the
//! whole statement and its context, so a proof made for one poll, voter,
//! option or trustee holds nowhere else.

use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use merlin::Transcript;

use crate::wire::{Ciphertext, Point};

/// Name of the protocol and its version: part of every transcript.
pub const PROTOCOL: &[u8] = b"capita-ballot/v1";

/// A transcript for one kind of proof.
#[must_use]
pub fn start(kind: &'static [u8]) -> Transcript {
    let mut t = Transcript::new(PROTOCOL);
    t.append_message(b"kind", kind);
    t
}

/// Adds a point.
pub fn point(t: &mut Transcript, label: &'static [u8], p: &RistrettoPoint) {
    t.append_message(label, p.compress().as_bytes());
}

/// Adds a point in its wire form.
pub fn wire_point(t: &mut Transcript, label: &'static [u8], p: &Point) {
    t.append_message(label, &p.0);
}

/// Adds a ciphertext in its wire form.
pub fn ciphertext(t: &mut Transcript, label: &'static [u8], c: &Ciphertext) {
    t.append_message(label, &c.a.0);
    t.append_message(label, &c.b.0);
}

/// The challenge: 64 bytes reduced to a scalar (no bias).
#[must_use]
pub fn challenge(t: &mut Transcript) -> Scalar {
    let mut wide = [0u8; 64];
    t.challenge_bytes(b"challenge", &mut wide);
    Scalar::from_bytes_mod_order_wide(&wide)
}
