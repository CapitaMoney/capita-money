// SPDX-License-Identifier: AGPL-3.0-only
//! The chat network with many devices in one process (memory transport):
//! direct letters, offline devices and their mailboxes, quota, expiry,
//! forums with keepers, refusals. Only invented test data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

mod common;

use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat_net::forum::topic_of;
use capita_chat_net::host::Store as _;
use capita_chat_net::memory::{subscribers, MemoryNet};
use capita_chat_net::node::{Delivery, Incoming, Via};
use capita_chat_net::{NetError, Refusal, Transport as _};
use common::{host_config, memory_store, next, node_config, quiet, World, DAY};

fn key(n: u8) -> [u8; 32] {
    [n; 32]
}

fn letter(text: &str) -> Letter {
    Letter::new(LetterKind::Other(42), text.as_bytes().to_vec())
}

fn body(i: &Incoming) -> String {
    match i {
        Incoming::Letter { letter, .. } => String::from_utf8(letter.body.clone()).unwrap(),
        Incoming::Post { post, .. } => post.post.text.clone(),
    }
}

#[tokio::test]
async fn a_letter_goes_directly_to_a_device_that_is_online() {
    let w = World::new();
    let net = MemoryNet::new();
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), None, node_config());

    let sent = a.send(&b.reach(), &letter("hello")).await.unwrap();
    assert_eq!(sent, Delivery::Direct);
    let got = next(&mut brx, 5).await.unwrap();
    assert_eq!(body(&got), "hello");
    let Incoming::Letter { via, id, .. } = got else {
        panic!("a letter")
    };
    assert_eq!(via, Via::Direct(alice.account));
    assert_eq!(id, letter("hello").id());

    // The same letter again is not handed over twice.
    a.send(&b.reach(), &letter("hello")).await.unwrap();
    assert!(quiet(&mut brx, 200).await);
}

#[tokio::test]
async fn an_offline_device_finds_its_letters_in_the_mailbox_and_they_are_deleted() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();
    let bob_box = bob.chat_key();
    assert!(host.store().registration(&bob_box).is_some());

    net.set_online(&key(2), false);
    for t in ["one", "two", "three"] {
        let d = a.send(&b.reach(), &letter(t)).await.unwrap();
        assert_eq!(d, Delivery::Mailbox(key(9)));
    }
    assert_eq!(host.store().list(&bob_box, 0, 10).len(), 3);
    // What the mailbox holds is sealed: none of the text is in it.
    for item in host.store().list(&bob_box, 0, 10) {
        assert!(!item.sealed.windows(3).any(|x| x == b"one" || x == b"two"));
    }

    net.set_online(&key(2), true);
    assert_eq!(b.fetch().await.unwrap(), 3);
    let mut got = Vec::new();
    for _ in 0..3 {
        let m = next(&mut brx, 5).await.unwrap();
        let Incoming::Letter { via, .. } = &m else {
            panic!("a letter")
        };
        assert_eq!(*via, Via::Mailbox(key(9)));
        got.push(body(&m));
    }
    got.sort();
    assert_eq!(got, ["one", "three", "two"]);
    // Delete after fetch.
    assert!(host.store().list(&bob_box, 0, 10).is_empty());
    assert_eq!(b.fetch().await.unwrap(), 0);
}

#[tokio::test]
async fn one_letter_to_a_group_reaches_each_member_its_own_way() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let carol = w.member(3, Some(3));
    let dave = w.member(4, Some(4));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), None, node_config());
    let (c, mut crx) = w.node(
        &carol,
        net.transport(key(3)),
        Some(host.hop()),
        node_config(),
    );
    let (d, _drx) = w.node(&dave, net.transport(key(4)), None, node_config());
    c.register().await.unwrap();
    net.set_online(&key(3), false);
    net.set_online(&key(4), false);

    let out = a
        .send_many(&[b.reach(), c.reach(), d.reach()], &letter("to all"))
        .await;
    assert_eq!(out[0], Ok(Delivery::Direct));
    assert_eq!(out[1], Ok(Delivery::Mailbox(key(9))));
    assert!(out[2].as_ref().unwrap_err().is_unreachable());
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "to all");

    net.set_online(&key(3), true);
    assert_eq!(c.fetch().await.unwrap(), 1);
    assert_eq!(body(&next(&mut crx, 5).await.unwrap()), "to all");
}

#[tokio::test]
async fn a_letter_sent_twice_by_two_ways_arrives_once() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();

    let l = letter("once");
    let sealed = l.seal(&b.reach().reach.box_key).unwrap();
    let status = a
        .deposit(&host.hop(), l.id(), vec![(bob.chat_key(), sealed)])
        .await
        .unwrap();
    assert_eq!(status, vec![None]);
    a.send(&b.reach(), &l).await.unwrap();
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "once");
    assert_eq!(b.fetch().await.unwrap(), 0, "the copy in the box is old");
    assert!(quiet(&mut brx, 200).await);
    assert!(host.store().list(&bob.chat_key(), 0, 10).is_empty());
}

#[tokio::test]
async fn the_daily_quota_holds_directly_and_at_the_mailbox() {
    let w = World::new();
    let net = MemoryNet::new();
    let mut hc = host_config();
    hc.limits.messages_per_day = 2;
    let host = w.host(net.transport(key(9)), memory_store(), hc).await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let carol = w.member(3, Some(3));
    let mut nc = node_config();
    nc.limits.messages_per_day = 2;
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, _brx) = w.node(&bob, net.transport(key(2)), None, nc.clone());
    let (c, _crx) = w.node(&carol, net.transport(key(3)), Some(host.hop()), nc);
    c.register().await.unwrap();

    a.send(&b.reach(), &letter("1")).await.unwrap();
    a.send(&b.reach(), &letter("2")).await.unwrap();
    assert_eq!(
        a.send(&b.reach(), &letter("3")).await,
        Err(NetError::Refused(Refusal::Quota))
    );

    net.set_online(&key(3), false);
    let to_box = |t: &str| {
        let l = letter(t);
        (
            l.id(),
            vec![(carol.chat_key(), l.seal(&carol.box_key.public()).unwrap())],
        )
    };
    let mut st = Vec::new();
    for t in ["a", "b", "c"] {
        let (id, items) = to_box(t);
        st.push(a.deposit(&host.hop(), id, items).await);
    }
    assert_eq!(st[0], Ok(vec![None]));
    assert_eq!(st[1], Ok(vec![None]));
    assert_eq!(st[2], Err(NetError::Refused(Refusal::Quota)));
    // The same letter again is not counted twice.
    let (id, items) = to_box("a");
    assert_eq!(a.deposit(&host.hop(), id, items).await, Ok(vec![None]));

    // A new day, a new quota.
    w.advance(DAY);
    assert_eq!(a.send(&b.reach(), &letter("4")).await, Ok(Delivery::Direct));
}

#[tokio::test]
async fn a_full_box_takes_no_more_and_too_long_letters_are_refused() {
    let w = World::new();
    let net = MemoryNet::new();
    let mut hc = host_config();
    hc.item_bytes = 4096;
    hc.box_bytes = 4096 * 4;
    let host = w.host(net.transport(key(9)), memory_store(), hc).await;
    let bob = w.member(2, Some(2));
    let (b, _brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();
    let boxk = bob.box_key.public();
    // Letters of about 3.6 KiB sealed: four fit into the box of 16 KiB.
    let alice = w.member(1, Some(1));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let mut st = Vec::new();
    for (n, tag) in [(3500, 1), (3500, 2), (5000, 3)] {
        let l = Letter::new(LetterKind::Other(42), vec![tag; n]);
        let r = a
            .deposit(
                &host.hop(),
                l.id(),
                vec![(bob.chat_key(), l.seal(&boxk).unwrap())],
            )
            .await
            .unwrap();
        st.extend(r);
    }
    // One sender fills at most a quarter of a box a day.
    assert_eq!(
        st,
        vec![None, Some(Refusal::BoxFull), Some(Refusal::TooLarge)]
    );
    // Others still get in, until the box is full.
    let mut st = Vec::new();
    for m in 3u8..=6 {
        let other = w.member(m, Some(m));
        let (o, _orx) = w.node(&other, net.transport(key(m)), None, node_config());
        let l = Letter::new(LetterKind::Other(42), vec![m; 3500]);
        st.extend(
            o.deposit(
                &host.hop(),
                l.id(),
                vec![(bob.chat_key(), l.seal(&boxk).unwrap())],
            )
            .await
            .unwrap(),
        );
    }
    assert_eq!(st, vec![None, None, None, Some(Refusal::BoxFull)]);
    let l = letter("nobody");
    let st = a
        .deposit(&host.hop(), l.id(), vec![([5; 32], l.seal(&boxk).unwrap())])
        .await
        .unwrap();
    assert_eq!(st, vec![Some(Refusal::UnknownBox)]);
}

#[tokio::test]
async fn letters_and_boxes_expire() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, _brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();
    net.set_online(&key(2), false);
    a.send(&b.reach(), &letter("old")).await.unwrap();
    w.advance(13 * DAY);
    assert_eq!(host.sweep(), (0, 0), "kept 14 days");
    w.advance(DAY + 1);
    assert_eq!(host.sweep().0, 1);
    assert!(host.store().list(&bob.chat_key(), 0, 10).is_empty());
    assert!(host.store().registration(&bob.chat_key()).is_some());
    // The box ends with the reach card (30 days).
    w.advance(17 * DAY);
    host.sweep();
    assert!(host.store().registration(&bob.chat_key()).is_none());
}

#[tokio::test]
async fn who_may_keep_a_box() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let other = w
        .host(net.transport(key(8)), memory_store(), host_config())
        .await;

    // A posting ban still receives (ladder step 2).
    let muted = w.member(1, Some(1));
    w.update(&muted.account, |i| {
        i.posting_ban_until = Some(w.today() + 5)
    });
    let (m, _mrx) = w.node(
        &muted,
        net.transport(key(1)),
        Some(host.hop()),
        node_config(),
    );
    m.register().await.unwrap();

    // A social ban does not.
    let banned = w.member(2, Some(2));
    w.update(&banned.account, |i| {
        i.social_ban_until = Some(w.today() + 5)
    });
    let (s, _srx) = w.node(
        &banned,
        net.transport(key(2)),
        Some(host.hop()),
        node_config(),
    );
    assert_eq!(s.register().await, Err(NetError::Refused(Refusal::Denied)));

    // A box at another mailbox is that mailbox's business.
    let carol = w.member(3, Some(3));
    let (c, _crx) = w.node(
        &carol,
        net.transport(key(3)),
        Some(other.hop()),
        node_config(),
    );
    c.register().await.unwrap();
    assert_eq!(host.store().box_count(), 1);
    assert_eq!(other.store().box_count(), 1);
}

#[tokio::test]
async fn devices_that_are_not_capita_accounts_get_nowhere() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let bob = w.member(2, Some(2));
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();

    // Not on the chain at all: refused at hello.
    let eve = w.stranger(66);
    let (e, _erx) = w.node(&eve, net.transport(key(66)), None, node_config());
    let r = e.send(&b.reach(), &letter("spam")).await;
    assert!(
        matches!(
            r,
            Err(NetError::Refused(Refusal::Identity | Refusal::Denied))
        ),
        "{r:?}"
    );
    assert!(quiet(&mut brx, 200).await);

    // Closed on the chain: neither directly nor by the mailbox.
    let ghost = w.member(67, None);
    w.update(&ghost.account, |i| i.active = false);
    let (g, _grx) = w.node(&ghost, net.transport(key(67)), None, node_config());
    let r = g.send(&b.reach(), &letter("spam")).await;
    assert!(matches!(r, Err(NetError::Refused(_))), "{r:?}");
    assert!(quiet(&mut brx, 200).await);
    net.set_online(&key(2), false);
    let r = g
        .deposit(&host.hop(), [1; 32], vec![(bob.chat_key(), vec![0; 300])])
        .await;
    assert!(matches!(r, Err(NetError::Refused(_))), "{r:?}");
    assert!(host.store().list(&bob.chat_key(), 0, 10).is_empty());
}

/// Task 2.72: who is not verified writes, a little, and to no minor.
#[tokio::test]
async fn unverified_people_have_a_small_quota_and_reach_no_minor() {
    let w = World::new();
    let net = MemoryNet::new();
    let mut hc = host_config();
    hc.limits.unverified_messages_per_day = 2;
    let host = w.host(net.transport(key(9)), memory_store(), hc).await;
    let mut nc = node_config();
    nc.limits.unverified_messages_per_day = 2;
    let dora = w.member(1, None);
    let bob = w.member(2, Some(2));
    let kim = w.member(3, Some(3));
    w.update(&kim.account, |i| i.minor = true);
    let (d, _drx) = w.node(&dora, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), nc.clone());
    let (k, mut krx) = w.node(&kim, net.transport(key(3)), Some(host.hop()), nc);
    b.register().await.unwrap();
    k.register().await.unwrap();

    d.send(&b.reach(), &letter("1")).await.unwrap();
    d.send(&b.reach(), &letter("2")).await.unwrap();
    assert_eq!(
        d.send(&b.reach(), &letter("3")).await,
        Err(NetError::Refused(Refusal::Quota))
    );
    for _ in 0..2 {
        assert!(next(&mut brx, 5).await.is_some());
    }

    // Kim's phone and Kim's box take nothing of hers, Bob's box does.
    let r = d.send(&k.reach(), &letter("psst")).await;
    assert!(
        matches!(r, Err(NetError::Refused(Refusal::Denied))),
        "{r:?}"
    );
    assert!(quiet(&mut krx, 200).await);
    let l = letter("both");
    let to = |m: &common::Member| (m.chat_key(), l.seal(&m.box_key.public()).unwrap());
    let st = d
        .deposit(&host.hop(), l.id(), vec![to(&kim), to(&bob)])
        .await;
    assert_eq!(st, Ok(vec![Some(Refusal::Denied), None]));
    // Kim's friends who are verified do.
    b.send(&k.reach(), &letter("hello Kim")).await.unwrap();
    assert_eq!(body(&next(&mut krx, 5).await.unwrap()), "hello Kim");

    // The mailbox counts too: a second one, not a third, new letters or not.
    for (text, right) in [("x", true), ("y", false)] {
        let l = letter(text);
        let sealed = l.seal(&bob.box_key.public()).unwrap();
        let r = d
            .deposit(&host.hop(), l.id(), vec![(bob.chat_key(), sealed)])
            .await;
        let wanted = if right {
            Ok(vec![None])
        } else {
            Err(NetError::Refused(Refusal::Quota))
        };
        assert_eq!(r, wanted);
    }
    // A chat key more is no quota more: the account counts.
    let r = d.follow([42; 32], &[host.hop()], None).await;
    assert!(r.is_ok(), "reading stays free");
}

/// Task 2.72: throwaway accounts never close a box, or a host, to members.
#[tokio::test]
async fn throwaway_accounts_fill_neither_a_box_nor_a_host() {
    let w = World::new();
    let net = MemoryNet::new();
    let mut hc = host_config();
    hc.item_bytes = 4096;
    hc.box_bytes = 4096 * 16;
    hc.max_boxes = 6;
    hc.unverified_boxes = 1;
    let host = w.host(net.transport(key(9)), memory_store(), hc).await;
    let bob = w.member(2, Some(2));
    let (b, _brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();
    let to_bob = |tag: u8| {
        let l = Letter::new(LetterKind::Other(42), vec![tag; 3500]);
        let sealed = l.seal(&bob.box_key.public()).unwrap();
        (l.id(), vec![(bob.chat_key(), sealed)])
    };
    // One letter each, and all of them together half the box.
    let mut st = Vec::new();
    for m in 100u8..112 {
        let dora = w.member(m, None);
        let (d, _drx) = w.node(&dora, net.transport(key(m)), None, node_config());
        for tag in [m, m + 100] {
            let (id, items) = to_bob(tag);
            st.extend(d.deposit(&host.hop(), id, items).await.unwrap());
        }
    }
    let left = st.iter().filter(|s| s.is_none()).count();
    assert_eq!(st[1], Some(Refusal::BoxFull), "the second of the first");
    assert!((7..=9).contains(&left), "{left}");
    let alice = w.member(1, Some(1));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (id, items) = to_bob(1);
    assert_eq!(a.deposit(&host.hop(), id, items).await, Ok(vec![None]));

    // Boxes: half of the host's, so members always find one.
    for m in 120u8..126 {
        let dora = w.member(m, None);
        let (d, _drx) = w.node(
            &dora,
            net.transport(key(m)),
            Some(host.hop()),
            node_config(),
        );
        let _ = d.register().await;
    }
    assert_eq!(host.store().box_count(), 3);
    let carol = w.member(3, Some(3));
    let (c, _crx) = w.node(
        &carol,
        net.transport(key(3)),
        Some(host.hop()),
        node_config(),
    );
    c.register().await.unwrap();
}

#[tokio::test]
async fn a_letter_that_cannot_be_opened_is_refused_or_dropped() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();

    // Sealed for another key, left in Bob's box.
    let wrong = BoxKey::generate().unwrap();
    let l = letter("not for bob");
    net.set_online(&key(2), false);
    a.deposit(
        &host.hop(),
        l.id(),
        vec![(bob.chat_key(), l.seal(&wrong.public()).unwrap())],
    )
    .await
    .unwrap();
    net.set_online(&key(2), true);
    assert_eq!(b.fetch().await.unwrap(), 0);
    assert!(quiet(&mut brx, 200).await);
    assert!(
        host.store().list(&bob.chat_key(), 0, 10).is_empty(),
        "acknowledged and gone"
    );
}

#[tokio::test]
async fn a_device_looks_up_where_another_waits() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, _brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
    b.register().await.unwrap();
    let found = a.lookup(&host.hop(), bob.chat_key()).await.unwrap();
    assert_eq!(found, b.reach());
    a.checker().reach(&bob.chat_key(), &found).unwrap();
    assert!(a.lookup(&host.hop(), [3; 32]).await.is_err());
}

#[tokio::test]
async fn forum_posts_spread_and_late_readers_catch_up_from_the_keeper() {
    let w = World::new();
    let net = MemoryNet::new();
    let host = w
        .host(net.transport(key(9)), memory_store(), host_config())
        .await;
    let forum = [42; 32];
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let carol = w.member(3, Some(3));
    let (a, mut arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), None, node_config());
    let keepers = [host.hop()];
    a.follow(forum, &keepers, None).await.unwrap();
    b.follow(forum, &keepers, None).await.unwrap();
    assert!(subscribers(&net, &topic_of(&forum)).contains(&key(9)));

    let p = w.post(&alice, forum, "first post");
    let id = a.publish(&p).await.unwrap();
    let got = next(&mut brx, 5).await.unwrap();
    let Incoming::Post {
        forum: f,
        id: gid,
        writer,
        ..
    } = &got
    else {
        panic!("a post")
    };
    assert_eq!((*f, *gid, writer.account), (forum, id, alice.account));
    assert!(quiet(&mut arx, 200).await, "no echo to the writer");

    // Carol was not there; the keeper has it.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (c, mut crx) = w.node(&carol, net.transport(key(3)), None, node_config());
    assert_eq!(c.follow(forum, &keepers, None).await.unwrap(), 1);
    assert_eq!(body(&next(&mut crx, 5).await.unwrap()), "first post");
}

#[tokio::test]
async fn the_post_quota_and_bad_posts() {
    let w = World::new();
    let net = MemoryNet::new();
    let forum = [42; 32];
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let mut nc = node_config();
    nc.limits.posts_per_day = 2;
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, nc.clone());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), None, nc);
    a.follow(forum, &[], None).await.unwrap();
    b.follow(forum, &[], None).await.unwrap();
    a.publish(&w.post(&alice, forum, "1")).await.unwrap();
    a.publish(&w.post(&alice, forum, "2")).await.unwrap();
    assert!(a.publish(&w.post(&alice, forum, "3")).await.is_err());
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "1");
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "2");

    // A neighbour sending posts that cannot hold is struck three times.
    let rogue = net.transport(key(77));
    let topic = rogue.join(topic_of(&forum), vec![]).await.unwrap();
    let mut forged = w.post(&alice, forum, "forged");
    forged.post.text = "changed after signing".into();
    for _ in 0..3 {
        topic.send.send(forged.to_bytes().unwrap()).await.unwrap();
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(b.strikes(&key(77)), 3);
    assert!(quiet(&mut brx, 100).await);
    // A post of another forum is not shown either.
    topic
        .send
        .send(w.post(&alice, [43; 32], "elsewhere").to_bytes().unwrap())
        .await
        .unwrap();
    assert!(quiet(&mut brx, 200).await);
}

#[tokio::test]
async fn a_mailbox_on_disk_keeps_its_letters_over_a_restart() {
    use capita_chat_net::store_fs::FsStore;
    let dir = std::env::temp_dir().join(format!("capita-chat-net-fs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let w = World::new();
    let net = MemoryNet::new();
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let forum = [42; 32];
    {
        let host = w
            .host(
                net.transport(key(9)),
                FsStore::open(&dir).unwrap(),
                host_config(),
            )
            .await;
        let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
        let (b, _brx) = w.node(&bob, net.transport(key(2)), Some(host.hop()), node_config());
        b.register().await.unwrap();
        a.follow(forum, &[host.hop()], None).await.unwrap();
        a.publish(&w.post(&alice, forum, "kept")).await.unwrap();
        net.set_online(&key(2), false);
        a.send(&b.reach(), &letter("on disk")).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        host.shutdown().await;
        net.set_online(&key(9), false);
    }
    let store = FsStore::open(&dir).unwrap();
    assert!(store.registration(&bob.chat_key()).is_some());
    assert_eq!(store.list(&bob.chat_key(), 0, 10).len(), 1);
    assert_eq!(store.forums(), vec![forum]);
    assert_eq!(store.posts_since(&forum, 0).len(), 1);

    let net2 = MemoryNet::new();
    let host = w.host(net2.transport(key(9)), store, host_config()).await;
    let (b, mut brx) = w.node(
        &bob,
        net2.transport(key(2)),
        Some(host.hop()),
        node_config(),
    );
    assert_eq!(b.fetch().await.unwrap(), 1);
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "on disk");
    assert!(host.store().list(&bob.chat_key(), 0, 10).is_empty());
    let left = std::fs::read_dir(
        dir.join("boxes").join(
            bob.chat_key()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        ),
    )
    .unwrap()
    .count();
    assert_eq!(left, 1, "only the registration is left on disk");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn after_unfollow_no_post_of_the_forum_comes_in() {
    let w = World::new();
    let net = MemoryNet::new();
    let forum = [43; 32];
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, net.transport(key(1)), None, node_config());
    let (b, mut brx) = w.node(&bob, net.transport(key(2)), None, node_config());
    a.follow(forum, &[], None).await.unwrap();
    b.follow(forum, &[], None).await.unwrap();
    a.publish(&w.post(&alice, forum, "before")).await.unwrap();
    assert_eq!(body(&next(&mut brx, 5).await.unwrap()), "before");
    b.unfollow(&forum);
    a.publish(&w.post(&alice, forum, "after")).await.unwrap();
    assert!(quiet(&mut brx, 300).await, "bob left the forum");
    assert!(b.publish(&w.post(&bob, forum, "x")).await.is_err());
}

/// Review of task 2.72: the letter id is only what the sender says. New
/// letters under an old id, or one id for ever more boxes, count as new ones.
#[tokio::test]
async fn an_old_letter_id_is_no_way_past_the_quota() {
    let w = World::new();
    let net = MemoryNet::new();
    let mut hc = host_config();
    hc.limits.unverified_messages_per_day = 3;
    hc.room_members = 2;
    let host = w.host(net.transport(key(9)), memory_store(), hc).await;
    let dora = w.member(1, None);
    let (d, _drx) = w.node(&dora, net.transport(key(1)), None, node_config());
    let mut nodes = Vec::new();
    let mut boxes = Vec::new();
    for seed in 2..7 {
        let m = w.member(seed, Some(seed));
        let (b, rx) = w.node(
            &m,
            net.transport(key(seed)),
            Some(host.hop()),
            node_config(),
        );
        b.register().await.unwrap();
        boxes.push(m);
        nodes.push((b, rx));
    }
    let l = letter("room");
    let hop = host.hop();
    let put = async |m: &common::Member| {
        let sealed = l.seal(&m.box_key.public()).unwrap();
        d.deposit(&hop, l.id(), vec![(m.chat_key(), sealed)])
            .await
            .map(|s| s[0])
    };
    // A room's message to two counts once; still lying there it is free.
    for m in [&boxes[0], &boxes[1], &boxes[0]] {
        assert_eq!(put(m).await, Ok(None));
    }
    // Fetched, and the same id again: counted again.
    let (b, rx) = &mut nodes[0];
    b.fetch().await.unwrap();
    assert!(next(rx, 5).await.is_some());
    assert_eq!(host.store().box_bytes(&boxes[0].chat_key()), 0);
    assert_eq!(put(&boxes[0]).await, Ok(None));
    // More boxes than a room has phones: once more.
    assert_eq!(put(&boxes[2]).await, Ok(None));
    assert_eq!(put(&boxes[3]).await, Ok(None));
    assert_eq!(put(&boxes[4]).await, Err(NetError::Refused(Refusal::Quota)));
}
