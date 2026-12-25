// SPDX-License-Identifier: AGPL-3.0-only
//! Phones of the tests: many in one process, over the memory transport and a
//! real mailbox. Invented test data only.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

#[path = "../../../capita-chat-net/tests/common/mod.rs"]
pub mod common;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::message::CallStep;
use capita_chat::name::NameCard;
use capita_chat_app::book::Entries;
use capita_chat_app::chat::{Keep, Message, News, Refused, Save, Stands, Status};
use capita_chat_app::ratings::Rules as Ratings;
use capita_chat_app::{Chat, ChatRules, Code};
use capita_chat_net::host::{Host, MemoryStore};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::transport::BoxFuture;
use capita_chat_net::Transport as _;
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, DeviceKey, Proof};
use common::{host_config, memory_store, node_config, SharedChain, World};
use ed25519_dalek::{Signer as _, SigningKey};

/// What a phone's store holds.
#[derive(Default)]
pub struct Disk {
    pub entries: Mutex<Entries>,
    pub messages: Mutex<Vec<Message>>,
    pub broken: AtomicBool,
    /// Steps of calls that came: the call, its age, the step.
    pub calls: Mutex<Vec<([u8; 32], u64, CallStep)>>,
}

pub struct OnDisk(Arc<Disk>);

impl Keep for OnDisk {
    fn keep(&self, save: Save) -> BoxFuture<bool> {
        let disk = self.0.clone();
        Box::pin(async move {
            tokio::task::yield_now().await;
            if disk.broken.load(Ordering::SeqCst) {
                return false;
            }
            let mut entries = disk.entries.lock().unwrap();
            for k in save.drop {
                entries.remove(&k);
            }
            entries.extend(save.put);
            let mut messages = disk.messages.lock().unwrap();
            for n in save.news {
                match n {
                    News::Message(m) => {
                        assert!(!messages.iter().any(|x| x.id == m.id), "shown twice");
                        messages.push(m);
                    }
                    News::Mark { id, status } => {
                        for m in messages.iter_mut().filter(|m| m.id == id) {
                            m.status = status;
                        }
                    }
                    News::Gone(chat) => messages.retain(|m| m.chat != chat),
                    News::Call {
                        ring, age, step, ..
                    } => disk.calls.lock().unwrap().push((ring, age, step)),
                }
            }
            true
        })
    }
}

/// Smaller than the alpha's, to get to the end of them.
pub const RULES: ChatRules = ChatRules {
    unverified_asking: 2,
    room_members: 5,
    ratings: Some(Ratings {
        kinds: 2,
        period_secs: 30 * 86_400,
        open_secs: 86_400,
        per_day: 3,
        per_writer: 5,
        per_row: 20,
        fewest_writers: 2,
    }),
};

pub type App = Chat<MemoryTransport, SharedChain>;

pub struct Phone {
    pub seed: u8,
    pub key: SigningKey,
    pub account: AccountBytes,
    pub disk: Arc<Disk>,
    pub app: App,
}

pub struct Net {
    pub w: World,
    pub net: MemoryNet,
    pub host: Host<MemoryTransport, SharedChain, MemoryStore>,
}

impl Net {
    pub async fn new() -> Self {
        let w = World::new();
        // MLS dates key packages by the real clock.
        let real = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        w.now.store(real, Ordering::SeqCst);
        let net = MemoryNet::new();
        let host = w
            .host(net.transport([99; 32]), memory_store(), host_config())
            .await;
        Self { w, net, host }
    }

    pub async fn open(&self, disk: &Arc<Disk>) -> App {
        let kept = disk.entries.lock().unwrap().clone();
        Chat::open(
            kept,
            self.w.checker(),
            node_config(),
            RULES,
            Box::new(OnDisk(disk.clone())),
        )
        .await
        .unwrap()
    }

    pub async fn sign_in(&self, p: &Phone) -> Result<(), Refused> {
        let signer = DeviceKey::Ed25519(p.key.verifying_key().to_bytes());
        let (cert, challenge) = p.app.draft(p.account, signer).await.unwrap();
        let proof = Proof::Ed25519(p.key.sign(&challenge).to_bytes());
        if self.w.person(&p.account).is_none() {
            let chosen = Some(format!("Self {}", p.seed));
            return p.app.sign_in(cert, proof, None, chosen).await;
        }
        let name = NameCard::sign(
            &self.w.issuer,
            p.account,
            &format!("Member {}", p.seed),
            self.w.today(),
        )
        .unwrap();
        p.app.sign_in(cert, proof, Some(name), None).await
    }

    pub async fn connect(&self, p: &Phone) {
        // The memory network's key is the one the phone keeps.
        let secret = p.app.network_secret().await;
        let transport = self.net.transport(secret);
        let hop = transport.hop();
        p.app
            .go_online(transport, hop, self.host.hop())
            .await
            .unwrap();
        p.app.tick().await.unwrap();
    }

    /// A phone, signed in and on the network.
    pub async fn phone(&self, seed: u8) -> Phone {
        self.phone_as(seed, true).await
    }

    /// A phone whose owner is not verified.
    pub async fn unverified(&self, seed: u8) -> Phone {
        self.phone_as(seed, false).await
    }

    async fn phone_as(&self, seed: u8, verified: bool) -> Phone {
        let p = self.new_phone(seed).await;
        if !verified {
            self.verified(&p, false);
        }
        self.sign_in(&p).await.unwrap();
        self.connect(&p).await;
        p
    }

    /// The account gets, or loses, its verification.
    pub fn verified(&self, p: &Phone, yes: bool) {
        self.w.update(&p.account, |i| {
            i.verified = yes;
            i.person = yes.then_some([p.seed; 32]);
        });
    }

    pub async fn new_phone(&self, seed: u8) -> Phone {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let device_key = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        let account = account_of(&device_key);
        {
            let mut chain = self.w.chain.0.write().unwrap();
            chain.open(account, device_key);
            chain.verify(&account, [seed; 32]);
        }
        let disk = Arc::new(Disk::default());
        let app = self.open(&disk).await;
        Phone {
            seed,
            key,
            account,
            disk,
            app,
        }
    }

    pub async fn off(&self, p: &Phone, off: bool) {
        self.net.set_online(&p.app.network_secret().await, !off);
    }

    /// Two phones with an open chat.
    pub async fn friends(&self, a: u8, b: u8) -> (Phone, Phone) {
        let (alice, bob) = (self.phone(a).await, self.phone(b).await);
        self.befriend(&alice, &bob).await;
        (alice, bob)
    }

    /// `alice` asks, `bob` says yes.
    pub async fn befriend(&self, alice: &Phone, bob: &Phone) {
        alice.app.ask(&bob.code().await).await.unwrap();
        until(|| async { bob.stands(alice).await == Some(Stands::Asking) }).await;
        bob.app.accept(&alice.chat().await).await.unwrap();
        until(|| async { alice.stands(bob).await == Some(Stands::Open) }).await;
    }
}

impl Phone {
    pub async fn code(&self) -> Code {
        let code = self.app.myself().await.unwrap().code.unwrap();
        Code::parse(&code.text()).unwrap()
    }
    pub async fn chat(&self) -> [u8; 32] {
        self.code().await.chat_key
    }
    pub async fn stands(&self, other: &Phone) -> Option<Stands> {
        self.app
            .people()
            .await
            .into_iter()
            .find(|p| p.account == other.account)
            .map(|p| p.stands)
    }
    pub async fn say(&self, to: &Phone, text: &str) -> [u8; 32] {
        self.app.write(&to.chat().await, None, text).await.unwrap()
    }
    pub fn texts(&self) -> Vec<String> {
        self.disk
            .messages
            .lock()
            .unwrap()
            .iter()
            .map(|m| m.text.clone())
            .collect()
    }
    pub fn status(&self, id: &[u8; 32]) -> Status {
        let list = self.disk.messages.lock().unwrap();
        list.iter().find(|m| m.id == *id).unwrap().status
    }
}

#[track_caller]
pub fn until<F: Future<Output = bool>>(f: impl FnMut() -> F) -> impl Future<Output = ()> {
    until_at(f, std::panic::Location::caller())
}

pub async fn until_at<F: Future<Output = bool>>(
    mut f: impl FnMut() -> F,
    at: &'static std::panic::Location<'static>,
) {
    for _ in 0..500 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened: {at}");
}
