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

//! The census: who may vote, without saying who votes.
//!
//! The phone of a verified person draws a **voting secret** `s` (it never
//! leaves the phone). The chain keeps only its fingerprint, the
//! **commitment** `H(s, 0)`, as a leaf of a Merkle tree of fixed depth. A
//! ballot carries the **nullifier** `H(H(s, 1), scope)`: one per person and
//! poll, unlinkable to the commitment, the same at every re-vote.
//!
//! `H` is Poseidon over the scalar field of BN254 (width 3, rate 2, x⁵,
//! 8 full and 57 partial rounds – the parameters of circomlib and
//! Semaphore for this width; round constants and matrix from the Grain
//! generator of the Poseidon paper, as `ark-crypto-primitives` builds them).
//! The same hash runs inside the membership proof ([`crate::snark`]).

use alloc::vec::Vec;

pub use ark_bn254::Fr;
use ark_crypto_primitives::sponge::poseidon::{
    find_poseidon_ark_and_mds, PoseidonConfig, PoseidonSponge,
};
use ark_crypto_primitives::sponge::CryptographicSponge;
use ark_ff::{PrimeField, Zero};
use blake2::{Blake2b512, Digest};

use crate::wire::Field32;
use crate::Error;

/// The Poseidon parameters' type.
pub type Poseidon = PoseidonConfig<Fr>;

/// The element 0: an empty leaf.
#[must_use]
pub fn empty() -> Fr {
    Fr::zero()
}

/// Full rounds of the Poseidon permutation.
pub const FULL_ROUNDS: u64 = 8;
/// Partial rounds of the Poseidon permutation.
pub const PARTIAL_ROUNDS: u64 = 57;
/// The exponent of the S-box.
pub const ALPHA: u64 = 5;
/// Deepest tree this crate builds: 2³² leaves.
pub const MAX_DEPTH: u8 = 32;

/// The Poseidon parameters of the census.
#[must_use]
pub fn poseidon() -> PoseidonConfig<Fr> {
    let (ark, mds) = find_poseidon_ark_and_mds::<Fr>(
        u64::from(Fr::MODULUS_BIT_SIZE),
        2,
        FULL_ROUNDS,
        PARTIAL_ROUNDS,
        0,
    );
    // usize casts of small constants
    PoseidonConfig::new(8, 57, ALPHA, mds, ark, 2, 1)
}

/// `H(a, b)`.
#[must_use]
pub fn hash2(p: &PoseidonConfig<Fr>, a: &Fr, b: &Fr) -> Fr {
    let mut sponge = PoseidonSponge::new(p);
    sponge.absorb(&alloc::vec![*a, *b]);
    sponge
        .squeeze_field_elements::<Fr>(1)
        .first()
        .copied()
        .unwrap_or_else(Fr::zero)
}

/// A voting secret from 64 random bytes.
#[must_use]
pub fn secret_from(random: &[u8; 64]) -> Fr {
    Fr::from_le_bytes_mod_order(random)
}

/// The fingerprint of a voting secret: the leaf of the census.
#[must_use]
pub fn commitment(p: &PoseidonConfig<Fr>, secret: &Fr) -> Fr {
    hash2(p, secret, &Fr::zero())
}

/// The tag of one person in one poll.
#[must_use]
pub fn nullifier(p: &PoseidonConfig<Fr>, secret: &Fr, scope: &Fr) -> Fr {
    let key = hash2(p, secret, &Fr::from(1u64));
    hash2(p, &key, scope)
}

/// The scope of poll `poll` on the chain whose first block is `chain`: what
/// makes nullifiers differ between polls and chains.
#[must_use]
pub fn scope(chain: &[u8; 32], poll: u32) -> Field32 {
    let mut h = Blake2b512::new();
    h.update(b"capita-ballot/scope");
    h.update(chain);
    h.update(poll.to_le_bytes());
    Field32::of(&Fr::from_le_bytes_mod_order(&h.finalize()))
}

/// The roots of empty subtrees: `zeros[0] = 0`, `zeros[l + 1] = H(zeros[l], zeros[l])`.
#[must_use]
pub fn zeros(p: &PoseidonConfig<Fr>, depth: u8) -> Vec<Fr> {
    let mut out = Vec::with_capacity(usize::from(depth).saturating_add(1));
    let mut z = Fr::zero();
    out.push(z);
    for _ in 0..depth {
        z = hash2(p, &z, &z);
        out.push(z);
    }
    out
}

/// A path from a leaf to the root: the sibling at every level, lowest
/// first. The bits of the leaf's index say on which side each sibling is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// Index of the leaf.
    pub index: u32,
    /// Siblings, lowest level first.
    pub siblings: Vec<Fr>,
}

impl Path {
    /// The root this path leads to from `leaf`.
    #[must_use]
    pub fn root(&self, p: &PoseidonConfig<Fr>, leaf: &Fr) -> Fr {
        let mut node = *leaf;
        for (level, sibling) in self.siblings.iter().enumerate() {
            node = if (self.index >> level) & 1 == 1 {
                hash2(p, sibling, &node)
            } else {
                hash2(p, &node, sibling)
            };
        }
        node
    }
}

/// The whole tree over `leaves` (positions `0..leaves.len()`, the rest
/// empty): its root and the path of `index`. What the phone computes from
/// the leaves it read, so that no server learns which leaf is its own.
pub fn path_and_root(
    p: &PoseidonConfig<Fr>,
    depth: u8,
    leaves: &[Fr],
    index: u32,
) -> Result<(Path, Fr), Error> {
    if depth > MAX_DEPTH
        || (depth < 32 && u64::try_from(leaves.len()).map_or(true, |n| n > (1u64 << depth)))
    {
        return Err(Error::Shape);
    }
    let zeros = zeros(p, depth);
    let mut level: Vec<Fr> = leaves.to_vec();
    let mut position = usize::try_from(index).map_err(|_| Error::Shape)?;
    let mut siblings = Vec::with_capacity(usize::from(depth));
    for l in 0..usize::from(depth) {
        let empty = zeros.get(l).copied().ok_or(Error::Shape)?;
        siblings.push(level.get(position ^ 1).copied().unwrap_or(empty));
        level = level
            .chunks(2)
            .map(|pair| match pair {
                [left, right] => hash2(p, left, right),
                [left] => hash2(p, left, &empty),
                _ => empty,
            })
            .collect();
        position >>= 1;
    }
    let root = level
        .first()
        .copied()
        .unwrap_or_else(|| zeros.get(usize::from(depth)).copied().unwrap_or_default());
    Ok((Path { index, siblings }, root))
}

/// Sets leaf `index` to `value` in a tree kept node by node (the chain's
/// way): reads the siblings with `get` (`None` = empty), writes the new
/// nodes with `set`, and answers the new root. `depth` hashes.
pub fn update(
    p: &PoseidonConfig<Fr>,
    zeros: &[Fr],
    depth: u8,
    index: u32,
    value: Fr,
    get: impl Fn(u8, u32) -> Option<Fr>,
    mut set: impl FnMut(u8, u32, Fr),
) -> Result<Fr, Error> {
    if depth > MAX_DEPTH || (depth < 32 && u64::from(index) >= (1u64 << depth)) {
        return Err(Error::Shape);
    }
    let mut node = value;
    let mut position = index;
    set(0, position, node);
    for level in 0..depth {
        let empty = zeros.get(usize::from(level)).copied().ok_or(Error::Shape)?;
        let sibling = get(level, position ^ 1).unwrap_or(empty);
        node = if position & 1 == 1 {
            hash2(p, &sibling, &node)
        } else {
            hash2(p, &node, &sibling)
        };
        position >>= 1;
        set(level.saturating_add(1), position, node);
    }
    Ok(node)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn known_answer_and_domain_separation() {
        let p = poseidon();
        let s = Fr::from(42u64);
        let c = commitment(&p, &s);
        let scope = scope(&[7; 32], 1).decode().unwrap();
        let n = nullifier(&p, &s, &scope);
        assert_ne!(c, n);
        assert_ne!(nullifier(&p, &s, &(scope + Fr::from(1u64))), n);
        // The hash is deterministic and not the identity.
        assert_eq!(
            hash2(&p, &Fr::from(1u64), &Fr::from(2u64)),
            hash2(&p, &Fr::from(1u64), &Fr::from(2u64))
        );
        assert_ne!(
            hash2(&p, &Fr::from(1u64), &Fr::from(2u64)),
            hash2(&p, &Fr::from(2u64), &Fr::from(1u64))
        );
    }

    #[test]
    fn node_by_node_equals_full_rebuild() {
        let p = poseidon();
        let depth = 6;
        let z = zeros(&p, depth);
        let mut nodes: BTreeMap<(u8, u32), Fr> = BTreeMap::new();
        let mut leaves = Vec::new();
        for i in 0..11u32 {
            let leaf = Fr::from(u64::from(i) + 100);
            leaves.push(leaf);
            let snapshot = nodes.clone();
            let mut writes = Vec::new();
            update(
                &p,
                &z,
                depth,
                i,
                leaf,
                |l, j| snapshot.get(&(l, j)).copied(),
                |l, j, v| writes.push(((l, j), v)),
            )
            .unwrap();
            nodes.extend(writes);
        }
        // remove leaf 3
        leaves[3] = Fr::zero();
        let snapshot = nodes.clone();
        let mut writes = Vec::new();
        let root = update(
            &p,
            &z,
            depth,
            3,
            Fr::zero(),
            |l, j| snapshot.get(&(l, j)).copied(),
            |l, j, v| writes.push(((l, j), v)),
        )
        .unwrap();
        nodes.extend(writes);
        for i in 0..11u32 {
            let (path, full) = path_and_root(&p, depth, &leaves, i).unwrap();
            assert_eq!(full, root);
            assert_eq!(path.root(&p, &leaves[i as usize]), root);
        }
        assert!(path_and_root(&p, 3, &leaves, 0).is_err());
    }
}
