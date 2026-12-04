// Capita Money – capita-keyshare-service tests: ceremonies through the
// board, and what the board refuses.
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

use std::collections::BTreeMap;

use capita_keyshare::{KeyRecord, KeyShare, Session, ThresholdKey};
use capita_keyshare_service::board::{
    Board, Complaints, Confirmation, Opening, Post, Refusal, MAX_BOARDS,
};
use capita_person_key::{KeyService, LocalKey};
use common::{ceremony, holders, plan, secret, MemHolders, START};

fn ignore(_: &capita_keyshare::BadAnswer) {}

fn new_session(tag: u8) -> Session {
    Session {
        id: [tag; 32],
        threshold: 3,
        holders: holders(tag, 5),
        from: None,
    }
}

/// Shares are not `Clone` (secrets); the tests copy them on purpose.
fn copy(shares: &BTreeMap<u16, KeyShare>) -> BTreeMap<u16, KeyShare> {
    shares
        .iter()
        .map(|(i, s)| (*i, KeyShare::from_hex(s.index, &s.to_hex()).unwrap()))
        .collect()
}

fn evaluate(record: &KeyRecord, shares: BTreeMap<u16, KeyShare>, input: &[u8]) -> [u8; 64] {
    let client = [42u8; 32];
    let key = ed25519_dalek::SigningKey::from_bytes(&client)
        .verifying_key()
        .to_bytes();
    let holders = MemHolders::new(shares, record.clone(), key);
    ThresholdKey::new(record.clone(), &client, holders, ignore)
        .unwrap()
        .evaluate(input)
        .unwrap()
}

#[test]
fn three_of_five_make_a_key_through_the_board() {
    let p = plan(new_session(1), 100_000);
    let parties = (1..=5).map(|i| (secret(1, i), None, i == 1)).collect();
    let done: Vec<_> = ceremony(&p, parties)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    let record = &done[0].record.clone();
    for d in &done {
        assert_eq!(d.record, *record, "everybody reads the same board");
        assert!(d.blamed.is_empty());
        assert!(d.unconfirmed.is_empty());
        assert!(d.share.as_ref().unwrap().fits(record));
    }
    assert_eq!(record.active().len(), 5);
    let mut shares: BTreeMap<u16, KeyShare> = done
        .into_iter()
        .map(|d| {
            let s = d.share.unwrap();
            (s.index, s)
        })
        .collect();
    let all = evaluate(record, copy(&shares), b"anna 1974-08-12");
    // two holders gone: the same value from the other three
    shares.remove(&2);
    shares.remove(&5);
    assert_eq!(evaluate(record, copy(&shares), b"anna 1974-08-12"), all);
    shares.remove(&1);
    let client = [42u8; 32];
    let key = ed25519_dalek::SigningKey::from_bytes(&client)
        .verifying_key()
        .to_bytes();
    let two = ThresholdKey::new(
        record.clone(),
        &client,
        MemHolders::new(shares, record.clone(), key),
        ignore,
    )
    .unwrap();
    assert!(
        two.evaluate(b"anna 1974-08-12").is_err(),
        "two of five are not enough"
    );
}

#[test]
fn the_alpha_secret_handed_on_gives_the_same_person_keys() {
    let alpha = [9u8; 32];
    let mover = secret(7, 1);
    let scalar = capita_keyshare::eval::scalar_of_local_secret(&alpha).unwrap();
    let (whole, whole_share) = KeyRecord::whole(&scalar, &mover, "http://identity");
    let session = Session {
        id: [2; 32],
        threshold: 3,
        holders: holders(2, 5),
        from: Some(whole.clone()),
    };
    let p = plan(session, 100_000);
    let mut parties: Vec<_> = (1..=5).map(|i| (secret(2, i), None, i == 1)).collect();
    parties.push((mover, Some(whole_share), false));
    let done: Vec<_> = ceremony(&p, parties)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    let record = done[0].record.clone();
    assert_eq!(record.key, whole.key, "the key stays the same");
    assert_eq!(record.key_id(), whole.key_id());
    assert!(done[5].share.is_none(), "the old holder takes no new share");
    let shares: BTreeMap<u16, KeyShare> = done
        .into_iter()
        .filter_map(|d| d.share.map(|s| (s.index, s)))
        .collect();
    assert_eq!(shares.len(), 5);
    let local = LocalKey::from_secret(&alpha).unwrap();
    for input in [&b"anna 1974-08-12"[..], b"", b"\x00\x01"] {
        assert_eq!(
            evaluate(&record, copy(&shares), input),
            local.evaluate(input).unwrap(),
            "same person keys as the one service had"
        );
    }
}

#[test]
fn an_absent_holder_is_waited_for_and_the_key_stands_without_it() {
    let p = plan(new_session(3), 300);
    let parties = (1..=4).map(|i| (secret(3, i), None, i == 1)).collect();
    let done: Vec<_> = ceremony(&p, parties)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    let record = &done[0].record;
    assert_eq!(record.holders.len(), 5, "its share exists, sealed to it");
    assert_eq!(done[0].unconfirmed, vec![5], "but it is not asked");
    assert_eq!(record.active().len(), 4);
    for d in &done {
        assert_eq!(d.record, *record);
    }
}

#[test]
fn three_absent_of_five_make_no_key() {
    let p = plan(new_session(4), 200);
    let parties = (1..=2).map(|i| (secret(4, i), None, i == 1)).collect();
    for r in ceremony(&p, parties) {
        assert!(r.is_err());
    }
}

#[test]
fn only_parties_with_what_they_need_take_part() {
    let p = plan(new_session(5), 100);
    // a stranger
    let r = ceremony(&p, vec![(secret(99, 1), None, false)]);
    assert!(r[0].as_ref().unwrap_err().contains("no party"));
    // an old share in a new key
    let alpha = capita_keyshare::eval::scalar_of_local_secret(&[9u8; 32]).unwrap();
    let (_, share) = KeyRecord::whole(&alpha, &secret(5, 1), "x");
    let r = ceremony(&p, vec![(secret(5, 1), Some(share), true)]);
    assert!(r[0].as_ref().unwrap_err().contains("old share"));
    // handing on without the old share
    let mover = secret(7, 1);
    let (whole, _) = KeyRecord::whole(&alpha, &mover, "x");
    let mut s = new_session(5);
    s.from = Some(whole);
    let r = ceremony(&plan(s, 100), vec![(mover, None, false)]);
    assert!(r[0].as_ref().unwrap_err().contains("old share"));
}

#[test]
fn the_board_refuses_what_it_must() {
    let s = new_session(6);
    let host = s.holders[0].clone();
    let me = secret(6, 1);
    let p = plan(s.clone(), 100);
    let id = p.id();
    let mut board = Board::new(host);
    let opening = Opening {
        plan: p.clone(),
        signature: me.sign(&id),
    };
    // only the hosting holder opens it
    let other = Opening {
        plan: p.clone(),
        signature: secret(6, 2).sign(&id),
    };
    assert_eq!(board.open(&other, START), Err(Refusal::NotOwn));
    assert_eq!(board.open(&opening, START + 100), Err(Refusal::Late));
    assert_eq!(board.open(&opening, START), Ok(id));
    assert_eq!(
        board.open(&opening, START + 1),
        Ok(id),
        "again: nothing changes"
    );
    assert_eq!(
        board.post(
            &[0; 32],
            Post::Confirm(Confirmation {
                holder: 1,
                record: [0; 32],
                signature: [0; 64]
            }),
            START
        ),
        Err(Refusal::Unknown)
    );

    // deals: by a dealer, first one counts, closed at the deadline
    let mut rng = rand_core::OsRng;
    let deal = capita_keyshare::Deal::make(&s, &me, 1, None, &mut rng).unwrap();
    // a signed deal of another shape (it would fill the board)
    let mut fat = deal.clone();
    fat.sealed.extend(deal.sealed.iter().cloned());
    fat.signature = me.sign(&fat.digest(&s.context()));
    assert!(matches!(
        board.post(&id, Post::Deal(fat), START),
        Err(Refusal::Malformed(_))
    ));
    let mut forged = deal.clone();
    forged.dealer = 2;
    assert_eq!(
        board.post(&id, Post::Deal(forged), START),
        Err(Refusal::Signature)
    );
    assert_eq!(board.post(&id, Post::Deal(deal.clone()), START), Ok(()));
    assert_eq!(
        board.post(&id, Post::Deal(deal), START),
        Ok(()),
        "the same again"
    );
    let second = capita_keyshare::Deal::make(&s, &me, 1, None, &mut rng).unwrap();
    assert_eq!(
        board.post(&id, Post::Deal(second), START),
        Err(Refusal::Taken)
    );
    let late = capita_keyshare::Deal::make(&s, &secret(6, 3), 3, None, &mut rng).unwrap();
    assert_eq!(
        board.post(&id, Post::Deal(late), START + 100),
        Err(Refusal::Late)
    );

    // complaints: signed by the holder, only its own
    let list = Complaints::signed(&p, &secret(6, 2), 2, vec![]);
    let mut wrong = list.clone();
    wrong.holder = 3;
    assert_eq!(
        board.post(&id, Post::Complaints(wrong), START + 150),
        Err(Refusal::Signature)
    );
    assert_eq!(board.post(&id, Post::Complaints(list), START + 150), Ok(()));
    let foreign = capita_keyshare::Complaint {
        from: 4,
        against: 1,
        key: [0; 32],
        proof: [0; 64],
        signature: [0; 64],
    };
    let list = Complaints::signed(&p, &secret(6, 3), 3, vec![foreign]);
    assert_eq!(
        board.post(&id, Post::Complaints(list), START + 150),
        Err(Refusal::Signature)
    );
    let list = Complaints::signed(&p, &secret(6, 3), 3, vec![]);
    assert_eq!(
        board.post(&id, Post::Complaints(list), START + 200),
        Err(Refusal::Late)
    );

    // confirmations: signed by the holder
    let message = capita_keyshare::group::hash32("confirm", &[&[5u8; 32]]);
    let c = Confirmation {
        holder: 4,
        record: [5; 32],
        signature: secret(6, 4).sign(&message),
    };
    let mut bad = c.clone();
    bad.holder = 5;
    assert_eq!(
        board.post(&id, Post::Confirm(bad), START + 250),
        Err(Refusal::Signature)
    );
    assert_eq!(
        board.post(&id, Post::Confirm(c.clone()), START + 250),
        Ok(())
    );
    assert_eq!(
        board.post(&id, Post::Confirm(c), START + 300),
        Err(Refusal::Late)
    );

    let view = board.view(&id, START + 300).unwrap();
    assert_eq!(
        (
            view.deals.len(),
            view.complaints.len(),
            view.confirmations.len()
        ),
        (1, 1, 1)
    );
    assert_eq!(view.now, START + 300);

    // at most a few boards, the old ones go
    for n in 1..MAX_BOARDS {
        let mut q = p.clone();
        q.deal_by += u64::try_from(n).unwrap();
        let o = Opening {
            signature: me.sign(&q.id()),
            plan: q,
        };
        assert!(board.open(&o, START).is_ok());
    }
    let mut q = p.clone();
    q.deal_by += 50;
    let o = Opening {
        signature: me.sign(&q.id()),
        plan: q.clone(),
    };
    assert_eq!(board.open(&o, START), Err(Refusal::Full));
    // a ceremony longer than a week
    let mut long = p.clone();
    long.confirm_by = START + 8 * 86_400;
    let o2 = Opening {
        signature: me.sign(&long.id()),
        plan: long,
    };
    assert!(matches!(board.open(&o2, START), Err(Refusal::Malformed(_))));
    // a day after the last deadline the boards are gone
    let mut later = q;
    let t = START + 300 + 86_400 + 1;
    later.deal_by = t + 10;
    later.complain_by = t + 20;
    later.confirm_by = t + 30;
    let o3 = Opening {
        signature: me.sign(&later.id()),
        plan: later,
    };
    assert!(board.open(&o3, t).is_ok());
    assert!(board.view(&id, t).is_none());
}
