// Capita Money – capita-keyshare tests: making a key together, complaints,
// the blame step, handing a key on.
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

use capita_keyshare::dkg::Sealed;
use capita_keyshare::group::{base, bytes, point};
use capita_keyshare::{Blame, Complaint, Deal, DkgError, KeyRecord, Party, Session, Why};
use common::{ceremony, parties, rebuild, session, share_scalar, Party as P};
use curve25519_dalek::scalar::Scalar;

fn no_cheat(_: u16, _: &mut Deal) {}

fn new_key(
    t: u16,
    holders: &[P],
    cheat: common::Cheat<'_>,
    extra: &[Complaint],
) -> Result<common::Outcome, DkgError> {
    let s = session(t, holders, None, 7);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    ceremony(&s, &dealers, holders, cheat, extra, 1)
}

fn resign(s: &Session, who: &P, deal: &mut Deal) {
    deal.signature = who.secret.sign(&deal.digest(&s.context()));
}

#[test]
fn three_of_five_make_a_key_nobody_holds() {
    let holders = parties(&[1, 2, 3, 4, 5], 1);
    let out = new_key(3, &holders, &no_cheat, &[]).unwrap();
    assert!(out.resolution.blamed.is_empty());
    assert!(out.complaints.is_empty());
    assert_eq!(out.resolution.dealers, vec![1, 2, 3, 4, 5]);
    assert_eq!(out.shares.len(), 5);
    assert_eq!(out.record.active().len(), 5);
    // Any three shares rebuild one key; it is the record's.
    let all: Vec<_> = out.shares.values().collect();
    let k = rebuild(&[all[0], all[1], all[2]]);
    assert_eq!(rebuild(&[all[2], all[3], all[4]]), k);
    assert_eq!(rebuild(&[all[0], all[2], all[4]]), k);
    assert_eq!(bytes(&base(&k)), out.record.key);
    // Two do not.
    assert_ne!(rebuild(&[all[0], all[1]]), k);
    for share in all {
        assert!(share.fits(&out.record));
    }
}

#[test]
fn a_dealer_who_seals_a_bad_value_is_blamed_and_the_key_is_made_without_it() {
    let holders = parties(&[1, 2, 3, 4, 5], 2);
    let s = session(3, &holders, None, 7);
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer == 2 {
            // flip a bit of the value sealed to holder 4
            deal.sealed[3].value[0] ^= 1;
            resign(&s, &holders[1], deal);
        }
    };
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &cheat, &[], 3).unwrap();
    assert_eq!(out.complaints.len(), 1);
    assert_eq!(
        out.resolution.blamed,
        vec![Blame {
            party: Party::Dealer(2),
            why: Why::BadValue { to: 4 }
        }]
    );
    assert_eq!(out.resolution.dealers, vec![1, 3, 4, 5]);
    // The dealer is out as a holder too; the victim keeps a correct share.
    assert!(!out.shares.contains_key(&2));
    assert!(out.shares.contains_key(&4));
    let shares: Vec<_> = out.shares.values().collect();
    let k = rebuild(&[shares[0], shares[1], shares[2]]);
    assert_eq!(rebuild(&[shares[1], shares[2], shares[3]]), k);
    assert_eq!(bytes(&base(&k)), out.record.key);
}

#[test]
fn a_seal_that_hides_no_scalar_is_the_dealers_fault() {
    let holders = parties(&[1, 2, 3, 4, 5], 3);
    let s = session(3, &holders, None, 7);
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer == 5 {
            deal.sealed[0].value = [0xff; 32];
            resign(&s, &holders[4], deal);
        }
    };
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &cheat, &[], 4).unwrap();
    assert_eq!(out.resolution.blamed[0].party, Party::Dealer(5));
    assert_eq!(out.resolution.blamed[0].why, Why::BadValue { to: 1 });
}

/// A complaint as a lying holder makes it: about a value that fits.
fn false_complaint(s: &Session, liar: &P, deal: &Deal) -> Complaint {
    let ctx = s.context();
    let sealed = deal.sealed.iter().find(|x| x.to == liar.index).unwrap();
    let e = point(&sealed.ephemeral).unwrap();
    // The liar knows its seal secret: reveal the true key with a true proof
    // (through `open`, which only complains about bad values, the liar
    // cannot: build it by hand).
    let seed_secret = liar.seal_secret();
    let shared = e * seed_secret;
    let from = liar.index.to_be_bytes();
    let against = deal.dealer.to_be_bytes();
    let proof = capita_keyshare::proof::SameLog::prove(
        &[&ctx, b"complaint", &from, &against],
        &seed_secret,
        &e,
        &mut common::rng(5),
    );
    let mut c = Complaint {
        from: liar.index,
        against: deal.dealer,
        key: bytes(&shared),
        proof: proof.to_bytes(),
        signature: [0; 64],
    };
    c.signature = liar.secret.sign(&c.digest(&ctx));
    c
}

/// The attack the warning of task 2.8 describes: dealer 2 posts dealer 1's
/// ephemeral key (or a multiple of it) in its seal to holder 4 and seals
/// garbage. Were holder 4 to complain, it would reveal `x_4 · E` – the
/// secret of dealer 1's seal to holder 4 – and enough such reveals give away
/// the key. The proof of knowledge on every ephemeral key stops it before
/// any complaint: the deal fails the public checks, holder 4 has nothing to
/// complain about, and dealer 2 is left out.
#[test]
fn a_dealer_who_borrows_another_dealer_s_seal_key_is_left_out_and_nothing_is_revealed() {
    use std::cell::RefCell;
    let holders = parties(&[1, 2, 3, 4, 5], 6);
    let s = session(3, &holders, None, 7);
    for variant in 0..3u8 {
        let first: RefCell<Option<Deal>> = RefCell::new(None);
        let cheat = |dealer: u16, deal: &mut Deal| {
            if dealer == 1 {
                *first.borrow_mut() = Some(deal.clone());
            }
            if dealer == 2 {
                let honest = first.borrow().clone().unwrap();
                let theirs = &honest.sealed[3];
                match variant {
                    // the same key, with dealer 1's proof
                    0 => {
                        deal.sealed[3].ephemeral = theirs.ephemeral;
                        deal.sealed[3].knowledge = theirs.knowledge;
                    }
                    // the same key, with its own (other) proof
                    1 => deal.sealed[3].ephemeral = theirs.ephemeral,
                    // twice the key
                    _ => {
                        let e = point(&theirs.ephemeral).unwrap() * Scalar::from(2u8);
                        deal.sealed[3].ephemeral = bytes(&e);
                    }
                }
                deal.sealed[3].value = [7u8; 32];
                resign(&s, &holders[1], deal);
            }
        };
        let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
        let out = ceremony(&s, &dealers, &holders, &cheat, &[], 11).unwrap();
        assert!(
            out.complaints.is_empty(),
            "variant {variant}: a seal key revealed"
        );
        assert_eq!(
            out.resolution.dealers,
            vec![1, 3, 4, 5],
            "variant {variant}"
        );
        assert!(out
            .resolution
            .blamed
            .iter()
            .any(|b| b.party == Party::Dealer(2)
                && matches!(&b.why, Why::Malformed(m) if m.contains("proof of knowledge"))));
        // the cheater is left out as a holder too (by its signing key)
        let active: Vec<u16> = out.record.active().iter().map(|h| h.holder.index).collect();
        assert_eq!(active, vec![1, 3, 4, 5]);
    }
}

#[test]
fn a_holder_who_complains_about_a_good_value_is_blamed() {
    let holders = parties(&[1, 2, 3, 4, 5], 4);
    let s = session(3, &holders, None, 7);
    // The ceremony deals with seed 1, dealer 1 first: the lie is about
    // exactly that deal.
    let real = Deal::make(&s, &holders[0].secret, 1, None, &mut common::rng(1)).unwrap();
    let lie = false_complaint(&s, &holders[2], &real);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &no_cheat, &[lie], 1).unwrap();
    assert_eq!(
        out.resolution.blamed,
        vec![Blame {
            party: Party::Holder(3),
            why: Why::FalseComplaint { against: 1 }
        }]
    );
    // The honest dealer stays in; the liar is out as dealer and holder.
    assert_eq!(out.resolution.dealers, vec![1, 2, 4, 5]);
    assert!(!out.shares.contains_key(&3));
    assert_eq!(out.shares.len(), 4);
}

#[test]
fn a_complaint_with_a_wrong_key_or_proof_blames_the_complainer() {
    let holders = parties(&[1, 2, 3, 4, 5], 4);
    let s = session(3, &holders, None, 7);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let mut r = common::rng(1);
    let real = Deal::make(&s, &holders[0].secret, 1, None, &mut r).unwrap();
    // a made-up key: any point, with the proof of the true one
    let mut forged = false_complaint(&s, &holders[3], &real);
    forged.key = bytes(&base(&Scalar::from(12345u64)));
    forged.signature = holders[3].secret.sign(&forged.digest(&s.context()));
    let out = ceremony(&s, &dealers, &holders, &no_cheat, &[forged], 1).unwrap();
    assert_eq!(
        out.resolution.blamed,
        vec![Blame {
            party: Party::Holder(4),
            why: Why::BadComplaint { against: 1 }
        }]
    );
    assert_eq!(out.resolution.dealers, vec![1, 2, 3, 5]);
}

#[test]
fn a_dealer_without_proof_of_knowledge_is_left_out() {
    let holders = parties(&[1, 2, 3, 4, 5], 5);
    let s = session(3, &holders, None, 7);
    // Rogue key: dealer 3 commits to a point whose secret it does not know
    // and drops the proof.
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer == 3 {
            deal.knowledge = None;
            resign(&s, &holders[2], deal);
        }
        if dealer == 4 {
            let mut k = deal.knowledge.unwrap();
            k[5] ^= 1;
            deal.knowledge = Some(k);
            resign(&s, &holders[3], deal);
        }
    };
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &cheat, &[], 9).unwrap();
    assert_eq!(
        out.resolution.blamed,
        vec![
            Blame {
                party: Party::Dealer(3),
                why: Why::NoKnowledge
            },
            Blame {
                party: Party::Dealer(4),
                why: Why::NoKnowledge
            }
        ]
    );
    assert_eq!(out.resolution.dealers, vec![1, 2, 5]);
    assert_eq!(out.shares.len(), 3);
}

#[test]
fn two_different_signed_deals_are_blamed_and_a_forged_one_is_ignored() {
    let holders = parties(&[1, 2, 3, 4, 5], 6);
    let s = session(3, &holders, None, 7);
    let mut r = common::rng(11);
    let mut deals: Vec<Deal> = holders
        .iter()
        .map(|p| Deal::make(&s, &p.secret, p.index, None, &mut r).unwrap())
        .collect();
    // dealer 2 posts a second, different deal
    deals.push(Deal::make(&s, &holders[1].secret, 2, None, &mut r).unwrap());
    // somebody posts a deal in the name of dealer 5, signed by holder 1
    let mut forged = Deal::make(&s, &holders[4].secret, 5, None, &mut r).unwrap();
    forged.commitments[1] = bytes(&base(&Scalar::from(3u64)));
    forged.signature = holders[0].secret.sign(&forged.digest(&s.context()));
    deals.insert(0, forged);
    let res = capita_keyshare::resolve(&s, &deals, &[]).unwrap();
    assert_eq!(
        res.blamed,
        vec![Blame {
            party: Party::Dealer(2),
            why: Why::TwoMessages
        }]
    );
    // dealer 5's genuine deal counts; holder 1 is not blamed for a message
    // nobody can prove it sent
    assert_eq!(res.dealers, vec![1, 3, 4, 5]);
}

#[test]
fn malformed_deals_are_left_out() {
    let holders = parties(&[1, 2, 3, 4, 5], 7);
    let s = session(3, &holders, None, 7);
    let cheat = |dealer: u16, deal: &mut Deal| {
        match dealer {
            1 => {
                deal.commitments.pop();
            }
            2 => {
                deal.sealed.swap(0, 1);
            }
            3 => {
                deal.sealed.push(Sealed {
                    to: 6,
                    ephemeral: deal.sealed[0].ephemeral,
                    value: [0; 32],
                    knowledge: deal.sealed[0].knowledge,
                });
            }
            _ => return,
        }
        resign(&s, &holders[usize::from(dealer) - 1], deal);
    };
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let err = ceremony(&s, &dealers, &holders, &cheat, &[], 9)
        .err()
        .unwrap();
    // three dealers out, two left, three needed
    assert_eq!(err, DkgError::TooFewDealers { left: 2, needed: 3 });
}

#[test]
fn two_cheaters_of_five_cannot_stop_three_of_five() {
    let holders = parties(&[1, 2, 3, 4, 5], 8);
    let s = session(3, &holders, None, 7);
    let real_of_4 = {
        // dealer 4's deal as the ceremony will make it (same seed, same order)
        let mut r2 = common::rng(1);
        let mut d = None;
        for p in &holders {
            let x = Deal::make(&s, &p.secret, p.index, None, &mut r2).unwrap();
            if p.index == 4 {
                d = Some(x);
            }
        }
        d.unwrap()
    };
    // dealer 1 seals a bad value to holder 2; holder 5 lies about dealer 4
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer == 1 {
            deal.sealed[1].value[7] ^= 0x10;
            resign(&s, &holders[0], deal);
        }
    };
    let lie = false_complaint(&s, &holders[4], &real_of_4);
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let out = ceremony(&s, &dealers, &holders, &cheat, &[lie], 1).unwrap();
    let mut blamed: Vec<_> = out
        .resolution
        .blamed
        .iter()
        .map(|b| b.party.clone())
        .collect();
    blamed.sort_by_key(|p| format!("{p:?}"));
    assert_eq!(blamed, vec![Party::Dealer(1), Party::Holder(5)]);
    assert_eq!(out.resolution.dealers, vec![2, 3, 4]);
    let shares: Vec<_> = out.shares.values().collect();
    assert_eq!(shares.len(), 3);
    let k = rebuild(&shares);
    assert_eq!(bytes(&base(&k)), out.record.key);
}

#[test]
fn three_cheaters_of_five_stop_three_of_five() {
    let holders = parties(&[1, 2, 3, 4, 5], 9);
    let s = session(3, &holders, None, 7);
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer <= 3 {
            let victim = usize::from(dealer % 5);
            deal.sealed[victim].value[3] ^= 0x01;
            resign(&s, &holders[usize::from(dealer) - 1], deal);
        }
    };
    let dealers: Vec<_> = holders.iter().map(|p| (p, None)).collect();
    let err = ceremony(&s, &dealers, &holders, &cheat, &[], 1)
        .err()
        .unwrap();
    assert!(matches!(
        err,
        DkgError::TooFewDealers { left: 2, needed: 3 }
            | DkgError::TooFewHolders { left: 2, needed: 3 }
    ));
}

#[test]
fn a_key_handed_on_to_other_holders_stays_the_same() {
    let old = parties(&[1, 2, 3, 4, 5], 10);
    let first = new_key(3, &old, &no_cheat, &[]).unwrap();
    let k = {
        let v: Vec<_> = first.shares.values().collect();
        rebuild(&[v[0], v[1], v[2]])
    };
    // New holders: two of the old ones (new indices) and three new ones,
    // now 3 of 5 again.
    let new = parties(&[1, 2, 3, 4, 5], 11);
    let s = session(3, &new, Some(first.record.clone()), 8);
    let dealers: Vec<_> = old
        .iter()
        .map(|p| (p, first.shares.get(&p.index)))
        .collect();
    let out = ceremony(&s, &dealers, &new, &no_cheat, &[], 21).unwrap();
    assert_eq!(out.record.key, first.record.key);
    let v: Vec<_> = out.shares.values().collect();
    assert_eq!(rebuild(&[v[0], v[3], v[4]]), k);
    // The old shares are no longer on the new polynomial.
    assert_ne!(
        share_scalar(v[0]),
        share_scalar(first.shares.get(&1).unwrap())
    );
}

#[test]
fn handing_on_needs_only_t_old_dealers_and_blames_a_wrong_constant() {
    let old = parties(&[1, 2, 3, 4, 5], 12);
    let first = new_key(3, &old, &no_cheat, &[]).unwrap();
    let new = parties(&[1, 2, 3, 4], 13);
    // 2 of 4 from now on
    let s = session(2, &new, Some(first.record.clone()), 9);
    // Old holder 5 is offline, old holder 2 deals another secret.
    let cheat = |dealer: u16, deal: &mut Deal| {
        if dealer == 2 {
            deal.commitments[0] = bytes(&base(&Scalar::from(77u64)));
            resign(&s, &old[1], deal);
        }
    };
    let dealers: Vec<_> = old
        .iter()
        .filter(|p| p.index != 5)
        .map(|p| (p, first.shares.get(&p.index)))
        .collect();
    let out = ceremony(&s, &dealers, &new, &cheat, &[], 22).unwrap();
    assert_eq!(
        out.resolution.blamed,
        vec![Blame {
            party: Party::Dealer(2),
            why: Why::WrongConstant
        }]
    );
    assert_eq!(out.resolution.dealers, vec![1, 3, 4]);
    assert_eq!(out.record.key, first.record.key);
    let v: Vec<_> = out.shares.values().collect();
    assert_eq!(v.len(), 4);
    let k = rebuild(&[v[1], v[3]]);
    assert_eq!(bytes(&base(&k)), first.record.key);
}

#[test]
fn a_dealer_cannot_deal_a_share_it_does_not_hold() {
    let old = parties(&[1, 2, 3], 14);
    let first = new_key(2, &old, &no_cheat, &[]).unwrap();
    let new = parties(&[1, 2, 3], 15);
    let s = session(2, &new, Some(first.record.clone()), 10);
    let wrong = first.shares.get(&2).unwrap();
    let err = Deal::make(
        &s,
        &old[0].secret,
        1,
        Some(&share_scalar(wrong)),
        &mut common::rng(1),
    );
    assert_eq!(err.err(), Some(DkgError::WrongShare));
}

#[test]
fn a_record_must_be_confirmed_and_consistent() {
    let holders = parties(&[1, 2, 3, 4, 5], 16);
    let out = new_key(3, &holders, &no_cheat, &[]).unwrap();
    let mut r = out.record.clone();
    r.check().unwrap();
    // one confirmation missing: 4 of 5 is the quorum, the record stands
    r.holders[4].confirmation = None;
    r.check().unwrap();
    // t = 3 confirmations are not enough: two such records of one
    // ceremony could share only cheaters (ADR 0038, quorum)
    r.holders[3].confirmation = None;
    assert_eq!(
        r.check(),
        Err(DkgError::Unconfirmed {
            confirmed: 3,
            needed: 4
        })
    );
    // a public share off the polynomial
    let mut r = out.record.clone();
    r.holders[4].public = bytes(&base(&Scalar::from(5u64)));
    assert!(matches!(r.check(), Err(DkgError::Malformed(_))));
    // a confirmation of another record does not count
    let mut r = out.record.clone();
    r.threshold = 2;
    assert!(r.check().is_err());
    // the JSON form reads back the same
    let json = serde_json::to_string(&out.record).unwrap();
    let back: KeyRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(back, out.record);
    // an address may change: the holder signs a new card, the
    // confirmations stay valid; another address without its card does not
    let mut r = out.record.clone();
    r.holders[0].holder.url = "https://elsewhere".into();
    assert!(matches!(r.check(), Err(DkgError::Malformed(_))));
    r.holders[0].holder = holders[0].secret.public(1, "https://elsewhere");
    r.check().unwrap();
}

#[test]
fn a_sealing_key_the_holder_did_not_sign_is_refused() {
    // the session's author lists a sealing key of its own for holders 1
    // and 2: with it and one more holder it would get t shares
    let holders = parties(&[1, 2, 3, 4, 5], 21);
    let author = common::Party::new(9, 99);
    let mut s = session(3, &holders, None, 22);
    s.check().unwrap();
    for h in s.holders.iter_mut().take(2) {
        h.seal = author.secret.seal_public();
    }
    assert!(matches!(s.check(), Err(DkgError::Malformed(_))));
    for p in &holders {
        assert!(matches!(
            Deal::make(&s, &p.secret, p.index, None, &mut common::rng(2)),
            Err(DkgError::Malformed(_))
        ));
    }
    // a whole card of the author's in place of holder 1 is well formed –
    // another holder – but holder 1's seed is then no party: it deals
    // nothing, opens nothing (its signing key, given by other means, is
    // missing from the list every party prints)
    let mut s = session(3, &holders, None, 23);
    s.holders[0] = author.secret.public(1, "http://author");
    s.check().unwrap();
    assert_eq!(
        Deal::make(&s, &holders[0].secret, 1, None, &mut common::rng(3)).err(),
        Some(DkgError::NotAHolder)
    );
    let deal = Deal::make(&s, &holders[1].secret, 2, None, &mut common::rng(4)).unwrap();
    assert_eq!(
        capita_keyshare::open(&s, &deal, &holders[0].secret, 1, &mut common::rng(5)).err(),
        Some(DkgError::NotAHolder)
    );
}

#[test]
fn two_records_of_one_ceremony_cannot_both_stand_while_fewer_than_t_cheat() {
    use capita_keyshare::quorum;
    assert_eq!(quorum(5, 3), 4);
    assert_eq!(quorum(3, 2), 3);
    assert_eq!(quorum(1, 1), 1);
    assert_eq!(quorum(64, 33), 49);
    for n in 1..=64usize {
        for t in 1..=n {
            let q = quorum(n, t);
            assert!(t <= q && q <= n, "n {n} t {t} q {q}");
            // two sets of q among n holders share at least 2q − n, more
            // than the t − 1 cheaters there may be
            assert!(2 * q > n + t - 1, "n {n} t {t} q {q}");
            // and no smaller quorum would do
            assert!(q == t || 2 * (q - 1) <= n + t - 1, "n {n} t {t} q {q}");
        }
    }
}

#[test]
fn sessions_are_checked() {
    let holders = parties(&[1, 2, 3], 17);
    let mut s = session(4, &holders, None, 1);
    assert!(s.check().is_err());
    s.threshold = 0;
    assert!(s.check().is_err());
    s.threshold = 2;
    s.holders.swap(0, 1);
    assert!(s.check().is_err());
    s.holders.swap(0, 1);
    s.holders[2].sign = s.holders[1].sign;
    assert!(s.check().is_err());
    let mut s = session(2, &holders, None, 1);
    s.holders[0].index = 0;
    assert!(s.check().is_err());
    // a deal of one session does not count in another
    let s1 = session(2, &holders, None, 1);
    let s2 = session(2, &holders, None, 2);
    let d = Deal::make(&s1, &holders[0].secret, 1, None, &mut common::rng(1)).unwrap();
    let res = capita_keyshare::resolve(&s2, &[d], &[]);
    assert_eq!(
        res.err(),
        Some(DkgError::TooFewDealers { left: 0, needed: 2 })
    );
}
