// Capita Money – capita-signers
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Several signatures on one text (rule 43, ADR 0102): k of n people have
//! signed, each with an Ed25519 key of their own. Used for the lists of new
//! versions (`tools/host`) and for the packages of texts (`capita-chat-net`,
//! and the same in `app/core/content.js`).
//!
//! Plain signatures side by side, not one joint signature: everybody can see
//! who signed, one signs days after the other, with any Ed25519 program, and
//! no ceremony is needed when somebody new comes in.

pub mod release;

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Most signatures looked at: more than anybody will ever need.
pub const MOST: usize = 64;

/// One signature and the key it is from, in lower-case hexadecimal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    /// Ed25519 public key.
    pub key: String,
    /// Its signature over the tag and the text.
    pub sig: String,
}

/// What a signature covers: the tag says what kind of text it is, so that
/// nobody's signature on one thing passes as one on another.
fn covered(tag: &str, text: &str) -> Vec<u8> {
    [tag.as_bytes(), text.as_bytes()].concat()
}

/// The signatures that count: from a key of `trusted`, valid, one per key,
/// in the order given.
#[must_use]
pub fn counting(tag: &str, text: &str, signatures: &[Signed], trusted: &[[u8; 32]]) -> Vec<Signed> {
    let bytes = covered(tag, text);
    let mut seen: Vec<[u8; 32]> = Vec::new();
    signatures
        .iter()
        .take(MOST)
        .filter(|s| {
            let (Some(key), Some(sig)) = (unhex::<32>(&s.key), unhex::<64>(&s.sig)) else {
                return false;
            };
            if !trusted.contains(&key) || seen.contains(&key) {
                return false;
            }
            let valid = VerifyingKey::from_bytes(&key)
                .and_then(|k| k.verify_strict(&bytes, &Signature::from_bytes(&sig)))
                .is_ok();
            if valid {
                seen.push(key);
            }
            valid
        })
        .cloned()
        .collect()
}

/// Whether `needed` different trusted keys have signed. Nobody trusted, or
/// none needed, is never enough.
#[must_use]
pub fn enough(
    tag: &str,
    text: &str,
    signatures: &[Signed],
    trusted: &[[u8; 32]],
    needed: u32,
) -> bool {
    needed > 0
        && counting(tag, text, signatures, trusted).len()
            >= usize::try_from(needed).unwrap_or(usize::MAX)
}

/// Signs a text.
#[must_use]
pub fn sign(seed: &[u8; 32], tag: &str, text: &str) -> Signed {
    let (key, sig) = sign_bytes(seed, &covered(tag, text));
    Signed {
        key: hex(&key),
        sig: hex(&sig),
    }
}

/// Signs bytes as they are: public key and signature. For transactions of
/// the chain; texts go through [`sign`].
#[must_use]
pub fn sign_bytes(seed: &[u8; 32], bytes: &[u8]) -> ([u8; 32], [u8; 64]) {
    let key = SigningKey::from_bytes(seed);
    (key.verifying_key().to_bytes(), key.sign(bytes).to_bytes())
}

/// The public key of a seed.
#[must_use]
pub fn public(seed: &[u8; 32]) -> String {
    hex(SigningKey::from_bytes(seed).verifying_key().as_bytes())
}

/// Lower-case hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `N` bytes from exactly that many lower-case hexadecimal digits.
#[must_use]
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => c.checked_sub(b'0'),
        b'a'..=b'f' => c.checked_sub(b'a').and_then(|d| d.checked_add(10)),
        _ => None,
    };
    if text.len() != N.checked_mul(2)? {
        return None;
    }
    let mut out = [0u8; N];
    for (o, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let [high, low] = pair else { return None };
        *o = digit(*high)?.checked_mul(16)?.checked_add(digit(*low)?)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "test\n";

    fn key(n: u8) -> [u8; 32] {
        unhex(&public(&[n; 32])).unwrap_or_default()
    }

    #[test]
    fn different_people_must_sign() {
        let trusted = [key(1), key(2), key(3)];
        let (a, b, c) = (
            sign(&[1; 32], TAG, "x"),
            sign(&[2; 32], TAG, "x"),
            sign(&[9; 32], TAG, "x"),
        );
        let ok = |s: &[Signed], needed| enough(TAG, "x", s, &trusted, needed);
        assert!(ok(&[a.clone(), b.clone()], 2));
        // the same person twice, a stranger, another text, another tag
        assert!(!ok(&[a.clone(), a.clone()], 2));
        assert!(!ok(&[a.clone(), c], 2));
        assert!(!ok(&[a.clone(), sign(&[2; 32], TAG, "y")], 2));
        assert!(!ok(&[a.clone(), sign(&[2; 32], "other\n", "x")], 2));
        // a bad signature first does not use up the key's place
        let wrong = Signed {
            key: b.key.clone(),
            sig: a.sig.clone(),
        };
        assert!(ok(&[wrong, a.clone(), b], 2));
        // written in another way is not a second one
        let upper = Signed {
            key: a.key.to_uppercase(),
            sig: a.sig.clone(),
        };
        assert!(!ok(&[a.clone(), upper], 2));
        assert!(!ok(std::slice::from_ref(&a), 0));
        assert!(!enough(TAG, "x", &[a], &[], 1));
    }
}
