// SPDX-License-Identifier: AGPL-3.0-only
//! The chat network on real iroh endpoints in one process, with a local
//! relay: relay-only devices (what a browser has), direct paths without a
//! relay, an offline phone and its mailbox over a restart, several peers at
//! once, forum gossip only among members. Only invented test data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

mod common;

use std::time::Duration;

use capita_chat::seal::{Letter, LetterKind};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::node::{Delivery, Incoming, Via};
use capita_chat_net::{Connection as _, GOSSIP_ALPN};
use common::{host_config, memory_store, next, node_config, World};
use iroh::{RelayMap, RelayMode};

async fn device(relay: Option<&RelayMap>, secret: u8, direct: bool) -> IrohTransport {
    let config = IrohConfig {
        secret: [secret; 32],
        direct,
        publish_direct: direct,
        bind: if direct {
            vec!["127.0.0.1:0".parse().unwrap()]
        } else {
            Vec::new()
        },
        insecure_relay_tls: true,
        ..IrohConfig::default()
    };
    let mode = relay.map_or(RelayMode::Disabled, |m| RelayMode::Custom(m.clone()));
    let t = IrohTransport::bind_with(config, mode).await.unwrap();
    if relay.is_some() {
        assert!(t.online(Duration::from_secs(10)).await, "relay not reached");
    }
    t
}

fn letter(text: &str) -> Letter {
    Letter::new(LetterKind::Other(42), text.as_bytes().to_vec())
}

fn text(i: &Incoming) -> String {
    match i {
        Incoming::Letter { letter, .. } => String::from_utf8(letter.body.clone()).unwrap(),
        Incoming::Post { post, .. } => post.post.text.clone(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_talk_through_the_relay_only() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(
        &alice,
        device(Some(&map), 11, false).await,
        None,
        node_config(),
    );
    let (b, mut brx) = w.node(
        &bob,
        device(Some(&map), 12, false).await,
        None,
        node_config(),
    );

    let hop = b.reach().reach.device.clone();
    assert_eq!(hop.relays, vec![url.to_string()]);
    assert!(hop.direct.is_empty(), "a phone names no IP address");

    assert_eq!(
        a.send(&b.reach(), &letter("hi bob")).await,
        Ok(Delivery::Direct)
    );
    let got = next(&mut brx, 10).await.unwrap();
    assert_eq!(text(&got), "hi bob");
    let Incoming::Letter { via, .. } = got else {
        panic!("a letter")
    };
    assert_eq!(via, Via::Direct(alice.account));
    let (conn, _) = a.connect(&hop).await.unwrap();
    assert_eq!(conn.relayed(), Some(true));
    assert_eq!(conn.remote(), hop.key);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_on_one_network_need_no_relay() {
    let w = World::new();
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(&alice, device(None, 21, true).await, None, node_config());
    let (b, mut brx) = w.node(&bob, device(None, 22, true).await, None, node_config());
    let hop = b.reach().reach.device.clone();
    assert!(hop.relays.is_empty());
    assert!(!hop.direct.is_empty(), "{hop:?}");
    assert_eq!(
        a.send(&b.reach(), &letter("lan")).await,
        Ok(Delivery::Direct)
    );
    assert_eq!(text(&next(&mut brx, 10).await.unwrap()), "lan");
    let (conn, _) = a.connect(&hop).await.unwrap();
    assert_eq!(conn.relayed(), Some(false));
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_offline_phone_gets_its_letters_from_the_mailbox_after_a_restart() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let host = w
        .host(
            device(Some(&map), 30, true).await,
            memory_store(),
            host_config(),
        )
        .await;
    let alice = w.member(1, Some(1));
    let bob = w.member(2, Some(2));
    let (a, _arx) = w.node(
        &alice,
        device(Some(&map), 31, false).await,
        None,
        node_config(),
    );
    let (b, _brx) = w.node(
        &bob,
        device(Some(&map), 32, false).await,
        Some(host.hop()),
        node_config(),
    );
    b.register().await.unwrap();
    let card = b.reach();
    b.shutdown().await;

    let sent = a.send(&card, &letter("while you were away")).await;
    assert_eq!(sent, Ok(Delivery::Mailbox(host.hop().key)));

    // The phone comes back: same keys, a new endpoint.
    let (b2, mut b2rx) = w.node(
        &bob,
        device(Some(&map), 32, false).await,
        Some(host.hop()),
        node_config(),
    );
    assert_eq!(b2.fetch().await.unwrap(), 1);
    let got = next(&mut b2rx, 10).await.unwrap();
    assert_eq!(text(&got), "while you were away");
    let Incoming::Letter { via, .. } = got else {
        panic!("a letter")
    };
    assert_eq!(via, Via::Mailbox(host.hop().key));
    assert_eq!(b2.fetch().await.unwrap(), 0);
    a.shutdown().await;
    b2.shutdown().await;
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_devices_write_to_each_other_at_once() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let mut nodes = Vec::new();
    for i in 0..5u8 {
        let m = w.member(40 + i, Some(40 + i));
        let (n, rx) = w.node(
            &m,
            device(Some(&map), 40 + i, i % 2 == 0).await,
            None,
            node_config(),
        );
        nodes.push((n, rx));
    }
    let cards: Vec<_> = nodes.iter().map(|(n, _)| n.reach()).collect();
    let sends = nodes.iter().enumerate().map(|(i, (n, _))| {
        let others: Vec<_> = cards
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, c)| c.clone())
            .collect();
        async move { n.send_many(&others, &letter(&format!("from {i}"))).await }
    });
    for out in n0_future::join_all(sends).await {
        assert!(out.iter().all(|r| *r == Ok(Delivery::Direct)), "{out:?}");
    }
    for (i, (_, rx)) in nodes.iter_mut().enumerate() {
        let mut got = Vec::new();
        for _ in 0..4 {
            got.push(text(&next(rx, 10).await.unwrap()));
        }
        got.sort();
        let want: Vec<String> = (0..5)
            .filter(|j| *j != i)
            .map(|j| format!("from {j}"))
            .collect();
        assert_eq!(got, want);
    }
    for (n, _) in &nodes {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forum_gossip_runs_only_among_members() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let host = w
        .host(
            device(Some(&map), 50, true).await,
            memory_store(),
            host_config(),
        )
        .await;
    let forum = [42; 32];
    let keepers = [host.hop()];
    let mut nodes = Vec::new();
    for i in 0..3u8 {
        let m = w.member(51 + i, Some(51 + i));
        let (n, rx) = w.node(
            &m,
            device(Some(&map), 51 + i, false).await,
            None,
            node_config(),
        );
        n.follow(forum, &keepers, None).await.unwrap();
        nodes.push((m, n, rx));
    }
    let post = w.post(&nodes[0].0, forum, "hello forum");
    nodes[0].1.publish(&post).await.unwrap();
    for (_, _, rx) in nodes.iter_mut().skip(1) {
        let got = next(rx, 15).await.expect("post spread");
        assert_eq!(text(&got), "hello forum");
    }

    // A late reader catches up from the keeper.
    let late = w.member(60, Some(60));
    let (l, mut lrx) = w.node(
        &late,
        device(Some(&map), 60, false).await,
        None,
        node_config(),
    );
    let mut caught = l.follow(forum, &keepers, None).await.unwrap();
    for _ in 0..20 {
        if caught > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        caught = l.catch_up(forum, &keepers[0], w.today()).await.unwrap();
    }
    assert_eq!(caught, 1);
    assert_eq!(text(&next(&mut lrx, 5).await.unwrap()), "hello forum");

    // A key that never showed a Capita identity gets no gossip connection.
    let stranger = device(Some(&map), 70, false).await;
    let host_addr = iroh::EndpointAddr::from_parts(
        iroh::PublicKey::from_bytes(&host.hop().key).unwrap(),
        [iroh::TransportAddr::Relay(
            host.hop().relays[0].parse().unwrap(),
        )],
    );
    match stranger.endpoint().connect(host_addr, GOSSIP_ALPN).await {
        Err(_) => {}
        Ok(conn) => {
            let closed = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
            assert!(
                closed.is_ok(),
                "the gossip connection of a stranger stays closed"
            );
            assert!(conn.accept_uni().await.is_err());
        }
    }
    for (_, n, _) in &nodes {
        n.shutdown().await;
    }
    l.shutdown().await;
    host.shutdown().await;
}
