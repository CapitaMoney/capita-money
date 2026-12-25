// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-chat-try` – test devices for the chat network, to try a mailbox
//! and a relay between real machines (runbook of the mini server). Test
//! data only: invented members, an invented identity service.
//!
//! ```text
//! capita-chat-try make <dir> <relay url | -> <ca.pem | -> <name>...
//!     test members, accounts.toml and issuer key for the mailbox, try.toml
//! capita-chat-try card <dir> <name> <mailbox hop.toml>
//!     register at the mailbox, write <dir>/<name>.card, go offline
//! capita-chat-try listen <dir> <name> <seconds>
//!     be online: fetch the box, then print letters as they come
//! capita-chat-try send <dir> <name> <card file> <text>
//!     send a letter: directly if the other is online, else to its mailbox
//! capita-chat-try fetch <dir> <name>
//!     take the letters waiting in the own box
//! ```
//!
//! Copy the whole `<dir>` to every machine that runs a test device; give
//! the mailbox `accounts.toml` and the issuer key `make` prints.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use std::sync::Arc;

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::Trusted;
use capita_chat::check::Identity;
use capita_chat::group::ChatDevice;
use capita_chat::name::NameCard;
use capita_chat::quota::Limits;
use capita_chat::reach::SignedReach;
use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat_mailbox::{
    hex, read_or_make_secret, unhex, AccountEntry, AccountsFile, FileChain, HopFile,
};
use capita_chat_net::check::{system_clock, Checker};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::node::{draft_reach, Delivery, Incoming, Node, NodeConfig, Via};
use capita_chat_net::{Connection as _, Transport as _};
use capita_keys::encoding::account_of;
use capita_keys::types::{Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

const USAGE: &str = "usage: capita-chat-try make <dir> <relay url|-> <ca.pem|-> <name>... | card <dir> <name> <mailbox hop.toml> | listen <dir> <name> <seconds> | send <dir> <name> <card file> <text> | fetch <dir> <name>";
/// The test chain's audience (not a real chain).
const TEST_AUDIENCE: [u8; 32] = [7; 32];
const CERT_DAYS: u32 = 30;

/// `<dir>/try.toml`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TryFile {
    audience: String,
    relays: Vec<String>,
    ca_files: Vec<String>,
    /// UDP too (false: relay only, as in a browser).
    direct: bool,
}

/// `<dir>/<name>.toml`: the member's seeds (test data).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MemberFile {
    name: String,
    account_seed: String,
    chat_seed: String,
    box_seed: String,
    net_seed: String,
    person: String,
}

fn seed() -> Result<String, String> {
    let mut s = [0u8; 32];
    getrandom::fill(&mut s).map_err(|e| e.to_string())?;
    Ok(hex(&s))
}

fn read_toml<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = toml::to_string(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn make(dir: &Path, relay: &str, ca: &str, names: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let issuer = SigningKey::from_bytes(&read_or_make_secret(&dir.join("issuer.hex"), true)?);
    let mut ca_files = Vec::new();
    if ca != "-" {
        std::fs::copy(ca, dir.join("ca.pem")).map_err(|e| format!("{ca}: {e}"))?;
        ca_files.push("ca.pem".to_string());
    }
    write_toml(
        &dir.join("try.toml"),
        &TryFile {
            audience: hex(&TEST_AUDIENCE),
            relays: if relay == "-" {
                Vec::new()
            } else {
                vec![relay.to_string()]
            },
            ca_files,
            direct: true,
        },
    )?;
    let mut accounts = AccountsFile::default();
    for name in names {
        let m = MemberFile {
            name: name.clone(),
            account_seed: seed()?,
            chat_seed: seed()?,
            box_seed: seed()?,
            net_seed: seed()?,
            person: seed()?,
        };
        write_toml(&dir.join(format!("{name}.toml")), &m)?;
        let key = SigningKey::from_bytes(&unhex::<32>(&m.account_seed)?);
        let device_key = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        accounts.account.push(AccountEntry {
            account: hex(&account_of(&device_key)),
            keys: vec![format!("ed25519:{}", hex(&key.verifying_key().to_bytes()))],
            person: Some(m.person.clone()),
            active: true,
            minor: false,
            posting_ban_until: None,
            social_ban_until: None,
        });
    }
    write_toml(&dir.join("accounts.toml"), &accounts)?;
    println!("made {} test members in {}", names.len(), dir.display());
    println!("for the mailbox configuration:");
    println!("[chain]");
    println!("audience = \"{}\"", hex(&TEST_AUDIENCE));
    println!(
        "issuers = [\"{}\"]",
        hex(&issuer.verifying_key().to_bytes())
    );
    println!(
        "accounts_file = \"accounts.toml\"   # copy {}/accounts.toml",
        dir.display()
    );
    Ok(())
}

struct Device {
    node: Node<IrohTransport, FileChain>,
    rx: mpsc::Receiver<Incoming>,
    name: String,
}

fn today() -> u32 {
    u32::try_from(system_clock()() / 86_400).unwrap_or(u32::MAX)
}

async fn device(
    dir: &Path,
    name: &str,
    mailbox: Option<capita_chat::reach::Hop>,
) -> Result<Device, String> {
    let t: TryFile = read_toml(&dir.join("try.toml"))?;
    let m: MemberFile = read_toml(&dir.join(format!("{name}.toml")))?;
    let audience = Audience(unhex::<32>(&t.audience)?);
    let issuer = SigningKey::from_bytes(&read_or_make_secret(&dir.join("issuer.hex"), false)?);
    let key = SigningKey::from_bytes(&unhex::<32>(&m.account_seed)?);
    let signer = DeviceKey::Ed25519(key.verifying_key().to_bytes());
    let account = account_of(&signer);
    let mut chat = ChatDevice::from_seed(&unhex::<32>(&m.chat_seed)?).map_err(|e| e.to_string())?;
    let day = today();
    let cert = ChatCert {
        account,
        signer,
        chat_key: chat.chat_key().map_err(|e| e.to_string())?,
        kind: Kind::Person,
        from_day: day,
        until_day: day.saturating_add(CERT_DAYS.saturating_sub(1)),
    };
    let proof = Proof::Ed25519(key.sign(&cert.challenge(&audience)).to_bytes());
    let name_card = NameCard::sign(&issuer, account, &m.name, day).map_err(|e| e.to_string())?;
    let identity = Identity {
        cert: SignedCert { cert, proof },
        name: Some(name_card),
        chosen: None,
    };
    chat.set_identity(identity.clone());
    let mut roots = Vec::new();
    for f in &t.ca_files {
        let pem = std::fs::read(dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
        roots.extend(pem_certs(&pem)?);
    }
    let transport = IrohTransport::bind(IrohConfig {
        secret: unhex::<32>(&m.net_seed)?,
        relays: t.relays.clone(),
        bind: Vec::new(),
        direct: t.direct,
        publish_direct: false,
        known_only: false,
        no_port_mapping: false,
        extra_roots: roots,
        insecure_relay_tls: false,
    })
    .await
    .map_err(|e| e.to_string())?;
    if !t.relays.is_empty() && !transport.online(Duration::from_secs(10)).await {
        eprintln!("{name}: relay not reached (yet)");
    }
    let box_key = BoxKey::from_seed(unhex::<32>(&m.box_seed)?).map_err(|e| e.to_string())?;
    let reach = chat
        .sign_reach(draft_reach(
            transport.hop(),
            &box_key,
            mailbox,
            day,
            CERT_DAYS,
        ))
        .map_err(|e| e.to_string())?;
    let checker = Checker {
        chain: FileChain::open(dir.join("accounts.toml"))?,
        audience,
        trusted: Arc::new(Trusted {
            issuers: vec![issuer.verifying_key().to_bytes()],
            ..Trusted::default()
        }),
        cert_days: CERT_DAYS,
        clock: system_clock(),
    };
    let (node, rx) = Node::start(
        transport,
        checker,
        identity,
        reach,
        box_key,
        NodeConfig::new(
            262_144,
            Limits {
                messages_per_day: 200,
                unverified_messages_per_day: 30,
                posts_per_day: 20,
            },
        ),
    )
    .map_err(|e| e.to_string())?;
    Ok(Device {
        node,
        rx,
        name: name.to_string(),
    })
}

fn pem_certs(pem: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    use rustls_pki_types::pem::PemObject as _;
    rustls_pki_types::CertificateDer::pem_slice_iter(pem)
        .map(|c| c.map(|c| c.to_vec()).map_err(|e| e.to_string()))
        .collect()
}

fn mailbox_of(dir: &Path, name: &str) -> Result<Option<capita_chat::reach::Hop>, String> {
    let p = dir.join(format!("{name}.mailbox.toml"));
    if p.exists() {
        HopFile::read(&p).map(Some)
    } else {
        Ok(None)
    }
}

fn show(name: &str, i: &Incoming) {
    match i {
        Incoming::Letter { letter, via, .. } => {
            let via = match via {
                Via::Direct(account) => format!("directly from account {}", hex(account)),
                Via::Mailbox(key) => format!("from mailbox {}", hex(key)),
            };
            println!(
                "{name}: letter {via}: {}",
                String::from_utf8_lossy(&letter.body)
            );
        }
        Incoming::Post { post, .. } => println!("{name}: post: {}", post.post.text),
    }
}

fn write_card(dir: &Path, d: &Device) -> Result<PathBuf, String> {
    let card = d.node.reach().to_bytes().map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.card", d.name));
    std::fs::write(&path, format!("{}\n", hex(&card)))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).cloned().ok_or(USAGE);
    let cmd = arg(0)?;
    let dir = PathBuf::from(arg(1)?);
    match cmd.as_str() {
        "make" => make(&dir, &arg(2)?, &arg(3)?, args.get(4..).unwrap_or(&[])),
        "card" => {
            let name = arg(2)?;
            let hop_path = PathBuf::from(arg(3)?);
            let mailbox = HopFile::read(&hop_path)?;
            std::fs::copy(&hop_path, dir.join(format!("{name}.mailbox.toml")))
                .map_err(|e| e.to_string())?;
            let d = device(&dir, &name, Some(mailbox)).await?;
            d.node
                .register()
                .await
                .map_err(|e| format!("register: {e}"))?;
            let path = write_card(&dir, &d)?;
            println!("{name}: box opened; card in {}", path.display());
            d.node.shutdown().await;
            Ok(())
        }
        "listen" => {
            let name = arg(2)?;
            let secs: u64 = arg(3)?.parse().map_err(|_| USAGE)?;
            let mut d = device(&dir, &name, mailbox_of(&dir, &name)?).await?;
            if d.node.reach().reach.mailbox.is_some() {
                d.node
                    .register()
                    .await
                    .map_err(|e| format!("register: {e}"))?;
                let n = d.node.fetch().await.map_err(|e| format!("fetch: {e}"))?;
                println!("{name}: {n} letters waited in the box");
            }
            let path = write_card(&dir, &d)?;
            println!("{name}: online for {secs} s; card in {}", path.display());
            let end = tokio::time::Instant::now()
                .checked_add(Duration::from_secs(secs))
                .ok_or(USAGE)?;
            while let Ok(Some(i)) = tokio::time::timeout_at(end, d.rx.recv()).await {
                show(&name, &i);
            }
            d.node.shutdown().await;
            Ok(())
        }
        "send" => {
            let name = arg(2)?;
            let card_text = std::fs::read_to_string(arg(3)?).map_err(|e| e.to_string())?;
            let text = arg(4)?;
            let card =
                SignedReach::from_bytes(&unhex_vec(&card_text)?).map_err(|e| e.to_string())?;
            let d = device(&dir, &name, mailbox_of(&dir, &name)?).await?;
            let letter = Letter::new(LetterKind::Other(42), text.into_bytes());
            let started = std::time::Instant::now();
            let sent = d
                .node
                .send(&card, &letter)
                .await
                .map_err(|e| format!("send: {e}"))?;
            let how = match sent {
                Delivery::Direct => {
                    let (conn, _) = d
                        .node
                        .connect(&card.reach.device)
                        .await
                        .map_err(|e| e.to_string())?;
                    match conn.relayed() {
                        Some(true) => "directly, through the relay".to_string(),
                        Some(false) => "directly, on a direct path".to_string(),
                        None => "directly".to_string(),
                    }
                }
                Delivery::Mailbox(k) => format!("to the mailbox {}", hex(&k)),
            };
            println!("{name}: sent {how} in {} ms", started.elapsed().as_millis());
            d.node.shutdown().await;
            Ok(())
        }
        "fetch" => {
            let name = arg(2)?;
            let mut d = device(&dir, &name, mailbox_of(&dir, &name)?).await?;
            let n = d.node.fetch().await.map_err(|e| format!("fetch: {e}"))?;
            println!("{name}: {n} letters");
            for _ in 0..n {
                if let Ok(Some(i)) = tokio::time::timeout(Duration::from_secs(2), d.rx.recv()).await
                {
                    show(&name, &i);
                }
            }
            d.node.shutdown().await;
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn unhex_vec(text: &str) -> Result<Vec<u8>, String> {
    let t = text.trim();
    if !t.len().is_multiple_of(2) {
        return Err("odd hex".into());
    }
    (0..t.len())
        .step_by(2)
        .map(|i| {
            t.get(i..i.saturating_add(2))
                .and_then(|p| u8::from_str_radix(p, 16).ok())
                .ok_or_else(|| "not hex".to_string())
        })
        .collect()
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("error")),
        )
        .with_writer(std::io::stderr)
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capita-chat-try: {e}");
            ExitCode::FAILURE
        }
    }
}
