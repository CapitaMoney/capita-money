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

//! The trustees: a key nobody holds alone.
//!
//! **Key generation** (Pedersen 1991, with Feldman's verifiable shares):
//! trustee `i` of `n` draws a polynomial `f_i` of degree `t − 1`, publishes
//! commitments `C_ik = a_ik·G` with a proof that it knows `a_i0` (no
//! trustee can cancel the others' keys), and seals `f_i(j)` for every
//! trustee `j` in a box only `j` opens. Each `j` checks every share it got
//! against the commitments. The election key is `K = Σ C_i0`; trustee `j`
//! holds `x_j = Σ_i f_i(j)` and everybody can compute its public share
//! `X_j = x_j·G` from the commitments. The secret `Σ a_i0` exists nowhere.
//!
//! **Complaints** (the complaint step of Pedersen's protocol, as in Gennaro,
//! Jarecki, Krawczyk, Rabin 1999): a trustee whose share from dealer `i` does
//! not open or does not match `i`'s commitments complains on the chain. The
//! dealer answers in public with the share `f_i(j)`; anyone checks it with
//! [`verify_answer`]. A wrong answer, or none in time, proves the dealer
//! dishonest: it is left out, and so is its polynomial. A right answer
//! settles the complaint and the complainer takes the share from the chain.
//! The answer reveals only `f_i(j)`, which the complainer was owed anyway: a
//! dishonest complainer learns nothing new, and an honest dealer never
//! receives more than `t − 1` complaints from the at most `t − 1` dishonest
//! trustees the scheme allows.
//!
//! **Count**: each trustee publishes `D_j = x_j·A` for the summed
//! ciphertext `(A, B)` of each option, with a proof that it used its share.
//! Any `t` of them give `x·A = Σ λ_j·D_j` (Lagrange at 0), and the count `m`
//! with `m·G = B − x·A`. The chain checks a claimed `m`; it does not
//! search.

use alloc::vec::Vec;

use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use merlin::Transcript;

use crate::proofs::{verify_dleq, verify_schnorr, DleqProof, SchnorrProof};
use crate::transcript::{start, wire_point};
use crate::wire::{Ciphertext, Point, Scalar32};
use crate::Error;

type Blake2b256 = Blake2b<U32>;

/// Length of a sealed share: 32 bytes and the 16-byte tag.
pub const SEALED_LEN: usize = 48;

/// A share sealed for one trustee: ephemeral key and ChaCha20-Poly1305.
/// A trustee left out before the deals gets [`ShareBox::EMPTY`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub struct ShareBox {
    /// `e·G`.
    pub ephemeral: Point,
    /// The share, sealed.
    pub sealed: [u8; SEALED_LEN],
}

impl ShareBox {
    /// The place of a trustee who sent no box key: nothing sealed.
    pub const EMPTY: Self = Self {
        ephemeral: Point([0; 32]),
        sealed: [0; SEALED_LEN],
    };
}

/// One trustee's part of the key generation, as published.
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
pub struct Deal {
    /// `C_ik = a_ik·G`, `k = 0 … t − 1`.
    pub commitments: Vec<Point>,
    /// Knowledge of `a_i0`.
    pub proof: SchnorrProof,
    /// `f_i(j)` sealed for trustee `j = 1 … n`, in that order.
    pub boxes: Vec<ShareBox>,
}

/// A trustee's decryption of one option of the sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Partial {
    /// `x_j·A`.
    pub share: Point,
    /// It used the share behind `X_j`.
    pub proof: DleqProof,
}

/// The context of a council: chain and number. Part of every proof and box
/// of its key generation.
#[must_use]
pub fn council_context(chain: &[u8; 32], council: u32) -> [u8; 32] {
    let mut h = Blake2b256::new();
    h.update(b"capita-ballot/council");
    h.update(chain);
    h.update(council.to_le_bytes());
    h.finalize().into()
}

fn dealer_transcript(council: &[u8; 32], dealer: u16) -> Transcript {
    let mut t = start(b"dealer");
    t.append_message(b"council", council);
    t.append_u64(b"dealer", u64::from(dealer));
    t
}

fn box_key_transcript(council: &[u8; 32], trustee: u16) -> Transcript {
    let mut t = start(b"box key");
    t.append_message(b"council", council);
    t.append_u64(b"trustee", u64::from(trustee));
    t
}

fn partial_transcript(scope: &[u8; 32], trustee: u16, option: u32, a: &Point) -> Transcript {
    let mut t = start(b"partial");
    t.append_message(b"scope", scope);
    t.append_u64(b"trustee", u64::from(trustee));
    t.append_u64(b"option", u64::from(option));
    wire_point(&mut t, b"a", a);
    t
}

/// Checks a trustee's proof that it holds the secret of its box key.
pub fn verify_box_key(
    council: &[u8; 32],
    trustee: u16,
    key: &Point,
    proof: &SchnorrProof,
) -> Result<(), Error> {
    verify_schnorr(box_key_transcript(council, trustee), &key.decode()?, proof)
        .map_err(|_| Error::TrusteeProof)
}

/// What the chain checks of a deal: `threshold` commitments that are
/// points, the proof for the first, one box per trustee.
pub fn verify_deal(
    council: &[u8; 32],
    dealer: u16,
    threshold: u16,
    trustees: u16,
    deal: &Deal,
) -> Result<(), Error> {
    if deal.commitments.len() != usize::from(threshold) || deal.boxes.len() != usize::from(trustees)
    {
        return Err(Error::Shape);
    }
    for c in &deal.commitments {
        c.decode()?;
    }
    for b in &deal.boxes {
        b.ephemeral.decode()?;
    }
    let first = deal.commitments.first().ok_or(Error::Shape)?.decode()?;
    verify_schnorr(dealer_transcript(council, dealer), &first, &deal.proof)
        .map_err(|_| Error::TrusteeProof)
}

/// `Σ_k j^k·C_k`: the public value of a polynomial at `j`.
fn evaluate(commitments: &[Point], j: u16) -> Result<RistrettoPoint, Error> {
    let x = Scalar::from(u64::from(j));
    let mut power = Scalar::ONE;
    let mut sum = RistrettoPoint::identity();
    for c in commitments {
        sum += power * c.decode()?;
        power *= x;
    }
    Ok(sum)
}

/// The election key: `Σ_i C_i0`.
pub fn election_key(deals: &[&[Point]]) -> Result<Point, Error> {
    let mut sum = RistrettoPoint::identity();
    for commitments in deals {
        sum += commitments.first().ok_or(Error::Shape)?.decode()?;
    }
    Ok(Point::of(&sum))
}

/// The public share of trustee `j` (1-based): `X_j = Σ_i Σ_k j^k·C_ik`.
pub fn share_key(deals: &[&[Point]], j: u16) -> Result<Point, Error> {
    let mut sum = RistrettoPoint::identity();
    for commitments in deals {
        sum += evaluate(commitments, j)?;
    }
    Ok(Point::of(&sum))
}

/// Checks a dealer's answer to a complaint: `share` must be the value of the
/// dealer's committed polynomial at `complainer` (1-based), `share·G =
/// Σ_k complainer^k·C_k`. Anyone can check it; the chain does.
pub fn verify_answer(
    commitments: &[Point],
    complainer: u16,
    share: &Scalar32,
) -> Result<(), Error> {
    if complainer == 0 || commitments.is_empty() {
        return Err(Error::Trustees);
    }
    if share.decode()? * G == evaluate(commitments, complainer)? {
        Ok(())
    } else {
        Err(Error::TrusteeProof)
    }
}

/// The fingerprint of an encrypted sum: a trustee names the sum it
/// decrypted, so that a decryption of another sum (made too early) is
/// refused as stale instead of judged a false proof.
#[must_use]
pub fn tally_digest(tally: &[Ciphertext]) -> [u8; 32] {
    let mut h = Blake2b256::new();
    h.update(b"capita-ballot/tally");
    h.update(u64::try_from(tally.len()).unwrap_or(u64::MAX).to_le_bytes());
    for c in tally {
        h.update(c.a.0);
        h.update(c.b.0);
    }
    h.finalize().into()
}

/// Checks a trustee's partial decryptions of the sum `tally` (one per
/// option) against its public share.
pub fn verify_partials(
    scope: &[u8; 32],
    trustee: u16,
    share: &Point,
    tally: &[Ciphertext],
    partials: &[Partial],
) -> Result<(), Error> {
    if tally.len() != partials.len() {
        return Err(Error::Shape);
    }
    let x = share.decode()?;
    for (option, (sum, partial)) in tally.iter().zip(partials).enumerate() {
        let option = u32::try_from(option).map_err(|_| Error::Shape)?;
        let t = partial_transcript(scope, trustee, option, &sum.a);
        verify_dleq(
            t,
            &G,
            &x,
            &sum.a.decode()?,
            &partial.share.decode()?,
            &partial.proof,
        )
        .map_err(|_| Error::TrusteeProof)?;
    }
    Ok(())
}

/// Lagrange coefficient at 0 of trustee `j` among `set`.
fn lagrange(set: &[u16], j: u16) -> Scalar {
    let xj = Scalar::from(u64::from(j));
    let mut num = Scalar::ONE;
    let mut den = Scalar::ONE;
    for m in set.iter().filter(|m| **m != j) {
        let xm = Scalar::from(u64::from(*m));
        num *= xm;
        den *= xm - xj;
    }
    num * den.invert()
}

/// `m_o·G` for every option: what the sum decrypts to with the partials of
/// the trustees in `by` (distinct, at least `threshold`), each already
/// checked with [`verify_partials`].
pub fn decrypted(
    tally: &[Ciphertext],
    by: &[(u16, &[Partial])],
    threshold: u16,
) -> Result<Vec<RistrettoPoint>, Error> {
    let set: Vec<u16> = by.iter().map(|(j, _)| *j).collect();
    let mut sorted = set.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != set.len() || set.len() < usize::from(threshold) || set.contains(&0) {
        return Err(Error::Trustees);
    }
    let mut out = Vec::with_capacity(tally.len());
    for (option, sum) in tally.iter().enumerate() {
        let mut xa = RistrettoPoint::identity();
        for (j, partials) in by {
            let d = partials.get(option).ok_or(Error::Shape)?.share.decode()?;
            xa += lagrange(&set, *j) * d;
        }
        out.push(sum.b.decode()? - xa);
    }
    Ok(out)
}

/// Checks claimed counts against what the sum decrypts to.
pub fn check_counts(decrypted: &[RistrettoPoint], counts: &[u64]) -> Result<(), Error> {
    if decrypted.len() != counts.len() {
        return Err(Error::Shape);
    }
    for (m, count) in decrypted.iter().zip(counts) {
        if Scalar::from(*count) * G != *m {
            return Err(Error::Count);
        }
    }
    Ok(())
}

/// What only a trustee does: making its key and deal, opening its boxes,
/// decrypting the sum, finding the counts.
#[cfg(feature = "trustee")]
pub mod side {
    use super::*;
    use crate::proofs::{prove_dleq_random, prove_schnorr};
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::ChaCha20Poly1305;
    use rand_core::CryptoRngCore;

    fn box_secret(
        council: &[u8; 32],
        dealer: u16,
        to: u16,
        ephemeral: &Point,
        key: &Point,
        shared: &RistrettoPoint,
    ) -> [u8; 32] {
        let mut h = Blake2b256::new();
        h.update(b"capita-ballot/box");
        h.update(council);
        h.update(dealer.to_le_bytes());
        h.update(to.to_le_bytes());
        h.update(ephemeral.0);
        h.update(key.0);
        h.update(shared.compress().as_bytes());
        h.finalize().into()
    }

    fn aad(council: &[u8; 32], dealer: u16, to: u16) -> Vec<u8> {
        let mut out = council.to_vec();
        out.extend_from_slice(&dealer.to_le_bytes());
        out.extend_from_slice(&to.to_le_bytes());
        out
    }

    /// A trustee's box key: secret and public part, with the proof for the
    /// chain.
    pub fn box_key(
        council: &[u8; 32],
        trustee: u16,
        rng: &mut impl CryptoRngCore,
    ) -> (Scalar, Point, SchnorrProof) {
        let y = Scalar::random(rng);
        let proof = prove_schnorr(box_key_transcript(council, trustee), &y, rng);
        (y, Point::of(&(y * G)), proof)
    }

    /// Seals `share` for the holder of `key`.
    pub fn seal(
        council: &[u8; 32],
        dealer: u16,
        to: u16,
        key: &Point,
        share: &Scalar,
        rng: &mut impl CryptoRngCore,
    ) -> Result<ShareBox, Error> {
        let e = Scalar::random(rng);
        let ephemeral = Point::of(&(e * G));
        let shared = e * key.decode()?;
        let k = box_secret(council, dealer, to, &ephemeral, key, &shared);
        let cipher = ChaCha20Poly1305::new(&k.into());
        let aad = aad(council, dealer, to);
        let sealed = cipher
            .encrypt(
                &[0u8; 12].into(),
                Payload {
                    msg: share.as_bytes(),
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Box)?;
        Ok(ShareBox {
            ephemeral,
            sealed: sealed.try_into().map_err(|_| Error::Box)?,
        })
    }

    /// Opens a box sealed for this trustee and checks the share against the
    /// dealer's commitments.
    pub fn open(
        council: &[u8; 32],
        dealer: u16,
        me: u16,
        secret: &Scalar,
        sealed: &ShareBox,
        commitments: &[Point],
    ) -> Result<Scalar, Error> {
        let key = Point::of(&(secret * G));
        let shared = secret * sealed.ephemeral.decode()?;
        let k = box_secret(council, dealer, me, &sealed.ephemeral, &key, &shared);
        let cipher = ChaCha20Poly1305::new(&k.into());
        let aad = aad(council, dealer, me);
        let plain = cipher
            .decrypt(
                &[0u8; 12].into(),
                Payload {
                    msg: &sealed.sealed,
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Box)?;
        let bytes: [u8; 32] = plain.try_into().map_err(|_| Error::Box)?;
        let share =
            Option::<Scalar>::from(Scalar::from_canonical_bytes(bytes)).ok_or(Error::Box)?;
        if share * G != evaluate(commitments, me)? {
            return Err(Error::TrusteeProof);
        }
        Ok(share)
    }

    /// Trustee `dealer`'s deal for the trustees with these box keys (in
    /// order, trustee 1 first).
    pub fn deal(
        council: &[u8; 32],
        dealer: u16,
        threshold: u16,
        box_keys: &[Point],
        rng: &mut impl CryptoRngCore,
    ) -> Result<Deal, Error> {
        let keys: Vec<Option<Point>> = box_keys.iter().copied().map(Some).collect();
        deal_keeping(council, dealer, threshold, &keys, rng).map(|(d, _)| d)
    }

    /// The deal, and the shares `f(1) … f(n)` it sealed: the dealer keeps
    /// them until the council stands, to answer complaints. A trustee
    /// without box key (`None`, left out before the deals) gets
    /// [`ShareBox::EMPTY`]; its share is still kept (and never used).
    pub fn deal_keeping(
        council: &[u8; 32],
        dealer: u16,
        threshold: u16,
        box_keys: &[Option<Point>],
        rng: &mut impl CryptoRngCore,
    ) -> Result<(Deal, Vec<Scalar>), Error> {
        if threshold == 0 || usize::from(threshold) > box_keys.len() {
            return Err(Error::Trustees);
        }
        let coefficients: Vec<Scalar> = (0..threshold).map(|_| Scalar::random(rng)).collect();
        let first = coefficients.first().copied().ok_or(Error::Trustees)?;
        let commitments = coefficients.iter().map(|a| Point::of(&(a * G))).collect();
        let proof = prove_schnorr(dealer_transcript(council, dealer), &first, rng);
        let mut boxes = Vec::with_capacity(box_keys.len());
        let mut shares = Vec::with_capacity(box_keys.len());
        for (index, key) in box_keys.iter().enumerate() {
            let to = u16::try_from(index)
                .ok()
                .and_then(|i| i.checked_add(1))
                .ok_or(Error::Trustees)?;
            let x = Scalar::from(u64::from(to));
            // Horner: f(x)
            let value = coefficients
                .iter()
                .rev()
                .fold(Scalar::ZERO, |acc, a| acc * x + a);
            boxes.push(match key {
                Some(key) => seal(council, dealer, to, key, &value, rng)?,
                None => ShareBox::EMPTY,
            });
            shares.push(value);
        }
        Ok((
            Deal {
                commitments,
                proof,
                boxes,
            },
            shares,
        ))
    }

    /// Opens every box for trustee `me` and checks each share against its
    /// dealer's commitments. `deals`: dealer number, its commitments, its
    /// box for `me`. Answers the good shares and the dealers to complain
    /// about (box does not open, or share off the polynomial).
    #[allow(clippy::type_complexity)]
    pub fn check_boxes(
        council: &[u8; 32],
        me: u16,
        secret: &Scalar,
        deals: &[(u16, &[Point], &ShareBox)],
    ) -> (Vec<(u16, Scalar)>, Vec<u16>) {
        let mut good = Vec::new();
        let mut complaints = Vec::new();
        for (dealer, commitments, sealed) in deals {
            match open(council, *dealer, me, secret, sealed, commitments) {
                Ok(share) => good.push((*dealer, share)),
                Err(_) => complaints.push(*dealer),
            }
        }
        (good, complaints)
    }

    /// A dealer's answers to the complaints of `complainers`: the shares it
    /// sealed for them (`dealt[j − 1] = f(j)`), in public.
    pub fn answers(dealt: &[Scalar], complainers: &[u16]) -> Result<Vec<(u16, Scalar32)>, Error> {
        complainers
            .iter()
            .map(|j| {
                let at = usize::from(*j).checked_sub(1).ok_or(Error::Trustees)?;
                dealt
                    .get(at)
                    .map(|s| (*j, Scalar32::of(s)))
                    .ok_or(Error::Trustees)
            })
            .collect()
    }

    /// The trustee's share of the election key once the council stands: the
    /// sum over the dealers left in (`qual`) of the share each sealed for
    /// it, or – where it complained and the dealer answered – the share
    /// the dealer revealed. A missing one: no share (the trustee cannot
    /// count; it never sends a decryption it cannot prove).
    pub fn final_share(
        opened: &[(u16, Scalar)],
        revealed: &[(u16, Scalar)],
        qual: &[u16],
    ) -> Result<Scalar, Error> {
        let mut sum = Scalar::ZERO;
        for dealer in qual {
            let share = opened
                .iter()
                .chain(revealed)
                .find(|(i, _)| i == dealer)
                .map(|(_, s)| *s)
                .ok_or(Error::Box)?;
            sum += share;
        }
        Ok(sum)
    }

    /// A trustee's decryption of the sum, with proofs.
    pub fn partials(
        scope: &[u8; 32],
        me: u16,
        share: &Scalar,
        tally: &[Ciphertext],
        rng: &mut impl CryptoRngCore,
    ) -> Result<Vec<Partial>, Error> {
        let mut out = Vec::with_capacity(tally.len());
        for (option, sum) in tally.iter().enumerate() {
            let option = u32::try_from(option).map_err(|_| Error::Shape)?;
            let a = sum.a.decode()?;
            let t = partial_transcript(scope, me, option, &sum.a);
            out.push(Partial {
                share: Point::of(&(share * a)),
                proof: prove_dleq_random(t, &G, &a, share, rng),
            });
        }
        Ok(out)
    }

    /// The counts behind decrypted sums: searched from 0 up to `most` (the
    /// number of ballots).
    pub fn find_counts(decrypted: &[RistrettoPoint], most: u64) -> Result<Vec<u64>, Error> {
        decrypted
            .iter()
            .map(|target| {
                let mut at = RistrettoPoint::identity();
                for m in 0..=most {
                    if at == *target {
                        return Ok(m);
                    }
                    at += G;
                }
                Err(Error::Count)
            })
            .collect()
    }
}

#[cfg(all(test, feature = "trustee"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::side::*;
    use super::*;
    use crate::elgamal::Pair;
    use rand_chacha::rand_core::SeedableRng;

    /// Five trustees, three needed: key generation, a sum of ballots, the
    /// count with every set of three, refusal with two or a wrong count.
    #[test]
    fn three_of_five() {
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(5);
        let council = council_context(&[9; 32], 1);
        let (n, t) = (5u16, 3u16);
        let keys: Vec<_> = (1..=n).map(|j| box_key(&council, j, &mut rng)).collect();
        for (j, (_, key, proof)) in (1..=n).zip(&keys) {
            assert_eq!(verify_box_key(&council, j, key, proof), Ok(()));
            assert!(verify_box_key(&council, j + 1, key, proof).is_err());
        }
        let box_keys: Vec<Point> = keys.iter().map(|k| k.1).collect();
        let deals: Vec<Deal> = (1..=n)
            .map(|i| deal(&council, i, t, &box_keys, &mut rng).unwrap())
            .collect();
        for (i, d) in (1..=n).zip(&deals) {
            assert_eq!(verify_deal(&council, i, t, n, d), Ok(()));
        }
        assert!(verify_deal(&council, 2, t, n, &deals[0]).is_err());
        let commitments: Vec<&[Point]> = deals.iter().map(|d| d.commitments.as_slice()).collect();
        let election = election_key(&commitments).unwrap().decode().unwrap();
        // every trustee opens its boxes and sums its share
        let shares: Vec<Scalar> = (1..=n)
            .map(|j| {
                (1..=n)
                    .map(|i| {
                        let d = &deals[usize::from(i - 1)];
                        open(
                            &council,
                            i,
                            j,
                            &keys[usize::from(j - 1)].0,
                            &d.boxes[usize::from(j - 1)],
                            &d.commitments,
                        )
                        .unwrap()
                    })
                    .sum()
            })
            .collect();
        for (j, x) in (1..=n).zip(&shares) {
            assert_eq!(Point::of(&(x * G)), share_key(&commitments, j).unwrap());
        }
        // a box opened by the wrong trustee fails
        assert!(open(
            &council,
            1,
            2,
            &keys[2].0,
            &deals[0].boxes[1],
            &deals[0].commitments
        )
        .is_err());

        // 7 ballots, two options: 4 for the first, 3 for the second
        let votes = [0usize, 1, 0, 0, 1, 1, 0];
        let tally = votes.iter().fold(alloc::vec![Pair::zero(); 2], |acc, v| {
            acc.iter()
                .enumerate()
                .map(|(o, sum)| {
                    sum.add(&Pair::encrypt(
                        &election,
                        u64::from(o == *v),
                        &Scalar::random(&mut rng),
                    ))
                })
                .collect()
        });
        let tally: Vec<Ciphertext> = tally.iter().map(Pair::wire).collect();
        let scope = [3u8; 32];
        let partials: Vec<Vec<Partial>> = (1..=n)
            .map(|j| partials(&scope, j, &shares[usize::from(j - 1)], &tally, &mut rng).unwrap())
            .collect();
        for j in 1..=n {
            let x = share_key(&commitments, j).unwrap();
            assert_eq!(
                verify_partials(&scope, j, &x, &tally, &partials[usize::from(j - 1)]),
                Ok(())
            );
        }
        // a partial of trustee 1 claimed for trustee 2
        assert!(verify_partials(
            &scope,
            2,
            &share_key(&commitments, 2).unwrap(),
            &tally,
            &partials[0]
        )
        .is_err());
        for set in [[1u16, 2, 3], [1, 3, 5], [2, 4, 5], [3, 4, 5]] {
            let by: Vec<(u16, &[Partial])> = set
                .iter()
                .map(|j| (*j, partials[usize::from(j - 1)].as_slice()))
                .collect();
            let d = decrypted(&tally, &by, t).unwrap();
            assert_eq!(find_counts(&d, 7).unwrap(), alloc::vec![4, 3]);
            assert_eq!(check_counts(&d, &[4, 3]), Ok(()));
            assert_eq!(check_counts(&d, &[3, 4]), Err(Error::Count));
        }
        let two: Vec<(u16, &[Partial])> = [1u16, 2]
            .iter()
            .map(|j| (*j, partials[usize::from(j - 1)].as_slice()))
            .collect();
        assert_eq!(decrypted(&tally, &two, t).err(), Some(Error::Trustees));
        let twice: Vec<(u16, &[Partial])> = [1u16, 1, 2]
            .iter()
            .map(|j| (*j, partials[usize::from(j - 1)].as_slice()))
            .collect();
        assert_eq!(decrypted(&tally, &twice, t).err(), Some(Error::Trustees));
    }
}
