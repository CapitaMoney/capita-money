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

//! The forms that travel: 32-byte points, scalars and field elements, and
//! ciphertexts. SCALE for the chain, hex strings in JSON for the app and the
//! trustee tool. Bytes are checked when they are used, not when they are
//! read: a stored value is never trusted to be well formed.

use ark_bn254::Fr;
use ark_ff::{BigInt, PrimeField};
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;

use crate::Error;

macro_rules! bytes32 {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
        pub struct $name(pub [u8; 32]);

        #[cfg(feature = "serde")]
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&hex::encode(&self.0))
            }
        }

        #[cfg(feature = "serde")]
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = <alloc::string::String as serde::Deserialize>::deserialize(d)?;
                let bytes = hex::decode(&text).map_err(serde::de::Error::custom)?;
                let array: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| serde::de::Error::custom("expected 32 bytes"))?;
                Ok(Self(array))
            }
        }
    };
}

bytes32!(
    /// A point of Ristretto255, compressed.
    Point
);
bytes32!(
    /// A scalar of Ristretto255, canonical little-endian.
    Scalar32
);
bytes32!(
    /// An element of the scalar field of BN254 (the field of the census
    /// tree and the membership proof), canonical little-endian.
    Field32
);

impl Point {
    /// The point, if the bytes are one.
    pub fn decode(&self) -> Result<RistrettoPoint, Error> {
        CompressedRistretto(self.0)
            .decompress()
            .ok_or(Error::Encoding)
    }

    /// The compressed form of a point.
    #[must_use]
    pub fn of(point: &RistrettoPoint) -> Self {
        Self(point.compress().to_bytes())
    }
}

impl Scalar32 {
    /// The scalar, if the bytes are its canonical form.
    pub fn decode(&self) -> Result<Scalar, Error> {
        Option::from(Scalar::from_canonical_bytes(self.0)).ok_or(Error::Encoding)
    }

    /// The canonical form of a scalar.
    #[must_use]
    pub fn of(scalar: &Scalar) -> Self {
        Self(scalar.to_bytes())
    }
}

impl Field32 {
    /// The field element, if the bytes are its canonical form.
    pub fn decode(&self) -> Result<Fr, Error> {
        let mut limbs = [0u64; 4];
        for (limb, chunk) in limbs.iter_mut().zip(self.0.chunks_exact(8)) {
            let mut eight = [0u8; 8];
            eight.copy_from_slice(chunk);
            *limb = u64::from_le_bytes(eight);
        }
        Fr::from_bigint(BigInt::new(limbs)).ok_or(Error::Encoding)
    }

    /// The canonical form of a field element.
    #[must_use]
    pub fn of(element: &Fr) -> Self {
        let mut out = [0u8; 32];
        for (chunk, limb) in out.chunks_exact_mut(8).zip(element.into_bigint().0) {
            chunk.copy_from_slice(&limb.to_le_bytes());
        }
        Self(out)
    }
}

/// An exponential ElGamal ciphertext `(r·G, m·G + r·K)` under the election
/// key `K`.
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
pub struct Ciphertext {
    /// `r·G`.
    pub a: Point,
    /// `m·G + r·K`.
    pub b: Point,
}

/// Lower-case hex, for the JSON forms.
#[cfg(feature = "serde")]
pub(crate) mod hex {
    use alloc::string::String;
    use alloc::vec::Vec;

    const DIGITS: &[u8; 16] = b"0123456789abcdef";

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().saturating_mul(2));
        for byte in bytes {
            for nibble in [byte >> 4, byte & 0x0f] {
                if let Some(&digit) = DIGITS.get(usize::from(nibble)) {
                    out.push(char::from(digit));
                }
            }
        }
        out
    }

    pub fn decode(text: &str) -> Result<Vec<u8>, &'static str> {
        let text = text.strip_prefix("0x").unwrap_or(text);
        let value = |c: u8| match c {
            b'0'..=b'9' => Ok(c.wrapping_sub(b'0')),
            b'a'..=b'f' => Ok(c.wrapping_sub(b'a').wrapping_add(10)),
            b'A'..=b'F' => Ok(c.wrapping_sub(b'A').wrapping_add(10)),
            _ => Err("not hex"),
        };
        let bytes = text.as_bytes();
        if !bytes.len().is_multiple_of(2) {
            return Err("odd number of hex digits");
        }
        bytes
            .chunks_exact(2)
            .map(|pair| match pair {
                [high, low] => Ok((value(*high)? << 4) | value(*low)?),
                _ => Err("not hex"),
            })
            .collect()
    }

    /// `#[serde(with = "crate::wire::hex::bytes")]` for `Vec<u8>`.
    pub mod bytes {
        use alloc::string::String;
        use alloc::vec::Vec;

        pub fn serialize<S: serde::Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
            s.serialize_str(&super::encode(v))
        }

        pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
            let text = <String as serde::Deserialize>::deserialize(d)?;
            super::decode(&text).map_err(serde::de::Error::custom)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_ff::UniformRand;
    use rand_chacha::rand_core::SeedableRng;

    #[test]
    fn field_round_trip_and_refusal() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(1);
        for _ in 0..20 {
            let x = Fr::rand(&mut rng);
            assert_eq!(Field32::of(&x).decode(), Ok(x));
        }
        assert_eq!(Field32([0xff; 32]).decode(), Err(Error::Encoding));
    }

    #[test]
    fn point_and_scalar_refusal() {
        assert_eq!(Point([0xff; 32]).decode(), Err(Error::Encoding));
        assert_eq!(Scalar32([0xff; 32]).decode(), Err(Error::Encoding));
    }
}
