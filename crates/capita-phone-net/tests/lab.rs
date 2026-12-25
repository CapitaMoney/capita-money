// SPDX-License-Identifier: AGPL-3.0-only
//! Two phones behind two home routers (Linux network namespaces, patchbay)
//! and our relay in a data centre: the native parts find a way straight from
//! phone to phone, and how much that is worth against the way through the
//! relay, which is all a web view has. Lines as people have them: 50 Mbit/s
//! at home, 8 ms to the provider, 15 ms from there to the data centre.
//! Simulated, not measured on phones.
//!
//! Needs what `services/chat-mailbox/tests/nat.rs` needs; skipped (with a
//! line saying why) without. Its own `main` because the user namespace must
//! be entered before any thread starts.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    missing_docs
)]

use std::collections::BTreeSet;
use std::future::Future;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use capita_chat_net::bridge::app::{BridgeTransport, Line};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::{Connection, Transport};
use capita_phone_net::{PhoneNet, Setup};
use patchbay::{Device, Lab, LinkCondition, LinkDirection, RouterPreset};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Runs `f` on the device's own runtime (its network namespace).
async fn on<T, F, Fut>(dev: &Device, f: F) -> T
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    dev.spawn(move |_| f()).unwrap().await.unwrap()
}

fn certificates(ip: &str) -> (Vec<u8>, String, String) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let names = CertificateParams::new(vec![ip.to_string()]).unwrap();
    let leaf = names.signed_by(&key, &issuer).unwrap();
    (ca_cert.der().to_vec(), leaf.pem(), key.serialize_pem())
}

/// A phone app: its native part in the device's network, joined to a page.
async fn native(dev: &Device, seed: u8, url: &str, ca: &[u8]) -> (BridgeTransport, Arc<PhoneNet>) {
    let network = IrohConfig {
        extra_roots: vec![ca.to_vec()],
        ..IrohConfig::default()
    };
    let setup = Setup {
        network,
        ..Setup::default()
    };
    // Its threads are made from here, so they live in the device's network.
    let net = on(dev, move || async move {
        Arc::new(PhoneNet::start(setup).unwrap())
    })
    .await;
    let (line, mut outbox) = Line::new();
    let (n, l) = (net.clone(), line.clone());
    tokio::spawn(async move {
        while let Some(batch) = outbox.next().await {
            n.heard(&batch);
        }
    });
    let n = net.clone();
    std::thread::spawn(move || {
        while let Some(batch) = n.next() {
            l.heard(&batch);
        }
    });
    let t = line.open([seed; 32], vec![url.to_owned()]).await.unwrap();
    (t, net)
}

/// What a web view has: the relay only.
async fn web(dev: &Device, seed: u8, url: &str, ca: &[u8]) -> IrohTransport {
    let config = IrohConfig {
        secret: [seed; 32],
        relays: vec![url.to_owned()],
        extra_roots: vec![ca.to_vec()],
        ..IrohConfig::default()
    };
    on(dev, move || async move {
        let t = IrohTransport::bind(config).await.unwrap();
        assert!(t.online(Duration::from_secs(15)).await, "relay reached");
        t
    })
    .await
}

const BYTES: usize = 12_000_000;

/// Delay (there and back, the middle of 20) and speed of a connection.
async fn measure<A: Connection, B: Connection>(name: &str, a: &A, b: &B) -> (Duration, f64) {
    let b = b.clone();
    let echo = tokio::spawn(async move {
        let (mut w, mut r) = b.accept().await.unwrap();
        let mut one = [0u8; 64];
        for _ in 0..20 {
            r.read_exact(&mut one).await.unwrap();
            w.write_all(&one).await.unwrap();
            w.flush().await.unwrap();
        }
        let mut all = vec![0u8; 64 * 1024];
        let mut n = 0;
        while n < BYTES {
            n += r.read(&mut all).await.unwrap();
        }
        w.write_all(&one).await.unwrap();
        w.shutdown().await.unwrap();
        // until the other side has read it
        let _ = b.accept().await;
    });
    let (mut w, mut r) = a.open().await.unwrap();
    let mut one = [7u8; 64];
    let mut took = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        w.write_all(&one).await.unwrap();
        w.flush().await.unwrap();
        r.read_exact(&mut one).await.unwrap();
        took.push(start.elapsed());
    }
    took.sort();
    let start = Instant::now();
    w.write_all(&vec![1u8; BYTES]).await.unwrap();
    w.shutdown().await.unwrap();
    r.read_exact(&mut one).await.unwrap();
    let speed = BYTES as f64 * 8.0 / 1e6 / start.elapsed().as_secs_f64();
    println!(
        "{name}: relayed {:?}, there and back {:?}, {speed:.1} Mbit/s",
        a.relayed(),
        took[10]
    );
    a.close();
    echo.await.unwrap();
    (took[10], speed)
}

async fn lab_test() {
    let lab = Lab::new().await.expect("lab");
    let router = |name: &'static str, preset| lab.add_router(name).preset(preset).build();
    let dc = router("dc", RouterPreset::Public).await.unwrap();
    let home1 = router("home1", RouterPreset::Home).await.unwrap();
    let home2 = router("home2", RouterPreset::Home).await.unwrap();
    let device = |name: &'static str, at| lab.add_device(name).uplink(at).build();
    let relay_dev = device("relay", dc.id()).await.unwrap();
    let one = device("one", home1.id()).await.unwrap();
    let two = device("two", home2.id()).await.unwrap();
    let home = LinkCondition::new().rate_mbit(50).latency_ms(8);
    let far = LinkCondition::new().rate_mbit(1000).latency_ms(15);
    for (dev, how) in [(&one, home), (&two, home), (&relay_dev, far)] {
        let iface = dev.iface("eth0").unwrap();
        iface.set_condition(how, LinkDirection::Both).await.unwrap();
    }

    let ip = relay_dev.ip().unwrap().to_string();
    let (ca, cert_pem, key_pem) = certificates(&ip);
    let dir = std::env::temp_dir().join(format!("capita-phone-lab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("relay.crt"), cert_pem).unwrap();
    std::fs::write(dir.join("relay.key"), key_pem).unwrap();
    let settings = format!(
        "http = \"{ip}:3340\"\npublic_urls = [\"https://{ip}:3443\"]\nquic = \"{ip}:7842\"\n[tls]\nhttps = \"{ip}:3443\"\ncert_file = \"relay.crt\"\nkey_file = \"relay.key\"\n"
    );
    std::fs::write(dir.join("relay.toml"), settings).unwrap();
    let settings = capita_chat_relay::Settings::load(&dir.join("relay.toml")).unwrap();
    let spawn = move || async move { capita_chat_relay::spawn(&settings).await.unwrap() };
    let _relay = on(&relay_dev, spawn).await;
    let url = format!("https://{ip}:3443");

    // 1. As it was: both only through the relay.
    let (a, b) = (web(&one, 1, &url, &ca).await, web(&two, 2, &url, &ca).await);
    let (hop, from) = (b.hop(), b.clone());
    let there = tokio::spawn(async move { from.incoming().await.unwrap() });
    let dialing = a.clone();
    let start = Instant::now();
    let c = on(
        &one,
        move || async move { dialing.dial(&hop).await.unwrap() },
    )
    .await;
    println!("through the relay: connected after {:?}", start.elapsed());
    let relay = measure("through the relay", &c, &there.await.unwrap()).await;
    a.shutdown().await;
    b.shutdown().await;

    // 2. Two phone apps that know each other.
    let (a, net_a) = native(&one, 3, &url, &ca).await;
    let (b, net_b) = native(&two, 4, &url, &ca).await;
    a.friends(BTreeSet::from([b.hop().key]));
    b.friends(BTreeSet::from([a.hop().key]));
    let hop = b.hop();
    let start = Instant::now();
    let (c, d) = tokio::join!(a.dial(&hop), b.incoming());
    let (c, d) = (c.unwrap(), d.unwrap());
    println!("phone to phone: connected after {:?}", start.elapsed());
    while c.relayed() != Some(false) || d.relayed() != Some(false) {
        assert!(start.elapsed() < Duration::from_secs(20), "no direct way");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    println!("phone to phone: straight after {:?}", start.elapsed());
    let direct = measure("phone to phone", &c, &d).await;
    assert!(
        direct.0 < relay.0,
        "straight is shorter: {direct:?} {relay:?}"
    );

    // 3. The phone's network goes and comes: the way is found again.
    let (c, d) = tokio::join!(a.dial(&hop), b.incoming());
    let (c, d) = (c.unwrap(), d.unwrap());
    let iface = one.iface("eth0").unwrap();
    iface.link_down().await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    iface.link_up().await.unwrap();
    net_a.changed();
    let start = Instant::now();
    let (mut w, _r) = c.open().await.unwrap();
    w.write_all(b"back").await.unwrap();
    w.flush().await.unwrap();
    let (_w, mut r) = tokio::time::timeout(Duration::from_secs(30), d.accept())
        .await
        .expect("the connection outlives a change of network")
        .unwrap();
    let mut got = [0u8; 4];
    r.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"back");
    println!(
        "after half a second without network: goes on after {:?}",
        start.elapsed()
    );

    net_a.close();
    net_b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

fn main() -> ExitCode {
    let missing = ["tc", "nft"].into_iter().find(|tool| {
        !["/usr/bin", "/sbin", "/usr/sbin"]
            .iter()
            .any(|d| std::path::Path::new(d).join(tool).is_file())
    });
    if let Some(tool) = missing {
        println!("lab: skipped ({tool} not found)");
        return ExitCode::SUCCESS;
    }
    if let Err(e) = patchbay::init_userns() {
        println!("lab: skipped (no user namespace: {e})");
        return ExitCode::SUCCESS;
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(120), lab_test())
            .await
            .expect("the lab finished in time");
    });
    println!("lab: ok");
    // Threads that still wait for a phone's line do not hold the end up.
    std::process::exit(0);
}
