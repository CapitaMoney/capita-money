// SPDX-License-Identifier: AGPL-3.0-only
//! Files that are known and forbidden, by their SHA-256.
//!
//! The list is exchangeable: whoever runs a host or the copyright check
//! brings one, or none. A hash finds only the very same bytes; a picture
//! saved anew is another one. Lists that find pictures by their looks are
//! given to checked organisations only and are not built here
//! (`docs/adr/0161-safety-of-files.md`).

use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The SHA-256 of a file.
pub type Hash = [u8; 32];

/// The SHA-256 of `bytes`.
#[must_use]
pub fn hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

/// Something that knows forbidden files.
pub trait Forbidden {
    /// `true` if the file with this hash is forbidden.
    fn holds(&self, hash: &Hash) -> bool;
}

/// No list at all (`safety.forbidden_list = "none"`).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoList;

impl Forbidden for NoList {
    fn holds(&self, _: &Hash) -> bool {
        false
    }
}

/// A list of hashes (`safety.forbidden_list = "sha256"`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HashList(BTreeSet<Hash>);

impl HashList {
    /// Reads a list: one hash of 64 hexadecimal signs a line; whatever
    /// follows it, and lines that begin with `#`, are notes.
    ///
    /// # Errors
    /// The number of the first line that is none. A list that is half read
    /// would look like a list.
    pub fn read(text: &str) -> Result<Self, usize> {
        let mut out = BTreeSet::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let word = line.split_whitespace().next().unwrap_or_default();
            out.insert(of_hex(word).ok_or(n.saturating_add(1))?);
        }
        Ok(Self(out))
    }

    /// How many files it knows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// `true` if it knows none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Forbidden for HashList {
    fn holds(&self, hash: &Hash) -> bool {
        self.0.contains(hash)
    }
}

fn of_hex(word: &str) -> Option<Hash> {
    if word.len() != 64 || !word.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (n, byte) in out.iter_mut().enumerate() {
        let at = n.checked_mul(2)?;
        let two = word.get(at..at.checked_add(2)?)?;
        if two.starts_with('+') {
            return None;
        }
        *byte = u8::from_str_radix(two, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn lists() {
        // the hash of nothing, from the standard
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let list = HashList::read(&format!("# test\n\n{} note\n", empty.to_uppercase())).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list.holds(&hash(b"")) && !list.holds(&hash(b"a")));
        assert!(!NoList.holds(&hash(b"")));
        assert_eq!(HashList::read("# a\nabc"), Err(2));
        assert!(HashList::read(&"é".repeat(32)).is_err());
        assert!(HashList::read(&"+1".repeat(32)).is_err());
        assert!(HashList::read("").unwrap().is_empty());
    }
}
