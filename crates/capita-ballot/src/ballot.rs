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
//! Each of those proofs has one more way to hold: "the same as in this
//! voter's ballot before" (before the first one: nothing chosen). So a
//! ballot made under force can leave the voter's vote as it was, and nobody
//! can tell it from one that changed it ([`make::Vote::Unchanged`], ADR
//! 0054). A ballot never holds anything but 0 and 1 per option, and an
//! allowed number of them or none.
//!
//! `round` counts the voter's ballots in this poll (1 = first). The chain
//! takes a ballot only with the next round: nobody can bring back an older
//! ballot of the voter, or the same one twice. The last ballot counts.

use alloc::vec::Vec;

use blake2::{Blake2b512, Digest};
use curve25519_dalek::ristretto::RistrettoPoint;
use merlin::Transcript;

use crate::elgamal::Pair;
use crate::proofs::{candidates, verify_one_of, OneOfProof};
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
    /// Per option: it holds 0 or 1, or what the ballot before held.
    pub option_proofs: Vec<OneOfProof>,
    /// The sum of the choices lies between the poll's minimum and maximum,
    /// or is that of the ballot before.
    pub sum_proof: OneOfProof,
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

/// The voter's ballot before this one as pairs; none: nothing chosen.
fn before(ctx: &PollContext, previous: Option<&[Ciphertext]>) -> Result<Vec<Pair>, Error> {
    let options = usize::from(ctx.options);
    match previous {
        None => Ok(alloc::vec![Pair::zero(); options]),
        Some(p) if p.len() == options => p.iter().map(Ciphertext::pair).collect(),
        Some(_) => Err(Error::Shape),
    }
}

fn total(pairs: &[Pair]) -> Pair {
    pairs.iter().fold(Pair::zero(), |sum, p| sum.add(p))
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
    /// `previous`: the choices of this voter's last ballot in the poll **as
    /// it was cast** (not as re-encrypted since), if there was one. Whether
    /// the round is the next one is the chain's question.
    pub fn verify<M: MembershipProof>(
        &self,
        ctx: &PollContext,
        previous: Option<&[Ciphertext]>,
        key: &[u8],
    ) -> Result<(), Error> {
        check_shape(ctx)?;
        let options = usize::from(ctx.options);
        if self.round == 0 || self.choices.len() != options || self.option_proofs.len() != options {
            return Err(Error::Shape);
        }
        let election: RistrettoPoint = ctx.key.decode()?;
        let old = before(ctx, previous)?;
        let mut sum = Pair::zero();
        for (j, ((choice, proof), was)) in self
            .choices
            .iter()
            .zip(&self.option_proofs)
            .zip(&old)
            .enumerate()
        {
            let pair = choice.pair()?;
            let t = context(b"option", ctx, &self.nullifier, self.round, j as u64);
            verify_one_of(t, &election, &candidates(&pair, 0, 1, was), proof)?;
            sum = sum.add(&pair);
        }
        let t = context(
            b"sum",
            ctx,
            &self.nullifier,
            self.round,
            u64::from(ctx.options),
        );
        verify_one_of(
            t,
            &election,
            &candidates(&sum, u64::from(ctx.min), u64::from(ctx.max), &total(&old)),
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
    option_proofs: &[OneOfProof],
    sum_proof: &OneOfProof,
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
    use crate::proofs::prove_one_of;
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

    /// What a ballot does. Both kinds look the same to everybody.
    #[derive(Clone, Copy, Debug)]
    pub enum Vote<'a> {
        /// Chooses the options marked `true`.
        Choose(&'a [bool]),
        /// Leaves the voter's vote as it was; as a first ballot it chooses
        /// nothing.
        Unchanged,
    }

    /// A ballot of `voter`, after its ballot `previous` as cast, if any.
    pub fn ballot(
        ctx: &PollContext,
        voter: &Voter<'_>,
        vote: Vote<'_>,
        round: u8,
        previous: Option<&[Ciphertext]>,
        rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
    ) -> Result<Ballot, Error> {
        check_shape(ctx)?;
        if round == 0 || previous.is_some() != (round > 1) {
            return Err(Error::Shape);
        }
        let options = usize::from(ctx.options);
        let (min, max) = (u64::from(ctx.min), u64::from(ctx.max));
        if let Vote::Choose(chosen) = vote {
            let count = chosen.iter().filter(|c| **c).count() as u64;
            if chosen.len() != options || count < min || count > max {
                return Err(Error::Shape);
            }
        }
        let election = ctx.key.decode()?;
        let nullifier = nullifier_of(ctx, &voter.secret)?;
        let old = before(ctx, previous)?;
        let mut pairs = Vec::with_capacity(options);
        let mut option_proofs = Vec::with_capacity(options);
        let mut r_sum = Scalar::ZERO;
        let mut count = 0usize;
        for (j, was) in old.iter().enumerate() {
            let r = Scalar::random(rng);
            // The number, and which of `candidates` is the true one.
            let (pair, index) = match vote {
                Vote::Choose(chosen) => {
                    let on = usize::from(chosen.get(j).copied().unwrap_or(false));
                    count = count.saturating_add(on);
                    (Pair::encrypt(&election, on as u64, &r), on)
                }
                Vote::Unchanged => (was.add(&Pair::encrypt(&election, 0, &r)), 2),
            };
            let t = context(b"option", ctx, &nullifier, round, j as u64);
            option_proofs.push(prove_one_of(
                t,
                &election,
                &candidates(&pair, 0, 1, was),
                index,
                &r,
                rng,
            )?);
            pairs.push(pair);
            r_sum += r;
        }
        let sums = candidates(&total(&pairs), min, max, &total(&old));
        let index = match vote {
            Vote::Choose(_) => count.checked_sub(usize::from(ctx.min)),
            Vote::Unchanged => sums.len().checked_sub(1),
        }
        .ok_or(Error::Shape)?;
        let t = context(b"sum", ctx, &nullifier, round, u64::from(ctx.options));
        let sum_proof = prove_one_of(t, &election, &sums, index, &r_sum, rng)?;
        let choices: Vec<Ciphertext> = pairs.iter().map(Pair::wire).collect();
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
        let b = ballot(
            &ctx,
            &voter,
            Vote::Choose(&[false, true, false]),
            1,
            None,
            &mut rng,
        )
        .unwrap();
        assert_eq!(
            b.verify::<Groth16Poseidon>(&ctx, None, &keys.verifying),
            Ok(())
        );
        // same voter, same poll: same nullifier
        let b2 = ballot(
            &ctx,
            &voter,
            Vote::Choose(&[true, false, false]),
            2,
            Some(&b.choices),
            &mut rng,
        )
        .unwrap();
        assert_eq!(b.nullifier, b2.nullifier);
        assert_eq!(
            b2.verify::<Groth16Poseidon>(&ctx, Some(&b.choices), &keys.verifying),
            Ok(())
        );
        // two options where one is allowed: refused when made
        assert!(ballot(
            &ctx,
            &voter,
            Vote::Choose(&[true, true, false]),
            1,
            None,
            &mut rng
        )
        .is_err());

        // swapped choices: the choice proofs still hold, the binding fails
        let mut swapped = b.clone();
        swapped.choices.swap(0, 1);
        swapped.option_proofs.swap(0, 1);
        assert!(swapped
            .verify::<Groth16Poseidon>(&ctx, None, &keys.verifying)
            .is_err());
        // choices of another ballot under this membership proof
        let mut mixed = b.clone();
        mixed.choices = b2.choices.clone();
        mixed.option_proofs = b2.option_proofs.clone();
        mixed.sum_proof = b2.sum_proof.clone();
        assert!(mixed
            .verify::<Groth16Poseidon>(&ctx, None, &keys.verifying)
            .is_err());
        // another round number
        let mut later = b.clone();
        later.round = 2;
        assert!(later
            .verify::<Groth16Poseidon>(&ctx, None, &keys.verifying)
            .is_err());
        // another poll
        let other = PollContext {
            scope: scope(&[2; 32], 2),
            ..ctx
        };
        assert!(b
            .verify::<Groth16Poseidon>(&other, None, &keys.verifying)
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
            forged.verify::<Groth16Poseidon>(&ctx, None, &keys.verifying),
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
    /// What the choices of `b` hold, opened with the election secret.
    fn opened(b: &Ballot, x: &Scalar) -> Vec<u64> {
        b.choices
            .iter()
            .map(|c| {
                let p = c.pair().unwrap();
                let m = p.b - x * p.a;
                (0..4u64).find(|n| Scalar::from(*n) * G == m).unwrap()
            })
            .collect()
    }

    #[test]
    fn a_ballot_that_leaves_the_vote_unchanged_passes_like_any_other() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(12);
        let depth = 2;
        let keys = setup(depth, &mut rng).unwrap();
        let pk = proving_key(&keys.proving).unwrap();
        let p = poseidon();
        let secret = Fr::from(5u64);
        let (path, root) = path_and_root(&p, depth, &[commitment(&p, &secret)], 0).unwrap();
        let x = Scalar::from(4_321u64);
        let ctx = PollContext {
            scope: scope(&[3; 32], 1),
            key: Point::of(&(x * G)),
            root: Field32::of(&root),
            options: 4,
            min: 2,
            max: 3,
        };
        let voter = Voter {
            secret,
            path,
            depth,
            proving_key: &pk,
        };
        let vk = &keys.verifying;
        let passes = |b: &Ballot, old: Option<&Ballot>| {
            b.verify::<Groth16Poseidon>(&ctx, old.map(|o| o.choices.as_slice()), vk)
        };
        let mut make = |vote: Vote<'_>, round: u8, old: Option<&Ballot>| {
            ballot(
                &ctx,
                &voter,
                vote,
                round,
                old.map(|o| o.choices.as_slice()),
                &mut rng,
            )
        };
        // first ballot under force: nothing chosen, though the poll asks for two
        let forced = make(Vote::Unchanged, 1, None).unwrap();
        assert_eq!(passes(&forced, None), Ok(()));
        assert_eq!(opened(&forced, &x), [0, 0, 0, 0]);
        // then the voter's own
        let own = [true, false, true, false];
        let free = make(Vote::Choose(&own), 2, Some(&forced)).unwrap();
        assert_eq!(passes(&free, Some(&forced)), Ok(()));
        assert_eq!(opened(&free, &x), [1, 0, 1, 0]);
        // forced again: the vote stays, the bytes are new
        let again = make(Vote::Unchanged, 3, Some(&free)).unwrap();
        assert_eq!(passes(&again, Some(&free)), Ok(()));
        assert_eq!(opened(&again, &x), [1, 0, 1, 0]);
        assert!(again.choices.iter().zip(&free.choices).all(|(a, b)| a != b));
        // both kinds have one shape
        assert_eq!(codec_len(&again), codec_len(&free));
        // it holds only after the ballot it was made after
        assert!(passes(&again, Some(&forced)).is_err());
        assert!(passes(&again, None).is_err());
        // a round without the ballot before it, and the other way round
        assert!(make(Vote::Unchanged, 2, None).is_err());
        assert!(make(Vote::Unchanged, 1, Some(&free)).is_err());
        // the poll's numbers still bind a choice
        for wrong in [[true, false, false, false], [true; 4]] {
            assert!(make(Vote::Choose(&wrong), 2, Some(&forced)).is_err());
        }
    }

    /// The parts a watcher can count.
    fn codec_len(b: &Ballot) -> Vec<usize> {
        let mut out: Vec<usize> = b.option_proofs.iter().map(|p| p.parts.len()).collect();
        out.extend([b.choices.len(), b.sum_proof.parts.len(), b.membership.len()]);
        out
    }
}
