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

//! A ballot: one ciphertext per option (1 = chosen), a proof per option
//! that it is 0 or 1, a proof that the number chosen is allowed, and the
//! membership proof bound to all of it.
//!
//! `round` counts the voter's ballots in this poll (1 = first). The chain
//! takes a ballot only with the next round: nobody can bring back an older
//! ballot of the voter, or the same one twice. The last ballot counts.

use alloc::vec::Vec;

use blake2::{Blake2b512, Digest};
use curve25519_dalek::ristretto::RistrettoPoint;
use merlin::Transcript;

use crate::elgamal::Pair;
use crate::proofs::{verify_range, RangeProof};
use crate::snark::{MembershipProof, MembershipPublic};
use crate::transcript::{start, wire_point};
use crate::wire::{Ciphertext, Field32, Point};
use crate::Error;

/// What a ballot is made for: fixed on the chain when the poll opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PollContext {
    /// The poll on this chain (`census::scope`).
    pub scope: Field32,
    /// The election key of the trustees.
    pub key: Point,
    /// Root of the census at the opening.
    pub root: Field32,
    /// Number of options.
    pub options: u8,
    /// Fewest options a ballot chooses.
    pub min: u8,
    /// Most options a ballot chooses.
    pub max: u8,
}

/// A ballot as it travels: without signer, without account.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        scale_info::TypeInfo
    )
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ballot {
    /// The voter's tag in this poll.
    pub nullifier: Field32,
    /// Which ballot of this voter in this poll: 1, 2, …
    pub round: u8,
    /// One ciphertext per option.
    pub choices: Vec<Ciphertext>,
    /// Per option: it encrypts 0 or 1.
    pub option_proofs: Vec<RangeProof>,
    /// The sum of the choices lies between the poll's minimum and maximum.
    pub sum_proof: RangeProof,
    /// The membership proof ([`MembershipProof`]).
    #[cfg_attr(feature = "serde", serde(with = "crate::wire::hex::bytes"))]
    pub membership: Vec<u8>,
}

fn context(
    kind: &'static [u8],
    ctx: &PollContext,
    nullifier: &Field32,
    round: u8,
    option: u64,
) -> Transcript {
    let mut t = start(kind);
    t.append_message(b"scope", &ctx.scope.0);
    wire_point(&mut t, b"election key", &ctx.key);
    t.append_message(b"nullifier", &nullifier.0);
    t.append_u64(b"round", u64::from(round));
    t.append_u64(b"option", option);
    t
}

fn check_shape(ctx: &PollContext) -> Result<(), Error> {
    if ctx.options == 0 || ctx.min > ctx.max || ctx.max > ctx.options {
        return Err(Error::Shape);
    }
    Ok(())
}

impl Ballot {
    /// The digest the membership proof is bound to: everything of the
    /// ballot but that proof. 31 bytes: always an element of the field.
    #[must_use]
    pub fn digest(&self, ctx: &PollContext) -> Field32 {
        digest_of(
            ctx,
            &self.nullifier,
            self.round,
            &self.choices,
            &self.option_proofs,
            &self.sum_proof,
        )
    }

    /// Checks the ballot for the poll: shape, every choice proof, the sum
    /// proof, the membership proof under `key` (the verifying key).
    /// Whether the round is the next one is the chain's question.
    pub fn verify<M: MembershipProof>(&self, ctx: &PollContext, key: &[u8]) -> Result<(), Error> {
        check_shape(ctx)?;
        let options = usize::from(ctx.options);
        if self.round == 0 || self.choices.len() != options || self.option_proofs.len() != options {
            return Err(Error::Shape);
        }
        let election: RistrettoPoint = ctx.key.decode()?;
        let mut sum = Pair::zero();
        for (j, (choice, proof)) in self.choices.iter().zip(&self.option_proofs).enumerate() {
            let pair = choice.pair()?;
            let t = context(b"option", ctx, &self.nullifier, self.round, j as u64);
            verify_range(t, &election, &pair.a, &pair.b, 0, 1, proof)?;
            sum = sum.add(&pair);
        }
        let t = context(
            b"sum",
            ctx,
            &self.nullifier,
            self.round,
            u64::from(ctx.options),
        );
        verify_range(
            t,
            &election,
            &sum.a,
            &sum.b,
            u64::from(ctx.min),
            u64::from(ctx.max),
            &self.sum_proof,
        )?;
        M::verify(
            key,
            &self.membership,
            &MembershipPublic {
                root: ctx.root,
                nullifier: self.nullifier,
                scope: ctx.scope,
                digest: self.digest(ctx),
            },
        )
    }
}

fn digest_of(
    ctx: &PollContext,
    nullifier: &Field32,
    round: u8,
    choices: &[Ciphertext],
    option_proofs: &[RangeProof],
    sum_proof: &RangeProof,
) -> Field32 {
    let mut h = Blake2b512::new();
    h.update(b"capita-ballot/digest");
    h.update(ctx.scope.0);
    h.update(ctx.key.0);
    h.update(ctx.root.0);
    h.update([ctx.options, ctx.min, ctx.max, round]);
    h.update(nullifier.0);
    for c in choices {
        h.update(c.a.0);
        h.update(c.b.0);
    }
    for proof in option_proofs.iter().chain(core::iter::once(sum_proof)) {
        h.update((proof.parts.len() as u64).to_le_bytes());
        for part in &proof.parts {
            h.update(part.c.0);
            h.update(part.z.0);
        }
    }
    let wide = h.finalize();
    let mut out = [0u8; 32];
    for (to, from) in out.iter_mut().zip(wide.iter().take(31)) {
        *to = *from;
    }
    Field32(out)
}

/// Making a ballot: on the phone.
#[cfg(feature = "prove")]
pub mod make {
    use super::*;
    use crate::census::{nullifier, poseidon, Path};
    use crate::proofs::prove_range;
    use crate::snark::prove::{prove, Membership};
    use ark_bn254::{Bn254, Fr};
    use ark_groth16::ProvingKey;
    use curve25519_dalek::scalar::Scalar;

    /// Everything the phone holds for one ballot.
    pub struct Voter<'a> {
        /// The voting secret.
        pub secret: Fr,
        /// The path of its leaf in the poll's census.
        pub path: Path,
        /// Depth of the census.
        pub depth: u8,
        /// The proving key.
        pub proving_key: &'a ProvingKey<Bn254>,
    }

    /// The voter's nullifier in the poll.
    pub fn nullifier_of(ctx: &PollContext, secret: &Fr) -> Result<Field32, Error> {
        Ok(Field32::of(&nullifier(
            &poseidon(),
            secret,
            &ctx.scope.decode()?,
        )))
    }

    /// A ballot that chooses the options marked `true`.
    pub fn ballot(
        ctx: &PollContext,
        voter: &Voter<'_>,
        chosen: &[bool],
        round: u8,
        rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
    ) -> Result<Ballot, Error> {
        check_shape(ctx)?;
        if chosen.len() != usize::from(ctx.options) || round == 0 {
            return Err(Error::Shape);
        }
        let count = chosen.iter().filter(|c| **c).count() as u64;
        if count < u64::from(ctx.min) || count > u64::from(ctx.max) {
            return Err(Error::Shape);
        }
        let election = ctx.key.decode()?;
        let nullifier = nullifier_of(ctx, &voter.secret)?;
        let mut choices = Vec::with_capacity(chosen.len());
        let mut option_proofs = Vec::with_capacity(chosen.len());
        let mut r_sum = Scalar::ZERO;
        for (j, on) in chosen.iter().enumerate() {
            let r = Scalar::random(rng);
            let m = u64::from(*on);
            choices.push(Pair::encrypt(&election, m, &r).wire());
            let t = context(b"option", ctx, &nullifier, round, j as u64);
            option_proofs.push(prove_range(t, &election, &r, m, 0, 1, rng)?);
            r_sum += r;
        }
        let t = context(b"sum", ctx, &nullifier, round, u64::from(ctx.options));
        let sum_proof = prove_range(
            t,
            &election,
            &r_sum,
            count,
            u64::from(ctx.min),
            u64::from(ctx.max),
            rng,
        )?;
        let digest = digest_of(ctx, &nullifier, round, &choices, &option_proofs, &sum_proof);
        let statement = Membership {
            depth: voter.depth,
            poseidon: poseidon(),
            public: [
                ctx.root.decode()?,
                nullifier.decode()?,
                ctx.scope.decode()?,
                digest.decode()?,
            ],
            secret: voter.secret,
            path: voter.path.clone(),
        };
        let membership = prove(voter.proving_key, statement, rng)?;
        Ok(Ballot {
            nullifier,
            round,
            choices,
            option_proofs,
            sum_proof,
            membership,
        })
    }
}

#[cfg(all(test, feature = "prove"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::make::*;
    use super::*;
    use crate::census::{commitment, path_and_root, poseidon, scope};
    use crate::snark::prove::{proving_key, setup};
    use crate::snark::Groth16Poseidon;
    use ark_bn254::Fr;
    use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
    use curve25519_dalek::scalar::Scalar;
    use rand_chacha::rand_core::SeedableRng;

    #[test]
    fn ballot_verifies_and_resists_tampering() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(11);
        let depth = 3;
        let keys = setup(depth, &mut rng).unwrap();
        let pk = proving_key(&keys.proving).unwrap();
        let p = poseidon();
        let secrets: Vec<Fr> = (10..14u64).map(Fr::from).collect();
        let leaves: Vec<Fr> = secrets.iter().map(|s| commitment(&p, s)).collect();
        let (path, root) = path_and_root(&p, depth, &leaves, 1).unwrap();
        let x = Scalar::from(987_654u64);
        let ctx = PollContext {
            scope: scope(&[2; 32], 1),
            key: Point::of(&(x * G)),
            root: Field32::of(&root),
            options: 3,
            min: 1,
            max: 1,
        };
        let voter = Voter {
            secret: secrets[1],
            path,
            depth,
            proving_key: &pk,
        };
        let b = ballot(&ctx, &voter, &[false, true, false], 1, &mut rng).unwrap();
        assert_eq!(b.verify::<Groth16Poseidon>(&ctx, &keys.verifying), Ok(()));
        // same voter, same poll: same nullifier
        let b2 = ballot(&ctx, &voter, &[true, false, false], 2, &mut rng).unwrap();
        assert_eq!(b.nullifier, b2.nullifier);
        assert_eq!(b2.verify::<Groth16Poseidon>(&ctx, &keys.verifying), Ok(()));
        // two options where one is allowed: refused when made
        assert!(ballot(&ctx, &voter, &[true, true, false], 1, &mut rng).is_err());

        // swapped choices: the choice proofs still hold, the binding fails
        let mut swapped = b.clone();
        swapped.choices.swap(0, 1);
        swapped.option_proofs.swap(0, 1);
        assert!(swapped
            .verify::<Groth16Poseidon>(&ctx, &keys.verifying)
            .is_err());
        // choices of another ballot under this membership proof
        let mut mixed = b.clone();
        mixed.choices = b2.choices.clone();
        mixed.option_proofs = b2.option_proofs.clone();
        mixed.sum_proof = b2.sum_proof.clone();
        assert!(mixed
            .verify::<Groth16Poseidon>(&ctx, &keys.verifying)
            .is_err());
        // another round number
        let mut later = b.clone();
        later.round = 2;
        assert!(later
            .verify::<Groth16Poseidon>(&ctx, &keys.verifying)
            .is_err());
        // another poll
        let other = PollContext {
            scope: scope(&[2; 32], 2),
            ..ctx
        };
        assert!(b
            .verify::<Groth16Poseidon>(&other, &keys.verifying)
            .is_err());
        // a forged choice: 2 in one option
        let mut forged = b.clone();
        let pair = forged.choices[1].pair().unwrap();
        forged.choices[1] = Pair {
            a: pair.a,
            b: pair.b + G,
        }
        .wire();
        assert_eq!(
            forged.verify::<Groth16Poseidon>(&ctx, &keys.verifying),
            Err(Error::ChoiceProof)
        );

        // the sum of the choices decrypts to the choice
        let sum = b
            .choices
            .iter()
            .fold(Pair::zero(), |acc, c| acc.add(&c.pair().unwrap()));
        assert_eq!(sum.b - x * sum.a, G);
        let second = b.choices[1].pair().unwrap();
        assert_eq!(second.b - x * second.a, G);
    }
}
