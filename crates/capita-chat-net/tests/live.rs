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

use capita_chat::chain::ChainView as _;
use capita_chat::rights::{may_post, Denied};
use capita_chat_net::live::{LiveChain, Source, Trusted};
use capita_chat_net::transport::BoxFuture;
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
/// Of an own document check, as the runtime wrote it in the vectors.
const LEVEL: u8 = 2;

fn chain(shelf: &Arc<Shelf>, now: &Arc<AtomicU64>) -> LiveChain {
    let clock = now.clone();
    LiveChain::new(
        Arc::new(Handle(shelf.clone())),
        Arc::new(move || clock.load(Ordering::SeqCst)),
        60,
        3600,
        LEVEL,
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
    assert!(live.account(&id).unwrap().active);
    now.store(until, Ordering::SeqCst);
    assert_eq!(may_post(&live, &id, day(until)), Err(Denied::Inactive));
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
    assert_eq!(Trusted::read(&Handle(shelf)).await, Ok(Trusted::default()));
}

/// A child a parent leads stands below the level of an own check (ADR 0052):
/// it does not chat, even if its account had a key.
#[tokio::test]
async fn below_the_level_of_an_own_check_nobody_writes() {
    let shelf = Arc::new(Shelf::default());
    let (id, bytes, _) = vector("verified");
    shelf
        .values
        .lock()
        .unwrap()
        .insert(map(ACCOUNTS, &id), bytes);
    let live = LiveChain::new(
        Arc::new(Handle(shelf)),
        Arc::new(|| T0),
        60,
        3600,
        LEVEL + 1,
    );
    live.refresh(id).await;
    assert_eq!(may_post(&live, &id, 0), Err(Denied::NotVerified));
}
