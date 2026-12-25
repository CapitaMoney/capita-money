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

//! Petitions (ADR 0131): opening one and signing one, with the same proof
//! of membership as a ballot and nothing encrypted. "I am one of the census,
//! and this tag is the only one I can have here" – without saying who.
//!
//! What a tag counts for is its scope: a **roll** (one petition opened per
//! person and roll) or a **petition** (one signature per person). Tags of
//! different scopes cannot be linked to each other, nor to a ballot's. The
//! proof is bound to what it is for: nobody can put it under other words.

use ark_bn254::Fr;
use ark_ff::PrimeField;
use blake2::{Blake2b512, Digest};

use crate::wire::Field32;

pub(crate) fn hashed(kind: &[u8], chain: &[u8; 32], number: u32) -> Blake2b512 {
    let mut h = Blake2b512::new();
    h.update(kind);
    h.update(chain);
    h.update(number.to_le_bytes());
    h
}

/// The scope of opening petitions on roll `roll` of the chain whose first
/// block is `chain`.
#[must_use]
pub fn opening_scope(chain: &[u8; 32], roll: u32) -> Field32 {
    let h = hashed(b"capita-petition/opening", chain, roll);
    Field32::of(&Fr::from_le_bytes_mod_order(&h.finalize()))
}

/// The scope of signing petition `petition`.
#[must_use]
pub fn signing_scope(chain: &[u8; 32], petition: u32) -> Field32 {
    let h = hashed(b"capita-petition/signing", chain, petition);
    Field32::of(&Fr::from_le_bytes_mod_order(&h.finalize()))
}

/// 31 bytes: always an element of the field.
pub(crate) fn short(h: Blake2b512) -> Field32 {
    let mut out = [0u8; 32];
    for (to, from) in out.iter_mut().zip(h.finalize().iter().take(31)) {
        *to = *from;
    }
    Field32(out)
}

/// What the proof of an opening is bound to: the scope and every word.
#[must_use]
pub fn opening_digest(scope: &Field32, topic: &[u8], title: &[u8], text: &[u8]) -> Field32 {
    let mut h = Blake2b512::new();
    h.update(b"capita-petition/opening-digest");
    h.update(scope.0);
    for part in [topic, title, text] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    short(h)
}

/// What the proof of a signature is bound to.
#[must_use]
pub fn signing_digest(scope: &Field32) -> Field32 {
    let mut h = Blake2b512::new();
    h.update(b"capita-petition/signing-digest");
    h.update(scope.0);
    short(h)
}

/// Making the proofs: on the phone.
#[cfg(feature = "prove")]
pub mod make {
    use super::*;
    use crate::ballot::make::Voter;
    use crate::census::{nullifier, poseidon};
    use crate::snark::prove::{prove, Membership};
    use crate::Error;
    use alloc::vec::Vec;

    /// The tag of `voter` in `scope`, and the proof that somebody of the
    /// census `root` has it and says what `digest` stands for.
    pub fn proof(
        voter: &Voter<'_>,
        root: &Field32,
        scope: &Field32,
        digest: &Field32,
        rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
    ) -> Result<(Field32, Vec<u8>), Error> {
        let p = poseidon();
        let tag = nullifier(&p, &voter.secret, &scope.decode()?);
        let statement = Membership {
            depth: voter.depth,
            poseidon: p,
            public: [root.decode()?, tag, scope.decode()?, digest.decode()?],
            secret: voter.secret,
            path: voter.path.clone(),
        };
        Ok((Field32::of(&tag), prove(voter.proving_key, statement, rng)?))
    }
}

#[cfg(all(test, feature = "prove"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::ballot::make::Voter;
    use crate::census::{commitment, path_and_root, poseidon, scope};
    use crate::snark::prove::{proving_key, setup};
    use crate::{Groth16Poseidon, MembershipProof, MembershipPublic};
    use alloc::vec::Vec;
    use rand_chacha::rand_core::SeedableRng;

    #[test]
    fn a_signature_holds_for_its_petition_and_words_alone() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(130);
        let keys = setup(3, &mut rng).unwrap();
        let pk = proving_key(&keys.proving).unwrap();
        let p = poseidon();
        let secrets: Vec<Fr> = (10..13u64).map(Fr::from).collect();
        let leaves: Vec<Fr> = secrets.iter().map(|s| commitment(&p, s)).collect();
        let (path, root) = path_and_root(&p, 3, &leaves, 1).unwrap();
        let root = Field32::of(&root);
        let voter = Voter {
            secret: secrets[1],
            path,
            depth: 3,
            proving_key: &pk,
        };
        let chain = [2; 32];
        let here = opening_scope(&chain, 4);
        let digest = opening_digest(&here, b"kudos", b"Title", b"Text");
        let (tag, proof) = make::proof(&voter, &root, &here, &digest, &mut rng).unwrap();
        let holds = |scope: Field32, digest: Field32, nullifier: Field32| {
            Groth16Poseidon::verify(
                &keys.verifying,
                &proof,
                &MembershipPublic {
                    root,
                    nullifier,
                    scope,
                    digest,
                },
            )
            .is_ok()
        };
        assert!(holds(here, digest, tag));
        // other words, the same letters cut elsewhere, another tag
        assert!(!holds(
            here,
            opening_digest(&here, b"kudos", b"Title", b"Text!"),
            tag
        ));
        assert_ne!(digest, opening_digest(&here, b"kudosT", b"itle", b"Text"));
        assert!(!holds(here, digest, signing_digest(&here)));
        // no two scopes are the same, a poll's neither
        let scopes = [
            here,
            opening_scope(&chain, 5),
            opening_scope(&[3; 32], 4),
            signing_scope(&chain, 4),
            scope(&chain, 4),
        ];
        for (i, a) in scopes.iter().enumerate() {
            assert!(scopes.iter().skip(i + 1).all(|b| a != b));
        }
        for other in &scopes[1..] {
            assert!(!holds(*other, digest, tag));
        }
        // another proof of the same person has the same tag
        let (again, _) = make::proof(&voter, &root, &here, &digest, &mut rng).unwrap();
        assert_eq!(again, tag);
    }
}
