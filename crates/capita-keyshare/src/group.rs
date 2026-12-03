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

//! The group (ristretto255), its byte forms, hashing into it, polynomials
//! and Lagrange coefficients.
//!
//! Every hash of this crate starts with [`TAG`] and a word of its own, and
//! every part after that carries its length: no two different lists of
//! parts hash alike, and no hash of one use stands for another.

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_TABLE;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::{Identity, IsIdentity};
use sha2::{Digest, Sha512};

/// Start of every hash of this crate.
pub const TAG: &[u8] = b"capita/keyshare/v1/";

/// `x · G` for the standard generator.
#[must_use]
pub fn base(x: &Scalar) -> RistrettoPoint {
    RISTRETTO_BASEPOINT_TABLE * x
}

/// A point from its 32 bytes; `None` for bytes that name no point and for
/// the neutral element, which no honest party ever sends.
#[must_use]
pub fn point(bytes: &[u8; 32]) -> Option<RistrettoPoint> {
    CompressedRistretto(*bytes)
        .decompress()
        .filter(|p| !p.is_identity())
}

/// A scalar from its 32 bytes, only in its one canonical form.
#[must_use]
pub fn scalar(bytes: &[u8; 32]) -> Option<Scalar> {
    Option::from(Scalar::from_canonical_bytes(*bytes))
}

/// The 32 bytes of a point.
#[must_use]
pub fn bytes(p: &RistrettoPoint) -> [u8; 32] {
    p.compress().to_bytes()
}

fn hasher(word: &str, parts: &[&[u8]]) -> Sha512 {
    let mut h = Sha512::new();
    h.update(TAG);
    h.update(word.as_bytes());
    for part in parts {
        let len = u64::try_from(part.len()).unwrap_or(u64::MAX);
        h.update(len.to_be_bytes());
        h.update(part);
    }
    h
}

/// A scalar from the parts, uniform (512 bits reduced modulo the order).
#[must_use]
pub fn hash_scalar(word: &str, parts: &[&[u8]]) -> Scalar {
    let wide: [u8; 64] = hasher(word, parts).finalize().into();
    Scalar::from_bytes_mod_order_wide(&wide)
}

/// 32 bytes from the parts.
#[must_use]
pub fn hash32(word: &str, parts: &[&[u8]]) -> [u8; 32] {
    let wide: [u8; 64] = hasher(word, parts).finalize().into();
    let mut out = [0u8; 32];
    for (to, from) in out.iter_mut().zip(wide.iter()) {
        *to = *from;
    }
    out
}

/// The value at `x` of the polynomial with these coefficients (lowest
/// first).
#[must_use]
pub fn polynomial_at(coefficients: &[Scalar], x: u16) -> Scalar {
    let x = Scalar::from(u64::from(x));
    coefficients
        .iter()
        .rev()
        .fold(Scalar::ZERO, |acc, c| acc * x + c)
}

/// `f(x) · G` from the commitments `a_k · G` of the coefficients of `f`
/// (Feldman): what a share at `x` must be, times `G`.
#[must_use]
pub fn commitments_at(commitments: &[RistrettoPoint], x: u16) -> RistrettoPoint {
    let x = Scalar::from(u64::from(x));
    commitments
        .iter()
        .rev()
        .fold(RistrettoPoint::identity(), |acc, c| acc * x + c)
}

/// The Lagrange coefficient of `i` for the value at zero of the polynomial
/// through the points of `set`: `∏ j / (j − i)` over the other `j`.
/// `None` if `i` is not in the set, or the set holds zero or an index twice.
#[must_use]
pub fn lagrange_at_zero(set: &[u16], i: u16) -> Option<Scalar> {
    if !set.contains(&i) {
        return None;
    }
    let mut seen = alloc::collections::BTreeSet::new();
    let mut top = Scalar::ONE;
    let mut bottom = Scalar::ONE;
    for &j in set {
        if j == 0 || !seen.insert(j) {
            return None;
        }
        if j == i {
            continue;
        }
        let sj = Scalar::from(u64::from(j));
        let si = Scalar::from(u64::from(i));
        top *= sj;
        bottom *= sj - si;
    }
    Some(top * bottom.invert())
}

/// The Lagrange coefficient of `i` for the value at `x` of the polynomial
/// through the points of `set`: `∏ (x − j) / (i − j)` over the other `j`.
/// `None` as for [`lagrange_at_zero`].
#[must_use]
pub fn lagrange_at(set: &[u16], i: u16, x: u16) -> Option<Scalar> {
    if !set.contains(&i) {
        return None;
    }
    let mut seen = alloc::collections::BTreeSet::new();
    let sx = Scalar::from(u64::from(x));
    let si = Scalar::from(u64::from(i));
    let mut top = Scalar::ONE;
    let mut bottom = Scalar::ONE;
    for &j in set {
        if j == 0 || !seen.insert(j) {
            return None;
        }
        if j == i {
            continue;
        }
        let sj = Scalar::from(u64::from(j));
        top *= sx - sj;
        bottom *= si - sj;
    }
    Some(top * bottom.invert())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn lagrange_at_a_point_rebuilds_the_value_there() {
        let f = [Scalar::from(5u64), Scalar::from(1u64), Scalar::from(8u64)];
        let set = [1u16, 3, 4];
        for x in [0u16, 2, 7] {
            let sum: Scalar = set
                .iter()
                .map(|&i| lagrange_at(&set, i, x).unwrap() * polynomial_at(&f, i))
                .sum();
            assert_eq!(sum, polynomial_at(&f, x));
        }
        assert_eq!(lagrange_at(&set, 3, 0), lagrange_at_zero(&set, 3));
    }

    #[test]
    fn lagrange_rebuilds_the_value_at_zero() {
        let f = [Scalar::from(7u64), Scalar::from(11u64), Scalar::from(13u64)];
        let set = [2u16, 5, 9];
        let sum: Scalar = set
            .iter()
            .map(|&i| lagrange_at_zero(&set, i).unwrap() * polynomial_at(&f, i))
            .sum();
        assert_eq!(sum, f[0]);
    }

    #[test]
    fn lagrange_refuses_zero_doubles_and_strangers() {
        assert!(lagrange_at_zero(&[0, 1, 2], 1).is_none());
        assert!(lagrange_at_zero(&[1, 1, 2], 2).is_none());
        assert!(lagrange_at_zero(&[1, 2, 3], 4).is_none());
    }

    #[test]
    fn commitments_follow_the_polynomial() {
        let f = [Scalar::from(3u64), Scalar::from(4u64)];
        let c: alloc::vec::Vec<_> = f.iter().map(base).collect();
        for x in 1..6u16 {
            assert_eq!(commitments_at(&c, x), base(&polynomial_at(&f, x)));
        }
    }

    #[test]
    fn hashes_keep_parts_apart() {
        assert_ne!(hash32("w", &[b"ab", b"c"]), hash32("w", &[b"a", b"bc"]));
        assert_ne!(hash32("w", &[b"abc"]), hash32("v", &[b"abc"]));
    }

    #[test]
    fn the_neutral_element_is_no_point() {
        assert!(point(&[0u8; 32]).is_none());
        assert!(point(&[0xffu8; 32]).is_none());
        assert!(scalar(&[0xffu8; 32]).is_none());
    }
}
