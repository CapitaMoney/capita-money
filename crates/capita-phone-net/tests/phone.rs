// SPDX-License-Identifier: AGPL-3.0-only
//! The phone app's two halves joined by a bridge as in the app, on real iroh
//! endpoints with a local relay: with a browser, with another phone, with a
//! stranger; the page freezes; files are passed on. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    missing_docs
)]

#[path = "../../capita-chat-net/tests/common/mod.rs"]
mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use capita_chat::seal::{Letter, LetterKind};
use capita_chat_net::bridge::app::{BridgeTransport, Line};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::serve::{serve, Gate, Limits};
use capita_chat_net::files::store::{FileStore, MemoryFiles};
use capita_chat_net::files::{FileId, PieceList, PIECE};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::node::{Delivery, Incoming};
use capita_chat_net::transport::Public;
use capita_chat_net::{Connection, NetKey, Transport};
use capita_phone_net::{PhoneNet, Setup, SILENCE};
use common::{host_config, memory_store, next, node_config, quiet, World};
use iroh::{RelayMap, RelayMode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The page and the native part of one phone.
struct Phone {
    line: Arc<Line>,
    net: Arc<PhoneNet>,
    /// The page runs; frozen, it neither says nor hears anything.
    page: Arc<AtomicBool>,
}

fn phone_with(dir: Option<PathBuf>, silence: Duration) -> Phone {
    let network = IrohConfig {
        insecure_relay_tls: true,
        ..IrohConfig::default()
    };
    let setup = Setup {
        dir,
        silence,
        network,
    };
    let net = Arc::new(PhoneNet::start(setup).unwrap());
    let (line, mut outbox) = Line::new();
    let page = Arc::new(AtomicBool::new(true));
    let (n, on) = (net.clone(), page.clone());
    tokio::spawn(async move {
        while let Some(batch) = outbox.next().await {
            if on.load(Ordering::SeqCst) {
                n.heard(&batch);
            }
        }
    });
    let (n, l) = (net.clone(), line.clone());
    std::thread::spawn(move || {
        while let Some(batch) = n.next() {
            l.heard(&batch);
        }
        l.give_up();
    });
    Phone { line, net, page }
}

fn phone() -> Phone {
    phone_with(None, SILENCE)
}

impl Phone {
    async fn chat(&self, seed: u8, relay: &str) -> BridgeTransport {
        self.line
            .open([seed; 32], vec![relay.to_owned()])
            .await
            .unwrap()
    }
}

/// What a web page has (`direct: false`), or a server.
async fn device(map: &RelayMap, seed: u8, direct: bool) -> IrohTransport {
    let config = IrohConfig {
        secret: [seed; 32],
        direct,
        publish_direct: direct,
        insecure_relay_tls: true,
        ..IrohConfig::default()
    };
    let t = IrohTransport::bind_with(config, RelayMode::Custom(map.clone()))
        .await
        .unwrap();
    assert!(t.online(Duration::from_secs(10)).await);
    t
}

fn friends(keys: &[NetKey]) -> BTreeSet<NetKey> {
    keys.iter().copied().collect()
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

/// Waits until `what` holds.
async fn soon(name: &str, mut what: impl FnMut() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < Duration::from_secs(20), "{name}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_and_a_browser_write_to_each_other() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let (alice, bob) = (w.member(1, Some(1)), w.member(2, Some(2)));
    let p = phone();
    let (a, mut arx) = w.node(&alice, p.chat(11, url.as_str()).await, None, node_config());
    let (b, mut brx) = w.node(&bob, device(&map, 12, false).await, None, node_config());
    let hop = a.reach().reach.device.clone();
    assert_eq!(hop.relays, vec![url.to_string()]);
    assert!(hop.direct.is_empty(), "a phone names no IP address");
    a.transport()
        .friends(friends(&[b.reach().reach.device.key]));

    let sent = a.send(&b.reach(), &letter("from the phone")).await;
    assert_eq!(sent, Ok(Delivery::Direct));
    assert_eq!(text(&next(&mut brx, 10).await.unwrap()), "from the phone");
    let sent = b.send(&a.reach(), &letter("from the browser")).await;
    assert_eq!(sent, Ok(Delivery::Direct));
    assert_eq!(text(&next(&mut arx, 10).await.unwrap()), "from the browser");
    let (conn, _) = a.connect(&b.reach().reach.device).await.unwrap();
    assert_eq!(conn.relayed(), Some(true), "a browser has only the relay");
    a.shutdown().await;
    assert!(!a.transport().is_up());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_phones_find_a_direct_way_and_big_letters_go_whole() {
    let (_map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let (p, q) = (phone(), phone());
    let (a, b) = (
        p.chat(21, url.as_str()).await,
        q.chat(22, url.as_str()).await,
    );
    a.friends(friends(&[b.hop().key]));
    b.friends(friends(&[a.hop().key]));
    let to = b.hop();
    let (out, coming) = tokio::join!(a.dial(&to), b.incoming());
    let (out, coming) = (out.unwrap(), coming.unwrap());
    assert_eq!(coming.remote(), a.hop().key);
    soon("a direct way", || {
        out.relayed() == Some(false) && coming.relayed() == Some(false)
    })
    .await;

    // far more than a stream may have on its way; back, too
    let big: Vec<u8> = (0..5_000_000u32).map(|i| (i % 251) as u8).collect();
    let echo = tokio::spawn(async move {
        let (mut w, mut r) = coming.accept().await.unwrap();
        let mut all = Vec::new();
        r.read_to_end(&mut all).await.unwrap();
        w.write_all(&all).await.unwrap();
        w.shutdown().await.unwrap();
        // the connection stays until the other side has read
        let _ = coming.accept().await;
    });
    let (mut w, mut r) = out.open().await.unwrap();
    let mut back = Vec::new();
    let write = async {
        w.write_all(&big).await.unwrap();
        w.shutdown().await.unwrap();
    };
    let (_, n) = tokio::join!(write, r.read_to_end(&mut back));
    assert_eq!(n.unwrap(), big.len());
    assert!(back == big);
    out.close();
    echo.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stranger_is_turned_away_and_the_letter_comes_by_mailbox() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let server = device(&map, 30, true).await;
    let host = w.host(server, memory_store(), host_config()).await;
    let (alice, bob) = (w.member(1, Some(1)), w.member(2, Some(2)));
    let p = phone();
    let (a, mut arx) = w.node(
        &alice,
        p.chat(31, url.as_str()).await,
        Some(host.hop()),
        node_config(),
    );
    // its own mailbox is no stranger
    a.register().await.unwrap();
    let stranger = device(&map, 32, true).await;
    let (b, mut brx) = w.node(&bob, stranger, None, node_config());

    let start = Instant::now();
    let sent = b.send(&a.reach(), &letter("hello")).await;
    assert_eq!(sent, Ok(Delivery::Mailbox(host.hop().key)));
    println!(
        "a stranger's letter lay in the mailbox after {:?}",
        start.elapsed()
    );
    tokio::time::timeout(Duration::from_secs(5), a.transport().knocked())
        .await
        .expect("the phone hears of it")
        .then_some(())
        .expect("the network is there");
    assert!(quiet(&mut arx, 200).await);
    assert_eq!(a.fetch().await.unwrap(), 1);
    assert_eq!(text(&next(&mut arx, 5).await.unwrap()), "hello");
    // the stranger never learned an address of the phone
    let info = b
        .transport()
        .endpoint()
        .remote_info(iroh::PublicKey::from_bytes(&a.reach().reach.device.key).unwrap());
    if let Some(info) = info.await {
        assert!(info.addrs().all(|x| !x.addr().is_ip()), "{info:?}");
    }

    // nor does the phone call strangers
    let sent = a.send(&b.reach(), &letter("hi")).await;
    assert!(sent.is_err(), "{sent:?}");
    assert!(quiet(&mut brx, 200).await);

    // friends now: both ways, without the mailbox
    let key = b.reach().reach.device.key;
    a.transport().friends(friends(&[key]));
    let sent = a.send(&b.reach(), &letter("hi friend")).await;
    assert_eq!(sent, Ok(Delivery::Direct));
    assert_eq!(text(&next(&mut brx, 5).await.unwrap()), "hi friend");
    let (conn, _) = a.connect(&b.reach().reach.device).await.unwrap();
    assert!(!conn.is_closed());

    // and no more
    a.transport().friends(BTreeSet::new());
    soon("the connection ends", || conn.is_closed()).await;
    assert!(a.send(&b.reach(), &letter("hi")).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_frozen_page_goes_off_the_network_and_comes_back() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let p = phone_with(None, Duration::from_secs(5));
    let browser = device(&map, 42, false).await;
    let a = p.chat(41, url.as_str()).await;
    a.friends(friends(&[browser.hop().key]));
    let to = a.hop();
    let (conn, _coming) = tokio::join!(browser.dial(&to), a.incoming());
    let conn = conn.unwrap();
    assert!(a.is_up());

    p.page.store(false, Ordering::SeqCst);
    soon("the phone leaves", || conn.is_closed() && !a.is_up()).await;
    let gone = tokio::time::timeout(Duration::from_secs(3), browser.dial(&a.hop())).await;
    assert!(!matches!(gone, Ok(Ok(_))), "still there");
    assert!(a.dial(&browser.hop()).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_network_replaces_the_first() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let p = phone();
    let first = p.chat(51, url.as_str()).await;
    let second = p.chat(51, url.as_str()).await;
    assert!(!first.is_up() && second.is_up());
    let browser = device(&map, 52, false).await;
    second.friends(friends(&[browser.hop().key]));
    let to = second.hop();
    let (conn, coming) = tokio::join!(browser.dial(&to), second.incoming());
    assert!(conn.is_ok() && coming.is_some());
    // letting go of the first does not touch the second
    drop(first);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(second.is_up());

    // the end of the native part is the end of all
    p.net.close();
    soon("the line breaks", || p.line.is_broken()).await;
    assert!(!second.is_up());
    assert!(p.line.open([1; 32], Vec::new()).await.is_err());
}

/// Whoever names a computer as their mailbox does not get it onto the list
/// of those this phone speaks with: only for the errand, and never to call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mailbox_of_somebody_else_is_known_for_one_errand() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let (mine, theirs) = (device(&map, 70, true).await, device(&map, 71, true).await);
    let host = w.host(mine.clone(), memory_store(), host_config()).await;
    let other = w.host(theirs.clone(), memory_store(), host_config()).await;
    let (alice, bob) = (w.member(1, Some(1)), w.member(2, Some(2)));
    let p = phone();
    let here = p.chat(72, url.as_str()).await;
    let (a, _arx) = w.node(&alice, here, Some(host.hop()), node_config());
    let away = device(&map, 73, false).await;
    let (b, _brx) = w.node(&bob, away, Some(other.hop()), node_config());
    b.register().await.unwrap();
    let card = b.reach();
    b.shutdown().await;
    assert!(a.transport().dial(&other.hop()).await.is_err());

    // two letters at once, and one after the other
    let (one, two) = (letter("one"), letter("two"));
    let (x, y) = tokio::join!(a.send(&card, &one), a.send(&card, &two));
    let there = Ok(Delivery::Mailbox(other.hop().key));
    assert_eq!((x, y), (there.clone(), there.clone()));
    assert_eq!(a.send(&card, &letter("three")).await, there);
    assert!(
        a.transport().dial(&other.hop()).await.is_err(),
        "still known after the errand"
    );
    // the own mailbox stays, and neither of them calls
    a.fetch().await.unwrap_err();
    a.register().await.unwrap();
    assert_eq!(a.fetch().await.unwrap(), 0);
    for host in [&mine, &theirs] {
        // Its address they know, so the call may get as far as a handshake.
        if let Ok(conn) = host.dial(&a.reach().reach.device).await {
            soon("the call is ended", || conn.is_closed()).await;
        }
    }
}

/// Somebody names a friend's device as their mailbox: the friend stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friend_named_as_a_mailbox_stays_connected() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let w = World::new();
    let (alice, bob, mallory) = (
        w.member(1, Some(1)),
        w.member(2, Some(2)),
        w.member(3, Some(3)),
    );
    let p = phone();
    let (a, _arx) = w.node(&alice, p.chat(75, url.as_str()).await, None, node_config());
    let (b, _brx) = w.node(&bob, device(&map, 76, false).await, None, node_config());
    let friend = b.reach().reach.device.clone();
    a.transport().friends(friends(&[friend.key]));
    let (conn, _) = a.connect(&friend).await.unwrap();
    let away = device(&map, 77, false).await;
    let (m, _mrx) = w.node(&mallory, away, Some(friend), node_config());
    let card = m.reach();
    m.shutdown().await;
    assert!(a.send(&card, &letter("hi")).await.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!conn.is_closed());
}

/// One friend cannot take all places of a phone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_friend_who_wants_too_much_waits() {
    let (map, url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let p = phone();
    let a = p.chat(81, url.as_str()).await;
    let (greedy, calm) = (device(&map, 82, false).await, device(&map, 83, false).await);
    a.friends(friends(&[greedy.hop().key, calm.hop().key]));
    let to = a.hop();
    let mut theirs = Vec::new();
    for _ in 0..4 {
        let (conn, coming) = tokio::join!(greedy.dial(&to), a.incoming());
        theirs.push((conn.unwrap(), coming.unwrap()));
    }
    if let Ok(fifth) = greedy.dial(&to).await {
        soon("the fifth is ended", || fifth.is_closed()).await;
    }

    let (conn, coming) = theirs.swap_remove(0);
    let mut held = Vec::new();
    for _ in 0..40 {
        let (mut w, r) = conn.open().await.unwrap();
        w.write_all(b"?").await.unwrap();
        w.flush().await.unwrap();
        held.push((w, r));
    }
    let mut taken = Vec::new();
    let more = Duration::from_millis(700);
    while let Ok(Ok(pair)) = tokio::time::timeout(more, coming.accept()).await {
        taken.push(pair);
    }
    assert_eq!(taken.len(), 32);
    // one that is over makes room for the next, though the other side never
    // ends it
    taken.pop();
    tokio::time::timeout(Duration::from_secs(8), coming.accept())
        .await
        .expect("there is room again")
        .unwrap();

    let (conn, coming) = tokio::join!(calm.dial(&to), a.incoming());
    let (conn, coming) = (conn.unwrap(), coming.unwrap());
    let (mut w, _r) = conn.open().await.unwrap();
    w.write_all(b"hello").await.unwrap();
    w.flush().await.unwrap();
    let mut five = [0u8; 5];
    let (_w, mut r) = coming.accept().await.unwrap();
    r.read_exact(&mut five).await.unwrap();
    assert_eq!(&five, b"hello");
}

/// A page that says what no page says: the line ends, nothing falls over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_batch_that_does_not_hold_ends_the_line() {
    let wrong: [&[u8]; 4] = [
        &[],
        &[1, 0, 0, 0],                         // not the first
        &[0, 0, 0, 0, 1, 0, 0, 0, 99],         // no such word
        &[0, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0], // a word only the phone says
    ];
    for batch in wrong {
        let net = PhoneNet::start(Setup::default()).unwrap();
        net.heard(batch);
        let net = Arc::new(net);
        let end = tokio::task::spawn_blocking(move || while net.next().is_some() {});
        tokio::time::timeout(Duration::from_secs(5), end)
            .await
            .expect("the line ends")
            .unwrap();
    }
}

/// A host that says nothing, and a page that is gone: loading ends too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn loading_ends_with_the_page() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let host = device(&map, 91, true).await;
    let silent = tokio::spawn({
        let host = host.clone();
        async move {
            let mut held = Vec::new();
            while let Some(conn) = host.incoming_public(Public::Files).await {
                held.push(conn);
            }
        }
    });
    let dir = folder("gone");
    let p = phone_with(Some(dir.clone()), Duration::from_secs(2));
    let (line, hosts) = (p.line.clone(), vec![host.hop()]);
    let start = Instant::now();
    let load = tokio::spawn(async move { line.load([7; 32], 5, hosts).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    p.page.store(false, Ordering::SeqCst);
    assert_eq!(load.await.unwrap(), Ok(false));
    println!("loading ended after {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(5));
    silent.abort();
    let _ = std::fs::remove_dir_all(dir);
}

struct Everything;
impl Gate for Everything {
    fn gives(&self, _: &FileId) -> bool {
        true
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("capita-phone-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_are_loaded_and_passed_on_only_on_wifi_and_power() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let bytes: Vec<u8> = (0..20 * PIECE as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let list = PieceList::of(&*bytes).unwrap();
    let there = Arc::new(MemoryFiles::new(1 << 30));
    there.begin(&list).unwrap();
    for (i, piece) in bytes.chunks(PIECE).enumerate() {
        there.put(&list.id(), i as u32, piece).unwrap();
    }
    let host = device(&map, 61, true).await;
    tokio::spawn(serve(
        host.clone(),
        there,
        Arc::new(Everything),
        Limits::default(),
    ));

    let (one, two) = (folder("one"), folder("two"));
    let (p, q) = (
        phone_with(Some(one.clone()), SILENCE),
        phone_with(Some(two.clone()), SILENCE),
    );
    let hosts = vec![host.hop()];
    let load = |p: &Phone| {
        let (line, id, hosts) = (p.line.clone(), list.id(), hosts.clone());
        let bytes = list.bytes();
        async move { line.load(id, bytes, hosts).await }
    };
    let start = Instant::now();
    assert_eq!(load(&p).await, Ok(true));
    println!("loaded in {:?}", start.elapsed());

    // wanted, but not on Wi-Fi and power
    p.line.pass_on(true, hosts.clone());
    p.net.state(true, false);
    soon("the state arrives", || p.line.state().wifi).await;
    assert!(!p.line.state().passing);
    p.net.state(true, true);
    soon("it passes on", || p.line.state().passing).await;
    // the host tells the next reader of this phone
    let reader = device(&map, 62, true).await;
    let asking = capita_chat_net::files::fetch::Asking::from(&reader, &host.hop())
        .await
        .unwrap();
    let start = Instant::now();
    while asking.sharers(&list.id()).await.unwrap().is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "nobody told the host"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let sharers = asking.sharers(&list.id()).await.unwrap();
    let mine = Arc::new(MemoryFiles::new(1 << 30));
    let mut wish = capita_chat_net::files::fetch::Wish::whole(list.id(), list.bytes(), Vec::new());
    wish.devices = sharers;
    let came = capita_chat_net::files::fetch::fetch(&reader, &wish, &mine)
        .await
        .unwrap();
    assert_eq!(came.from_devices, 20);
    println!("a reader had it from the phone after {:?}", start.elapsed());
    assert_eq!(load(&q).await, Ok(true));
    let kept = FolderFiles::open(two.clone(), 1 << 30).unwrap();
    assert!(kept.list(&list.id()).is_some());

    // off power: at once no more, and soon off the network
    p.net.state(true, false);
    soon("it stops", || !p.line.state().passing).await;
    let start = Instant::now();
    while !asking.sharers(&list.id()).await.unwrap().is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the host still names it"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("the host forgot the phone after {:?}", start.elapsed());
    let start = Instant::now();
    // what is not to be had is a no, not a wait for ever
    assert_eq!(p.line.load([9; 32], 5, hosts).await, Ok(false));
    println!("a file nobody has: {:?}", start.elapsed());
    for dir in [one, two] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}
