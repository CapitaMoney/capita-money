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

//! Who a share holder is: a signing key (Ed25519) for everything it posts,
//! and a key that shares are sealed to (ristretto255). Both come from one
//! secret seed of 32 bytes, kept in a file of the holder's own.

use curve25519_dalek::scalar::Scalar;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::group::{base, bytes, hash32, hash_scalar};
use crate::wire;

/// A share holder as everybody knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holder {
    /// Its number, 1 … 65 535: where its share of the secret polynomial
    /// is taken. Never 0 (that is the secret itself).
    pub index: u16,
    /// Its Ed25519 public key.
    #[serde(with = "wire::hex32")]
    pub sign: [u8; 32],
    /// The point shares are sealed to.
    #[serde(with = "wire::hex32")]
    pub seal: [u8; 32],
    /// Where it answers (its address), for clients and the ceremony.
    #[serde(default)]
    pub url: String,
    /// Its own signature over index, both keys and address
    /// ([`Holder::card_message`]): only the owner of `sign` can list a
    /// sealing key for it, so whoever writes a session cannot slip in a
    /// sealing key of its own (ADR 0038).
    #[serde(with = "wire::hex64")]
    pub card: [u8; 64],
}

impl Holder {
    /// What the holder's card signs.
    #[must_use]
    pub fn card_message(&self) -> [u8; 32] {
        hash32(
            "holder-card",
            &[
                &self.index.to_be_bytes(),
                &self.sign,
                &self.seal,
                self.url.as_bytes(),
            ],
        )
    }

    /// Whether the card is signed by the holder's own key.
    #[must_use]
    pub fn card_ok(&self) -> bool {
        self.signed(&self.card_message(), &self.card)
    }

    /// Whether this entry is `me`'s: its signing key and its sealing key.
    #[must_use]
    pub fn is_me(&self, me: &HolderSecret) -> bool {
        self.sign == me.verifying_key() && self.seal == me.seal_public()
    }

    /// Whether `signature` is this holder's over `message`.
    #[must_use]
    pub fn signed(&self, message: &[u8], signature: &[u8; 64]) -> bool {
        VerifyingKey::from_bytes(&self.sign)
            .map(|key| {
                key.verify(message, &Signature::from_bytes(signature))
                    .is_ok()
            })
            .unwrap_or(false)
    }
}

/// A share holder's own secrets: never leave its machine.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct HolderSecret {
    sign: [u8; 32],
    seal: Scalar,
}

impl HolderSecret {
    /// From the holder's seed of 32 random bytes.
    #[must_use]
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            sign: hash32("holder-sign", &[seed]),
            seal: hash_scalar("holder-seal", &[seed]),
        }
    }

    /// This holder's public part, at `index`, answering at `url`.
    #[must_use]
    pub fn public(&self, index: u16, url: &str) -> Holder {
        let mut holder = Holder {
            index,
            sign: SigningKey::from_bytes(&self.sign)
                .verifying_key()
                .to_bytes(),
            seal: self.seal_public(),
            url: url.to_owned(),
            card: [0u8; 64],
        };
        holder.card = self.sign(&holder.card_message());
        holder
    }

    /// The point shares are sealed to.
    #[must_use]
    pub fn seal_public(&self) -> [u8; 32] {
        bytes(&base(&self.seal))
    }

    /// Signs `message`.
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        SigningKey::from_bytes(&self.sign).sign(message).to_bytes()
    }

    /// The Ed25519 public key.
    #[must_use]
    pub fn verifying_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.sign)
            .verifying_key()
            .to_bytes()
    }

    pub(crate) const fn seal_secret(&self) -> &Scalar {
        &self.seal
    }
}

impl core::fmt::Debug for HolderSecret {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("HolderSecret(…)")
    }
}
