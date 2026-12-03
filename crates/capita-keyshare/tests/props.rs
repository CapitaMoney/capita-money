// Capita Money – capita-keyshare property tests: for random sizes, seeds
// and cheaters, the key is one, any t shares agree, cheaters are named
// exactly, and handing on keeps the key.
// SPDX-License-Identifier: AGPL-3.0-only

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

mod common;

use std::collections::BTreeSet;

use capita_keyshare::group::{base, bytes};
use capita_keyshare::{combine, Ask, Deal, Party, Why};
use common::{ceremony, parties, rebuild, session};
use proptest::prelude::*;

fn no_cheat(_: u16, _: &mut Deal) {}

/// `t` distinct indices of `1..=n`, chosen by `pick`.
fn subset(n: u16, t: u16, mut pick: u64) -> Vec<u16> {
    let mut left: Vec<u16> = (1..=n).collect();
    let mut out = Vec::new();
    for _ in 0..t {
        let i = usize::try_from(pick % u64::try_from(left.len()).unwrap()).unwrap();
        pick /= 7;
        pick = pick.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        out.push(left.remove(i));
    }
    out.sort_unstable();
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_t_shares_give_the_one_key_and_the_one_answer(
        n in 1u16..=7, t_raw in 1u16..=7, seed in any::<u64>(), pick in any::<u64>(), tag in 1u8..=250
    ) {
        let t = 1 + (t_raw - 1) % n;
        let indices: Vec<u16> = (1..=n).collect();
        let holders = parties(&indices, tag);
        let s = session(t, &holders, None, tag);
        let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
        let out = ceremony(&s, &dealers, &holders, &no_cheat, &[], seed).unwrap();
        prop_assert!(out.resolution.blamed.is_empty());
        let chosen = subset(n, t, pick);
        let shares: Vec<_> = chosen.iter().map(|i| out.shares.get(i).unwrap()).collect();
        let k = rebuild(&shares);
        prop_assert_eq!(bytes(&base(&k)), out.record.key);
        // The answers of exactly these holders give k · B.
        let b_scalar = curve25519_dalek::scalar::Scalar::from(seed | 1);
        let b = base(&b_scalar);
        let client = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let ask = Ask::new(&client, out.record.key_id(), 1, vec![bytes(&b)], &mut common::rng(seed));
        let answers: Vec<_> = shares
            .iter()
            .map(|sh| capita_keyshare::answer(sh, &out.record, &ask, &mut common::rng(seed ^ 1)).unwrap())
            .collect();
        let combined = combine(&out.record, &[bytes(&b)], &answers).unwrap();
        prop_assert_eq!(combined.elements[0], b * k);
        prop_assert!(combined.bad.is_empty());
    }

    #[test]
    fn cheating_dealers_are_named_exactly_while_enough_are_honest(
        n in 3u16..=7, seed in any::<u64>(), mask in any::<u8>(), tag in 1u8..=250
    ) {
        // n ≥ 2t − 1: up to t − 1 cheaters, at least t honest.
        let t = n.div_ceil(2);
        let indices: Vec<u16> = (1..=n).collect();
        let mut cheaters: BTreeSet<u16> = indices
            .iter()
            .copied()
            .filter(|i| mask & (1 << (i - 1)) != 0)
            .collect();
        while cheaters.len() > usize::from(n - t) {
            let last = *cheaters.iter().next_back().unwrap();
            cheaters.remove(&last);
        }
        let holders = parties(&indices, tag);
        let s = session(t, &holders, None, tag);
        let honest: Vec<u16> = indices.iter().copied().filter(|i| !cheaters.contains(i)).collect();
        // Each cheater seals a bad value to the first honest holder.
        let victim = honest[0];
        let cheat = |dealer: u16, deal: &mut Deal| {
            if cheaters.contains(&dealer) {
                let pos = usize::from(victim) - 1;
                deal.sealed[pos].value[0] ^= 0x40;
                let who = &holders[usize::from(dealer) - 1];
                deal.signature = who.secret.sign(&deal.digest(&s.context()));
            }
        };
        let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
        let out = ceremony(&s, &dealers, &holders, &cheat, &[], seed).unwrap();
        let blamed: BTreeSet<u16> = out
            .resolution
            .blamed
            .iter()
            .map(|b| match (&b.party, &b.why) {
                (Party::Dealer(i), Why::BadValue { to }) if *to == victim => *i,
                other => panic!("unexpected blame {other:?}"),
            })
            .collect();
        prop_assert_eq!(&blamed, &cheaters);
        prop_assert_eq!(out.resolution.dealers.clone(), honest.clone());
        let shares: Vec<_> = honest.iter().map(|i| out.shares.get(i).unwrap()).collect();
        prop_assert_eq!(shares.len(), honest.len());
        let k = rebuild(&shares[..usize::from(t)]);
        prop_assert_eq!(bytes(&base(&k)), out.record.key);
        let k2 = rebuild(&shares[shares.len() - usize::from(t)..]);
        prop_assert_eq!(k, k2);
    }

    #[test]
    fn handing_on_keeps_the_key_for_any_sizes(
        n1 in 1u16..=5, t1_raw in 1u16..=5, n2 in 1u16..=5, t2_raw in 1u16..=5,
        seed in any::<u64>(), pick in any::<u64>(), tag in 1u8..=120
    ) {
        let t1 = 1 + (t1_raw - 1) % n1;
        let t2 = 1 + (t2_raw - 1) % n2;
        let old = parties(&(1..=n1).collect::<Vec<_>>(), tag);
        let s1 = session(t1, &old, None, tag);
        let d1: Vec<_> = old.iter().map(|p| (p, None)).collect();
        let first = ceremony(&s1, &d1, &old, &no_cheat, &[], seed).unwrap();
        let new = parties(&(1..=n2).collect::<Vec<_>>(), tag + 120);
        let s2 = session(t2, &new, Some(first.record.clone()), tag + 1);
        // any t1 of the old holders deal
        let dealing = subset(n1, t1, pick);
        let d2: Vec<_> = old
            .iter()
            .filter(|p| dealing.contains(&p.index))
            .map(|p| (p, first.shares.get(&p.index)))
            .collect();
        let second = ceremony(&s2, &d2, &new, &no_cheat, &[], seed ^ 0x55).unwrap();
        prop_assert_eq!(second.record.key, first.record.key);
        let shares: Vec<_> = subset(n2, t2, pick ^ 3).iter().map(|i| second.shares.get(i).unwrap()).collect();
        prop_assert_eq!(bytes(&base(&rebuild(&shares))), first.record.key);
    }
}
