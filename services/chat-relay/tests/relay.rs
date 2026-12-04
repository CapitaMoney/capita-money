// SPDX-License-Identifier: AGPL-3.0-only
//! The relay as the alpha runs it: a certificate from an own CA, devices
//! that trust that CA and nothing else special, relay-only connections
//! through it; the allow list; configuration checks. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::{Connection as _, Transport as _};
use capita_chat_relay::{read_allow_file, spawn, Settings};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("capita-chat-relay-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// An own CA and a relay certificate for localhost signed by it; answers
/// the CA certificate (DER).
fn own_ca(dir: &Path) -> Vec<u8> {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    std::fs::write(dir.join("relay.crt"), leaf.pem()).unwrap();
    std::fs::write(dir.join("relay.key"), key.serialize_pem()).unwrap();
    ca_cert.der().to_vec()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn settings(dir: &Path, https: u16, allow: Option<&Path>) -> Settings {
    let text = format!(
        r#"
http = "127.0.0.1:0"
public_urls = ["https://localhost:{https}"]
quic = "127.0.0.1:0"
{allow}
[tls]
https = "127.0.0.1:{https}"
cert_file = "relay.crt"
key_file = "relay.key"

[limits]
bytes_per_second = 10000000
"#,
        allow = allow.map_or(String::new(), |p| format!(
            "allow_file = {:?}",
            p.display().to_string()
        ))
    );
    let path = dir.join("relay.toml");
    std::fs::write(&path, text).unwrap();
    Settings::load(&path).unwrap()
}

async fn device(url: &str, ca: &[u8], secret: u8) -> IrohTransport {
    IrohTransport::bind(IrohConfig {
        secret: [secret; 32],
        relays: vec![url.to_string()],
        direct: false,
        extra_roots: vec![ca.to_vec()],
        ..IrohConfig::default()
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_talk_through_our_relay_with_its_own_ca() {
    let dir = temp("ca");
    let ca = own_ca(&dir);
    let port = free_port();
    let s = settings(&dir, port, None);
    let server = spawn(&s).await.unwrap();
    assert!(server.quic_addr().is_some());
    let url = format!("https://localhost:{port}");

    let a = device(&url, &ca, 1).await;
    let b = device(&url, &ca, 2).await;
    assert!(
        a.online(Duration::from_secs(10)).await,
        "a reaches the relay"
    );
    assert!(
        b.online(Duration::from_secs(10)).await,
        "b reaches the relay"
    );
    assert_eq!(b.hop().relays, vec![format!("{url}/")]);

    let conn = a.dial(&b.hop()).await.unwrap();
    let (mut w, _r) = capita_chat_net::Connection::open(&conn).await.unwrap();
    w.write_all(b"through the relay").await.unwrap();
    w.shutdown().await.unwrap();
    let inc = b.incoming().await.unwrap();
    let (_w2, mut r2) = inc.accept().await.unwrap();
    let mut got = Vec::new();
    r2.read_to_end(&mut got).await.unwrap();
    assert_eq!(got, b"through the relay");
    assert_eq!(conn.relayed(), Some(true));
    a.shutdown().await;
    b.shutdown().await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_does_not_trust_the_ca_does_not_get_in() {
    let dir = temp("untrusted");
    let _ca = own_ca(&dir);
    let port = free_port();
    let server = spawn(&settings(&dir, port, None)).await.unwrap();
    let url = format!("https://localhost:{port}");
    let a = IrohTransport::bind(IrohConfig {
        secret: [3; 32],
        relays: vec![url],
        direct: false,
        ..IrohConfig::default()
    })
    .await
    .unwrap();
    assert!(!a.online(Duration::from_secs(3)).await);
    a.shutdown().await;
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_listed_keys_use_a_relay_with_an_allow_file() {
    let dir = temp("allow");
    let ca = own_ca(&dir);
    let port = free_port();
    let listed = iroh::SecretKey::from_bytes(&[4; 32]).public();
    let allow = dir.join("allow.txt");
    std::fs::write(&allow, format!("# test keys\n{listed}\n")).unwrap();
    assert_eq!(read_allow_file(&allow).unwrap().len(), 1);
    let server = spawn(&settings(&dir, port, Some(&allow))).await.unwrap();
    let url = format!("https://localhost:{port}");
    let ok = device(&url, &ca, 4).await;
    let no = device(&url, &ca, 5).await;
    assert!(ok.online(Duration::from_secs(10)).await);
    assert!(!no.online(Duration::from_secs(3)).await);
    ok.shutdown().await;
    no.shutdown().await;
    server.shutdown().await.unwrap();
}

#[test]
fn settings_that_cannot_work_are_refused() {
    let dir = temp("bad");
    let load = |text: &str| {
        let p = dir.join("r.toml");
        std::fs::write(&p, text).unwrap();
        Settings::load(&p)
    };
    assert!(load("http = \"0.0.0.0:1\"\npublic_urls = []\n").is_err());
    assert!(load("http = \"0.0.0.0:1\"\npublic_urls = [\"ftp://x\"]\n").is_err());
    assert!(
        load("http = \"0.0.0.0:1\"\npublic_urls = [\"https://x\"]\nquic = \"0.0.0.0:2\"\n")
            .is_err()
    );
    assert!(load(
        "http = \"0.0.0.0:1\"\npublic_urls = [\"https://x\"]\n[tls]\nhttps = \"0.0.0.0:3\"\n"
    )
    .is_err());
    assert!(load("http = \"0.0.0.0:1\"\npublic_urls = [\"https://x\"]\nfoo = 1\n").is_err());
    let s = load("http = \"0.0.0.0:1\"\npublic_urls = [\"https://x\"]\n").unwrap();
    assert!(s.tls.is_none());
    std::fs::write(dir.join("bad-allow.txt"), "nonsense\n").unwrap();
    assert!(read_allow_file(&dir.join("bad-allow.txt")).is_err());
}
