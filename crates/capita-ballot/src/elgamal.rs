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

//! Exponential ElGamal on Ristretto255: `Enc(m, r) = (r·G, m·G + r·K)`.
//! Ciphertexts add up to the encryption of the sum. Small sums only: the
//! count is found as `m` with `m·G = M`, and the claimed number is checked,
//! not searched, on the chain.
//!
//! Re-encryption adds `Enc(0, s)`: the plaintext stays, the bytes change,
//! and whoever knew the old randomness can no longer show what the stored
//! ballot holds. A [`DleqProof`] shows the author changed nothing else.

use blake2::Digest;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use merlin::Transcript;

use crate::proofs::{prove_dleq, verify_dleq, DleqProof};
use crate::transcript::{ciphertext, start};
use crate::wire::{Ciphertext, Point};
use crate::Error;

/// A ciphertext as group elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// `r·G`.
    pub a: RistrettoPoint,
    /// `m·G + r·K`.
    pub b: RistrettoPoint,
}

impl Pair {
    /// The encryption of 0 with randomness 0: the start of a sum.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            a: RistrettoPoint::identity(),
            b: RistrettoPoint::identity(),
        }
    }

    /// `m` encrypted under `key` with randomness `r`.
    #[must_use]
    pub fn encrypt(key: &RistrettoPoint, m: u64, r: &Scalar) -> Self {
        Self {
            a: r * G,
            b: Scalar::from(m) * G + r * key,
        }
    }

    /// The encryption of the sum.
    #[must_use]
    pub fn add(&self, other: &Self) -> Self {
        Self {
            a: self.a + other.a,
            b: self.b + other.b,
        }
    }

    /// The encryption of the difference.
    #[must_use]
    pub fn sub(&self, other: &Self) -> Self {
        Self {
            a: self.a - other.a,
            b: self.b - other.b,
        }
    }

    /// The wire form.
    #[must_use]
    pub fn wire(&self) -> Ciphertext {
        Ciphertext {
            a: Point::of(&self.a),
            b: Point::of(&self.b),
        }
    }
}

impl Ciphertext {
    /// The group elements, if both are points.
    pub fn pair(&self) -> Result<Pair, Error> {
        Ok(Pair {
            a: self.a.decode()?,
            b: self.b.decode()?,
        })
    }
}

/// The transcript of a re-encryption: which ballot, which option.
fn reencryption_transcript(
    context: &[u8],
    option: u32,
    old: &Ciphertext,
    new: &Ciphertext,
) -> Transcript {
    let mut t = start(b"reencrypt");
    t.append_message(b"context", context);
    t.append_u64(b"option", u64::from(option));
    ciphertext(&mut t, b"old", old);
    ciphertext(&mut t, b"new", new);
    t
}

/// Re-encrypts `old` under `key` with the secret `s`; `nonce` for the
/// proof. Both must be secret, random and used once. `context` names the
/// ballot (poll and nullifier) so the proof holds for it only.
pub fn reencrypt(
    key: &RistrettoPoint,
    old: &Ciphertext,
    context: &[u8],
    option: u32,
    s: &Scalar,
    nonce: &Scalar,
) -> Result<(Ciphertext, DleqProof), Error> {
    let fresh = old.pair()?.add(&Pair::encrypt(key, 0, s));
    let new = fresh.wire();
    let proof = prove_dleq(
        reencryption_transcript(context, option, old, &new),
        &G,
        key,
        s,
        nonce,
    );
    Ok((new, proof))
}

/// [`reencrypt`] with the secret and the nonce drawn from `seed`: what a
/// block author does with the seed its node gives for the block (never
/// published). The same seed, ballot and option give the same values; a
/// new seed for every block keeps them fresh.
pub fn reencrypt_from_seed(
    key: &RistrettoPoint,
    old: &Ciphertext,
    context: &[u8],
    option: u32,
    seed: &[u8; 32],
) -> Result<(Ciphertext, DleqProof), Error> {
    let draw = |label: &[u8]| {
        let mut h = blake2::Blake2b512::new();
        h.update(b"capita-ballot/reencrypt-seed");
        h.update(label);
        h.update(seed);
        h.update((context.len() as u64).to_le_bytes());
        h.update(context);
        h.update(option.to_le_bytes());
        let wide: [u8; 64] = h.finalize().into();
        Scalar::from_bytes_mod_order_wide(&wide)
    };
    reencrypt(key, old, context, option, &draw(b"s"), &draw(b"nonce"))
}

/// Checks that `new` is `old` plus an encryption of zero under `key`.
pub fn verify_reencryption(
    key: &RistrettoPoint,
    old: &Ciphertext,
    new: &Ciphertext,
    context: &[u8],
    option: u32,
    proof: &DleqProof,
) -> Result<(), Error> {
    let delta = new.pair()?.sub(&old.pair()?);
    verify_dleq(
        reencryption_transcript(context, option, old, new),
        &G,
        &delta.a,
        key,
        &delta.b,
        proof,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn scalar(n: u64) -> Scalar {
        Scalar::from(n) * Scalar::from(0x9e37_79b9_7f4a_7c15u64)
    }

    #[test]
    fn sums_decrypt_to_sums() {
        let x = scalar(11);
        let key = x * G;
        let sum = (1..=5u64).fold(Pair::zero(), |acc, i| {
            acc.add(&Pair::encrypt(&key, i % 2, &scalar(i)))
        });
        assert_eq!(sum.b - x * sum.a, Scalar::from(3u64) * G);
    }

    #[test]
    fn reencryption_keeps_plaintext_and_is_proven() {
        let x = scalar(5);
        let key = x * G;
        let old = Pair::encrypt(&key, 1, &scalar(9)).wire();
        let (new, proof) = reencrypt(&key, &old, b"poll 1 / n", 0, &scalar(3), &scalar(4)).unwrap();
        assert_ne!(old, new);
        let p = new.pair().unwrap();
        assert_eq!(p.b - x * p.a, G);
        assert_eq!(
            verify_reencryption(&key, &old, &new, b"poll 1 / n", 0, &proof),
            Ok(())
        );
        assert!(verify_reencryption(&key, &old, &new, b"poll 2 / n", 0, &proof).is_err());
        assert!(verify_reencryption(&key, &old, &new, b"poll 1 / n", 1, &proof).is_err());
        // changing the vote under the cover of a re-encryption fails
        let changed = Pair { a: p.a, b: p.b + G }.wire();
        assert!(verify_reencryption(&key, &old, &changed, b"poll 1 / n", 0, &proof).is_err());
    }
}
