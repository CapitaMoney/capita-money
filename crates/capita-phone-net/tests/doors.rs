// SPDX-License-Identifier: AGPL-3.0-only
//! The door Swift uses (Java's is the same behind other names): numbers that
//! were never given, that are over, and bytes nobody meant.
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    missing_docs
)]

use std::ptr::{null, null_mut};
use std::time::Duration;

use capita_chat::reach::Hop;
use capita_chat_net::bridge::app::Line;
use capita_chat_net::bridge::{read_batch, Frame, Secret, MAX_BATCH};
use capita_phone_net::door::c::{
    capita_net_changed, capita_net_free, capita_net_heard, capita_net_next, capita_net_start,
    capita_net_state, capita_net_stop,
};

fn heard(line: u64, bytes: &[u8]) {
    // SAFETY: a slice.
    unsafe { capita_net_heard(line, bytes.as_ptr(), bytes.len()) }
}

fn next(line: u64) -> Option<Vec<u8>> {
    let mut len = 0;
    // SAFETY: a number to write to; what comes is taken over and given back.
    unsafe {
        let at = capita_net_next(line, &raw mut len);
        if at.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(at, len).to_vec();
        capita_net_free(at, len);
        Some(bytes)
    }
}

fn start() -> u64 {
    // SAFETY: null is allowed.
    unsafe { capita_net_start(null(), 0) }
}

#[test]
fn a_line_starts_says_its_state_and_stops() {
    let line = start();
    assert_ne!(line, 0);
    capita_net_state(line, true, false);
    let mut frames = Vec::new();
    while !frames.contains(&Frame::State {
        wifi: true,
        power: false,
        passing: false,
    }) {
        frames.extend(read_batch(&next(line).unwrap()).unwrap().1);
    }
    capita_net_changed(line);
    let waiting = std::thread::spawn(move || while next(line).is_some() {});
    std::thread::sleep(Duration::from_millis(100));
    capita_net_stop(line);
    waiting.join().unwrap();
    assert_ne!(start(), line, "a number is given once");
}

#[test]
fn wrong_numbers_and_empty_pointers_do_nothing() {
    for line in [0, 77_777, u64::MAX] {
        heard(line, b"hello");
        capita_net_state(line, true, true);
        capita_net_changed(line);
        capita_net_stop(line);
        assert_eq!(next(line), None);
    }
    let line = start();
    // SAFETY: null is allowed.
    unsafe {
        capita_net_heard(line, null(), 5);
        capita_net_heard(line, [0u8].as_ptr(), usize::MAX);
        assert!(capita_net_next(line, null_mut()).is_null());
        capita_net_free(null_mut(), 5);
    }
    capita_net_stop(line);
    capita_net_stop(line);
    heard(line, &[0; 4]);
    // SAFETY: a slice that is no text.
    let odd = unsafe { capita_net_start([0xff, 0xfe].as_ptr(), 2) };
    assert_ne!(odd, 0);
    capita_net_stop(odd);
}

/// One word of every kind, for the page's and the phone's reader.
fn batches() -> Vec<Vec<u8>> {
    let hop = Hop {
        relays: vec!["https://relay.test".into()],
        ..Hop::key(
            ed25519_dalek::SigningKey::from_bytes(&[7; 32])
                .verifying_key()
                .to_bytes(),
        )
    };
    let mut frames = vec![
        Frame::Alive,
        Frame::State {
            wifi: true,
            power: true,
            passing: false,
        },
        Frame::Open {
            net: 1,
            secret: Secret([3; 32]),
            relays: Vec::new(),
        },
        Frame::Opened {
            net: 1,
            hop: hop.clone(),
        },
        Frame::Friends {
            net: 1,
            keys: vec![hop.key, [5; 32]],
        },
        Frame::Host {
            net: 1,
            key: hop.key,
            on: true,
        },
        Frame::Learn {
            net: 1,
            hop: hop.clone(),
        },
        Frame::Knock { net: 1 },
        Frame::Dial {
            net: 1,
            conn: 2,
            hop: hop.clone(),
        },
        Frame::Connected {
            conn: 2,
            relayed: true,
        },
        Frame::Incoming {
            net: 1,
            conn: 1 << 31,
            key: hop.key,
            relayed: true,
        },
        Frame::Path {
            conn: 2,
            relayed: false,
        },
        Frame::Closed { conn: 2 },
        Frame::Stream { conn: 2, stream: 3 },
        Frame::Credit {
            stream: 3,
            bytes: 262_144,
        },
        Frame::Data {
            stream: 3,
            bytes: vec![1; 300],
        },
        Frame::End { stream: 3 },
        Frame::Stop { stream: 3 },
        Frame::PassOn {
            on: false,
            hosts: vec![hop.clone()],
        },
        Frame::Load {
            id: [4; 32],
            bytes: 10,
            hosts: Vec::new(),
        },
        Frame::Loaded {
            id: [4; 32],
            there: false,
        },
        Frame::Shut { net: 1 },
    ];
    let batch = |frames: &[Frame]| {
        let mut out = vec![0; 4];
        for f in frames {
            let bytes = f.to_bytes().unwrap();
            assert_eq!(&Frame::from_bytes(&bytes).unwrap(), f);
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        }
        assert_eq!(read_batch(&out).unwrap(), (0, frames.to_vec()));
        out
    };
    let mut all: Vec<Vec<u8>> = frames
        .iter()
        .map(|f| batch(std::slice::from_ref(f)))
        .collect();
    all.push(batch(&frames));
    // what each side may say, so that spoilt ones get further
    frames.retain(|f| {
        !matches!(
            f,
            Frame::State { .. }
                | Frame::Opened { .. }
                | Frame::Knock { .. }
                | Frame::Connected { .. }
                | Frame::Incoming { .. }
                | Frame::Path { .. }
                | Frame::Loaded { .. }
        )
    });
    all.push(batch(&frames));
    all
}

#[test]
fn hostile_batches_are_refused() {
    let good = batches();
    capita_hostile::feed("bridge batch", &good, capita_hostile::rounds(20_000), |b| {
        if let Ok((_, frames)) = read_batch(b) {
            for f in frames {
                let again = f.to_bytes().expect("what was read can be written");
                assert_eq!(Frame::from_bytes(&again), Ok(f));
            }
        }
    });
    assert!(read_batch(&vec![0; MAX_BATCH + 1]).is_err());
}

#[test]
fn hostile_batches_do_not_fell_the_page() {
    // each round a fresh page: a batch that does not hold ends the line
    capita_hostile::feed(
        "bridge page",
        &batches(),
        capita_hostile::rounds(20_000),
        |b| {
            let (line, _outbox) = Line::new();
            line.heard(b);
            line.heard(b);
        },
    );
}

#[test]
fn hostile_batches_do_not_fell_the_phone() {
    // each round a runtime of its own, so far fewer of them
    capita_hostile::feed(
        "bridge phone",
        &batches(),
        capita_hostile::rounds(150),
        |b| {
            let line = start();
            heard(line, b);
            heard(line, b"\x01\0\0\0");
            // it still answers, or has ended the line; it never hangs
            let _ = next(line);
            capita_net_stop(line);
        },
    );
}
