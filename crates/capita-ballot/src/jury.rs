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

//! The secret answer of somebody drawn to decide a quarrel (ADR 0196).
//!
//! It is a [`crate::Ballot`] without the census: one ciphertext per possible
//! answer under the election key of a council of trustees, a proof per
//! ciphertext that it holds 0 or 1, and a proof that exactly one holds 1.
//! Who answers is public – they were drawn by name, and somebody else is
//! drawn for who stays silent –, so there is no membership proof: the
//! account signs, and its name is part of every proof. Nobody can hand in
//! another one's ciphertext as their own, or a part of it, to have it
//! opened: a proof holds only for whoever knows its randomness.
//!
//! Only the sum is ever decrypted, and only once everybody has answered
//! (the ledger's rule). With the counts everybody learns what a few people
//! together can always work out: when all said the same, all said it.

use alloc::vec::Vec;

use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use merlin::Transcript;

use crate::elgamal::Pair;
use crate::proofs::{verify_one_of, OneOfProof};
use crate::transcript::{start, wire_point};
use crate::trustee::{decrypted, Partial};
use crate::wire::{Ciphertext, Point};
use crate::Error;

/// Most answers a case has.
pub const MOST_ANSWERS: u8 = 8;

/// What an answer is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JuryContext<'a> {
    /// The case ([`scope`]).
    pub scope: [u8; 32],
    /// The election key of the council that will open the sum.
    pub key: Point,
    /// How many answers there are.
    pub answers: u8,
    /// Who answers: the bytes of their account.
    pub juror: &'a [u8],
}

/// An answer as it travels, signed by the account of whoever gives it.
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
pub struct SecretAnswer {
    /// One ciphertext per possible answer: 1 at the one given.
    pub choices: Vec<Ciphertext>,
    /// Each of them holds 0 or 1.
    pub option_proofs: Vec<OneOfProof>,
    /// Together they hold 1.
    pub sum_proof: OneOfProof,
}

/// The case on this chain: its subject as the ledger writes it, and when it
/// was opened (the same quarrel can come up again). Apart from the scope of
/// every poll: the hash begins with another word.
#[must_use]
pub fn scope(chain: &[u8; 32], subject: &[u8], opened: u32) -> [u8; 32] {
    let mut h = Blake2b::<U32>::new();
    h.update(b"capita-ballot/jury");
    h.update(chain);
    h.update(opened.to_le_bytes());
    h.update(subject);
    h.finalize().into()
}

fn context(ctx: &JuryContext<'_>, option: u64) -> Transcript {
    let mut t = start(b"jury");
    t.append_message(b"scope", &ctx.scope);
    wire_point(&mut t, b"election key", &ctx.key);
    t.append_message(b"juror", ctx.juror);
    t.append_u64(b"answers", u64::from(ctx.answers));
    t.append_u64(b"option", option);
    t
}

/// The pairs of which one encrypts 0 if `c` holds one of `numbers`.
fn holds(c: &Pair, numbers: core::ops::RangeInclusive<u64>) -> Vec<Pair> {
    numbers
        .map(|m| Pair {
            a: c.a,
            b: c.b - Scalar::from(m) * G,
        })
        .collect()
}

fn checked_key(ctx: &JuryContext<'_>) -> Result<RistrettoPoint, Error> {
    if ctx.answers < 2 || ctx.answers > MOST_ANSWERS {
        return Err(Error::Shape);
    }
    let key = ctx.key.decode()?;
    // With it everything would lie open.
    if key == RistrettoPoint::identity() {
        return Err(Error::Encoding);
    }
    Ok(key)
}

impl SecretAnswer {
    /// Checks the answer: one ciphertext and one proof per possible answer,
    /// each 0 or 1, together 1.
    ///
    /// # Errors
    /// [`Error::Shape`], [`Error::Encoding`], [`Error::ChoiceProof`].
    pub fn verify(&self, ctx: &JuryContext<'_>) -> Result<(), Error> {
        let key = checked_key(ctx)?;
        let answers = usize::from(ctx.answers);
        if self.choices.len() != answers || self.option_proofs.len() != answers {
            return Err(Error::Shape);
        }
        let mut sum = Pair::zero();
        for (j, (choice, proof)) in self.choices.iter().zip(&self.option_proofs).enumerate() {
            let pair = choice.pair()?;
            verify_one_of(context(ctx, j as u64), &key, &holds(&pair, 0..=1), proof)?;
            sum = sum.add(&pair);
        }
        verify_one_of(
            context(ctx, u64::from(ctx.answers)),
            &key,
            &holds(&sum, 1..=1),
            &self.sum_proof,
        )
    }
}

/// The sum before anybody has answered.
#[must_use]
pub fn empty(answers: u8) -> Vec<Ciphertext> {
    alloc::vec![Pair::zero().wire(); usize::from(answers)]
}

/// The sum with one more answer, already checked.
///
/// # Errors
/// Not as many ciphertexts, or some that are none.
pub fn add(sum: &[Ciphertext], answer: &SecretAnswer) -> Result<Vec<Ciphertext>, Error> {
    if sum.len() != answer.choices.len() {
        return Err(Error::Shape);
    }
    sum.iter()
        .zip(&answer.choices)
        .map(|(s, c)| Ok(s.pair()?.add(&c.pair()?).wire()))
        .collect()
}

/// How often each answer was given, out of the sum of `seats` answers and
/// what enough trustees opened of it. Each part was checked before
/// ([`crate::trustee::verify_partials`]).
///
/// # Errors
/// Too few trustees; counts that are not those of `seats` answers.
pub fn counts(
    sum: &[Ciphertext],
    by: &[(u16, &[Partial])],
    threshold: u16,
    seats: u8,
) -> Result<Vec<u8>, Error> {
    let mut left = seats;
    let counts = decrypted(sum, by, threshold)?
        .into_iter()
        .map(|target| {
            let mut at = RistrettoPoint::identity();
            for n in 0..=seats {
                if at == target {
                    left = left.checked_sub(n).ok_or(Error::Count)?;
                    return Ok(n);
                }
                at += G;
            }
            Err(Error::Count)
        })
        .collect::<Result<Vec<u8>, Error>>()?;
    if left == 0 {
        Ok(counts)
    } else {
        Err(Error::Count)
    }
}

/// Making an answer: on the phone.
#[cfg(feature = "prove")]
pub mod make {
    use super::*;
    use crate::proofs::prove_one_of;

    /// The answer `said`, sealed.
    ///
    /// # Errors
    /// [`Error::Shape`]: there is no such answer.
    pub fn answer(
        ctx: &JuryContext<'_>,
        said: u8,
        rng: &mut impl rand_core::CryptoRngCore,
    ) -> Result<SecretAnswer, Error> {
        let key = checked_key(ctx)?;
        if said >= ctx.answers {
            return Err(Error::Shape);
        }
        let (mut choices, mut option_proofs) = (Vec::new(), Vec::new());
        let (mut sum, mut r_sum) = (Pair::zero(), Scalar::ZERO);
        for j in 0..ctx.answers {
            let on = j == said;
            let r = Scalar::random(rng);
            let pair = Pair::encrypt(&key, u64::from(on), &r);
            option_proofs.push(prove_one_of(
                context(ctx, u64::from(j)),
                &key,
                &holds(&pair, 0..=1),
                usize::from(on),
                &r,
                rng,
            )?);
            sum = sum.add(&pair);
            r_sum += r;
            choices.push(pair.wire());
        }
        let sum_proof = prove_one_of(
            context(ctx, u64::from(ctx.answers)),
            &key,
            &holds(&sum, 1..=1),
            0,
            &r_sum,
            rng,
        )?;
        Ok(SecretAnswer {
            choices,
            option_proofs,
            sum_proof,
        })
    }
}

#[cfg(all(test, feature = "trustee"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::trustee::side::partials;
    use crate::trustee::verify_partials;
    use rand_chacha::rand_core::SeedableRng;
    use rand_chacha::ChaCha20Rng;

    const CASE: [u8; 32] = [3; 32];

    /// A key of which three of five hold enough.
    fn council(rng: &mut ChaCha20Rng) -> (Point, Vec<(u16, Scalar, Point)>) {
        let a: Vec<Scalar> = (0..3).map(|_| Scalar::random(rng)).collect();
        let shares = (1..=5u16)
            .map(|j| {
                let x = Scalar::from(u64::from(j));
                let share = a[0] + a[1] * x + a[2] * x * x;
                (j, share, Point::of(&(share * G)))
            })
            .collect();
        (Point::of(&(a[0] * G)), shares)
    }

    fn ctx<'a>(key: Point, juror: &'a [u8]) -> JuryContext<'a> {
        JuryContext {
            scope: CASE,
            key,
            answers: 3,
            juror,
        }
    }

    #[test]
    fn five_answers_are_summed_and_any_three_trustees_open_the_sum_alone() {
        let mut rng = ChaCha20Rng::seed_from_u64(1);
        let (key, shares) = council(&mut rng);
        let mut sum = empty(3);
        for (n, said) in [2, 0, 1, 1, 2].into_iter().enumerate() {
            let juror = [n as u8; 32];
            let answer = make::answer(&ctx(key, &juror), said, &mut rng).unwrap();
            assert_eq!(answer.verify(&ctx(key, &juror)), Ok(()));
            sum = add(&sum, &answer).unwrap();
        }
        let parts: Vec<(u16, Vec<Partial>)> = shares
            .iter()
            .map(|(j, share, public)| {
                let p = partials(&CASE, *j, share, &sum, &mut rng).unwrap();
                assert_eq!(verify_partials(&CASE, *j, public, &sum, &p), Ok(()));
                // not for another case, not for another trustee
                assert!(verify_partials(&[4; 32], *j, public, &sum, &p).is_err());
                assert!(verify_partials(&CASE, *j + 1, public, &sum, &p).is_err());
                (*j, p)
            })
            .collect();
        for three in [[0, 1, 2], [0, 2, 4], [2, 3, 4]] {
            let by: Vec<(u16, &[Partial])> = three
                .iter()
                .map(|i| (parts[*i].0, parts[*i].1.as_slice()))
                .collect();
            assert_eq!(counts(&sum, &by, 3, 5), Ok(alloc::vec![1, 2, 2]));
            assert_eq!(counts(&sum, &by[..2], 3, 5), Err(Error::Trustees));
            // two of them pretending to be enough find nothing
            assert_eq!(counts(&sum, &by[..2], 2, 5), Err(Error::Count));
            // and a sum that is not that of all seats is none
            assert_eq!(counts(&sum, &by, 3, 6), Err(Error::Count));
            assert_eq!(counts(&sum, &by, 3, 4), Err(Error::Count));
        }
    }

    #[test]
    fn an_answer_holds_for_its_juror_and_its_case_only() {
        let mut rng = ChaCha20Rng::seed_from_u64(2);
        let (key, _) = council(&mut rng);
        let (other_key, _) = council(&mut rng);
        let good = ctx(key, &[1; 32]);
        let answer = make::answer(&good, 1, &mut rng).unwrap();
        for other in [
            ctx(key, &[2; 32]),
            ctx(other_key, &[1; 32]),
            JuryContext {
                scope: [9; 32],
                ..good
            },
            JuryContext { answers: 2, ..good },
            JuryContext { answers: 4, ..good },
        ] {
            assert!(answer.verify(&other).is_err(), "{other:?}");
        }
        assert!(make::answer(&good, 3, &mut rng).is_err());
        // With no key at all nothing is sealed.
        let open = ctx(Point::of(&RistrettoPoint::identity()), &[1; 32]);
        assert_eq!(
            make::answer(&open, 1, &mut rng).err(),
            Some(Error::Encoding)
        );
        // Two answers in one, none, or the ciphertext of somebody else.
        let more = make::answer(&good, 2, &mut rng).unwrap();
        let mut two = answer.clone();
        two.choices[2] = more.choices[2];
        two.option_proofs[2] = more.option_proofs[2].clone();
        assert_eq!(two.verify(&good), Err(Error::ChoiceProof));
        let mut none = answer.clone();
        none.choices[1] = more.choices[1];
        none.option_proofs[1] = more.option_proofs[1].clone();
        assert_eq!(none.verify(&good), Err(Error::ChoiceProof));
        let mut short = answer.clone();
        short.choices.pop();
        assert_eq!(short.verify(&good), Err(Error::Shape));
        let mut swapped = answer;
        swapped.choices.swap(0, 1);
        assert_eq!(swapped.verify(&good), Err(Error::ChoiceProof));
    }

    #[test]
    fn a_number_other_than_0_and_1_has_no_proof() {
        let mut rng = ChaCha20Rng::seed_from_u64(3);
        let (key, _) = council(&mut rng);
        let good = ctx(key, &[1; 32]);
        let k = key.decode().unwrap();
        // Somebody who wants to count three times.
        let r = Scalar::random(&mut rng);
        let three = Pair::encrypt(&k, 3, &r);
        for index in 0..2 {
            assert!(crate::proofs::prove_one_of(
                context(&good, 0),
                &k,
                &holds(&three, 0..=1),
                index,
                &r,
                &mut rng
            )
            .is_err());
        }
    }

    #[test]
    fn every_case_has_its_own_scope() {
        let a = scope(&[1; 32], b"case", 7);
        assert_ne!(a, scope(&[2; 32], b"case", 7));
        assert_ne!(a, scope(&[1; 32], b"cast", 7));
        assert_ne!(a, scope(&[1; 32], b"case", 8));
    }
}
