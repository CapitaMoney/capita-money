// SPDX-License-Identifier: AGPL-3.0-only
//! Stands in for the phone's shell where there is no phone: one line of the
//! native part over standard input and output, so that a browser can play
//! the phone app (`app/tests/phones/chat.mjs`). Bytes as hex.
//!
//! In: `heard <hex>`, `state <wifi 0|1> <power 0|1>`. Out: `data <hex>`, and
//! for people `open` and `shut` when the page wants a network or not any
//! more, `direct` when a connection goes straight, `knock` when a
//! stranger was turned away. The end of the input ends the line.
#![allow(clippy::unwrap_used, clippy::print_stdout, missing_docs)]

use std::io::{BufRead as _, Write as _};
use std::sync::Arc;

use capita_chat_net::bridge::{read_batch, Frame};
use capita_phone_net::{PhoneNet, Setup};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| char::from(b).to_digit(16);
    text.as_bytes()
        .chunks(2)
        .map(|pair| match *pair {
            [a, b] => u8::try_from(digit(a)?.checked_mul(16)?.checked_add(digit(b)?)?).ok(),
            _ => None,
        })
        .collect()
}

fn main() {
    let dir = std::env::args().nth(1).map(Into::into);
    let setup = Setup {
        dir,
        ..Setup::default()
    };
    let net = Arc::new(PhoneNet::start(setup).unwrap());
    let from = net.clone();
    let out = std::thread::spawn(move || {
        while let Some(batch) = from.next() {
            let mut out = std::io::stdout().lock();
            for frame in read_batch(&batch).unwrap().1 {
                match frame {
                    Frame::Connected { relayed: false, .. }
                    | Frame::Incoming { relayed: false, .. }
                    | Frame::Path { relayed: false, .. } => writeln!(out, "direct").unwrap(),
                    Frame::Knock { .. } => writeln!(out, "knock").unwrap(),
                    _ => {}
                }
            }
            writeln!(out, "data {}", hex(&batch)).unwrap();
            out.flush().unwrap();
        }
    });
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.split_once(' ') {
            Some(("heard", batch)) => {
                let batch = unhex(batch).unwrap();
                for frame in read_batch(&batch).unwrap().1 {
                    match frame {
                        Frame::Open { .. } => println!("open"),
                        Frame::Shut { .. } => println!("shut"),
                        _ => {}
                    }
                }
                net.heard(&batch);
            }
            Some(("state", s)) => net.state(s.starts_with('1'), s.ends_with('1')),
            _ => {}
        }
    }
    net.close();
    out.join().unwrap();
}
