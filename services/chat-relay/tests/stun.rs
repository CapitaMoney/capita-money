// SPDX-License-Identifier: AGPL-3.0-only
//! The answers to „what is my address?“ against the vectors of RFC 5769
//! (2.2, 2.3), and over a real socket.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, missing_docs)]

use capita_chat_relay::stun::{answer, serve};

const ID: [u8; 16] = [
    0x21, 0x12, 0xa4, 0x42, 0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae,
];

fn question() -> Vec<u8> {
    [&[0, 1, 0, 0][..], &ID].concat()
}

#[test]
fn the_vectors_of_the_standard() {
    let v4 = answer(&question(), "192.0.2.1:32853".parse().unwrap()).unwrap();
    assert_eq!(v4[..4], [1, 1, 0, 12]);
    assert_eq!(v4[4..20], ID);
    assert_eq!(
        v4[20..],
        [0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]
    );
    let from = "[2001:db8:1234:5678:11:2233:4455:6677]:32853"
        .parse()
        .unwrap();
    let v6 = answer(&question(), from).unwrap();
    assert_eq!(
        v6[20..],
        [
            0, 0x20, 0, 0x14, 0, 2, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79,
            0xbc, 0x25, 0xf4, 0xb5, 0xbe, 0xd2, 0xb9, 0xd9
        ]
    );
    // An IPv4 address on a socket for both is told as what it is.
    let mapped = answer(&question(), "[::ffff:192.0.2.1]:32853".parse().unwrap());
    assert_eq!(mapped.unwrap(), v4);
}

#[test]
fn anything_else_gets_no_answer() {
    let from = "192.0.2.1:1".parse().unwrap();
    let q = question();
    for n in 0..q.len() {
        assert!(answer(&q[..n], from).is_none());
    }
    let changed = |i: usize, b: u8| {
        let mut q = question();
        q[i] = b;
        q
    };
    assert!(answer(&changed(1, 2), from).is_none()); // not a binding
    assert!(answer(&changed(0, 1), from).is_none()); // an answer
    assert!(answer(&changed(3, 4), from).is_none()); // a wrong length
    assert!(answer(&changed(4, 0), from).is_none()); // another protocol
}

#[tokio::test]
async fn over_the_network() {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = socket.local_addr().unwrap();
    tokio::spawn(serve(socket));
    let me = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    me.send_to(b"hello?", at).await.unwrap();
    me.send_to(&question(), at).await.unwrap();
    let mut got = [0u8; 64];
    let (n, _) = me.recv_from(&mut got).await.unwrap();
    assert_eq!(
        Some(got[..n].to_vec()),
        answer(&question(), me.local_addr().unwrap())
    );
}
