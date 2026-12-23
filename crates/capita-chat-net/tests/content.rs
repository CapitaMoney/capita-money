// SPDX-License-Identifier: AGPL-3.0-only
//! Texts from device to device (ADR 0055): signature and hash decide,
//! nothing blocked or false gets through, a shelf copies another one.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use std::sync::Arc;
use std::time::Duration;

use capita_chat_net::content::{
    copy_from, hex, serve, ContentRules, FolderShelf, MemoryShelf, Package, PageHash, Reading,
    Shelf, CONTENT_TAG,
};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::{NetError, Transport};
use ed25519_dalek::{Signer as _, SigningKey};
use sha2::{Digest as _, Sha256};

fn publisher() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn rules() -> ContentRules {
    ContentRules {
        publishers: vec![publisher().verifying_key().to_bytes()],
        needed: 1,
        page_bytes: 1000,
        ..ContentRules::default()
    }
}

fn sha(bytes: &[u8]) -> PageHash {
    Sha256::digest(bytes).into()
}

fn sign(manifest: &str, key: &SigningKey) -> String {
    let mut bytes = CONTENT_TAG.as_bytes().to_vec();
    bytes.extend_from_slice(manifest.as_bytes());
    serde_json::json!({
        "manifest": manifest,
        "key": hex(&key.verifying_key().to_bytes()),
        "sig": hex(&key.sign(&bytes).to_bytes()),
    })
    .to_string()
}

fn manifest(book: &str, version: u64, pages: &[&str]) -> String {
    let pages: Vec<_> = pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            serde_json::json!({ "id": format!("p{i}"), "title": "T", "sha256": hex(&sha(p.as_bytes())), "bytes": p.len() })
        })
        .collect();
    serde_json::json!({ "v": 1, "book": book, "lang": "en", "version": version, "pages": pages })
        .to_string()
}

/// Puts a book on a shelf without any check, as a hostile host would.
fn put(shelf: &impl Shelf, book: &str, version: u64, pages: &[&str]) -> Package {
    for p in pages {
        shelf.put_page(&sha(p.as_bytes()), p.as_bytes()).unwrap();
    }
    let text = sign(&manifest(book, version, pages), &publisher());
    let p = Package::open(&text, &rules()).unwrap();
    shelf.put_package(&p).unwrap();
    p
}

fn device(net: &MemoryNet, key: u8, shelf: &Arc<MemoryShelf>, r: ContentRules) -> MemoryTransport {
    let t = net.transport([key; 32]);
    tokio::spawn(serve(t.clone(), shelf.clone(), r));
    t
}

#[test]
fn a_package_counts_only_with_a_publishers_signature_and_a_sound_manifest() {
    let good = manifest("help", 3, &["one", "two"]);
    let p = Package::open(&sign(&good, &publisher()), &rules()).unwrap();
    assert_eq!((p.book.as_str(), p.version, p.pages.len()), ("help", 3, 2));

    let refused = |text: &str, r: &ContentRules| Package::open(text, r).unwrap_err();
    // another signer; the right key named over another's signature; a changed text
    let other = SigningKey::from_bytes(&[8; 32]);
    refused(&sign(&good, &other), &rules());
    let theirs = hex(&other.verifying_key().to_bytes());
    let ours = hex(&publisher().verifying_key().to_bytes());
    refused(&sign(&good, &other).replace(&theirs, &ours), &rules());
    let changed = sign(&good, &publisher()).replace(r#"\"version\":3"#, r#"\"version\":4"#);
    assert_ne!(changed, sign(&good, &publisher()));
    refused(&changed, &rules());
    // blocked by its hash
    let mut blocked = rules();
    blocked.blocked.insert(sha(good.as_bytes()));
    refused(&sign(&good, &publisher()), &blocked);
    // signed, but not sound
    for bad in [
        manifest("../help", 1, &["one"]),
        manifest("Help", 1, &["one"]),
        manifest("help", 0, &["one"]),
        manifest("help", 1 << 53, &["one"]),
        manifest("help", 1, &[]),
        manifest("help", 1, &[&"x".repeat(1001)]),
        manifest("help", 1, &["one"]).replace(r#""v":1"#, r#""v":2"#),
        manifest("help", 1, &["one", "two"]).replace("p1", "p0"),
    ] {
        refused(&sign(&bad, &publisher()), &rules());
    }
}

#[tokio::test]
async fn a_reader_without_an_account_gets_books_and_pages() {
    let net = MemoryNet::new();
    let shelf = Arc::new(MemoryShelf::default());
    let book = put(&*shelf, "help", 1, &["one", "two"]);
    let host = device(&net, 1, &shelf, rules());
    let me = net.transport([2; 32]);

    let from = Reading::from(&me, &host.hop()).await.unwrap();
    assert_eq!(from.books().await.unwrap(), ["help.en"]);
    let got = from.package("help", "en", &rules()).await.unwrap().unwrap();
    assert_eq!(got, book);
    let page = from.page(&got.pages[1], &rules()).await.unwrap().unwrap();
    assert_eq!(page, b"two");
    // what it has not, and names that are none
    assert_eq!(from.package("help", "de", &rules()).await, Ok(None));
    assert_eq!(from.package("../secrets", "en", &rules()).await, Ok(None));
    // a device that gives no texts answers nobody
    net.set_online(&[1; 32], false);
    assert!(Reading::from(&me, &host.hop()).await.is_err());
}

#[tokio::test]
async fn false_bytes_and_blocked_pages_are_neither_given_nor_taken() {
    let net = MemoryNet::new();
    let shelf = Arc::new(MemoryShelf::default());
    let book = put(&*shelf, "help", 1, &["one", "two"]);
    let host = device(&net, 1, &shelf, rules());
    let me = net.transport([2; 32]);
    // the page's bytes were changed on the host: it does not give them
    shelf.put_page(&book.pages[0].sha256, b"uno").unwrap();
    let from = Reading::from(&me, &host.hop()).await.unwrap();
    assert_eq!(from.page(&book.pages[0], &rules()).await, Ok(None));
    // a host that gives them anyway is found out
    let mut wrong = book.pages[1].clone();
    wrong.bytes = 4;
    assert_eq!(
        from.page(&wrong, &rules()).await,
        Err(NetError::Malformed("another page"))
    );
    // blocked: here by the reader, there by the host
    let mut blocked = rules();
    blocked.blocked.insert(book.pages[1].sha256);
    assert_eq!(from.page(&book.pages[1], &blocked).await, Ok(None));
    let strict = device(&net, 3, &shelf, blocked);
    let from = Reading::from(&me, &strict.hop()).await.unwrap();
    assert_eq!(from.page(&book.pages[1], &rules()).await, Ok(None));
}

#[tokio::test]
async fn a_shelf_copies_what_is_newer_and_never_goes_back() {
    let net = MemoryNet::new();
    let theirs = Arc::new(MemoryShelf::default());
    put(&*theirs, "help", 2, &["one", "two"]);
    put(&*theirs, "rules", 1, &["three"]);
    let host = device(&net, 1, &theirs, rules());
    let me = net.transport([2; 32]);
    let dir = std::env::temp_dir().join(format!("capita-shelf-{}", std::process::id()));
    let mine = FolderShelf::open(dir.clone()).unwrap();

    let copied = copy_from(&me, &host.hop(), &mine, &rules()).await;
    assert_eq!(copied, Ok(2));
    assert_eq!(mine.books(), ["help.en", "rules.en"]);
    assert_eq!(mine.page(&sha(b"three")).unwrap(), b"three");
    assert_eq!(copy_from(&me, &host.hop(), &mine, &rules()).await, Ok(0));

    // an older book, and a newer one whose page is missing: nothing changes
    put(&*theirs, "help", 1, &["old"]);
    let broken = sign(&manifest("rules", 2, &["lost"]), &publisher());
    let broken = Package::open(&broken, &rules()).unwrap();
    theirs.put_package(&broken).unwrap();
    assert_eq!(copy_from(&me, &host.hop(), &mine, &rules()).await, Ok(0));
    let version = |book| {
        let text = mine.package(book, "en").unwrap();
        Package::open(&text, &rules()).unwrap().version
    };
    assert_eq!((version("help"), version("rules")), (2, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_real_connections() {
    let bind = |secret: u8| {
        IrohTransport::bind(IrohConfig {
            secret: [secret; 32],
            direct: true,
            publish_direct: true,
            bind: vec!["127.0.0.1:0".parse().unwrap()],
            ..IrohConfig::default()
        })
    };
    let (host, me) = (bind(41).await.unwrap(), bind(42).await.unwrap());
    let shelf = Arc::new(MemoryShelf::default());
    put(&*shelf, "help", 1, &["one", "two"]);
    tokio::spawn(serve(host.clone(), shelf, rules()));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let mine = MemoryShelf::default();
    assert_eq!(copy_from(&me, &host.hop(), &mine, &rules()).await, Ok(1));
    assert_eq!(mine.page(&sha(b"two")).unwrap(), b"two");
    // the other way round nobody gives texts: refused, not a long wait
    let (there, r) = (me.hop(), rules());
    let asked = tokio::time::timeout(Duration::from_secs(5), copy_from(&host, &there, &mine, &r));
    assert!(asked.await.unwrap().is_err());
    host.shutdown().await;
    me.shutdown().await;
}

#[test]
fn several_publishers_must_sign_when_the_rules_say_so() {
    let (one, two) = (publisher(), SigningKey::from_bytes(&[8; 32]));
    let rules = ContentRules {
        publishers: [&one, &two].map(|k| k.verifying_key().to_bytes()).to_vec(),
        needed: 2,
        ..rules()
    };
    let m = manifest("help", 1, &["a"]);
    let signed = |k: &SigningKey| -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(&sign(&m, k)).unwrap();
        serde_json::json!({ "key": v["key"], "sig": v["sig"] })
    };
    let with = |more: Vec<serde_json::Value>| {
        let mut v: serde_json::Value = serde_json::from_str(&sign(&m, &one)).unwrap();
        v["more"] = more.into();
        Package::open(&v.to_string(), &rules)
    };
    assert!(with(vec![]).is_err());
    assert!(with(vec![signed(&one)]).is_err(), "one person twice");
    assert!(with(vec![signed(&SigningKey::from_bytes(&[9; 32]))]).is_err());
    let p = with(vec![signed(&one), signed(&two)]).unwrap();
    // Passed on without the one that does not count, and still good.
    let text: serde_json::Value = serde_json::from_str(&p.text).unwrap();
    assert_eq!(text["more"], serde_json::json!([signed(&two)]));
    assert!(Package::open(&p.text, &rules).is_ok());
}
