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

//! Two zero-knowledge proofs, made non-interactive with a hash
//! (Fiat–Shamir), each bound to a context of its use:
//!
//! - [`Knowledge`] (Schnorr): the dealer knows the secret behind its first
//!   commitment – it cannot cancel the others' secrets by choosing its own
//!   as a function of theirs.
//! - [`SameLog`] (Chaum–Pedersen): two pairs of points share one
//!   exponent, `X = x · G` and `Z = x · B`. A share holder proves that its
//!   answer was made with its share; a complaining holder proves that the
//!   key it reveals is the one its secret makes.
//!
//! The random number of each proof is hedged: drawn from the caller's
//! generator and hashed together with the secret and the statement, so a
//! weak generator does not reveal the secret.

use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use rand_core::CryptoRngCore;
use zeroize::Zeroize;

use crate::group::{base, bytes, hash_scalar, scalar};

fn nonce(word: &str, secret: &Scalar, statement: &[&[u8]], rng: &mut impl CryptoRngCore) -> Scalar {
    let mut fresh = [0u8; 32];
    rng.fill_bytes(&mut fresh);
    let mut parts: alloc::vec::Vec<&[u8]> = alloc::vec![&fresh, secret.as_bytes()];
    parts.extend_from_slice(statement);
    let r = hash_scalar(word, &parts);
    fresh.zeroize();
    r
}

/// Proof of knowledge of `a` with `A = a · G`: 64 bytes, `c ‖ s`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knowledge {
    c: Scalar,
    s: Scalar,
}

impl Knowledge {
    fn challenge(context: &[&[u8]], a: &RistrettoPoint, r: &RistrettoPoint) -> Scalar {
        let (a, r) = (bytes(a), bytes(r));
        let mut parts: alloc::vec::Vec<&[u8]> = context.to_vec();
        parts.push(&a);
        parts.push(&r);
        hash_scalar("knowledge", &parts)
    }

    /// Proves knowledge of `a` for `context`.
    pub fn prove(context: &[&[u8]], a: &Scalar, rng: &mut impl CryptoRngCore) -> Self {
        let big_a = base(a);
        let ab = bytes(&big_a);
        let mut statement = context.to_vec();
        statement.push(&ab);
        let mut k = nonce("knowledge-nonce", a, &statement, rng);
        let c = Self::challenge(context, &big_a, &base(&k));
        let s = k + c * a;
        k.zeroize();
        Self { c, s }
    }

    /// Whether the proof shows knowledge of the exponent of `a` for
    /// `context`.
    #[must_use]
    pub fn verify(&self, context: &[&[u8]], a: &RistrettoPoint) -> bool {
        let r = base(&self.s) - a * self.c;
        Self::challenge(context, a, &r) == self.c
    }

    /// The 64 bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; 64] {
        join(&self.c, &self.s)
    }

    /// From 64 bytes; `None` unless both halves are canonical scalars.
    #[must_use]
    pub fn from_bytes(b: &[u8; 64]) -> Option<Self> {
        split(b).map(|(c, s)| Self { c, s })
    }
}

/// Proof that `X = x · G` and `Z = x · B` for one `x`: 64 bytes, `c ‖ s`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SameLog {
    c: Scalar,
    s: Scalar,
}

impl SameLog {
    fn challenge(
        context: &[&[u8]],
        x: &RistrettoPoint,
        b: &RistrettoPoint,
        z: &RistrettoPoint,
        r1: &RistrettoPoint,
        r2: &RistrettoPoint,
    ) -> Scalar {
        let all = [bytes(x), bytes(b), bytes(z), bytes(r1), bytes(r2)];
        let mut parts: alloc::vec::Vec<&[u8]> = context.to_vec();
        for p in &all {
            parts.push(p);
        }
        hash_scalar("same-log", &parts)
    }

    /// Proves that `x · G` and `x · b` share the exponent `x`, for
    /// `context`.
    pub fn prove(
        context: &[&[u8]],
        x: &Scalar,
        b: &RistrettoPoint,
        rng: &mut impl CryptoRngCore,
    ) -> Self {
        let big_x = base(x);
        let z = b * x;
        let (xb, bb, zb) = (bytes(&big_x), bytes(b), bytes(&z));
        let mut statement = context.to_vec();
        statement.extend_from_slice(&[&xb, &bb, &zb]);
        let mut k = nonce("same-log-nonce", x, &statement, rng);
        let c = Self::challenge(context, &big_x, b, &z, &base(&k), &(b * k));
        let s = k + c * x;
        k.zeroize();
        Self { c, s }
    }

    /// Whether `x = log_G X = log_B Z` is proven for `context`.
    #[must_use]
    pub fn verify(
        &self,
        context: &[&[u8]],
        x: &RistrettoPoint,
        b: &RistrettoPoint,
        z: &RistrettoPoint,
    ) -> bool {
        let r1 = base(&self.s) - x * self.c;
        let r2 = b * self.s - z * self.c;
        Self::challenge(context, x, b, z, &r1, &r2) == self.c
    }

    /// The 64 bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; 64] {
        join(&self.c, &self.s)
    }

    /// From 64 bytes; `None` unless both halves are canonical scalars.
    #[must_use]
    pub fn from_bytes(b: &[u8; 64]) -> Option<Self> {
        split(b).map(|(c, s)| Self { c, s })
    }
}

fn join(c: &Scalar, s: &Scalar) -> [u8; 64] {
    let mut out = [0u8; 64];
    for (to, from) in out.iter_mut().zip(c.as_bytes().iter().chain(s.as_bytes())) {
        *to = *from;
    }
    out
}

fn split(b: &[u8; 64]) -> Option<(Scalar, Scalar)> {
    let (c, s) = b.split_at(32);
    let c: [u8; 32] = c.try_into().ok()?;
    let s: [u8; 32] = s.try_into().ok()?;
    Some((scalar(&c)?, scalar(&s)?))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use rand_chacha::rand_core::SeedableRng;
    use rand_chacha::ChaCha20Rng;

    #[test]
    fn knowledge_holds_for_its_context_only() {
        let mut rng = ChaCha20Rng::seed_from_u64(1);
        let a = Scalar::from(42u64);
        let p = Knowledge::prove(&[b"ctx"], &a, &mut rng);
        assert!(p.verify(&[b"ctx"], &base(&a)));
        assert!(!p.verify(&[b"other"], &base(&a)));
        assert!(!p.verify(&[b"ctx"], &base(&Scalar::from(43u64))));
        let back = Knowledge::from_bytes(&p.to_bytes()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn same_log_catches_a_wrong_answer() {
        let mut rng = ChaCha20Rng::seed_from_u64(2);
        let x = Scalar::from(1234u64);
        let b = base(&Scalar::from(99u64));
        let p = SameLog::prove(&[b"c"], &x, &b, &mut rng);
        assert!(p.verify(&[b"c"], &base(&x), &b, &(b * x)));
        // another exponent for Z
        assert!(!p.verify(&[b"c"], &base(&x), &b, &(b * Scalar::from(1235u64))));
        // another context
        assert!(!p.verify(&[b"d"], &base(&x), &b, &(b * x)));
        // another base
        assert!(!p.verify(&[b"c"], &base(&x), &(b + b), &(b * x)));
    }

    #[test]
    fn non_canonical_bytes_are_refused() {
        assert!(SameLog::from_bytes(&[0xff; 64]).is_none());
        assert!(Knowledge::from_bytes(&[0xff; 64]).is_none());
    }
}
