// SPDX-License-Identifier: AGPL-3.0-only
//! The mailbox service end to end, as on the mini server: our relay with a
//! certificate from an own CA, the mailbox from its configuration file,
//! and two test devices run with `capita-chat-try` – one registers and
//! goes offline, the other writes, the first fetches. Then both online:
//! the letter goes directly. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use capita_chat_mailbox::{start, FileChain, HopFile, Settings};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("capita-chat-mailbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn own_ca(dir: &Path) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    std::fs::write(dir.join("ca.pem"), ca_cert.pem()).unwrap();
    std::fs::write(dir.join("relay.crt"), leaf.pem()).unwrap();
    std::fs::write(dir.join("relay.key"), key.serialize_pem()).unwrap();
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn sh(bin: &'static str, args: Vec<String>) -> (bool, String) {
    tokio::task::spawn_blocking(move || {
        let out = Command::new(bin).args(&args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    })
    .await
    .unwrap()
}

const TRY: &str = env!("CARGO_BIN_EXE_capita-chat-try");
const MAILBOX: &str = env!("CARGO_BIN_EXE_capita-chat-mailbox");

fn s(x: &Path) -> String {
    x.display().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_test_devices_meet_through_relay_and_mailbox() {
    let dir = temp("e2e");
    own_ca(&dir);
    let port = free_port();
    std::fs::write(
        dir.join("relay.toml"),
        format!(
            "http = \"127.0.0.1:0\"\npublic_urls = [\"https://localhost:{port}\"]\nquic = \"127.0.0.1:0\"\n[tls]\nhttps = \"127.0.0.1:{port}\"\ncert_file = \"relay.crt\"\nkey_file = \"relay.key\"\n"
        ),
    )
    .unwrap();
    let relay = capita_chat_relay::spawn(
        &capita_chat_relay::Settings::load(&dir.join("relay.toml")).unwrap(),
    )
    .await
    .unwrap();
    let url = format!("https://localhost:{port}");

    // Test members.
    let devices = dir.join("devices");
    let (ok, out) = sh(
        TRY,
        vec![
            "make".into(),
            s(&devices),
            url.clone(),
            s(&dir.join("ca.pem")),
            "alice".into(),
            "bob".into(),
        ],
    )
    .await;
    assert!(ok, "{out}");
    let issuers = out
        .lines()
        .find(|l| l.starts_with("issuers = "))
        .unwrap()
        .to_string();

    // The mailbox, from its configuration file.
    let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    std::fs::copy(devices.join("accounts.toml"), dir.join("accounts.toml")).unwrap();
    std::fs::write(
        dir.join("mailbox.toml"),
        format!(
            "data_dir = \"data\"\nrules = {:?}\nkey_file = \"secrets/mailbox.hex\"\nrelays = [\"{url}\"]\nbind = [\"127.0.0.1:0\"]\ntrust_ca_files = [\"ca.pem\"]\n[chain]\naudience = \"{}\"\n{issuers}\naccounts_file = \"accounts.toml\"\n",
            s(&rules),
            "07".repeat(32)
        ),
    )
    .unwrap();
    let cfg = s(&dir.join("mailbox.toml"));
    let (ok, out) = sh(MAILBOX, vec![cfg.clone(), "key".into()]).await;
    assert!(ok, "{out}");
    assert!(out.contains(&format!("relays = [\"{url}/\"]")), "{out}");
    let (ok, out) = sh(MAILBOX, vec![cfg.clone(), "check".into()]).await;
    assert!(ok && out.contains("accounts: 2"), "{out}");

    let settings = Settings::load(&dir.join("mailbox.toml")).unwrap();
    let running = start(&settings).await.unwrap();
    assert!(running.online, "the mailbox reaches the relay");
    assert_eq!(running.chain.len(), 2);
    let hop = dir.join("hop.toml");
    std::fs::write(&hop, HopFile::text(&running.host.hop()).unwrap()).unwrap();

    // Bob opens his box and goes offline; Alice writes; Bob fetches.
    let (ok, out) = sh(TRY, vec!["card".into(), s(&devices), "bob".into(), s(&hop)]).await;
    assert!(ok, "{out}");
    let card = s(&devices.join("bob.card"));
    let (ok, out) = sh(
        TRY,
        vec![
            "send".into(),
            s(&devices),
            "alice".into(),
            card.clone(),
            "while you were away".into(),
        ],
    )
    .await;
    assert!(ok && out.contains("to the mailbox"), "{out}");
    let (ok, out) = sh(TRY, vec!["fetch".into(), s(&devices), "bob".into()]).await;
    assert!(
        ok && out.contains("1 letters") && out.contains("while you were away"),
        "{out}"
    );
    let (ok, out) = sh(TRY, vec!["fetch".into(), s(&devices), "bob".into()]).await;
    assert!(ok && out.contains("0 letters"), "{out}");

    // Bob online: the letter goes directly.
    let listen = tokio::spawn(sh(
        TRY,
        vec!["listen".into(), s(&devices), "bob".into(), "12".into()],
    ));
    tokio::time::sleep(Duration::from_secs(4)).await;
    let (ok, out) = sh(
        TRY,
        vec![
            "send".into(),
            s(&devices),
            "alice".into(),
            card,
            "now directly".into(),
        ],
    )
    .await;
    assert!(ok && out.contains("sent directly"), "{out}");
    let (ok, out) = listen.await.unwrap();
    assert!(ok && out.contains("now directly"), "{out}");

    // A device not in the accounts file gets nothing in.
    let (ok, out) = sh(
        TRY,
        vec![
            "make".into(),
            s(&dir.join("strangers")),
            url.clone(),
            s(&dir.join("ca.pem")),
            "eve".into(),
        ],
    )
    .await;
    assert!(ok, "{out}");
    let (ok, out) = sh(
        TRY,
        vec![
            "card".into(),
            s(&dir.join("strangers")),
            "eve".into(),
            s(&hop),
        ],
    )
    .await;
    assert!(!ok && out.contains("register"), "{out}");

    // The accounts file is read again when it changes.
    let more = FileChain::open(dir.join("strangers/accounts.toml")).unwrap();
    assert_eq!(more.len(), 1);

    running.host.shutdown().await;
    relay.shutdown().await.unwrap();
}

/// Two hosts, the second with an empty folder: it copies the app's own
/// signed books (`app/content/`) under the values of the rules file and
/// holds the same files afterwards (ADR 0055).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_copies_the_apps_books_from_another_host() {
    let dir = temp("content");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let book = repo.join("app/content");
    std::fs::write(dir.join("accounts.toml"), "").unwrap();
    let config = |name: &str, content: &str| {
        let file = dir.join(format!("{name}.toml"));
        std::fs::write(
            &file,
            format!(
                "data_dir = \"{name}\"\nrules = \"{}\"\nkey_file = \"{name}.key\"\nbind = [\"127.0.0.1:0\"]\n[content]\n{content}\n[chain]\naudience = \"{}\"\naccounts_file = \"accounts.toml\"\n",
                s(&repo.join("rules/alpha.toml")),
                "00".repeat(32),
            ),
        )
        .unwrap();
        let settings = Settings::load(&file).unwrap();
        settings.secret(true).unwrap();
        settings
    };
    let first = start(&config("first", &format!("dir = \"{}\"", s(&book))))
        .await
        .unwrap();
    std::fs::write(
        dir.join("hop.toml"),
        HopFile::text(&first.host.hop()).unwrap(),
    )
    .unwrap();
    let second = start(&config(
        "second",
        "dir = \"books\"\ncopy_from = [\"hop.toml\"]",
    ))
    .await
    .unwrap();

    let named = |d: &Path| {
        let mut files: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().into_string().unwrap(), e.path()))
            // a web server's own file (.htaccess); a page on its way
            .filter(|(name, _)| !name.starts_with('.') && !name.ends_with(".new"))
            .map(|(name, path)| (name, std::fs::read(path).unwrap()))
            .collect();
        files.sort();
        files
    };
    let books = dir.join("books");
    for _ in 0..100 {
        if named(&books).len() >= named(&book).len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(named(&books) == named(&book), "the same files on both");
    first.host.shutdown().await;
    second.host.shutdown().await;
    std::fs::remove_dir_all(dir).unwrap();
}
