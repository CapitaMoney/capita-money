// SPDX-License-Identifier: AGPL-3.0-only
//! The trustees under attack (ADR 0035, blame step): a dishonest trustee in
//! every phase – box key, deal, complaint, answer, decryption – is found by
//! public checks alone, and the honest ones still make a working key and a
//! right count. Then properties over random councils: any `threshold` of the
//! trustees left in decrypt the same sum, a dealer's answer passes only with
//! its committed share, a changed byte breaks every proof.
#![cfg(feature = "trustee")]
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use capita_ballot::elgamal::Pair;
use capita_ballot::proofs::DleqProof;
use capita_ballot::trustee::side::{
    answers, box_key, check_boxes, deal, deal_keeping, final_share, find_counts, partials, seal,
};
use capita_ballot::trustee::{
    council_context, decrypted, election_key, share_key, tally_digest, verify_answer,
    verify_box_key, verify_deal, verify_partials, Deal, Partial, ShareBox,
};
use capita_ballot::wire::{Ciphertext, Point, Scalar32};
use capita_ballot::Error;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;
use proptest::prelude::*;
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;

/// A council kept in memory: box secrets, deals, the shares each dealer
/// sealed.
struct Council {
    ctx: [u8; 32],
    secrets: Vec<Scalar>,
    keys: Vec<Point>,
    deals: Vec<Deal>,
    dealt: Vec<Vec<Scalar>>,
}

fn council(n: u16, t: u16, seed: u64) -> Council {
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let ctx = council_context(
        &seed.to_le_bytes().repeat(4).try_into().unwrap(),
        u32::from(n),
    );
    let made: Vec<_> = (1..=n).map(|j| box_key(&ctx, j, &mut rng)).collect();
    for (j, (_, key, proof)) in (1..=n).zip(&made) {
        verify_box_key(&ctx, j, key, proof).unwrap();
    }
    let keys: Vec<Point> = made.iter().map(|m| m.1).collect();
    let some: Vec<Option<Point>> = keys.iter().copied().map(Some).collect();
    let (deals, dealt): (Vec<Deal>, Vec<Vec<Scalar>>) = (1..=n)
        .map(|i| deal_keeping(&ctx, i, t, &some, &mut rng).unwrap())
        .unzip();
    for (i, d) in (1..=n).zip(&deals) {
        verify_deal(&ctx, i, t, n, d).unwrap();
    }
    Council {
        ctx,
        secrets: made.iter().map(|m| m.0).collect(),
        keys,
        deals,
        dealt,
    }
}

impl Council {
    /// What trustee `j` finds in its boxes from the dealers in `from`.
    fn check(&self, j: u16, from: &[u16]) -> (Vec<(u16, Scalar)>, Vec<u16>) {
        let view: Vec<(u16, &[Point], &ShareBox)> = from
            .iter()
            .map(|i| {
                let d = &self.deals[usize::from(*i - 1)];
                (*i, d.commitments.as_slice(), &d.boxes[usize::from(j - 1)])
            })
            .collect();
        check_boxes(&self.ctx, j, &self.secrets[usize::from(j - 1)], &view)
    }

    fn commitments(&self, qual: &[u16]) -> Vec<&[Point]> {
        qual.iter()
            .map(|i| self.deals[usize::from(*i - 1)].commitments.as_slice())
            .collect()
    }
}

/// `votes` ballots (option index each) encrypted under `key`, summed.
fn tally(key: &Point, options: usize, votes: &[usize], rng: &mut ChaCha20Rng) -> Vec<Ciphertext> {
    let key = key.decode().unwrap();
    let sum = votes.iter().fold(vec![Pair::zero(); options], |acc, v| {
        acc.iter()
            .enumerate()
            .map(|(o, s)| {
                s.add(&Pair::encrypt(
                    &key,
                    u64::from(o == *v),
                    &Scalar::random(rng),
                ))
            })
            .collect()
    });
    sum.iter().map(Pair::wire).collect()
}

fn expected(options: usize, votes: &[usize]) -> Vec<u64> {
    (0..options)
        .map(|o| u64::try_from(votes.iter().filter(|v| **v == o).count()).unwrap())
        .collect()
}

/// The count by the trustees in `by` with their shares: proofs checked,
/// then decrypted and searched.
fn count_with(
    scope: &[u8; 32],
    sum: &[Ciphertext],
    by: &[(u16, Scalar)],
    shares: &[Point],
    t: u16,
    most: u64,
    rng: &mut ChaCha20Rng,
) -> Result<Vec<u64>, Error> {
    let made: Vec<(u16, Vec<Partial>)> = by
        .iter()
        .map(|(j, x)| (*j, partials(scope, *j, x, sum, rng).unwrap()))
        .collect();
    for (j, ps) in &made {
        verify_partials(scope, *j, &shares[usize::from(*j - 1)], sum, ps)?;
    }
    let view: Vec<(u16, &[Partial])> = made.iter().map(|(j, p)| (*j, p.as_slice())).collect();
    find_counts(&decrypted(sum, &view, t)?, most)
}

// ------------------------------------------------------------ every phase

/// Phase 1 – a box key whose proof belongs to another trustee or council,
/// or a key the trustee does not know (copied from another): refused.
#[test]
fn dishonest_box_key() {
    let mut rng = ChaCha20Rng::seed_from_u64(1);
    let ctx = council_context(&[1; 32], 7);
    let (_, key, proof) = box_key(&ctx, 2, &mut rng);
    assert_eq!(verify_box_key(&ctx, 2, &key, &proof), Ok(()));
    assert!(verify_box_key(&ctx, 3, &key, &proof).is_err());
    assert!(verify_box_key(&council_context(&[1; 32], 8), 2, &key, &proof).is_err());
    // trustee 3 copies trustee 2's key: its proof is bound to trustee 2
    assert!(verify_box_key(&ctx, 3, &key, &proof).is_err());
    // a key of somebody else, with a proof for a key of its own
    let (_, other, other_proof) = box_key(&ctx, 3, &mut rng);
    assert!(verify_box_key(&ctx, 3, &key, &other_proof).is_err());
    assert_eq!(verify_box_key(&ctx, 3, &other, &other_proof), Ok(()));
}

/// Phase 2 – deals that do not hold their shape or proof: refused by the
/// chain before anything is stored. A dealer who cancels the others' key
/// (first commitment = minus their sum) cannot prove it knows its secret.
#[test]
fn dishonest_deal_shapes() {
    let c = council(5, 3, 2);
    let mut d = c.deals[0].clone();
    assert_eq!(verify_deal(&c.ctx, 1, 3, 5, &d), Ok(()));
    assert_eq!(verify_deal(&c.ctx, 2, 3, 5, &d), Err(Error::TrusteeProof));
    d.commitments.pop();
    assert_eq!(verify_deal(&c.ctx, 1, 3, 5, &d), Err(Error::Shape));
    let mut d = c.deals[0].clone();
    d.boxes.pop();
    assert_eq!(verify_deal(&c.ctx, 1, 3, 5, &d), Err(Error::Shape));
    let mut d = c.deals[0].clone();
    d.commitments[1] = Point([0xff; 32]);
    assert_eq!(verify_deal(&c.ctx, 1, 3, 5, &d), Err(Error::Encoding));
    // the rogue key: C_0 = −Σ C_i0 of the others, with dealer 1's proof
    let others: curve25519_dalek::ristretto::RistrettoPoint = c.deals[1..]
        .iter()
        .map(|d| d.commitments[0].decode().unwrap())
        .sum();
    let mut rogue = c.deals[0].clone();
    rogue.commitments[0] = Point::of(&-others);
    assert_eq!(
        verify_deal(&c.ctx, 1, 3, 5, &rogue),
        Err(Error::TrusteeProof)
    );
}

/// Phase 2 – a dealer seals trustee 4 a share off its polynomial, and
/// trustee 2 a box that does not open. Both complain; the dealer must
/// answer with the committed shares (a wrong answer is caught); with them
/// the council stands and counts right.
#[test]
fn bad_boxes_complaints_and_answers() {
    let mut rng = ChaCha20Rng::seed_from_u64(3);
    let mut c = council(5, 3, 3);
    // dealer 1 cheats twice
    let off = c.dealt[0][3] + Scalar::ONE;
    c.deals[0].boxes[3] = seal(&c.ctx, 1, 4, &c.keys[3], &off, &mut rng).unwrap();
    c.deals[0].boxes[1].sealed[0] ^= 1;
    // the chain cannot see it: the deal still passes
    assert_eq!(verify_deal(&c.ctx, 1, 3, 5, &c.deals[0]), Ok(()));
    let all: Vec<u16> = (1..=5).collect();
    let mut opened = Vec::new();
    for j in 1..=5u16 {
        let (good, complaints) = c.check(j, &all);
        if j == 2 || j == 4 {
            assert_eq!(complaints, vec![1]);
        } else {
            assert!(complaints.is_empty());
        }
        opened.push(good);
    }
    // the honest answer of dealer 1 passes; a made-up one does not
    let answered = answers(&c.dealt[0], &[2, 4]).unwrap();
    for (j, share) in &answered {
        assert_eq!(verify_answer(&c.deals[0].commitments, *j, share), Ok(()));
    }
    assert_eq!(
        verify_answer(&c.deals[0].commitments, 4, &Scalar32::of(&off)),
        Err(Error::TrusteeProof)
    );
    // an answer meant for trustee 2 given to trustee 4
    assert!(verify_answer(&c.deals[0].commitments, 4, &answered[0].1).is_err());
    // a non-canonical scalar
    assert_eq!(
        verify_answer(&c.deals[0].commitments, 2, &Scalar32([0xff; 32])),
        Err(Error::Encoding)
    );
    assert!(verify_answer(&c.deals[0].commitments, 0, &answered[0].1).is_err());
    // complaints settled: everyone has its share, the key works
    let shares: Vec<Point> = (1..=5)
        .map(|j| share_key(&c.commitments(&all), j).unwrap())
        .collect();
    let mut x = Vec::new();
    for j in 1..=5u16 {
        let revealed: Vec<(u16, Scalar)> = answered
            .iter()
            .filter(|(to, _)| *to == j)
            .map(|(_, s)| (1u16, s.decode().unwrap()))
            .collect();
        let s = final_share(&opened[usize::from(j - 1)], &revealed, &all).unwrap();
        assert_eq!(Point::of(&(s * G)), shares[usize::from(j - 1)]);
        x.push((j, s));
    }
    let key = election_key(&c.commitments(&all)).unwrap();
    let votes = [0, 1, 1, 2, 1, 0, 1];
    let sum = tally(&key, 3, &votes, &mut rng);
    let counted = count_with(&[5; 32], &sum, &[x[1], x[3], x[4]], &shares, 3, 7, &mut rng).unwrap();
    assert_eq!(counted, expected(3, &votes));
}

/// Phase 3 – a dishonest complainer accuses an honest dealer. The answer
/// settles it (the share was right) and costs the honest side nothing: the
/// share revealed is the complainer's own.
#[test]
fn false_complaint_is_settled() {
    let mut rng = ChaCha20Rng::seed_from_u64(4);
    let c = council(5, 3, 4);
    let all: Vec<u16> = (1..=5).collect();
    let (good, complaints) = c.check(3, &all);
    assert!(complaints.is_empty());
    // trustee 3 complains against dealer 2 anyway
    let answered = answers(&c.dealt[1], &[3]).unwrap();
    assert_eq!(
        verify_answer(&c.deals[1].commitments, 3, &answered[0].1),
        Ok(())
    );
    // the revealed share is what trustee 3 opened itself
    let own = good.iter().find(|(i, _)| *i == 2).unwrap().1;
    assert_eq!(answered[0].1, Scalar32::of(&own));
    let key = election_key(&c.commitments(&all)).unwrap();
    let shares: Vec<Point> = (1..=5)
        .map(|j| share_key(&c.commitments(&all), j).unwrap())
        .collect();
    let x: Vec<(u16, Scalar)> = [1u16, 3, 5]
        .iter()
        .map(|j| (*j, final_share(&c.check(*j, &all).0, &[], &all).unwrap()))
        .collect();
    let votes = [1, 1, 0];
    let sum = tally(&key, 2, &votes, &mut rng);
    assert_eq!(
        count_with(&[6; 32], &sum, &x, &shares, 3, 3, &mut rng).unwrap(),
        expected(2, &votes)
    );
}

/// Phase 3/4 – dealer 5 does not answer (or answers wrong) and is left
/// out with its polynomial: the key and the shares of the others come from
/// the dealers left in, and any three of them count.
#[test]
fn dealer_left_out() {
    let mut rng = ChaCha20Rng::seed_from_u64(5);
    let mut c = council(5, 3, 5);
    c.deals[4].boxes[0].sealed[5] ^= 0x40;
    let all: Vec<u16> = (1..=5).collect();
    assert_eq!(c.check(1, &all).1, vec![5]);
    let qual: Vec<u16> = (1..=4).collect();
    let key = election_key(&c.commitments(&qual)).unwrap();
    assert_ne!(key, election_key(&c.commitments(&all)).unwrap());
    let shares: Vec<Point> = (1..=5)
        .map(|j| share_key(&c.commitments(&qual), j).unwrap())
        .collect();
    let x: Vec<(u16, Scalar)> = qual
        .iter()
        .map(|j| (*j, final_share(&c.check(*j, &qual).0, &[], &qual).unwrap()))
        .collect();
    for (j, s) in &x {
        assert_eq!(Point::of(&(s * G)), shares[usize::from(*j - 1)]);
    }
    let votes = [0, 0, 1, 0];
    let sum = tally(&key, 2, &votes, &mut rng);
    for set in [[0usize, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] {
        let by: Vec<(u16, Scalar)> = set.iter().map(|k| x[*k]).collect();
        assert_eq!(
            count_with(&[7; 32], &sum, &by, &shares, 3, 4, &mut rng).unwrap(),
            expected(2, &votes)
        );
    }
    // trustee 1 without the share of dealer 5 it complained about: its share
    // over all five cannot be made, and it knows before sending anything
    assert_eq!(final_share(&c.check(1, &all).0, &[], &all), Err(Error::Box));
}

/// Phase 4 – a dishonest decryption: another share, another sum, another
/// option order, a proof of another trustee, a changed proof. Every one is
/// refused by the public check, so a cheater cannot spoil the count.
#[test]
fn dishonest_decryptions() {
    let mut rng = ChaCha20Rng::seed_from_u64(6);
    let c = council(5, 3, 6);
    let all: Vec<u16> = (1..=5).collect();
    let key = election_key(&c.commitments(&all)).unwrap();
    let shares: Vec<Point> = (1..=5)
        .map(|j| share_key(&c.commitments(&all), j).unwrap())
        .collect();
    let x2 = final_share(&c.check(2, &all).0, &[], &all).unwrap();
    let scope = [8u8; 32];
    let sum = tally(&key, 3, &[0, 2, 2], &mut rng);
    let good = partials(&scope, 2, &x2, &sum, &mut rng).unwrap();
    assert_eq!(verify_partials(&scope, 2, &shares[1], &sum, &good), Ok(()));
    // a share not its own
    let wrong = partials(&scope, 2, &(x2 + Scalar::ONE), &sum, &mut rng).unwrap();
    assert!(verify_partials(&scope, 2, &shares[1], &sum, &wrong).is_err());
    // another sum (made before the poll closed)
    let other = tally(&key, 3, &[1], &mut rng);
    let stale = partials(&scope, 2, &x2, &other, &mut rng).unwrap();
    assert!(verify_partials(&scope, 2, &shares[1], &sum, &stale).is_err());
    assert_ne!(tally_digest(&sum), tally_digest(&other));
    assert_eq!(tally_digest(&sum), tally_digest(&sum.clone()));
    // options swapped
    let mut swapped = good.clone();
    swapped.swap(0, 1);
    assert!(verify_partials(&scope, 2, &shares[1], &sum, &swapped).is_err());
    // claimed for trustee 3, or for another poll
    assert!(verify_partials(&scope, 3, &shares[2], &sum, &good).is_err());
    assert!(verify_partials(&[9; 32], 2, &shares[1], &sum, &good).is_err());
    // the right decryption with a changed proof, or a changed decryption
    let mut bent = good.clone();
    bent[1].proof = DleqProof {
        c: bent[1].proof.z,
        z: bent[1].proof.c,
    };
    assert!(verify_partials(&scope, 2, &shares[1], &sum, &bent).is_err());
    let mut moved = good.clone();
    moved[0].share = Point::of(&(moved[0].share.decode().unwrap() + G));
    assert!(verify_partials(&scope, 2, &shares[1], &sum, &moved).is_err());
    // one decryption short
    assert_eq!(
        verify_partials(&scope, 2, &shares[1], &sum, &good[..2]),
        Err(Error::Shape)
    );
}

// ------------------------------------------------------------ properties

fn subset(mask: u32, n: u16) -> Vec<u16> {
    (1..=n).filter(|j| mask & (1 << (j - 1)) != 0).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Any council size, any dealers left out (as long as `t` remain), any
    /// `t` or more of the rest: the shares fit the public share keys and
    /// the count is right.
    #[test]
    fn any_council_counts_right(
        n in 1u16..=7,
        t_pick in 0u16..7,
        out_mask in any::<u32>(),
        by_mask in any::<u32>(),
        votes in proptest::collection::vec(0usize..3, 0..12),
        seed in any::<u64>(),
    ) {
        let t = 1 + t_pick % n;
        let c = council(n, t, seed);
        let mut qual = subset(!out_mask, n);
        if qual.len() < usize::from(t) {
            qual = (1..=n).collect();
        }
        let mut by_set: Vec<u16> = qual.iter().copied().filter(|j| by_mask & (1 << (j - 1)) != 0).collect();
        if by_set.len() < usize::from(t) {
            by_set = qual[..usize::from(t)].to_vec();
        }
        let commitments = c.commitments(&qual);
        let key = election_key(&commitments).unwrap();
        let shares: Vec<Point> = (1..=n).map(|j| share_key(&commitments, j).unwrap()).collect();
        let x: Vec<(u16, Scalar)> = by_set
            .iter()
            .map(|j| (*j, final_share(&c.check(*j, &qual).0, &[], &qual).unwrap()))
            .collect();
        for (j, s) in &x {
            prop_assert_eq!(Point::of(&(s * G)), shares[usize::from(*j - 1)]);
        }
        let mut rng = ChaCha20Rng::seed_from_u64(seed ^ 0x55);
        let sum = tally(&key, 3, &votes, &mut rng);
        let counted = count_with(&[1; 32], &sum, &x, &shares, t, u64::try_from(votes.len()).unwrap(), &mut rng).unwrap();
        prop_assert_eq!(counted, expected(3, &votes));
        // fewer than t never decrypt
        if t > 1 {
            let few: Vec<(u16, Vec<Partial>)> = x[..usize::from(t) - 1]
                .iter()
                .map(|(j, s)| (*j, partials(&[1; 32], *j, s, &sum, &mut rng).unwrap()))
                .collect();
            let view: Vec<(u16, &[Partial])> = few.iter().map(|(j, p)| (*j, p.as_slice())).collect();
            prop_assert_eq!(decrypted(&sum, &view, t).err(), Some(Error::Trustees));
        }
    }

    /// A dealer's answer passes for exactly one value: the share it
    /// committed to for that trustee.
    #[test]
    fn answer_passes_only_with_the_committed_share(
        seed in any::<u64>(),
        j in 1u16..=5,
        delta in 1u64..u64::MAX,
    ) {
        let c = council(5, 3, seed);
        let right = answers(&c.dealt[0], &[j]).unwrap()[0].1;
        prop_assert_eq!(verify_answer(&c.deals[0].commitments, j, &right), Ok(()));
        let off = Scalar32::of(&(right.decode().unwrap() + Scalar::from(delta)));
        prop_assert!(verify_answer(&c.deals[0].commitments, j, &off).is_err());
        // the share for j is no answer for another trustee
        let k = j % 5 + 1;
        prop_assert!(verify_answer(&c.deals[0].commitments, k, &right).is_err());
        // nor against another dealer's commitments
        prop_assert!(verify_answer(&c.deals[1].commitments, j, &right).is_err());
    }

    /// One changed byte anywhere in a decryption share breaks its check.
    #[test]
    fn a_changed_byte_breaks_a_decryption(
        seed in any::<u64>(),
        option in 0usize..2,
        field in 0usize..3,
        byte in 0usize..32,
        bit in 0u8..8,
    ) {
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let c = council(3, 2, seed);
        let all: Vec<u16> = (1..=3).collect();
        let key = election_key(&c.commitments(&all)).unwrap();
        let share = share_key(&c.commitments(&all), 1).unwrap();
        let x = final_share(&c.check(1, &all).0, &[], &all).unwrap();
        let sum = tally(&key, 2, &[0, 1, 1], &mut rng);
        let mut ps = partials(&[2; 32], 1, &x, &sum, &mut rng).unwrap();
        prop_assert_eq!(verify_partials(&[2; 32], 1, &share, &sum, &ps), Ok(()));
        let target = match field {
            0 => &mut ps[option].share.0,
            1 => &mut ps[option].proof.c.0,
            _ => &mut ps[option].proof.z.0,
        };
        target[byte] ^= 1 << bit;
        prop_assert!(verify_partials(&[2; 32], 1, &share, &sum, &ps).is_err());
    }

    /// One changed byte in a box: it does not open for its trustee (a
    /// complaint follows), and never yields another share.
    #[test]
    fn a_changed_byte_breaks_a_box(
        seed in any::<u64>(),
        byte in 0usize..80,
        bit in 0u8..8,
    ) {
        let mut c = council(3, 2, seed);
        let b = &mut c.deals[0].boxes[1];
        if byte < 32 {
            b.ephemeral.0[byte] ^= 1 << bit;
        } else {
            b.sealed[byte - 32] ^= 1 << bit;
        }
        let all: Vec<u16> = (1..=3).collect();
        let (good, complaints) = c.check(2, &all);
        prop_assert_eq!(complaints, vec![1]);
        prop_assert!(good.iter().all(|(i, _)| *i != 1));
    }
}

/// A deal for a council where trustee 2 never sent a box key: its place
/// holds the empty box, the chain takes the deal, the others' boxes open.
#[test]
fn deal_without_a_box_key() {
    let mut rng = ChaCha20Rng::seed_from_u64(9);
    let ctx = council_context(&[4; 32], 1);
    let made: Vec<_> = (1..=4u16).map(|j| box_key(&ctx, j, &mut rng)).collect();
    let keys: Vec<Option<Point>> = made
        .iter()
        .enumerate()
        .map(|(i, m)| (i != 1).then_some(m.1))
        .collect();
    let (d, dealt) = deal_keeping(&ctx, 1, 2, &keys, &mut rng).unwrap();
    assert_eq!(d.boxes[1], ShareBox::EMPTY);
    assert_eq!(dealt.len(), 4);
    assert_eq!(verify_deal(&ctx, 1, 2, 4, &d), Ok(()));
    let (good, complaints) = check_boxes(&ctx, 3, &made[2].0, &[(1, &d.commitments, &d.boxes[2])]);
    assert!(complaints.is_empty());
    assert_eq!(good[0].1, dealt[2]);
    // the plain deal is the same thing with every key present
    let all: Vec<Point> = made.iter().map(|m| m.1).collect();
    assert_eq!(deal(&ctx, 1, 2, &all, &mut rng).unwrap().boxes.len(), 4);
    // too few trustees for the threshold
    assert_eq!(
        deal_keeping(&ctx, 1, 5, &keys, &mut rng).err(),
        Some(Error::Trustees)
    );
    assert_eq!(answers(&dealt, &[0]).err(), Some(Error::Trustees));
    assert_eq!(answers(&dealt, &[5]).err(), Some(Error::Trustees));
}
