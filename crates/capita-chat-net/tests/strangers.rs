// SPDX-License-Identifier: AGPL-3.0-only
//! What strangers send, broken in every way a dice finds (task 2.69,
//! `tools/hostile`): nothing here may crash or hang.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, missing_docs)]

use capita_hostile::{feed, rounds};

use capita_chat_net::content::{ContentRules, Package};
use capita_chat_net::wire::{Item, Reply, Request};
use ed25519_dalek::{Signer as _, SigningKey};

#[test]
fn frames() {
    let requests = [
        Request::Letter(vec![1; 80]),
        Request::Register(vec![2; 80]),
        Request::Deposit {
            id: [3; 32],
            items: vec![([4; 32], vec![5; 40]), ([6; 32], vec![7; 9])],
        },
        Request::Fetch { skip: 1, max: 50 },
        Request::Keep { forum: [1; 32] },
        Request::Sync {
            forum: [1; 32],
            since_day: 20_000,
        },
        Request::Lookup { chat_key: [2; 32] },
    ]
    .map(|r| r.to_bytes().unwrap());
    feed("request", &requests, rounds(60_000), |bytes| {
        if let Ok(request) = Request::from_bytes(bytes) {
            assert_eq!(request.to_bytes().unwrap(), bytes);
        }
    });
    let replies = [
        Reply::Ok,
        Reply::Deposited(vec![None, None]),
        Reply::Item(Item {
            id: [1; 32],
            at: 9,
            sealed: vec![3; 50],
        }),
        Reply::End,
        Reply::Post(vec![1; 90]),
        Reply::Reach(vec![1; 90]),
        Reply::Ack(vec![[1; 32], [2; 32]]),
    ]
    .map(|r| r.to_bytes().unwrap());
    feed("reply", &replies, rounds(60_000), |bytes| {
        // Not byte for byte: a reason this version does not know reads as
        // „unsupported".
        if let Ok(reply) = Reply::from_bytes(bytes) {
            let again = reply.to_bytes().unwrap();
            assert_eq!(Reply::from_bytes(&again).unwrap(), reply);
        }
    });
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A publisher's own package may be wrong too: each change is signed again.
#[test]
fn packages() {
    let key = SigningKey::from_bytes(&[1; 32]);
    let public = key.verifying_key().to_bytes();
    let rules = ContentRules {
        publishers: vec![public],
        needed: 1,
        page_bytes: 100_000,
        ..ContentRules::default()
    };
    let manifest = format!(
        r#"{{"v":1,"book":"rules","lang":"en","version":3,"pages":[{{"id":"a","title":"A","sha256":"{}","bytes":12}}]}}"#,
        "ab".repeat(32)
    );
    let sign = |manifest: &str| {
        let mut signed = capita_chat_net::content::CONTENT_TAG.as_bytes().to_vec();
        signed.extend_from_slice(manifest.as_bytes());
        serde_json::json!({
            "manifest": manifest,
            "key": hex(&public),
            "sig": hex(&key.sign(&signed).to_bytes()),
        })
        .to_string()
    };
    assert!(Package::open(&sign(&manifest), &rules).is_ok());
    feed(
        "manifest",
        &[manifest.into_bytes()],
        rounds(2_000),
        |bytes| {
            let _ = Package::open(&sign(&String::from_utf8_lossy(bytes)), &rules);
        },
    );
    let whole = sign("{}").into_bytes();
    feed("package", &[whole], rounds(20_000), |bytes| {
        assert!(Package::open(&String::from_utf8_lossy(bytes), &rules).is_err());
    });
}
