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
//! - [`OneOfProof`] (Cramer–Damgård–Schoenmakers 1994): one of several
//!   pairs encrypts 0, without saying which. With the pairs of
//!   [`candidates`] it says: a ciphertext holds one of the numbers
//!   `lo..=hi`, or what an earlier ciphertext held (ADR 0054). Proves each
//!   option of a ballot and the number of options chosen.
//!
//! Each proof is `(challenge, response)` pairs; the verifier recomputes the
//! commitments and checks the challenge against the transcript.

use alloc::vec::Vec;

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use merlin::Transcript;

use crate::elgamal::Pair;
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

/// Proof that one of several pairs encrypts 0: one `(challenge, response)`
/// per pair.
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
pub struct OneOfProof {
    /// For each pair: challenge and response.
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

/// The pairs of which one encrypts 0 if `c` holds one of `lo..=hi` or the
/// same as `previous`: `c − m` for each number `m`, then `c − previous`.
#[must_use]
pub fn candidates(c: &Pair, lo: u64, hi: u64, previous: &Pair) -> Vec<Pair> {
    let mut out: Vec<Pair> = (lo..=hi)
        .map(|m| Pair {
            a: c.a,
            b: c.b - Scalar::from(m) * G,
        })
        .collect();
    out.push(c.sub(previous));
    out
}

fn one_of_statement(t: &mut Transcript, key: &RistrettoPoint, pairs: &[Pair]) {
    point(t, b"key", key);
    t.append_u64(b"pairs", pairs.len() as u64);
    for pair in pairs {
        point(t, b"a", &pair.a);
        point(t, b"b", &pair.b);
    }
}

/// Checks that one of `pairs` encrypts 0 under `key`.
pub fn verify_one_of(
    mut t: Transcript,
    key: &RistrettoPoint,
    pairs: &[Pair],
    proof: &OneOfProof,
) -> Result<(), Error> {
    if pairs.is_empty() || proof.parts.len() != pairs.len() {
        return Err(Error::Shape);
    }
    one_of_statement(&mut t, key, pairs);
    let mut sum = Scalar::ZERO;
    for (pair, part) in pairs.iter().zip(&proof.parts) {
        let c = part.c.decode()?;
        let z = part.z.decode()?;
        point(&mut t, b"t1", &(z * G - c * pair.a));
        point(&mut t, b"t2", &(z * key - c * pair.b));
        sum += c;
    }
    if challenge(&mut t) == sum {
        Ok(())
    } else {
        Err(Error::ChoiceProof)
    }
}

/// Proves that one of `pairs` encrypts 0: the pair at `index`, which is
/// `(r·G, r·key)`. The proof does not tell which.
#[cfg(feature = "prove")]
pub fn prove_one_of(
    mut t: Transcript,
    key: &RistrettoPoint,
    pairs: &[Pair],
    index: usize,
    r: &Scalar,
    rng: &mut impl rand_core::CryptoRngCore,
) -> Result<OneOfProof, Error> {
    let own = pairs.get(index).ok_or(Error::Shape)?;
    if *own != Pair::encrypt(key, 0, r) {
        return Err(Error::Shape);
    }
    one_of_statement(&mut t, key, pairs);
    let w = Scalar::random(rng);
    // Simulated parts for every pair but the true one.
    let mut parts: Vec<(Scalar, Scalar)> = Vec::with_capacity(pairs.len());
    let mut others = Scalar::ZERO;
    for (j, pair) in pairs.iter().enumerate() {
        if j == index {
            parts.push((Scalar::ZERO, Scalar::ZERO));
            point(&mut t, b"t1", &(w * G));
            point(&mut t, b"t2", &(w * key));
        } else {
            let c = Scalar::random(rng);
            let z = Scalar::random(rng);
            point(&mut t, b"t1", &(z * G - c * pair.a));
            point(&mut t, b"t2", &(z * key - c * pair.b));
            others += c;
            parts.push((c, z));
        }
    }
    let c_true = challenge(&mut t) - others;
    let slot = parts.get_mut(index).ok_or(Error::Shape)?;
    *slot = (c_true, w + c_true * r);
    Ok(OneOfProof {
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
    fn a_number_in_the_range_or_the_earlier_one_holds_and_nothing_else() {
        let mut rng = rng();
        let key = Scalar::random(&mut rng) * G;
        // the earlier ciphertext holds 7: outside every range here
        let previous = Pair::encrypt(&key, 7, &Scalar::random(&mut rng));
        for (lo, hi) in [(0u64, 1u64), (1, 1), (0, 3), (2, 5)] {
            for m in lo..=hi {
                let r = Scalar::random(&mut rng);
                let c = Pair::encrypt(&key, m, &r);
                let pairs = candidates(&c, lo, hi, &previous);
                let index = usize::try_from(m - lo).unwrap();
                let proof = prove_one_of(start(b"r"), &key, &pairs, index, &r, &mut rng).unwrap();
                assert_eq!(verify_one_of(start(b"r"), &key, &pairs, &proof), Ok(()));
                // the same proof for another number, context or earlier ciphertext fails
                let more = Pair { a: c.a, b: c.b + G };
                for (t, wrong) in [
                    (b"r", candidates(&more, lo, hi, &previous)),
                    (b"s", pairs.clone()),
                    (b"r", candidates(&c, lo, hi, &Pair::zero())),
                ] {
                    assert!(verify_one_of(start(t), &key, &wrong, &proof).is_err());
                }
            }
            // what the earlier one held, encrypted anew
            let s = Scalar::random(&mut rng);
            let c = previous.add(&Pair::encrypt(&key, 0, &s));
            let pairs = candidates(&c, lo, hi, &previous);
            let last = pairs.len() - 1;
            let proof = prove_one_of(start(b"r"), &key, &pairs, last, &s, &mut rng).unwrap();
            assert_eq!(verify_one_of(start(b"r"), &key, &pairs, &proof), Ok(()));
        }
    }

    #[test]
    fn nothing_is_proven_of_a_pair_that_does_not_hold_zero() {
        let mut rng = rng();
        let key = Scalar::random(&mut rng) * G;
        let r = Scalar::random(&mut rng);
        // 2 where 0, 1 or the earlier 0 are allowed
        let two = candidates(&Pair::encrypt(&key, 2, &r), 0, 1, &Pair::zero());
        for index in 0..4 {
            assert_eq!(
                prove_one_of(start(b"r"), &key, &two, index, &r, &mut rng),
                Err(Error::Shape)
            );
        }
        // the proof of a 1 under the ciphertext of a 2
        let one = candidates(&Pair::encrypt(&key, 1, &r), 0, 1, &Pair::zero());
        let proof = prove_one_of(start(b"r"), &key, &one, 1, &r, &mut rng).unwrap();
        assert!(verify_one_of(start(b"r"), &key, &two, &proof).is_err());
        // a part too few or none at all
        let mut short = proof.clone();
        short.parts.pop();
        assert_eq!(
            verify_one_of(start(b"r"), &key, &one, &short),
            Err(Error::Shape)
        );
        assert_eq!(
            verify_one_of(start(b"r"), &key, &[], &OneOfProof::default()),
            Err(Error::Shape)
        );
    }
}
