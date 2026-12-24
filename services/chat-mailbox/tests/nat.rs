// SPDX-License-Identifier: AGPL-3.0-only
//! The chat network behind real NATs (Linux network namespaces, patchbay):
//! our relay and a mailbox in a data centre, members behind home routers
//! (endpoint-independent mapping: hole punching works) and behind
//! symmetric carrier NAT (only the relay works), a phone whose link goes
//! down. Test data only.
//!
//! Needs unprivileged user namespaces, `tc` and `nft`; skipped (with a
//! line saying why) where they are missing. Its own `main` because the
//! user namespace must be entered before any thread starts.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use std::future::Future;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::{MemoryChain, Trusted};
use capita_chat::check::Identity;
use capita_chat::group::ChatDevice;
use capita_chat::name::NameCard;
use capita_chat::post::{Post, SignedPost};
use capita_chat::quota::Limits;
use capita_chat::reach::{Hop, SignedReach};
use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat_net::check::Checker;
use capita_chat_net::host::{Host, HostConfig, MemoryStore};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::node::{draft_reach, Delivery, Incoming, Node, NodeConfig};
use capita_chat_net::{Connection as _, Transport as _};
use capita_keys::encoding::account_of;
use capita_keys::types::{Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};
use patchbay::{Device, Lab, RouterPreset};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::sync::mpsc;

const DAY: u64 = 86_400;
const TODAY: u32 = 20_500;
const DAYS: u32 = 30;
const AUDIENCE: Audience = Audience([7; 32]);

type N = Node<IrohTransport, MemoryChain>;

struct World {
    chain: Arc<MemoryChain>,
    issuer: SigningKey,
    now: Arc<AtomicU64>,
}

struct Member {
    account: [u8; 32],
    device: Arc<ChatDevice>,
    identity: Identity,
    box_seed: [u8; 32],
}

fn member_keys(seed: u8) -> (SigningKey, [u8; 32]) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let account = account_of(&DeviceKey::Ed25519(key.verifying_key().to_bytes()));
    (key, account)
}

impl World {
    fn new(seeds: &[u8]) -> Self {
        let mut chain = MemoryChain::new();
        for s in seeds {
            let (key, account) = member_keys(*s);
            chain.open(account, DeviceKey::Ed25519(key.verifying_key().to_bytes()));
            chain.verify(&account, [*s; 32]);
        }
        Self {
            chain: Arc::new(chain),
            issuer: SigningKey::from_bytes(&[200; 32]),
            now: Arc::new(AtomicU64::new(u64::from(TODAY) * DAY + DAY / 2)),
        }
    }

    fn checker(&self) -> Checker<MemoryChain> {
        let now = self.now.clone();
        Checker {
            chain: self.chain.clone(),
            audience: AUDIENCE,
            trusted: Arc::new(Trusted {
                issuers: vec![self.issuer.verifying_key().to_bytes()],
                ..Trusted::default()
            }),
            cert_days: DAYS,
            clock: Arc::new(move || now.load(Ordering::SeqCst)),
        }
    }

    fn member(&self, seed: u8) -> Member {
        let (key, account) = member_keys(seed);
        let mut device = ChatDevice::from_seed(&[seed.wrapping_add(100); 32]).unwrap();
        let cert = ChatCert {
            account,
            signer: DeviceKey::Ed25519(key.verifying_key().to_bytes()),
            chat_key: device.chat_key().unwrap(),
            kind: Kind::Person,
            from_day: TODAY,
            until_day: TODAY + DAYS - 1,
        };
        let proof = Proof::Ed25519(key.sign(&cert.challenge(&AUDIENCE)).to_bytes());
        let identity = Identity {
            cert: SignedCert { cert, proof },
            name: Some(NameCard::sign(&self.issuer, account, "Erika Mustermann", TODAY).unwrap()),
            chosen: None,
        };
        device.set_identity(identity.clone());
        Member {
            account,
            device: Arc::new(device),
            identity,
            box_seed: [seed.wrapping_add(50); 32],
        }
    }
}

fn host_config() -> HostConfig {
    HostConfig::new(
        14,
        262_144,
        16_777_216,
        30,
        Limits {
            messages_per_day: 200,
            unverified_messages_per_day: 30,
            posts_per_day: 20,
        },
    )
}

fn node_config() -> NodeConfig {
    let mut c = NodeConfig::new(262_144, host_config().limits);
    c.dial_timeout = Duration::from_secs(4);
    c
}

/// Runs `f` on the device's own runtime (its network namespace).
async fn on<T, F, Fut>(dev: &Device, f: F) -> T
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    dev.spawn(move |_| f()).unwrap().await.unwrap()
}

struct Phone {
    dev: Device,
    node: N,
    rx: mpsc::Receiver<Incoming>,
}

async fn phone(
    w: &World,
    dev: &Device,
    m: &Member,
    seed: u8,
    relay: &str,
    ca: &[u8],
    mailbox: Option<Hop>,
) -> Phone {
    let (relay, ca) = (relay.to_string(), ca.to_vec());
    let (checker, identity, device) = (w.checker(), m.identity.clone(), m.device.clone());
    let box_seed = m.box_seed;
    let (node, rx) = on(dev, move || async move {
        let t = IrohTransport::bind(IrohConfig {
            secret: [seed; 32],
            relays: vec![relay],
            direct: true,
            extra_roots: vec![ca],
            ..IrohConfig::default()
        })
        .await
        .unwrap();
        assert!(t.online(Duration::from_secs(15)).await, "relay reached");
        let box_key = BoxKey::from_seed(box_seed).unwrap();
        let reach = device
            .sign_reach(draft_reach(t.hop(), &box_key, mailbox, TODAY, DAYS))
            .unwrap();
        Node::start(t, checker, identity, reach, box_key, node_config()).unwrap()
    })
    .await;
    Phone {
        dev: dev.clone(),
        node,
        rx,
    }
}

async fn send(
    p: &Phone,
    to: SignedReach,
    text: &str,
) -> Result<Delivery, capita_chat_net::NetError> {
    let node = p.node.clone();
    let letter = Letter::new(LetterKind::Other(42), text.as_bytes().to_vec());
    on(&p.dev, move || async move { node.send(&to, &letter).await }).await
}

async fn relayed(p: &Phone, to: Hop) -> Option<bool> {
    let node = p.node.clone();
    on(&p.dev, move || async move {
        let (conn, _) = node.connect(&to).await.ok()?;
        conn.relayed()
    })
    .await
}

async fn next_text(p: &mut Phone, secs: u64) -> String {
    match tokio::time::timeout(Duration::from_secs(secs), p.rx.recv()).await {
        Ok(Some(Incoming::Letter { letter, .. })) => String::from_utf8(letter.body).unwrap(),
        Ok(Some(Incoming::Post { post, .. })) => post.post.text,
        other => panic!("nothing arrived: {other:?}"),
    }
}

fn certificates(ip: &str) -> (Vec<u8>, String, String) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec![ip.to_string()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    (ca_cert.der().to_vec(), leaf.pem(), key.serialize_pem())
}

fn missing_tools() -> Option<String> {
    for tool in ["tc", "nft"] {
        let found = std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path)
                .chain(["/sbin".into(), "/usr/sbin".into()])
                .any(|d| d.join(tool).is_file())
        });
        if !found {
            return Some(format!("{tool} not found"));
        }
    }
    None
}

#[allow(clippy::too_many_lines)]
async fn lab_test() {
    let lab = Lab::new().await.expect("lab");
    let dc = lab
        .add_router("dc")
        .preset(RouterPreset::Public)
        .build()
        .await
        .unwrap();
    let home1 = lab
        .add_router("home1")
        .preset(RouterPreset::Home)
        .build()
        .await
        .unwrap();
    let home2 = lab
        .add_router("home2")
        .preset(RouterPreset::Home)
        .build()
        .await
        .unwrap();
    let cgnat1 = lab
        .add_router("cgnat1")
        .preset(RouterPreset::IspCgnatSymmetric)
        .build()
        .await
        .unwrap();
    let cgnat2 = lab
        .add_router("cgnat2")
        .preset(RouterPreset::IspCgnatSymmetric)
        .build()
        .await
        .unwrap();
    let relay_dev = lab
        .add_device("relay")
        .uplink(dc.id())
        .build()
        .await
        .unwrap();
    let mailbox_dev = lab
        .add_device("mailbox")
        .uplink(dc.id())
        .build()
        .await
        .unwrap();
    let alice_dev = lab
        .add_device("alice")
        .uplink(home1.id())
        .build()
        .await
        .unwrap();
    let bob_dev = lab
        .add_device("bob")
        .uplink(home2.id())
        .build()
        .await
        .unwrap();
    let carol_dev = lab
        .add_device("carol")
        .uplink(cgnat1.id())
        .build()
        .await
        .unwrap();
    let dave_dev = lab
        .add_device("dave")
        .uplink(cgnat2.id())
        .build()
        .await
        .unwrap();

    // Our relay, with a certificate of an own CA for its address.
    let ip = relay_dev.ip().unwrap().to_string();
    let (ca, cert_pem, key_pem) = certificates(&ip);
    let dir = std::env::temp_dir().join(format!("capita-chat-nat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("relay.crt"), cert_pem).unwrap();
    std::fs::write(dir.join("relay.key"), key_pem).unwrap();
    std::fs::write(
        dir.join("relay.toml"),
        format!(
            "http = \"{ip}:3340\"\npublic_urls = [\"https://{ip}:3443\"]\nquic = \"{ip}:7842\"\n[tls]\nhttps = \"{ip}:3443\"\ncert_file = \"relay.crt\"\nkey_file = \"relay.key\"\n"
        ),
    )
    .unwrap();
    let settings = capita_chat_relay::Settings::load(&dir.join("relay.toml")).unwrap();
    let _relay = on(&relay_dev, move || async move {
        capita_chat_relay::spawn(&settings).await.unwrap()
    })
    .await;
    let url = format!("https://{ip}:3443");

    // The mailbox in the data centre.
    let w = World::new(&[1, 2, 3, 4]);
    let (checker, url2, ca2) = (w.checker(), url.clone(), ca.clone());
    let host = on(&mailbox_dev, move || async move {
        let t = IrohTransport::bind(IrohConfig {
            secret: [90; 32],
            relays: vec![url2],
            direct: true,
            publish_direct: true,
            extra_roots: vec![ca2],
            ..IrohConfig::default()
        })
        .await
        .unwrap();
        assert!(t.online(Duration::from_secs(15)).await);
        Host::start(t, checker, MemoryStore::default(), host_config()).await
    })
    .await;
    let mb = host.hop();
    println!("mailbox hop: {mb:?}");

    let (ma, mb_, mc, md) = (w.member(1), w.member(2), w.member(3), w.member(4));
    let mut alice = phone(&w, &alice_dev, &ma, 11, &url, &ca, Some(mb.clone())).await;
    let mut bob = phone(&w, &bob_dev, &mb_, 12, &url, &ca, Some(mb.clone())).await;
    let mut carol = phone(&w, &carol_dev, &mc, 13, &url, &ca, Some(mb.clone())).await;
    let mut dave = phone(&w, &dave_dev, &md, 14, &url, &ca, Some(mb.clone())).await;
    for p in [&alice, &bob, &carol, &dave] {
        let node = p.node.clone();
        on(
            &p.dev,
            move || async move { node.register().await.unwrap() },
        )
        .await;
    }

    // 1. Two home routers: the letter goes at once (through the relay),
    // then hole punching finds the direct path.
    let card = bob.node.reach();
    assert_eq!(
        send(&alice, card.clone(), "home to home").await,
        Ok(Delivery::Direct)
    );
    assert_eq!(next_text(&mut bob, 10).await, "home to home");
    let mut direct = false;
    for _ in 0..40 {
        if relayed(&alice, card.reach.device.clone()).await == Some(false) {
            direct = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    println!("home to home: direct path found: {direct}");
    assert!(direct, "hole punching between two home routers");

    // 2. Two symmetric carrier NATs: only the relay; the letter still goes.
    let card = dave.node.reach();
    assert_eq!(
        send(&carol, card.clone(), "cgnat to cgnat").await,
        Ok(Delivery::Direct)
    );
    assert_eq!(next_text(&mut dave, 10).await, "cgnat to cgnat");
    let path = relayed(&carol, card.reach.device.clone()).await;
    println!("cgnat to cgnat: relayed: {path:?}");
    assert_eq!(path, Some(true));

    // 3. Home and carrier NAT, both ways.
    assert_eq!(
        send(&alice, carol.node.reach(), "home to cgnat").await,
        Ok(Delivery::Direct)
    );
    assert_eq!(next_text(&mut carol, 10).await, "home to cgnat");
    assert_eq!(
        send(&carol, alice.node.reach(), "cgnat to home").await,
        Ok(Delivery::Direct)
    );
    assert_eq!(next_text(&mut alice, 10).await, "cgnat to home");

    // 4. Bob's link goes down (a phone in a tunnel): the letter waits in
    // the mailbox; back online, Bob fetches it.
    let bob_card = bob.node.reach();
    bob.dev.iface("eth0").unwrap().link_down().await.unwrap();
    let sent = send(&dave, bob_card, "while offline").await;
    assert_eq!(sent, Ok(Delivery::Mailbox(mb.key)));
    bob.dev.iface("eth0").unwrap().link_up().await.unwrap();
    let node = bob.node.clone();
    let mut fetched = 0;
    for _ in 0..20 {
        let n = node.clone();
        match on(&bob.dev, move || async move { n.fetch().await }).await {
            Ok(k) => {
                fetched = k;
                break;
            }
            Err(e) => {
                println!("bob not back yet: {e}");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
    assert_eq!(fetched, 1);
    assert_eq!(next_text(&mut bob, 5).await, "while offline");

    // 5. A forum across all NATs, the mailbox as keeper.
    let forum = [42; 32];
    for p in [&alice, &bob, &carol, &dave] {
        let (node, keeper) = (p.node.clone(), mb.clone());
        on(&p.dev, move || async move {
            node.follow(forum, &[keeper], None).await.unwrap();
        })
        .await;
    }
    let post = w.checker().with(|ctx| {
        SignedPost::write(
            &ma.device,
            ctx,
            Post {
                forum,
                parent: None,
                day: TODAY,
                text: "forum across NATs".into(),
            },
        )
        .unwrap()
    });
    let node = alice.node.clone();
    on(&alice.dev, move || async move {
        node.publish(&post).await.unwrap()
    })
    .await;
    for p in [&mut bob, &mut carol, &mut dave] {
        assert_eq!(next_text(p, 20).await, "forum across NATs");
    }
    println!("forum post reached members behind every kind of NAT");

    let _ = ma.account;
    for p in [&alice, &bob, &carol, &dave] {
        let node = p.node.clone();
        on(&p.dev, move || async move { node.shutdown().await }).await;
    }
    on(&mailbox_dev, move || async move { host.shutdown().await }).await;
    let _ = std::fs::remove_dir_all(&dir);
}

fn main() -> ExitCode {
    if !cfg!(target_os = "linux") {
        println!("nat: skipped (Linux only)");
        return ExitCode::SUCCESS;
    }
    if let Some(why) = missing_tools() {
        println!("nat: skipped ({why})");
        return ExitCode::SUCCESS;
    }
    if let Err(e) = patchbay::init_userns() {
        println!("nat: skipped (no user namespace: {e})");
        return ExitCode::SUCCESS;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(240), lab_test())
            .await
            .expect("the NAT lab finished in time");
    });
    println!("nat: ok");
    ExitCode::SUCCESS
}
