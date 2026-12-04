// Capita Money – capita-mrtd
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The hashes of one data group under every algorithm a security object
//! may name: SHA-1, SHA-224, SHA-256, SHA-384, SHA-512 (ICAO 9303-10).
//!
//! The checked phone keeps the photo (DG2) and sends these instead
//! (ADR 0038); passive authentication compares the one the security object
//! names ([`crate::pa::GroupData::Digests`]).

use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};

/// Length of [`GroupDigests::to_bytes`].
pub const LEN: usize = 20 + 28 + 32 + 48 + 64;

/// One data group's hashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupDigests {
    /// SHA-1.
    pub sha1: [u8; 20],
    /// SHA-224.
    pub sha224: [u8; 28],
    /// SHA-256.
    pub sha256: [u8; 32],
    /// SHA-384.
    pub sha384: [u8; 48],
    /// SHA-512.
    pub sha512: [u8; 64],
}

impl GroupDigests {
    /// The hashes of `data`.
    #[must_use]
    pub fn of(data: &[u8]) -> Self {
        Self {
            sha1: Sha1::digest(data).into(),
            sha224: Sha224::digest(data).into(),
            sha256: Sha256::digest(data).into(),
            sha384: Sha384::digest(data).into(),
            sha512: Sha512::digest(data).into(),
        }
    }

    /// The hash under `algorithm` as passive authentication names it
    /// (`"SHA-1"`, `"SHA-224"`, `"SHA-256"`, `"SHA-384"`, `"SHA-512"`).
    #[must_use]
    pub fn under(&self, algorithm: &str) -> Option<&[u8]> {
        match algorithm {
            "SHA-1" => Some(&self.sha1),
            "SHA-224" => Some(&self.sha224),
            "SHA-256" => Some(&self.sha256),
            "SHA-384" => Some(&self.sha384),
            "SHA-512" => Some(&self.sha512),
            _ => None,
        }
    }

    /// SHA-1 ‖ SHA-224 ‖ SHA-256 ‖ SHA-384 ‖ SHA-512.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; LEN] {
        let mut out = [0u8; LEN];
        let mut at = 0usize;
        for part in [
            &self.sha1[..],
            &self.sha224[..],
            &self.sha256[..],
            &self.sha384[..],
            &self.sha512[..],
        ] {
            let end = at.saturating_add(part.len());
            if let Some(slot) = out.get_mut(at..end) {
                slot.copy_from_slice(part);
            }
            at = end;
        }
        out
    }

    /// From [`GroupDigests::to_bytes`]; `None` unless exactly [`LEN`] bytes.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LEN {
            return None;
        }
        let (sha1, rest) = bytes.split_first_chunk::<20>()?;
        let (sha224, rest) = rest.split_first_chunk::<28>()?;
        let (sha256, rest) = rest.split_first_chunk::<32>()?;
        let (sha384, rest) = rest.split_first_chunk::<48>()?;
        let sha512 = <[u8; 64]>::try_from(rest).ok()?;
        Some(Self {
            sha1: *sha1,
            sha224: *sha224,
            sha256: *sha256,
            sha384: *sha384,
            sha512,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hashes_of_abc_are_the_published_ones() {
        let d = GroupDigests::of(b"abc");
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(&d.sha1), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            hex(&d.sha224),
            "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"
        );
        assert_eq!(
            hex(&d.sha256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(hex(&d.sha384).starts_with("cb00753f45a35e8bb5a03d699ac65007"));
        assert!(hex(&d.sha512).starts_with("ddaf35a193617abacc417349ae204131"));
        assert_eq!(d.under("SHA-256"), Some(&d.sha256[..]));
        assert_eq!(d.under("MD5"), None);
    }

    #[test]
    fn bytes_round_trip_and_wrong_lengths_are_refused() {
        let d = GroupDigests::of(b"a data group");
        assert_eq!(GroupDigests::from_bytes(&d.to_bytes()), Some(d));
        assert_eq!(GroupDigests::from_bytes(&d.to_bytes()[1..]), None);
        let mut long = d.to_bytes().to_vec();
        long.push(0);
        assert_eq!(GroupDigests::from_bytes(&long), None);
    }
}
