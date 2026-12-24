// SPDX-License-Identifier: AGPL-3.0-only
//! The members read from the chain: with the very bytes the runtime wrote
//! (`app/tests/state-vectors.json`) at the addresses the app asks
//! (`app/chain/calls.js`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use capita_chat::chain::{ChainView as _, Trusted};
use capita_chat::rights::{may_chat, may_post, Denied};
use capita_chat_net::live::{read_trusted, twox64_entry, value, LiveChain, ReadRules, Source};
use capita_chat_net::transport::BoxFuture;
use capita_core::attributes::VerificationLevel;
use capita_credential::types::{Issuer, IssuerStatus, PublicKey, Realm};
use capita_keys::types::DeviceKey;
use codec::Encode as _;

fn unhex(t: &str) -> Vec<u8> {
    let t = t.trim_start_matches("0x");
    (0..t.len() / 2)
        .map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// A chain of a few values, that can be cut off and counts the questions.
#[derive(Default)]
struct Shelf {
    values: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
    down: AtomicBool,
    asked: AtomicUsize,
}

struct Handle(Arc<Shelf>);

impl Source for Handle {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>> {
        self.0.asked.fetch_add(1, Ordering::SeqCst);
        let r = if self.0.down.load(Ordering::SeqCst) {
            Err("cut off".to_string())
        } else {
            Ok(self.0.values.lock().unwrap().get(&address).cloned())
        };
        Box::pin(async move { r })
    }
}

/// `app/chain/calls.js`: `at.capitaAccount`, `at.keys` without the account.
const ACCOUNTS: &str = "a548bbc39eb310c0d6ddd87476ff475b8ee7418a6531173d60d1f6a82d8f4d51";
const KEYS: &str = "9f99a2ce711f3a31b2fc05604c93f1799f99a2ce711f3a31b2fc05604c93f179";

fn map(prefix: &str, key: &[u8]) -> Vec<u8> {
    use blake2::Digest as _;
    let mut h = blake2::Blake2b::<blake2::digest::consts::U16>::new();
    h.update(key);
    let d: [u8; 16] = h.finalize().into();
    [unhex(prefix).as_slice(), &d, key].concat()
}

fn vector(name: &str) -> ([u8; 32], Vec<u8>, u64) {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/tests/state-vectors.json"),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let a = v["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"].as_str().unwrap().contains(name))
        .unwrap_or_else(|| panic!("{name}"));
    let bytes = unhex(a["account"]["bytes"].as_str().unwrap());
    let until = a["account"]["view"]["levelUntil"].as_u64().unwrap_or(0);
    (bytes[..32].try_into().unwrap(), bytes, until)
}

const T0: u64 = 1_800_700_000;

fn chain(shelf: &Arc<Shelf>, now: &Arc<AtomicU64>) -> LiveChain {
    let clock = now.clone();
    LiveChain::new(
        Arc::new(Handle(shelf.clone())),
        Arc::new(move || clock.load(Ordering::SeqCst)),
        ReadRules {
            fresh_secs: 60,
            stale_secs: 3600,
            document_level: 2,
            adult_age: 18,
        },
    )
}

#[tokio::test]
async fn a_member_as_the_runtime_wrote_it_may_write_until_the_verification_ends() {
    let shelf = Arc::new(Shelf::default());
    let now = Arc::new(AtomicU64::new(T0));
    let live = chain(&shelf, &now);
    let (id, bytes, until) = vector("verified");
    let person: [u8; 32] = bytes[33..65].try_into().unwrap();
    let key = DeviceKey::Ed25519([7; 32]);
    {
        let mut v = shelf.values.lock().unwrap();
        v.insert(map(ACCOUNTS, &id), bytes);
        v.insert(map(KEYS, &id), vec![key].encode());
    }
    let day = |s: u64| u32::try_from(s / 86_400).unwrap();

    // Not read yet: not known, which is not „no such account".
    assert!(live.account(&id).is_none());
    assert!(!live.knows(&id));

    live.refresh(id).await;
    assert!(live.knows(&id));
    let info = live.account(&id).unwrap();
    assert_eq!(info.keys, [key]);
    assert_eq!(info.person, Some(person));
    assert!(info.active);
    // The chain names no account for this person: nobody's first account.
    assert_eq!(may_post(&live, &id, day(T0)), Err(Denied::SecondAccount));

    // It names this one.
    let person_account = {
        // Capita::PersonAccount: same pallet as Capita::Accounts.
        let item: Vec<u8> = [0u64, 1]
            .iter()
            .flat_map(|seed| {
                use core::hash::Hasher as _;
                let mut h = twox_hash::XxHash64::with_seed(*seed);
                h.write(b"PersonAccount");
                h.finish().to_le_bytes()
            })
            .collect();
        let hex: String = item.iter().map(|b| format!("{b:02x}")).collect();
        map(&format!("{}{hex}", &ACCOUNTS[..32]), &person)
    };
    shelf
        .values
        .lock()
        .unwrap()
        .insert(person_account, id.to_vec());
    now.store(T0 + 61, Ordering::SeqCst);
    live.refresh(id).await;
    assert_eq!(may_post(&live, &id, day(T0)), Ok(person));

    // Read again only after `chain_fresh_secs`.
    let asked = shelf.asked.load(Ordering::SeqCst);
    live.refresh(id).await;
    assert_eq!(shelf.asked.load(Ordering::SeqCst), asked);

    // The verification ends by the clock, without another question.
    now.store(until - 1, Ordering::SeqCst);
    live.refresh(id).await;
    assert!(live.account(&id).unwrap().verified);
    now.store(until, Ordering::SeqCst);
    assert_eq!(may_post(&live, &id, day(until)), Err(Denied::NotVerified));
    // The account goes on as one of somebody who is not verified; it stays
    // the person's, so a second one gains nothing.
    let writer = may_chat(&live, &id, day(until)).unwrap();
    assert!(!writer.verified);
    assert_eq!(writer.counted, person);
}

#[tokio::test]
async fn a_break_of_the_node_is_bridged_but_not_for_long() {
    let shelf = Arc::new(Shelf::default());
    let now = Arc::new(AtomicU64::new(T0));
    let live = chain(&shelf, &now);
    let (id, bytes, _) = vector("verified");
    shelf
        .values
        .lock()
        .unwrap()
        .insert(map(ACCOUNTS, &id), bytes);
    live.refresh(id).await;
    shelf.down.store(true, Ordering::SeqCst);
    now.store(T0 + 3599, Ordering::SeqCst);
    live.refresh(id).await;
    assert!(live.account(&id).is_some());
    now.store(T0 + 3600, Ordering::SeqCst);
    live.refresh(id).await;
    assert!(live.account(&id).is_none());
    assert!(!live.knows(&id));
}

#[tokio::test]
async fn unverified_and_locked_accounts_do_not_write() {
    let shelf = Arc::new(Shelf::default());
    let now = Arc::new(AtomicU64::new(T0));
    let live = chain(&shelf, &now);
    let (id, bytes, _) = vector("not verified");
    shelf
        .values
        .lock()
        .unwrap()
        .insert(map(ACCOUNTS, &id), bytes);
    live.refresh(id).await;
    assert_eq!(may_post(&live, &id, 0), Err(Denied::NotVerified));
    let writer = may_chat(&live, &id, 0).unwrap();
    assert!(!writer.verified && !writer.minor);
    assert_eq!(writer.counted, id);
    // A value laid out differently is not guessed.
    shelf
        .values
        .lock()
        .unwrap()
        .insert(map(ACCOUNTS, &id), vec![1, 2, 3]);
    now.store(T0 + 4000, Ordering::SeqCst);
    live.refresh(id).await;
    assert!(live.account(&id).is_none());
}

#[tokio::test]
async fn an_empty_chain_trusts_nobody() {
    let shelf = Arc::new(Shelf::default());
    assert_eq!(read_trusted(&Handle(shelf)).await, Ok(Trusted::default()));
}

fn service(key: u8, status: IssuerStatus) -> Vec<u8> {
    Issuer {
        did: b"did:web:id.example.org".to_vec(),
        keys: vec![PublicKey::Ed25519([key; 32])],
        realm: Realm(1),
        max_level: VerificationLevel(2),
        residence: false,
        attributes: Vec::new(),
        max_validity: None,
        status,
    }
    .encode()
}

#[tokio::test]
async fn identity_services_come_and_go_while_it_runs() {
    let shelf = Arc::new(Shelf::default());
    let now = Arc::new(AtomicU64::new(T0));
    let live = chain(&shelf, &now);
    let put = |list: &[(u8, IssuerStatus)]| {
        let mut v = shelf.values.lock().unwrap();
        v.insert(
            value("Credential", "NextIssuer"),
            u32::try_from(list.len()).unwrap().encode(),
        );
        for (n, (key, status)) in (0u32..).zip(list) {
            v.insert(
                twox64_entry("Credential", "Issuers", &n.to_le_bytes()),
                service(*key, *status),
            );
        }
    };
    let counts = || live.trusted().map(|t| t.issuers.clone());
    put(&[(1, IssuerStatus::Active)]);
    // Nothing read yet: whoever asks goes on with what it was started with.
    assert_eq!(counts(), None);
    live.refresh([9; 32]).await;
    assert_eq!(counts(), Some(vec![[1; 32]]));

    // A new one; it counts once the values are read again.
    put(&[(1, IssuerStatus::Active), (2, IssuerStatus::Active)]);
    live.refresh([9; 32]).await;
    assert_eq!(counts(), Some(vec![[1; 32]]));
    now.store(T0 + 60, Ordering::SeqCst);
    live.refresh([9; 32]).await;
    assert_eq!(counts(), Some(vec![[1; 32], [2; 32]]));

    // The first is withdrawn while the node is away: seen as soon as it is back.
    put(&[(1, IssuerStatus::Revoked), (2, IssuerStatus::Active)]);
    shelf.down.store(true, Ordering::SeqCst);
    now.store(T0 + 120, Ordering::SeqCst);
    live.refresh([9; 32]).await;
    assert_eq!(counts(), Some(vec![[1; 32], [2; 32]]));
    shelf.down.store(false, Ordering::SeqCst);
    live.refresh([9; 32]).await;
    assert_eq!(counts(), Some(vec![[2; 32]]));
}
