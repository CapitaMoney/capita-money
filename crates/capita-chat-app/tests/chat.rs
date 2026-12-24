// SPDX-License-Identifier: AGPL-3.0-only
//! Phones that ask each other, write, go off, restart and lose the chain:
//! many in one process, over the memory transport and a real mailbox.
//! Invented test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

#[path = "../../capita-chat-net/tests/common/mod.rs"]
mod common;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::chain::Trusted;
use capita_chat::message::CallStep;
use capita_chat::name::NameCard;
use capita_chat::reach::SignedReach;
use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat::Denied;
use capita_chat_app::book::{Book, Entries};
use capita_chat_app::chat::{Keep, Message, News, Refused, Save, Stands, Status};
use capita_chat_app::{Chat, Code};
use capita_chat_net::host::{Host, MemoryStore, Store as _};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::transport::BoxFuture;
use capita_chat_net::wire::Item;
use capita_chat_net::Transport as _;
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, DeviceKey, Proof};
use common::{host_config, memory_store, node_config, SharedChain, World, DAY, DAYS};
use ed25519_dalek::{Signer as _, SigningKey};

/// What a phone's store holds.
#[derive(Default)]
struct Disk {
    entries: Mutex<Entries>,
    messages: Mutex<Vec<Message>>,
    broken: AtomicBool,
    /// Steps of calls that came: the call, its age, the step.
    calls: Mutex<Vec<([u8; 32], u64, CallStep)>>,
}

struct OnDisk(Arc<Disk>);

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

type App = Chat<MemoryTransport, SharedChain>;

struct Phone {
    seed: u8,
    key: SigningKey,
    account: AccountBytes,
    disk: Arc<Disk>,
    app: App,
}

struct Net {
    w: World,
    net: MemoryNet,
    host: Host<MemoryTransport, SharedChain, MemoryStore>,
}

impl Net {
    async fn new() -> Self {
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

    async fn open(&self, disk: &Arc<Disk>) -> App {
        let kept = disk.entries.lock().unwrap().clone();
        Chat::open(
            kept,
            self.w.checker(),
            node_config(),
            Box::new(OnDisk(disk.clone())),
        )
        .await
        .unwrap()
    }

    async fn sign_in(&self, p: &Phone) -> Result<(), Refused> {
        let signer = DeviceKey::Ed25519(p.key.verifying_key().to_bytes());
        let (cert, challenge) = p.app.draft(p.account, signer).await.unwrap();
        let proof = Proof::Ed25519(p.key.sign(&challenge).to_bytes());
        let name = NameCard::sign(
            &self.w.issuer,
            p.account,
            &format!("Member {}", p.seed),
            self.w.today(),
        )
        .unwrap();
        p.app.sign_in(cert, proof, Some(name)).await
    }

    async fn connect(&self, p: &Phone) {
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
    async fn phone(&self, seed: u8) -> Phone {
        let p = self.new_phone(seed).await;
        self.sign_in(&p).await.unwrap();
        self.connect(&p).await;
        p
    }

    async fn new_phone(&self, seed: u8) -> Phone {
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

    async fn off(&self, p: &Phone, off: bool) {
        self.net.set_online(&p.app.network_secret().await, !off);
    }

    /// Two phones with an open chat.
    async fn friends(&self, a: u8, b: u8) -> (Phone, Phone) {
        let (alice, bob) = (self.phone(a).await, self.phone(b).await);
        alice.app.ask(&bob.code().await).await.unwrap();
        until(|| async { bob.stands(&alice).await == Some(Stands::Asking) }).await;
        bob.app.accept(&alice.chat().await).await.unwrap();
        until(|| async { alice.stands(&bob).await == Some(Stands::Open) }).await;
        (alice, bob)
    }
}

impl Phone {
    async fn code(&self) -> Code {
        let code = self.app.myself().await.unwrap().code.unwrap();
        Code::parse(&code.text()).unwrap()
    }
    async fn chat(&self) -> [u8; 32] {
        self.code().await.chat_key
    }
    async fn stands(&self, other: &Phone) -> Option<Stands> {
        self.app
            .people()
            .await
            .into_iter()
            .find(|p| p.account == other.account)
            .map(|p| p.stands)
    }
    async fn say(&self, to: &Phone, text: &str) -> [u8; 32] {
        self.app.write(&to.chat().await, None, text).await.unwrap()
    }
    fn texts(&self) -> Vec<String> {
        self.disk
            .messages
            .lock()
            .unwrap()
            .iter()
            .map(|m| m.text.clone())
            .collect()
    }
    fn status(&self, id: &[u8; 32]) -> Status {
        let list = self.disk.messages.lock().unwrap();
        list.iter().find(|m| m.id == *id).unwrap().status
    }
}

#[track_caller]
fn until<F: Future<Output = bool>>(f: impl FnMut() -> F) -> impl Future<Output = ()> {
    until_at(f, std::panic::Location::caller())
}

async fn until_at<F: Future<Output = bool>>(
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

#[tokio::test]
async fn ask_accept_write_and_comment() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    // Both see the signed name, whatever the code said.
    let who = &alice.app.people().await[0];
    assert_eq!((who.name.as_str(), who.named), ("Member 2", true));
    assert_eq!(bob.app.people().await[0].name, "Member 1");

    let first = alice.say(&bob, "Hello Bob").await;
    until(|| async { bob.texts() == ["Hello Bob"] }).await;
    until(|| async { alice.status(&first) == Status::Delivered }).await;
    let answer = bob
        .app
        .write(&alice.chat().await, Some(first), "Hello Alice")
        .await
        .unwrap();
    until(|| async { alice.texts().len() == 2 }).await;
    let got = alice.disk.messages.lock().unwrap()[1].clone();
    assert_eq!((got.id, got.parent), (answer, Some(first)));
    assert!(!got.mine);
    // Nothing waits on either phone.
    for p in [&alice, &bob] {
        until(|| async {
            !p.disk
                .entries
                .lock()
                .unwrap()
                .keys()
                .any(|k| k.starts_with(b"b/o/"))
        })
        .await;
    }
}

#[tokio::test]
async fn a_phone_that_is_off_finds_everything_in_its_mailbox() {
    let n = Net::new().await;
    let (alice, bob) = (n.phone(1).await, n.phone(2).await);
    let code = bob.code().await;
    n.off(&bob, true).await;
    alice.app.ask(&code).await.unwrap();
    until(|| async { !n.host.store().list(&code.chat_key, 0, 9).is_empty() }).await;
    assert_eq!(bob.stands(&alice).await, None);
    n.off(&bob, false).await;
    bob.app.tick().await.unwrap();
    assert_eq!(bob.stands(&alice).await, Some(Stands::Asking));

    // Alice is off while Bob accepts and writes: the welcome and the first
    // messages wait in her mailbox, whatever their order there.
    n.off(&alice, true).await;
    bob.app.accept(&alice.chat().await).await.unwrap();
    for t in ["one", "two", "three"] {
        let id = bob.say(&alice, t).await;
        until(|| async { bob.status(&id) == Status::Left }).await;
    }
    n.off(&alice, false).await;
    until(|| async {
        let _ = alice.app.tick().await;
        alice.texts().len() == 3
    })
    .await;
    let mut texts = alice.texts();
    texts.sort();
    assert_eq!(texts, ["one", "three", "two"]);
    assert!(n.host.store().list(&alice.chat().await, 0, 9).is_empty());
}

#[tokio::test]
async fn chats_go_on_after_a_restart_and_written_letters_are_not_lost() {
    let n = Net::new().await;
    let (mut alice, bob) = n.friends(1, 2).await;
    alice.say(&bob, "before").await;
    until(|| async { bob.texts() == ["before"] }).await;
    // Written with no network at all, then the app is closed.
    n.off(&alice, true).await;
    alice.app.go_offline().await;
    let waiting = alice.say(&bob, "written in the tunnel").await;
    assert_eq!(alice.status(&waiting), Status::Waiting);
    alice.app = n.open(&alice.disk).await;
    assert_eq!(alice.stands(&bob).await, Some(Stands::Open));
    n.off(&alice, false).await;
    n.connect(&alice).await;
    until(|| async { bob.texts() == ["before", "written in the tunnel"] }).await;
    until(|| async { alice.status(&waiting) == Status::Delivered }).await;
    bob.say(&alice, "got it").await;
    until(|| async { alice.texts().len() == 3 }).await;
}

#[tokio::test]
async fn no_is_not_told_and_not_asked_again() {
    // Which of two that both asked opens the chat depends on their keys.
    tokio::join!(no_and_then_yes(true), no_and_then_yes(false));
}

async fn no_and_then_yes(alice_first: bool) {
    let n = Net::new().await;
    let (mut alice, mut bob) = (n.phone(1).await, n.phone(2).await);
    if (alice.chat().await < bob.chat().await) != alice_first {
        std::mem::swap(&mut alice, &mut bob);
    }
    alice.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.stands(&alice).await.is_some() }).await;
    bob.app.decline(&alice.chat().await).await.unwrap();
    assert_eq!(bob.stands(&alice).await, None);
    assert_eq!(alice.stands(&bob).await, Some(Stands::Asked));
    alice.app.ask(&bob.code().await).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(bob.stands(&alice).await, None);
    // Until Bob asks himself: then both want it.
    bob.app.ask(&alice.code().await).await.unwrap();
    until(|| async { bob.stands(&alice).await == Some(Stands::Open) }).await;
    until(|| async { alice.stands(&bob).await == Some(Stands::Open) }).await;
    bob.say(&alice, "changed my mind").await;
    until(|| async { alice.texts() == ["changed my mind"] }).await;
}

#[tokio::test]
async fn two_that_ask_each_other_at_once_get_one_chat() {
    let n = Net::new().await;
    let (alice, bob) = (n.phone(1).await, n.phone(2).await);
    let (a, b) = (alice.code().await, bob.code().await);
    n.off(&alice, true).await;
    n.off(&bob, true).await;
    n.off(&alice, false).await;
    alice.app.ask(&b).await.unwrap();
    until(|| async { !n.host.store().list(&b.chat_key, 0, 9).is_empty() }).await;
    n.off(&alice, true).await;
    n.off(&bob, false).await;
    bob.app.ask(&a).await.unwrap();
    until(|| async { !n.host.store().list(&a.chat_key, 0, 9).is_empty() }).await;
    n.off(&alice, false).await;
    until(|| async {
        let _ = alice.app.tick().await;
        let _ = bob.app.tick().await;
        alice.stands(&bob).await == Some(Stands::Open)
            && bob.stands(&alice).await == Some(Stands::Open)
    })
    .await;
    alice.say(&bob, "x").await;
    bob.say(&alice, "y").await;
    until(|| async { alice.texts().len() == 2 && bob.texts().len() == 2 }).await;
    // The request that came last was an old one: nobody is asked again.
    for p in [&alice, &bob] {
        assert!(!p.app.people().await[0].again);
    }
}

#[tokio::test]
async fn a_phone_that_ended_the_chat_can_ask_anew() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    alice.say(&bob, "old").await;
    until(|| async { bob.texts() == ["old"] }).await;
    alice.app.forget(&bob.chat().await).await.unwrap();
    assert!(alice.texts().is_empty());
    // Dates have seconds, and the test's clock stands still.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    alice.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.app.people().await[0].again }).await;
    // Bob's chat is untouched until he says yes.
    assert_eq!(bob.stands(&alice).await, Some(Stands::Open));
    bob.app.accept(&alice.chat().await).await.unwrap();
    until(|| async { alice.stands(&bob).await == Some(Stands::Open) }).await;
    assert!(!bob.app.people().await[0].again);
    bob.say(&alice, "new").await;
    until(|| async { alice.texts() == ["new"] }).await;
}

#[tokio::test]
async fn a_strangers_message_or_welcome_is_never_shown() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let carol = n.phone(3).await;
    // Bob ends the chat; Alice does not know.
    bob.app.forget(&alice.chat().await).await.unwrap();
    alice.say(&bob, "still there?").await;
    // Carol only asked.
    carol.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.stands(&carol).await == Some(Stands::Asking) }).await;
    assert_eq!(
        carol.app.write(&bob.chat().await, None, "hi").await,
        Err(Refused::Unknown)
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(bob.texts().is_empty());
}

#[tokio::test]
async fn a_banned_account_stops_at_once_and_unverified_ones_never_start() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    n.w.update(&alice.account, |i| i.active = false);
    assert_eq!(
        alice.app.write(&bob.chat().await, None, "x").await,
        Err(Refused::Me(Denied::Inactive))
    );
    assert_eq!(bob.app.ask(&alice.code().await).await, Err(Refused::Known));
    n.w.update(&alice.account, |i| i.active = true);
    let dora = n.new_phone(4).await;
    n.w.update(&dora.account, |i| i.person = None);
    assert_eq!(
        n.sign_in(&dora).await,
        Err(Refused::Me(Denied::NotVerified))
    );
    assert_eq!(dora.app.tick().await, Err(Refused::Offline));
    assert_eq!(
        alice.app.ask(&alice.code().await).await,
        Err(Refused::Myself)
    );
}

#[tokio::test]
async fn after_the_certificates_ran_out_the_first_message_brings_the_new_one() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    n.w.advance(u64::from(DAYS + 5) * DAY);
    let chat = bob.chat().await;
    assert_eq!(
        alice.app.write(&chat, None, "x").await,
        Err(Refused::SignIn)
    );
    n.sign_in(&alice).await.unwrap();
    alice.app.tick().await.unwrap();
    // Bob is still signed out: his letters wait until he signs in again.
    let id = alice.app.write(&chat, None, "long time").await.unwrap();
    n.sign_in(&bob).await.unwrap();
    until(|| async {
        let _ = bob.app.tick().await;
        let _ = alice.app.tick().await;
        bob.texts() == ["long time"]
    })
    .await;
    assert_ne!(alice.status(&id), Status::Refused);
}

#[tokio::test]
async fn what_could_not_be_kept_did_not_happen() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    // Bob's store is full: the letter is not lost, it waits.
    bob.disk.broken.store(true, Ordering::SeqCst);
    let id = alice.say(&bob, "one").await;
    until(|| async { alice.status(&id) == Status::Left }).await;
    assert!(bob.texts().is_empty());
    assert!(bob.app.tick().await.is_ok());
    assert!(bob.texts().is_empty());
    bob.disk.broken.store(false, Ordering::SeqCst);
    bob.app.tick().await.unwrap();
    assert_eq!(bob.texts(), ["one"]);
    // Alice's store is full: nothing leaves.
    alice.disk.broken.store(true, Ordering::SeqCst);
    assert_eq!(
        alice.app.write(&bob.chat().await, None, "two").await,
        Err(Refused::NotKept)
    );
    alice.disk.broken.store(false, Ordering::SeqCst);
    alice.say(&bob, "three").await;
    until(|| async { bob.texts() == ["one", "three"] }).await;
}

#[tokio::test]
async fn the_quota_lets_messages_wait() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let limit = usize::try_from(node_config().limits.messages_per_day).unwrap();
    // The request counted as well, so did the card.
    let mut last = [0; 32];
    for i in 0..limit {
        last = alice.say(&bob, &format!("{i}")).await;
    }
    until(|| async { alice.status(&last) == Status::Quota }).await;
    let before = bob.texts().len();
    assert!(before < limit && before > limit - 5, "{before}");
    n.w.advance(DAY);
    alice.app.tick().await.unwrap();
    until(|| async { bob.texts().len() == limit }).await;
}

impl Phone {
    /// What `other` was sent in a request, as its phone opened it.
    async fn request_from(&self, n: &Net, other: &Phone) -> Letter {
        let seeds = Book::read(&self.disk.entries.lock().unwrap().clone())
            .unwrap()
            .unwrap()
            .seeds;
        let open = BoxKey::from_seed(seeds.letters).unwrap();
        let to = self.chat().await;
        n.off(self, true).await;
        other.app.ask(&self.code().await).await.unwrap();
        until(|| async { !n.host.store().list(&to, 0, 9).is_empty() }).await;
        let kept = n.host.store().list(&to, 0, 9);
        n.off(self, false).await;
        open.open(&kept[0].sealed).unwrap()
    }
}

/// Puts a letter into somebody's box, as any member can.
async fn drop_in(n: &Net, to: &Phone, seed: u8, letter: &Letter) {
    let code = to.code().await;
    let box_key = {
        let kept = n.host.store().registration(&code.chat_key).unwrap();
        SignedReach::from_bytes(&kept.reach).unwrap().reach.box_key
    };
    let item = Item {
        id: letter.id(),
        at: n.w.now.load(Ordering::SeqCst) + u64::from(seed),
        sealed: letter.seal(&box_key).unwrap(),
    };
    n.host.store().put(&code.chat_key, &item).unwrap();
}

#[tokio::test]
async fn a_request_counts_only_for_the_phone_it_asked() {
    let n = Net::new().await;
    let (alice, carol) = n.friends(1, 3).await;
    let bob = n.phone(2).await;
    let dave = n.phone(4).await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    // Alice asks Bob; Bob hands the request on to Carol and to Dave.
    let request = bob.request_from(&n, &alice).await;
    drop_in(&n, &carol, 0, &request).await;
    drop_in(&n, &dave, 0, &request).await;
    for p in [&carol, &dave] {
        p.app.tick().await.unwrap();
        assert!(n.host.store().list(&p.chat().await, 0, 9).is_empty());
    }
    // Carol is not told that Alice has a new phone, Dave not that she asks.
    assert!(!carol.app.people().await[0].again);
    assert_eq!(dave.stands(&alice).await, None);
    // Bob, who was asked, sees it.
    bob.app.tick().await.unwrap();
    assert_eq!(bob.stands(&alice).await, Some(Stands::Asking));
}

#[tokio::test]
async fn letters_of_no_known_chat_do_not_block_the_mailbox() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let carol = n.phone(3).await;
    // Bob waits for Carol, so a letter of an unknown chat could be hers.
    n.off(&carol, true).await;
    bob.app.ask(&carol.code().await).await.unwrap();
    n.off(&bob, true).await;
    // Messages of a chat Bob is not in: well-formed, many, the oldest.
    let (dave, erin) = n.friends(4, 5).await;
    n.off(&erin, true).await;
    dave.say(&erin, "not for Bob").await;
    let erins = erin.chat().await;
    until(|| async { !n.host.store().list(&erins, 0, 9).is_empty() }).await;
    let sealed = n.host.store().list(&erins, 0, 9).pop().unwrap().sealed;
    let kept = erin.disk.entries.lock().unwrap().clone();
    let seeds = Book::read(&kept).unwrap().unwrap().seeds;
    let real = BoxKey::from_seed(seeds.letters)
        .unwrap()
        .open(&sealed)
        .unwrap();
    for i in 0..150u8 {
        // Another letter each time: the bytes after the group id differ.
        let mut body = real.body.clone();
        let last = body.len() - 1;
        body[last] = i;
        drop_in(&n, &bob, 0, &Letter::new(LetterKind::Mls, body)).await;
    }
    // A friend's message lies behind them.
    n.w.now.fetch_add(1000, Ordering::SeqCst);
    let bobs = bob.chat().await;
    alice.say(&bob, "hello").await;
    until(|| async { n.host.store().list(&bobs, 0, 500).len() >= 151 }).await;
    n.off(&bob, false).await;
    bob.app.tick().await.unwrap();
    assert_eq!(bob.texts(), ["hello"]);
    // They stay for one more round, then they are gone.
    bob.app.tick().await.unwrap();
    assert!(n.host.store().list(&bobs, 0, 500).is_empty());
}

#[tokio::test]
async fn one_account_has_one_request_at_a_time() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    // The same person on two phones, one after the other.
    let first = n.phone(1).await;
    first.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.stands(&first).await == Some(Stands::Asking) }).await;
    let second = n.phone(1).await;
    second.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.stands(&second).await == Some(Stands::Asking) }).await;
    assert_eq!(bob.app.people().await.len(), 1);
}

#[tokio::test]
async fn a_call_is_one_line_in_the_chat_and_a_late_one_says_so() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let (to_bob, to_alice) = (bob.chat().await, alice.chat().await);
    let calls = |p: &Phone| p.disk.calls.lock().unwrap().clone();

    let ring = CallStep::Ring("the way to Alice".into());
    let id = alice.app.call(&to_bob, ring.clone()).await.unwrap();
    until(|| async { calls(&bob) == [(id, 0, ring.clone())] }).await;
    let answer = CallStep::Answer(id, "the way to Bob".into());
    bob.app.call(&to_alice, answer.clone()).await.unwrap();
    until(|| async { calls(&alice) == [(id, 0, answer.clone())] }).await;
    alice.app.call(&to_bob, CallStep::End(id)).await.unwrap();
    until(|| async { calls(&bob).len() == 2 }).await;
    // Only the ring stands in the chat, and what it says does not.
    for (p, mine) in [(&alice, true), (&bob, false)] {
        let lines = p.disk.messages.lock().unwrap().clone();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (lines[0].id, lines[0].call, lines[0].mine),
            (id, true, mine)
        );
        assert_eq!(lines[0].text, "");
        let entries = p.disk.entries.lock().unwrap();
        assert!(!entries
            .values()
            .any(|v| v.windows(10).any(|w| w == b"the way to")));
    }

    // Bob's phone is off and comes back two minutes later.
    n.off(&bob, true).await;
    alice.app.call(&to_bob, ring).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    n.w.now.fetch_add(120, Ordering::SeqCst);
    n.off(&bob, false).await;
    until(|| async {
        let _ = bob.app.tick().await;
        calls(&bob).len() == 3
    })
    .await;
    assert!(calls(&bob)[2].1 >= 120);

    // Who may not write may not call.
    n.w.update(&alice.account, |i| i.active = false);
    assert!(alice
        .app
        .call(&to_bob, CallStep::Ring("x".into()))
        .await
        .is_err());
}

#[tokio::test]
async fn an_identity_service_comes_or_goes_while_the_chat_runs() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let says = |issuers: Vec<[u8; 32]>| {
        *n.w.chain.1.write().unwrap() = Some(Arc::new(Trusted {
            issuers,
            ..Trusted::default()
        }));
    };
    let named = || async { alice.app.people().await[0].named };
    assert!(named().await);
    // Withdrawn: the name is not confirmed any more, the chat goes on.
    says(Vec::new());
    assert!(!named().await);
    bob.say(&alice, "still me").await;
    until(|| async { alice.texts() == ["still me"] }).await;
    assert!(!named().await);
    // Counts (again), without a restart.
    says(n.w.issuers.clone());
    assert!(named().await);
}
