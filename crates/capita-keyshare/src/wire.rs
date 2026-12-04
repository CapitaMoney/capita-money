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

//! Bytes as hexadecimal text in the JSON forms: what people and other
//! programs read. What is signed is never the JSON, always fixed bytes.

use alloc::string::String;
use alloc::vec::Vec;

/// Lower-case hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write;
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Bytes from hexadecimal (an optional `0x` in front).
#[must_use]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            core::str::from_utf8(pair)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect()
}

/// Exactly `N` bytes from hexadecimal.
#[must_use]
pub fn unhex_n<const N: usize>(text: &str) -> Option<[u8; N]> {
    unhex(text)?.try_into().ok()
}

macro_rules! fixed {
    ($name:ident, $n:expr) => {
        /// Serde form of a fixed number of bytes as hexadecimal.
        pub mod $name {
            use serde::{Deserialize, Deserializer, Serializer};

            /// Writes the bytes.
            pub fn serialize<S: Serializer>(v: &[u8; $n], s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&super::hex(v))
            }

            /// Reads the bytes.
            pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; $n], D::Error> {
                let text = alloc::string::String::deserialize(d)?;
                super::unhex_n::<$n>(&text).ok_or_else(|| {
                    serde::de::Error::custom(concat!(
                        "expected ",
                        stringify!($n),
                        " bytes in hexadecimal"
                    ))
                })
            }
        }
    };
}

fixed!(hex16, 16);
fixed!(hex32, 32);
fixed!(hex64, 64);

/// Serde form of a list of 32-byte values as hexadecimal.
pub mod hex32_list {
    use alloc::string::String;
    use alloc::vec::Vec;
    use serde::{Deserialize, Deserializer, Serializer};

    /// Writes the list.
    pub fn serialize<S: Serializer>(v: &[[u8; 32]], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|b| super::hex(b)))
    }

    /// Reads the list.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[u8; 32]>, D::Error> {
        Vec::<String>::deserialize(d)?
            .iter()
            .map(|t| {
                super::unhex_n::<32>(t)
                    .ok_or_else(|| serde::de::Error::custom("expected 32 bytes in hexadecimal"))
            })
            .collect()
    }
}

/// Serde form of an optional 64-byte value as hexadecimal.
pub mod hex64_opt {
    use alloc::string::String;
    use serde::{Deserialize, Deserializer, Serializer};

    /// Writes the value or `null`.
    pub fn serialize<S: Serializer>(v: &Option<[u8; 64]>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(b) => s.serialize_some(&super::hex(b)),
            None => s.serialize_none(),
        }
    }

    /// Reads the value or `null`.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 64]>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|t| {
                super::unhex_n::<64>(&t)
                    .ok_or_else(|| serde::de::Error::custom("expected 64 bytes in hexadecimal"))
            })
            .transpose()
    }
}
