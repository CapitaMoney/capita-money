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

//! Zero-knowledge proofs of the sigma kind, the ones Helios and Belenios use:
//!
//! - [`DleqProof`] (Chaum–Pedersen 1992): two pairs share one discrete
//!   logarithm, `X = x·G` and `Y = x·H`. Proves a partial decryption of a
//!   trustee and a re-encryption of a block author; with one pair it is a
//!   Schnorr proof of knowledge ([`SchnorrProof`]).
//! - [`RangeProof`] (Cramer–Damgård–Schoenmakers 1994): a ciphertext
//!   encrypts one of the numbers `lo..=hi`, without saying which. Proves
//!   each option is 0 or 1, and that the number of chosen options is
//!   allowed.
//!
//! Each proof is `(challenge, response)` pairs; the verifier recomputes the
//! commitments and checks the challenge against the transcript.

use alloc::vec::Vec;

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use merlin::Transcript;

use crate::transcript::{challenge, point};
use crate::wire::Scalar32;
use crate::Error;

/// Proof that `log_G X = log_H Y`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DleqProof {
    /// The challenge.
    pub c: Scalar32,
    /// The response `w + c·x`.
    pub z: Scalar32,
}

/// Proof of knowledge of `x` with `X = x·G`.
pub type SchnorrProof = DleqProof;

/// Proof that a ciphertext encrypts one of `lo..=hi`: one
/// `(challenge, response)` pair per candidate number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RangeProof {
    /// For each candidate `lo, lo + 1, …, hi`: challenge and response.
    pub parts: Vec<DleqProof>,
}

fn dleq_commit(
    t: &mut Transcript,
    g: &RistrettoPoint,
    x: &RistrettoPoint,
    h: &RistrettoPoint,
    y: &RistrettoPoint,
) {
    point(t, b"g", g);
    point(t, b"x", x);
    point(t, b"h", h);
    point(t, b"y", y);
}

/// Checks a proof that `log_g x = log_h y`. `t` carries the context.
pub fn verify_dleq(
    mut t: Transcript,
    g: &RistrettoPoint,
    x: &RistrettoPoint,
    h: &RistrettoPoint,
    y: &RistrettoPoint,
    proof: &DleqProof,
) -> Result<(), Error> {
    let c = proof.c.decode()?;
    let z = proof.z.decode()?;
    let t1 = z * g - c * x;
    let t2 = z * h - c * y;
    dleq_commit(&mut t, g, x, h, y);
    point(&mut t, b"t1", &t1);
    point(&mut t, b"t2", &t2);
    if challenge(&mut t) == c {
        Ok(())
    } else {
        Err(Error::ChoiceProof)
    }
}

/// Proves `log_g x = log_h y = secret`. `nonce` must be secret, random and
/// used once; [`prove_dleq_random`] draws it.
#[must_use]
pub fn prove_dleq(
    mut t: Transcript,
    g: &RistrettoPoint,
    h: &RistrettoPoint,
    secret: &Scalar,
    nonce: &Scalar,
) -> DleqProof {
    let x = secret * g;
    let y = secret * h;
    dleq_commit(&mut t, g, &x, h, &y);
    point(&mut t, b"t1", &(nonce * g));
    point(&mut t, b"t2", &(nonce * h));
    let c = challenge(&mut t);
    DleqProof {
        c: Scalar32::of(&c),
        z: Scalar32::of(&(nonce + c * secret)),
    }
}

/// [`prove_dleq`] with a nonce drawn from `rng`.
#[cfg(feature = "prove")]
#[must_use]
pub fn prove_dleq_random(
    t: Transcript,
    g: &RistrettoPoint,
    h: &RistrettoPoint,
    secret: &Scalar,
    rng: &mut impl rand_core::CryptoRngCore,
) -> DleqProof {
    prove_dleq(t, g, h, secret, &Scalar::random(rng))
}

/// Checks a proof of knowledge of `log_G x`.
pub fn verify_schnorr(
    t: Transcript,
    x: &RistrettoPoint,
    proof: &SchnorrProof,
) -> Result<(), Error> {
    verify_dleq(t, &G, x, &G, x, proof)
}

/// Proves knowledge of `secret` with `x = secret·G`.
#[cfg(feature = "prove")]
#[must_use]
pub fn prove_schnorr(
    t: Transcript,
    secret: &Scalar,
    rng: &mut impl rand_core::CryptoRngCore,
) -> SchnorrProof {
    prove_dleq_random(t, &G, &G, secret, rng)
}

/// The statement of candidate `m`: `(a, b − m·G)` is `(r·G, r·K)`.
fn shifted(b: &RistrettoPoint, m: u64) -> RistrettoPoint {
    b - Scalar::from(m) * G
}

fn range_statement(
    t: &mut Transcript,
    key: &RistrettoPoint,
    a: &RistrettoPoint,
    b: &RistrettoPoint,
    lo: u64,
    hi: u64,
) {
    point(t, b"key", key);
    point(t, b"a", a);
    point(t, b"b", b);
    t.append_u64(b"lo", lo);
    t.append_u64(b"hi", hi);
}

/// Checks that `(a, b)` under `key` encrypts one of `lo..=hi`.
pub fn verify_range(
    mut t: Transcript,
    key: &RistrettoPoint,
    a: &RistrettoPoint,
    b: &RistrettoPoint,
    lo: u64,
    hi: u64,
    proof: &RangeProof,
) -> Result<(), Error> {
    let count = hi
        .checked_sub(lo)
        .and_then(|d| d.checked_add(1))
        .ok_or(Error::Shape)?;
    if u64::try_from(proof.parts.len()).ok() != Some(count) {
        return Err(Error::Shape);
    }
    range_statement(&mut t, key, a, b, lo, hi);
    let mut sum = Scalar::ZERO;
    for (m, part) in (lo..=hi).zip(&proof.parts) {
        let c = part.c.decode()?;
        let z = part.z.decode()?;
        let t1 = z * G - c * a;
        let t2 = z * key - c * shifted(b, m);
        point(&mut t, b"t1", &t1);
        point(&mut t, b"t2", &t2);
        sum += c;
    }
    if challenge(&mut t) == sum {
        Ok(())
    } else {
        Err(Error::ChoiceProof)
    }
}

/// Proves that `(r·G, m·G + r·key)` encrypts one of `lo..=hi`; `m` must be
/// one of them.
#[cfg(feature = "prove")]
pub fn prove_range(
    mut t: Transcript,
    key: &RistrettoPoint,
    r: &Scalar,
    m: u64,
    lo: u64,
    hi: u64,
    rng: &mut impl rand_core::CryptoRngCore,
) -> Result<RangeProof, Error> {
    if !(lo..=hi).contains(&m) {
        return Err(Error::Shape);
    }
    let a = r * G;
    let b = Scalar::from(m) * G + r * key;
    range_statement(&mut t, key, &a, &b, lo, hi);
    let w = Scalar::random(rng);
    // Simulated parts for every candidate but the true one.
    let mut parts: Vec<(Scalar, Scalar)> = Vec::new();
    let mut others = Scalar::ZERO;
    for j in lo..=hi {
        if j == m {
            parts.push((Scalar::ZERO, Scalar::ZERO));
            point(&mut t, b"t1", &(w * G));
            point(&mut t, b"t2", &(w * key));
        } else {
            let c = Scalar::random(rng);
            let z = Scalar::random(rng);
            point(&mut t, b"t1", &(z * G - c * a));
            point(&mut t, b"t2", &(z * key - c * shifted(&b, j)));
            others += c;
            parts.push((c, z));
        }
    }
    let total = challenge(&mut t);
    let c_true = total - others;
    let index =
        usize::try_from(m.checked_sub(lo).ok_or(Error::Shape)?).map_err(|_| Error::Shape)?;
    let slot = parts.get_mut(index).ok_or(Error::Shape)?;
    *slot = (c_true, w + c_true * r);
    Ok(RangeProof {
        parts: parts
            .into_iter()
            .map(|(c, z)| DleqProof {
                c: Scalar32::of(&c),
                z: Scalar32::of(&z),
            })
            .collect(),
    })
}

#[cfg(all(test, feature = "prove"))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::transcript::start;
    use rand_chacha::rand_core::SeedableRng;

    fn rng() -> rand_chacha::ChaCha20Rng {
        rand_chacha::ChaCha20Rng::seed_from_u64(7)
    }

    #[test]
    fn dleq_holds_and_binds_context() {
        let mut rng = rng();
        let x = Scalar::random(&mut rng);
        let h = Scalar::random(&mut rng) * G;
        let proof = prove_dleq_random(start(b"test"), &G, &h, &x, &mut rng);
        assert_eq!(
            verify_dleq(start(b"test"), &G, &(x * G), &h, &(x * h), &proof),
            Ok(())
        );
        assert!(verify_dleq(start(b"other"), &G, &(x * G), &h, &(x * h), &proof).is_err());
        assert!(verify_dleq(start(b"test"), &G, &(x * G), &h, &(x * h + G), &proof).is_err());
    }

    #[test]
    fn range_holds_for_every_member_and_fails_outside() {
        let mut rng = rng();
        let key = Scalar::random(&mut rng) * G;
        for (lo, hi) in [(0u64, 1u64), (1, 1), (0, 3), (2, 5)] {
            for m in lo..=hi {
                let r = Scalar::random(&mut rng);
                let proof = prove_range(start(b"r"), &key, &r, m, lo, hi, &mut rng).unwrap();
                let a = r * G;
                let b = Scalar::from(m) * G + r * key;
                assert_eq!(
                    verify_range(start(b"r"), &key, &a, &b, lo, hi, &proof),
                    Ok(())
                );
                // the same proof for another plaintext fails
                assert!(verify_range(start(b"r"), &key, &a, &(b + G), lo, hi, &proof).is_err());
            }
        }
        let r = Scalar::random(&mut rng);
        assert_eq!(
            prove_range(start(b"r"), &key, &r, 2, 0, 1, &mut rng),
            Err(Error::Shape)
        );
    }

    #[test]
    fn forged_range_proof_for_two_fails() {
        // A ciphertext of 2 with a "proof" made as if it were 1.
        let mut rng = rng();
        let key = Scalar::random(&mut rng) * G;
        let r = Scalar::random(&mut rng);
        let proof = prove_range(start(b"r"), &key, &r, 1, 0, 1, &mut rng).unwrap();
        let a = r * G;
        let b2 = Scalar::from(2u64) * G + r * key;
        assert!(verify_range(start(b"r"), &key, &a, &b2, 0, 1, &proof).is_err());
    }
}
