// SPDX-License-Identifier: AGPL-3.0-only
//! The mailbox asks the node beside it: values, no value, an error of the
//! node and a node that is gone are told apart – only the first two are
//! answers of the chain. What the values mean: `capita-chat-net/tests/live.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;

use capita_chat::chain::{ChainView as _, Trusted};
use capita_chat_mailbox::{Members, NodeSource};
use capita_chat_net::live::{read_trusted, LiveChain, ReadRules, Source as _};

/// A node that knows one value and refuses one address; answers `n` times.
fn node(n: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(n) {
            let mut r = BufReader::new(stream.unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let line = line.trim().to_ascii_lowercase();
                if let Some(v) = line.strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line.is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).unwrap();
            let ask: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let answer = match (ask["method"].as_str(), ask["params"][0].as_str()) {
                (Some("chain_getBlockHash"), _) => {
                    serde_json::json!({ "result": format!("0x{}", "07".repeat(32)) })
                }
                (_, Some("0x01")) => serde_json::json!({ "result": "0x0a0b" }),
                (_, Some("0x02")) => serde_json::json!({ "error": { "code": -1 } }),
                (_, Some("0x03")) => serde_json::json!({ "result": "0x0" }),
                _ => serde_json::json!({ "result": null }),
            }
            .to_string();
            write!(
                r.get_mut(),
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
    });
    url
}

#[tokio::test]
async fn values_and_errors_of_the_node_are_told_apart() {
    let source = NodeSource::new(&node(5));
    assert_eq!(source.genesis().await, Ok([7; 32]));
    assert_eq!(source.get(vec![1]).await, Ok(Some(vec![10, 11])));
    assert!(source.get(vec![2]).await.is_err(), "the node refused");
    assert!(source.get(vec![3]).await.is_err(), "not hex");
    assert_eq!(source.get(vec![4]).await, Ok(None));
    // Now nobody answers.
    assert!(source.get(vec![4]).await.is_err());
}

#[tokio::test]
async fn a_chain_that_trusts_nobody_yet() {
    let trusted = read_trusted(&NodeSource::new(&node(3))).await.unwrap();
    assert_eq!(trusted, Trusted::default());
}

#[tokio::test]
async fn a_node_that_is_gone_is_no_no() {
    // The first question is answered, then nobody is there.
    let chain = LiveChain::new(
        std::sync::Arc::new(NodeSource::new(&node(0))),
        std::sync::Arc::new(|| 1_000),
        ReadRules {
            fresh_secs: 60,
            stale_secs: 3600,
            document_level: 2,
            adult_age: 18,
        },
    );
    let members = Members::Chain(chain);
    members.refresh([1; 32]).await;
    // Not „no such account": whoever asks is told to come again.
    assert!(!members.knows(&[1; 32]));
}
