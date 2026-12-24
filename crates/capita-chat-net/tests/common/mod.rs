// SPDX-License-Identifier: AGPL-3.0-only
//! Test data shared by the network tests: a chain in memory that tests may
//! change while nodes run, a clock that tests move, members with chat keys
//! and box keys. Only invented test data.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::{AccountInfo, ChainView, MemoryChain, Person, Trusted};
use capita_chat::check::Identity;
use capita_chat::group::ChatDevice;
use capita_chat::name::NameCard;
use capita_chat::post::{Post, SignedPost};
use capita_chat::quota::Limits;
use capita_chat::reach::{Hop, SignedReach};
use capita_chat::seal::BoxKey;
use capita_chat_net::check::Checker;
use capita_chat_net::host::{Host, HostConfig, MemoryStore, Store};
use capita_chat_net::node::{draft_reach, Incoming, Node, NodeConfig};
use capita_chat_net::Transport;
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};
use tokio::sync::mpsc;

pub const DAY: u64 = 86_400;
pub const TODAY: u32 = 20_500;
pub const DAYS: u32 = 30;
pub const AUDIENCE: Audience = Audience([7; 32]);

/// A chain view tests may change while nodes read it.
#[derive(Default)]
pub struct SharedChain(
    pub RwLock<MemoryChain>,
    pub RwLock<Option<Arc<Trusted>>>,
    /// Nothing is known just now.
    pub AtomicBool,
);

impl ChainView for SharedChain {
    fn knows(&self, account: &AccountBytes) -> bool {
        !self.2.load(Ordering::SeqCst) && self.0.read().unwrap().knows(account)
    }
    fn account(&self, account: &AccountBytes) -> Option<AccountInfo> {
        if !self.knows(account) {
            return None;
        }
        self.0.read().unwrap().account(account)
    }
    fn first_account_of(&self, person: &Person) -> Option<AccountBytes> {
        self.0.read().unwrap().first_account_of(person)
    }
    fn trusted(&self) -> Option<Arc<Trusted>> {
        self.1.read().unwrap().clone()
    }
}

/// One member: Capita key, account, chat device, box key.
pub struct Member {
    pub key: SigningKey,
    pub account: AccountBytes,
    pub device: ChatDevice,
    pub identity: Identity,
    pub box_key: BoxKey,
}

impl Member {
    pub fn chat_key(&self) -> [u8; 32] {
        self.identity.cert.cert.chat_key
    }
}

pub struct World {
    pub chain: Arc<SharedChain>,
    pub issuer: SigningKey,
    pub issuers: Vec<[u8; 32]>,
    pub now: Arc<AtomicU64>,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> Self {
        let issuer = SigningKey::from_bytes(&[200; 32]);
        let issuers = vec![issuer.verifying_key().to_bytes()];
        Self {
            chain: Arc::new(SharedChain::default()),
            issuer,
            issuers,
            // Noon of TODAY.
            now: Arc::new(AtomicU64::new(u64::from(TODAY) * DAY + DAY / 2)),
        }
    }

    pub fn today(&self) -> u32 {
        u32::try_from(self.now.load(Ordering::SeqCst) / DAY).unwrap()
    }

    pub fn advance(&self, secs: u64) {
        self.now.fetch_add(secs, Ordering::SeqCst);
    }

    pub fn checker(&self) -> Checker<SharedChain> {
        let now = self.now.clone();
        Checker {
            chain: self.chain.clone(),
            audience: AUDIENCE,
            trusted: Arc::new(Trusted {
                issuers: self.issuers.clone(),
                ..Trusted::default()
            }),
            cert_days: DAYS,
            clock: Arc::new(move || now.load(Ordering::SeqCst)),
        }
    }

    /// Opens an account; `person` = verified as that person (`None`: an
    /// account nobody verified).
    pub fn member(&self, seed: u8, person: Option<u8>) -> Member {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let device_key = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        let account = account_of(&device_key);
        {
            let mut chain = self.chain.0.write().unwrap();
            chain.open(account, device_key);
            if let Some(p) = person {
                chain.verify(&account, [p; 32]);
            }
        }
        self.member_of(key, account, person.is_some())
    }

    /// A member whose account is not on the chain at all.
    pub fn stranger(&self, seed: u8) -> Member {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let account = account_of(&DeviceKey::Ed25519(key.verifying_key().to_bytes()));
        self.member_of(key, account, false)
    }

    fn member_of(&self, key: SigningKey, account: AccountBytes, named: bool) -> Member {
        let mut device = ChatDevice::new().unwrap();
        let today = self.today();
        let cert = ChatCert {
            account,
            signer: DeviceKey::Ed25519(key.verifying_key().to_bytes()),
            chat_key: device.chat_key().unwrap(),
            kind: Kind::Person,
            from_day: today,
            until_day: today + DAYS - 1,
        };
        let proof = Proof::Ed25519(key.sign(&cert.challenge(&AUDIENCE)).to_bytes());
        let name = named
            .then(|| NameCard::sign(&self.issuer, account, "Erika Mustermann", today).unwrap());
        let identity = Identity {
            cert: SignedCert { cert, proof },
            name,
            chosen: None,
        };
        device.set_identity(identity.clone());
        Member {
            key,
            account,
            device,
            identity,
            box_key: BoxKey::generate().unwrap(),
        }
    }

    pub fn person(&self, account: &AccountBytes) -> Option<Person> {
        self.chain.account(account)?.person
    }

    pub fn update(&self, account: &AccountBytes, f: impl FnOnce(&mut AccountInfo)) {
        self.chain.0.write().unwrap().update(account, f);
    }

    /// A reach card for `m` at `hop`, with an optional mailbox.
    pub fn reach(&self, m: &Member, hop: Hop, mailbox: Option<Hop>) -> SignedReach {
        m.device
            .sign_reach(draft_reach(hop, &m.box_key, mailbox, self.today(), DAYS))
            .unwrap()
    }

    /// Starts a node for `m` on `transport`.
    pub fn node<T: Transport>(
        &self,
        m: &Member,
        transport: T,
        mailbox: Option<Hop>,
        config: NodeConfig,
    ) -> (Node<T, SharedChain>, mpsc::Receiver<Incoming>) {
        let reach = self.reach(m, transport.hop(), mailbox);
        Node::start(
            transport,
            self.checker(),
            m.identity.clone(),
            reach,
            BoxKey::from_seed(*m.box_key.seed()).unwrap(),
            config,
        )
        .unwrap()
    }

    /// Starts a mailbox host on `transport`.
    pub async fn host<T: Transport, S: Store>(
        &self,
        transport: T,
        store: S,
        config: HostConfig,
    ) -> Host<T, SharedChain, S> {
        Host::start(transport, self.checker(), store, config).await
    }

    pub fn post(&self, m: &Member, forum: [u8; 32], text: &str) -> SignedPost {
        let checker = self.checker();
        checker.with(|ctx| {
            SignedPost::write(
                &m.device,
                ctx,
                Post {
                    forum,
                    parent: None,
                    day: self.today(),
                    text: text.into(),
                },
            )
            .unwrap()
        })
    }
}

const LIMITS: Limits = Limits {
    messages_per_day: 200,
    unverified_messages_per_day: 30,
    posts_per_day: 20,
};

/// The alpha's values (`rules/alpha.toml`), with room to shrink in tests.
pub fn node_config() -> NodeConfig {
    let mut c = NodeConfig::new(262_144, LIMITS);
    c.dial_timeout = Duration::from_secs(3);
    c.request_timeout = Duration::from_secs(10);
    c
}

pub fn host_config() -> HostConfig {
    HostConfig::new(14, 262_144, 16_777_216, 30, LIMITS)
}

pub fn memory_store() -> MemoryStore {
    MemoryStore::default()
}

/// The next message of a node's channel, or `None` after `secs`.
pub async fn next(rx: &mut mpsc::Receiver<Incoming>, secs: u64) -> Option<Incoming> {
    tokio::time::timeout(Duration::from_secs(secs), rx.recv())
        .await
        .ok()
        .flatten()
}

/// Nothing arrives within `millis`.
pub async fn quiet(rx: &mut mpsc::Receiver<Incoming>, millis: u64) -> bool {
    tokio::time::timeout(Duration::from_millis(millis), rx.recv())
        .await
        .is_err()
}
