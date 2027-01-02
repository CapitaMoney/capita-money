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

//! # capita-ballot
//!
//! The cryptography of the secret ballot (`docs/adr/0035-secret-ballot.md`),
//! assembled from reviewed parts – never cryptography of its own:
//!
//! - **Encrypted choices** ([`elgamal`]): exponential ElGamal on Ristretto255
//!   (`curve25519-dalek`). One ciphertext per option, 1 = chosen, 0 = not.
//!   Ciphertexts add up while encrypted: the count never decrypts a single
//!   ballot.
//! - **Proofs that a ballot is well formed** ([`proofs`]): disjunctive
//!   Chaum–Pedersen proofs as in Helios and Belenios (each option 0 or 1, the
//!   number of chosen options between a poll's minimum and maximum), made
//!   non-interactive with Merlin transcripts.
//! - **Census** ([`census`]): every verified person holds a voting secret on
//!   the phone; the chain keeps only a fingerprint of it (commitment) as a
//!   leaf of a Poseidon Merkle tree over BN254.
//! - **Membership proof** ([`snark`]): a Groth16 proof (arkworks) that says
//!   "my fingerprint is a leaf of the poll's census, and this is my one tag
//!   (nullifier) for this poll" without saying which leaf. The proof is
//!   bound to the encrypted choices.
//! - **Petitions** ([`petition`], ADR 0131): opening and signing one with
//!   the same proof, one tag per person and petition.
//! - **Ratings** ([`ratings`], ADR 0173): one report of a month with the same
//!   proof, one tag per person and month.
//! - **Trustees** ([`trustee`]): the key that opens the count is made by
//!   Pedersen's distributed key generation; any `threshold` of `n` trustees
//!   decrypt the sum, each with a proof, nobody alone.
//! - **Re-encryption** ([`elgamal::reencrypt`]): block authors add a fresh
//!   encryption of zero to stored ballots, with a proof. The voter's own
//!   randomness stops being a receipt.
//!
//! The parts that may change sit behind traits picked by name in the rules
//! file (ADR 0034): [`MembershipProof`] (`voting.proof_system`) and
//! [`CountMethod`] (`voting.count_method`).
//!
//! Status: test chain, non-binding polls only. Before any binding vote: an
//! outside audit of this crate, and keys from a multi-party ceremony instead
//! of the single-party test setup (ADR 0035).

#![no_std]
// Group and field arithmetic is modular: it never overflows. The few
// integer operations of this crate use checked arithmetic.
#![allow(clippy::arithmetic_side_effects)]

extern crate alloc;
#[cfg(any(test, feature = "std"))]
extern crate std;

pub mod ballot;
pub mod census;
pub mod count;
pub mod elgamal;
pub mod jury;
pub mod petition;
pub mod proofs;
pub mod ratings;
pub mod snark;
pub mod transcript;
pub mod trustee;
pub mod wire;

pub use ballot::{Ballot, PollContext};
pub use count::{CountMethod, HomomorphicElGamal};
pub use snark::{Groth16Poseidon, MembershipProof, MembershipPublic};
pub use wire::{Ciphertext, Field32, Point, Scalar32};

/// Why a ballot, a proof or a key is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Bytes that are no point of the group, no canonical scalar or no
    /// field element.
    Encoding,
    /// The ballot does not fit the poll: number of options, choices.
    Shape,
    /// A proof of the encrypted choices does not hold.
    ChoiceProof,
    /// The membership proof does not hold.
    Membership,
    /// A trustee's proof does not hold.
    TrusteeProof,
    /// Not enough trustees, or a trustee twice.
    Trustees,
    /// The claimed count does not match the decrypted sum.
    Count,
    /// A share box does not open.
    Box,
}
