// SPDX-License-Identifier: AGPL-3.0-only
//! One phone's chat: asking, accepting, writing, reading.
//!
//! **Asking.** Alice has Bob's code. Her phone asks the mailbox in it where
//! Bob's phone waits and sends a *request*: her reach card and a key
//! package. Bob sees who asks – account and signed name, checked on the
//! chain – and says yes or no. On yes his phone starts the MLS chat with her
//! key package and sends the *welcome*; hers takes a welcome only from a
//! phone it asked. On no, nothing is sent. Asks somebody anew whose chat is
//! open – their phone lost it –, the old chat stays until the new yes.
//!
//! **Who is not verified** chats like everybody else, where they were
//! invited (ADR 0110): they ask only with the invitation of a code, are
//! shown under a name they chose, and do not meet minors. Every phone checks
//! that itself, with every request, welcome and message. Rooms: [`rooms`].
//!
//! [`rooms`]: crate::rooms
//!
//! **Cards.** Certificates and reach cards run out after `chat.cert_days`.
//! Before the first message of a day to somebody, a phone sends them its own
//! *card* (identity and reach card): whatever was renewed in between, the
//! message that follows can be checked.
//!
//! **Sending.** Every letter is kept before it leaves and stays until the
//! receiving phone or its mailbox took it. Letters to one phone go in order;
//! a phone that is not there does not hold up the others.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex as Lock, PoisonError, RwLock, Weak};

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::ChainView;
use capita_chat::check::{Checked, Identity};
use capita_chat::codec::{put_long, Reader};
use capita_chat::group::{chat_of, ChatDevice, Incoming as Read};
use capita_chat::message::{Body, CallSignal, CallStep, ChatMessage};
use capita_chat::name::NameCard;
use capita_chat::reach::{Hop, SignedReach};
use capita_chat::request::{Door, SignedRequest};
use capita_chat::rights::{may_chat, may_meet, may_receive, Writer};
use capita_chat::seal::{seed, BoxKey, Letter, LetterKind};
use capita_chat::{ChatError, Context, Denied};
use capita_chat_net::check::Checker;
use capita_chat_net::node::{draft_reach, Delivery, Incoming, Node, NodeConfig, Sink, Via};
use capita_chat_net::transport::BoxFuture;
use capita_chat_net::{NetError, Refusal, Transport};
use capita_keys::types::{AccountBytes, DeviceKey, Proof};
use tokio::sync::{oneshot, Mutex, MutexGuard};

use crate::book::{call_them, Book, Contact, Entries, InRoom, Out, State};
use crate::code::Code;
use crate::ratings::{Due, NoRating};

/// Most people whose requests wait at a time (one each); further ones are
/// dropped – they can ask again.
pub(crate) const MAX_ASKING: usize = 50;
/// Rounds a letter of a room waits in the mailbox for the one before it:
/// the opener's phone may be off for a while.
const ROOM_WAITS: u64 = 200;
/// So many letters stay longer than a round, and so many bytes together.
const WAITING: usize = 64;
const WAITING_BYTES: usize = 1 << 20;
/// Accounts read from the chain at a time.
const AT_ONCE: usize = 10;
/// Most fetches in one [`Chat::tick`].
const ROUNDS: usize = 5;
/// Where the MLS library's entries live in the store.
const MLS: &[u8] = b"m/";

/// What the rules file says of the chat on a phone (`chat.*`).
#[derive(Clone, Copy, Debug)]
pub struct ChatRules {
    /// `chat.unverified_asking`.
    pub unverified_asking: usize,
    /// `chat.room_members`.
    pub room_members: usize,
    /// `ratings.*`; none: nothing is rated.
    pub ratings: Option<crate::ratings::Rules>,
}

/// The phone's own encrypted store.
pub trait Keep: Send + Sync + 'static {
    /// Keeps a step: all of it or nothing. `false`: it could not.
    fn keep(&self, save: Save) -> BoxFuture<bool>;
}

/// One step to keep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Save {
    /// Entries to write.
    pub put: Vec<(Vec<u8>, Vec<u8>)>,
    /// Entries to delete.
    pub drop: Vec<Vec<u8>>,
    /// What the step means for the messages shown.
    pub news: Vec<News>,
}

/// A change in what the screens show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A message, written or received.
    Message(Message),
    /// How far a message written here got.
    Mark {
        /// The message.
        id: [u8; 32],
        /// How far.
        status: Status,
    },
    /// A chat is gone: its messages go too.
    Gone([u8; 32]),
    /// A step of a video call came; nothing of it is kept. A
    /// [`CallStep::Ring`] is also a [`News::Message`].
    Call {
        /// The chat.
        chat: [u8; 32],
        /// The call: its ring's id.
        ring: [u8; 32],
        /// When it was sent, by the sender's clock.
        at: u64,
        /// How long ago that is by this phone's, in seconds.
        age: u64,
        /// The step.
        step: CallStep,
    },
}

/// A message as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The chat: the other phone's chat key, or the room's id.
    pub chat: [u8; 32],
    /// In a room: who wrote it, as they were then.
    pub from: Option<From>,
    /// The message's id.
    pub id: [u8; 32],
    /// Written here.
    pub mine: bool,
    /// When it was written or came (seconds since 1970-01-01).
    pub at: u64,
    /// The message it comments on.
    pub parent: Option<[u8; 32]>,
    /// The text; empty for [`Status::Unreadable`] and for a call.
    pub text: String,
    /// A video call, not a text.
    pub call: bool,
    /// How far it got.
    pub status: Status,
}

/// Who wrote a message in a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct From {
    /// Their phone's chat key.
    pub phone: [u8; 32],
    /// The name.
    pub name: String,
    /// Whether an identity service signed the name.
    pub named: bool,
    /// Whether they were verified.
    pub verified: bool,
}

/// How far a message got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Waits here: the other phone and its mailbox are not reached.
    Waiting,
    /// Waits here: the daily quota is used up.
    Quota,
    /// In the other phone's mailbox; in a room: gone to everybody.
    Left,
    /// On the other phone.
    Delivered,
    /// Not taken: this account may not write to them.
    Refused,
    /// Received.
    Received,
    /// Something came that could not be read.
    Unreadable,
}

/// Why something was not done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// This phone's certificate is missing or ran out: sign in to the chat.
    SignIn,
    /// The own account may not write, and why.
    Me(Denied),
    /// The other account may not write, and why.
    Them(Denied),
    /// The chain cannot be read just now.
    Later,
    /// No network, or the mailbox is not there.
    Offline,
    /// The phone of the code is not known at its mailbox (any more).
    NotFound,
    /// The own code.
    Myself,
    /// A chat with this phone is already open.
    Known,
    /// No such chat or request.
    Unknown,
    /// The request ran out: they have to ask again.
    TooOld,
    /// An empty text or name, or one that is too long.
    Text,
    /// The room holds nobody more.
    Full,
    /// Somebody is in the room who may not be there; only its opener can
    /// take them out.
    Stranger,
    /// The room is over, or this phone is not in it.
    Over,
    /// Enough for today.
    Enough,
    /// The phone's store did not take it.
    NotKept,
    /// Anything else (said in English, for the log).
    Other(String),
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Refused {}

impl core::convert::From<ChatError> for Refused {
    fn from(e: ChatError) -> Self {
        match e {
            ChatError::Expired | ChatError::NoIdentity => Self::SignIn,
            ChatError::Denied(d) => Self::Me(d),
            ChatError::Full => Self::Full,
            other => Self::Other(other.to_string()),
        }
    }
}

/// The same error when it is about the other one.
pub(crate) fn theirs(e: ChatError) -> Refused {
    match e {
        ChatError::Denied(d) => Refused::Them(d),
        ChatError::Expired => Refused::TooOld,
        ChatError::Full => Refused::Full,
        other => Refused::Other(other.to_string()),
    }
}

impl core::convert::From<NetError> for Refused {
    fn from(e: NetError) -> Self {
        match e {
            NetError::Refused(Refusal::UnknownBox) => Self::NotFound,
            NetError::Refused(Refusal::Identity) => Self::SignIn,
            e if e.is_unreachable() => Self::Offline,
            other => Self::Other(other.to_string()),
        }
    }
}

/// How the screens see somebody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// The other phone's chat key: the id of the chat.
    pub chat: [u8; 32],
    /// The account.
    pub account: AccountBytes,
    /// The name.
    pub name: String,
    /// Whether an identity service signed the name.
    pub named: bool,
    /// Whether they are verified: they carry the tick.
    pub verified: bool,
    /// How it stands.
    pub stands: Stands,
    /// The chat is open and they ask anew: their phone lost it. Yes
    /// ([`Chat::accept`]) starts it afresh.
    pub again: bool,
}

/// How it stands with somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// This phone asked.
    Asked,
    /// They ask.
    Asking,
    /// Open.
    Open,
}

/// How the screens see this phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Me {
    /// The account the phone signed in for.
    pub account: Option<AccountBytes>,
    /// The signed name.
    pub name: Option<String>,
    /// What this phone's owner calls themselves.
    pub chosen: Option<String>,
    /// Whether the account is verified today, as far as known.
    pub verified: bool,
    /// Only verified people may ask for a chat.
    pub only_verified: bool,
    /// Last day the certificate holds.
    pub until_day: Option<u32>,
    /// Today, as this phone counts days.
    pub today: u32,
    /// The own code, once the phone is on the network.
    pub code: Option<Code>,
}

pub(crate) struct Live {
    pub(crate) book: Book,
    pub(crate) device: ChatDevice,
    stored: Entries,
}

pub(crate) struct Inner<T: Transport, C> {
    pub(crate) checker: Checker<C>,
    config: NodeConfig,
    pub(crate) rules: ChatRules,
    keep: Box<dyn Keep>,
    pub(crate) live: Mutex<Live>,
    node: RwLock<Option<Node<T, C>>>,
    /// One round of sending at a time.
    sending: Mutex<()>,
    /// One [`Chat::tick`] at a time.
    ticking: Mutex<()>,
    waits: Lock<Waits>,
    /// The hour the accounts of everybody known were read last.
    looked: Lock<u64>,
    /// The network keys of the friends, as the transport heard them last.
    friends: Lock<BTreeSet<[u8; 32]>>,
    /// When somebody asked last for the report of ratings, and before when
    /// none is given ([`Chat::ratings_due`]).
    asked: Lock<(u64, u64)>,
}

/// Letters in the mailbox that belong to no chat known here. The welcome that
/// opens their chat may lie behind them, so they stay for one more round –
/// and no longer: anybody can send such letters. In a room that is known they
/// stay for longer ([`ROOM_WAITS`]).
#[derive(Default)]
struct Waits {
    round: u64,
    /// The rounds a letter was seen in, the first and the last, and its size.
    seen: BTreeMap<[u8; 32], (u64, u64, usize)>,
    /// A welcome could not be dealt with in this round, or the one before.
    welcome: (bool, bool),
}

impl Waits {
    fn next_round(&mut self) {
        let last = self.round;
        self.round = last.saturating_add(1);
        self.welcome = (false, self.welcome.0);
        self.seen.retain(|_, (_, seen, _)| *seen >= last);
    }

    /// Whether the letter `id` may stay in the mailbox, for `rounds` rounds.
    /// Anybody who knows a room can send letters that look like its next
    /// ones, so only so many of all stay longer than a round.
    fn may_wait(&mut self, id: [u8; 32], size: usize, rounds: u64) -> bool {
        let round = self.round;
        let (first, last, _) = self.seen.entry(id).or_insert((round, round, size));
        *last = round;
        let first = *first;
        let age = |first: u64| round.saturating_sub(first);
        let long = self
            .seen
            .iter()
            .filter(|(other, (f, l, _))| **other != id && age(*f) >= 1 && *l == round);
        let (n, bytes) = long.fold((0usize, size), |(n, b), (_, (_, _, s))| {
            (n.saturating_add(1), b.saturating_add(*s))
        });
        let room = n < WAITING && bytes <= WAITING_BYTES;
        (age(first) < 1 || (room && age(first) < rounds)) || self.welcome.0 || self.welcome.1
    }
}

/// One phone's chat. Cloning gives another handle.
pub struct Chat<T: Transport, C> {
    pub(crate) inner: Arc<Inner<T, C>>,
}

impl<T: Transport, C> Clone for Chat<T, C> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Transport, C> core::fmt::Debug for Chat<T, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Chat").finish_non_exhaustive()
    }
}

fn all(book: &Book, device: &ChatDevice) -> Result<Entries, ChatError> {
    let mut all = book.entries()?;
    for (k, v) in device.kept() {
        all.insert([MLS, &k].concat(), v);
    }
    Ok(all)
}

/// This phone's request to the phone `to`.
pub(crate) fn request(
    live: &Live,
    to: &[u8; 32],
    mine: SignedReach,
    answer: bool,
    door: Door,
) -> Result<Letter, ChatError> {
    let key_package = live.device.key_package()?;
    let request = SignedRequest::new(&live.device, to, mine, key_package, answer, door)?;
    Ok(Letter::new(LetterKind::Request, request.to_bytes()?))
}

/// A card: identity, reach card.
pub(crate) fn put_card(
    out: &mut Vec<u8>,
    identity: &Identity,
    reach: &SignedReach,
) -> Result<(), ChatError> {
    put_long(out, &identity.to_bytes()?, "identity")?;
    put_long(out, &reach.to_bytes()?, "reach")
}

pub(crate) fn take_card_of(r: &mut Reader<'_>) -> Result<(Identity, SignedReach), ChatError> {
    let identity = Identity::from_bytes(r.long("identity")?)?;
    let reach = SignedReach::from_bytes(r.long("reach")?)?;
    Ok((identity, reach))
}

pub(crate) fn card(identity: &Identity, reach: &SignedReach) -> Result<Letter, ChatError> {
    let mut body = Vec::new();
    put_card(&mut body, identity, reach)?;
    Ok(Letter::new(LetterKind::Card, body))
}

fn read_card(body: &[u8]) -> Result<(Identity, SignedReach), ChatError> {
    let mut r = Reader::new(body);
    let card = take_card_of(&mut r)?;
    r.end("card")?;
    Ok(card)
}

/// Whether this phone's owner and `them` may chat with each other: neither
/// is a minor with somebody who is not verified. A posting ban of the own
/// account does not stop the reading.
fn meets<C: ChainView>(live: &Live, ctx: &Context<'_, C>, them: &Writer) -> Result<(), Refused> {
    let identity = live.book.identity.as_ref().ok_or(Refused::SignIn)?;
    let me = may_receive(ctx.chain, &identity.cert.cert.account, ctx.today);
    may_meet(&me.map_err(Refused::Me)?, them).map_err(Refused::Them)
}

/// Whether an identity is not older than the one known: an older card that
/// comes late changes nothing.
pub(crate) fn newer(old: Option<&Identity>, new: &Identity) -> bool {
    old.is_none_or(|old| new.cert.cert.until_day >= old.cert.cert.until_day)
}

/// Why a letter did not go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stuck {
    /// Not now.
    Waits(Status),
    /// One of the two may not (today).
    Denied,
    /// It cannot go.
    Never,
}

/// What happens to a letter that came.
pub(crate) enum Fate {
    /// Dealt with; the sender may forget it.
    Done,
    /// Not now; it comes again.
    Later,
}

impl<T: Transport, C: ChainView + Send + Sync + 'static> Chat<T, C> {
    /// Opens the chat from what the phone kept (`entries`; empty on a new
    /// phone, which gets its keys now). Works without a network: what is
    /// there can be read, what is written waits.
    ///
    /// # Errors
    /// What was kept is damaged or of another version; [`Refused::NotKept`].
    pub async fn open(
        entries: Entries,
        checker: Checker<C>,
        config: NodeConfig,
        rules: ChatRules,
        keep: Box<dyn Keep>,
    ) -> Result<Self, Refused> {
        let mut book = match Book::read(&entries)? {
            Some(book) => book,
            None => Book::new()?,
        };
        book.ratings.by(rules.ratings, seed()?);
        let mut device = ChatDevice::from_seed(&book.seeds.chat)?;
        let fresh = device.kept();
        let mut mls: BTreeMap<Vec<u8>, Vec<u8>> = entries
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(MLS)?.to_vec(), v.clone())))
            .collect();
        for (k, v) in fresh {
            mls.entry(k).or_insert(v);
        }
        device.put_back(mls);
        if let Some(me) = &book.identity {
            device.set_identity(me.clone());
        }
        let chat = Self {
            inner: Arc::new(Inner {
                checker,
                config,
                rules,
                keep,
                live: Mutex::new(Live {
                    book,
                    device,
                    stored: entries,
                }),
                node: RwLock::new(None),
                sending: Mutex::new(()),
                ticking: Mutex::new(()),
                waits: Lock::new(Waits::default()),
                looked: Lock::new(0),
                friends: Lock::default(),
                asked: Lock::default(),
            }),
        };
        // A new phone's keys are kept before anybody hears of them.
        let mut live = chat.inner.live.lock().await;
        chat.step(&mut live, |_, _, _| Ok(())).await?;
        drop(live);
        Ok(chat)
    }

    /// The secret of the network key, to start the transport with.
    pub async fn network_secret(&self) -> [u8; 32] {
        self.inner.live.lock().await.book.seeds.network
    }

    /// Does one step on book and MLS state, and keeps it. An error, or a
    /// store that did not take it, leaves everything as it was.
    pub(crate) async fn step<R>(
        &self,
        live: &mut MutexGuard<'_, Live>,
        f: impl FnOnce(&mut Live, &Context<'_, C>, &mut Vec<News>) -> Result<R, Refused>,
    ) -> Result<R, Refused> {
        let book = live.book.clone();
        let mls = live.device.kept();
        let mut news = Vec::new();
        let done = self
            .inner
            .checker
            .with(|ctx| f(live, ctx, &mut news))
            .and_then(|r| Ok((r, all(&live.book, &live.device)?)));
        let undo = |live: &mut Live| {
            if let Some(me) = &book.identity {
                live.device.set_identity(me.clone());
            }
            live.book = book;
            live.device.put_back(mls);
        };
        let (result, now) = match done {
            Ok(done) => done,
            Err(e) => {
                undo(live);
                return Err(e);
            }
        };
        let save = Save {
            put: now
                .iter()
                .filter(|(k, v)| live.stored.get(*k) != Some(v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            drop: live
                .stored
                .keys()
                .filter(|k| !now.contains_key(*k))
                .cloned()
                .collect(),
            news,
        };
        if save != Save::default() && !self.inner.keep.keep(save).await {
            undo(live);
            return Err(Refused::NotKept);
        }
        live.stored = now;
        self.introduce(&live.book, false);
        Ok(result)
    }

    /// Tells the network whom this phone chats with: with direct ways it
    /// speaks with nobody else (ADR 0150). Somebody who only asked, or was
    /// asked, is no friend yet, nor is who is only in the same room.
    /// `anew`: also when nothing changed.
    fn introduce(&self, book: &Book, anew: bool) {
        let Some(node) = self.node() else { return };
        let open = |c: &Contact| match (&c.state, &c.reach) {
            (State::Open(_), Some(r)) => Some(r.reach.device.key),
            _ => None,
        };
        let now: BTreeSet<_> = book.contacts.values().filter_map(open).collect();
        let mut before = (self.inner.friends.lock()).unwrap_or_else(PoisonError::into_inner);
        if anew || *before != now {
            before.clone_from(&now);
            node.transport().friends(now);
        }
    }

    pub(crate) async fn refresh(&self, account: &AccountBytes) -> Result<(), Refused> {
        self.inner
            .checker
            .refresh(account)
            .await
            .map_err(|_| Refused::Later)
    }

    /// Reads several accounts from the chain, if need be; the error of any.
    pub(crate) async fn refresh_all(&self, accounts: &[AccountBytes]) -> Result<(), Refused> {
        let mut all = Ok(());
        for some in accounts.chunks(AT_ONCE) {
            let read = n0_future::join_all(some.iter().map(|a| self.refresh(a))).await;
            all = read.into_iter().fold(all, Result::and);
        }
        all
    }

    /// The own account, read from the chain again if need be.
    pub(crate) async fn me(&self) -> Result<AccountBytes, Refused> {
        let me = self
            .inner
            .live
            .lock()
            .await
            .book
            .identity
            .as_ref()
            .map(|i| i.cert.cert.account)
            .ok_or(Refused::SignIn)?;
        self.refresh(&me).await?;
        Ok(me)
    }

    fn waits(&self) -> std::sync::MutexGuard<'_, Waits> {
        self.inner
            .waits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn node(&self) -> Option<Node<T, C>> {
        self.inner
            .node
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    // ---------------------------------------------------- signing in

    /// The certificate the Capita key `signer` of `account` is to sign
    /// ([`ChatCert::challenge`] with the chain's audience): from yesterday,
    /// so that a phone whose clock is a little behind takes it too.
    ///
    /// # Errors
    /// Never in practice (a chat key of another length).
    pub async fn draft(
        &self,
        account: AccountBytes,
        signer: DeviceKey,
    ) -> Result<(ChatCert, [u8; 32]), Refused> {
        let chat_key = self.inner.live.lock().await.device.chat_key()?;
        let from_day = self.inner.checker.today().saturating_sub(1);
        let cert = ChatCert {
            account,
            signer,
            chat_key,
            kind: Kind::Person,
            from_day,
            until_day: from_day.saturating_add(self.inner.checker.cert_days.saturating_sub(1)),
        };
        let challenge = cert.challenge(&self.inner.checker.audience);
        Ok((cert, challenge))
    }

    /// Signs the phone in with the signed certificate. A name card that
    /// does not hold is left out (the name is then missing, not wrong).
    /// `chosen` is what the owner calls themselves; without it what they
    /// said before stays.
    ///
    /// # Errors
    /// [`Refused::Text`]: nothing is left of the chosen name.
    /// The signature or the account does not hold; [`Refused::Me`]; another
    /// account than before ([`Refused::Myself`]: leave the chat first).
    pub async fn sign_in(
        &self,
        cert: ChatCert,
        proof: Proof,
        name: Option<NameCard>,
        chosen: Option<String>,
    ) -> Result<(), Refused> {
        let account = cert.account;
        self.refresh(&account).await?;
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, ctx, _| {
            if live
                .book
                .identity
                .as_ref()
                .is_some_and(|i| i.cert.cert.account != account)
            {
                return Err(Refused::Myself);
            }
            let chosen = match chosen {
                Some(name) => {
                    let signed = live.device.sign_name(&account, &name);
                    Some(signed.map_err(|_| Refused::Text)?)
                }
                None => live.book.identity.as_ref().and_then(|i| i.chosen.clone()),
            };
            let identity = Identity {
                cert: SignedCert { cert, proof },
                name: name.filter(|n| n.verify(&account, &ctx.trusted.issuers).is_ok()),
                chosen,
            };
            let me = ctx.identity(&identity, &live.device.chat_key()?)?;
            ctx.writer(&me)?;
            live.device.set_identity(identity.clone());
            live.book.identity = Some(identity);
            Ok(())
        })
        .await?;
        self.show_role(&live)
    }

    /// Changes what the owner of this phone calls themselves. Whom they
    /// write to next hears of it.
    ///
    /// # Errors
    /// [`Refused::Text`], [`Refused::SignIn`].
    pub async fn rename(&self, name: &str) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            let mut identity = live.book.identity.clone().ok_or(Refused::SignIn)?;
            let chosen = live.device.sign_name(&identity.cert.cert.account, name);
            identity.chosen = Some(chosen.map_err(|_| Refused::Text)?);
            live.device.set_identity(identity.clone());
            live.book.identity = Some(identity);
            live.book.contacts.values_mut().for_each(|c| c.card_day = 0);
            live.book.mates.values_mut().for_each(|m| m.card_day = 0);
            Ok(())
        })
        .await?;
        self.show_role(&live)
    }

    /// Whether only verified people may ask for a chat.
    ///
    /// # Errors
    /// [`Refused::NotKept`].
    pub async fn only_verified(&self, only: bool) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            live.book.only_verified = only;
            Ok(())
        })
        .await
    }

    /// Shows on the network what the phone is now.
    fn show_role(&self, live: &Live) -> Result<(), Refused> {
        if let (Some(node), Some((identity, reach))) = (self.node(), self.role(live)?) {
            node.set_role(identity, reach)?;
        }
        Ok(())
    }

    /// What this phone shows, with a reach card signed today; `None` before
    /// it is on the network.
    fn role(&self, live: &Live) -> Result<Option<(Identity, SignedReach)>, Refused> {
        let Some(node) = self.node() else {
            return Ok(None);
        };
        let identity = live.book.identity.clone().ok_or(Refused::SignIn)?;
        let mailbox = node.reach().reach.mailbox;
        let reach = self.reach(live, node.reach().reach.device, mailbox)?;
        Ok(Some((identity, reach)))
    }

    fn reach(&self, live: &Live, hop: Hop, mailbox: Option<Hop>) -> Result<SignedReach, Refused> {
        let box_key = BoxKey::from_seed(live.book.seeds.letters)?;
        Ok(live.device.sign_reach(draft_reach(
            hop,
            &box_key,
            mailbox,
            self.inner.checker.today().saturating_sub(1),
            self.inner.checker.cert_days,
        ))?)
    }

    // ---------------------------------------------------- the network

    /// Goes on the network: `transport` was started with
    /// [`Chat::network_secret`], `hop` is where it waits (its relays),
    /// `mailbox` the mailbox that keeps this phone's letters.
    ///
    /// # Errors
    /// [`Refused::SignIn`]; the transport has another key.
    pub async fn go_online(&self, transport: T, hop: Hop, mailbox: Hop) -> Result<(), Refused> {
        self.me().await?;
        let live = self.inner.live.lock().await;
        let identity = live.book.identity.clone().ok_or(Refused::SignIn)?;
        self.inner
            .checker
            .with(|ctx| ctx.identity(&identity, &live.device.chat_key()?))?;
        let reach = self.reach(&live, hop, Some(mailbox))?;
        let box_key = BoxKey::from_seed(live.book.seeds.letters)?;
        drop(live);
        let weak = Arc::downgrade(&self.inner);
        let node = Node::start_with(
            transport,
            self.inner.checker.clone(),
            identity,
            reach,
            box_key,
            self.inner.config.clone(),
            Self::sink(weak),
        )?;
        *self
            .inner
            .node
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(node);
        self.introduce(&self.inner.live.lock().await.book, true);
        Ok(())
    }

    /// What arrives is dealt with in a task of its own: a request that is
    /// given up in the middle (its time is over) does not stop a step
    /// between keeping and remembering.
    fn sink(weak: Weak<Inner<T, C>>) -> Sink {
        Arc::new(move |incoming| {
            let weak = weak.clone();
            Box::pin(async move {
                let (tx, rx) = oneshot::channel();
                n0_future::task::spawn(async move {
                    let kept = match (weak.upgrade(), incoming) {
                        (Some(inner), Incoming::Letter { id, letter, via }) => {
                            Self { inner }.take(id, letter, &via).await
                        }
                        // Forums have no screens yet.
                        (Some(_), Incoming::Post { .. }) => true,
                        (None, _) => false,
                    };
                    let _ = tx.send(kept);
                });
                rx.await.unwrap_or(false)
            })
        })
    }

    /// The regular round: the box at the mailbox renewed, letters fetched,
    /// letters sent. The app calls it at start, when it comes to the front
    /// and every now and then. Answers how many letters came.
    ///
    /// # Errors
    /// [`Refused::Offline`], [`Refused::SignIn`].
    pub async fn tick(&self) -> Result<usize, Refused> {
        let Some(node) = self.node() else {
            return Err(Refused::Offline);
        };
        let _one = self.inner.ticking.lock().await;
        self.waits().next_round();
        self.me().await?;
        let today = self.inner.checker.today();
        let days = self.inner.checker.cert_days;
        if node.reach().reach.until_day < today.saturating_add(days / 2) {
            let live = self.inner.live.lock().await;
            self.show_role(&live)?;
        }
        let fetched = async {
            node.register().await?;
            let mut came = 0usize;
            for _ in 0..ROUNDS {
                // A letter may wait for one that came after it (the welcome
                // before the first message): once more, until nothing comes.
                let new = node.fetch().await?;
                came = came.saturating_add(new);
                if new == 0 {
                    break;
                }
            }
            Ok::<usize, NetError>(came)
        }
        .await;
        self.look_around().await;
        self.flush().await;
        Ok(fetched?)
    }

    /// Once an hour, and at start: who is known, and who is in the rooms, as
    /// the chain sees them now. Not reached: next time.
    async fn look_around(&self) {
        let hour = self.inner.checker.now().div_euclid(3600);
        let looked = || {
            self.inner
                .looked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if *looked() == hour {
            return;
        }
        let accounts: BTreeSet<AccountBytes> = {
            let live = self.inner.live.lock().await;
            let contacts = live.book.contacts.values().map(|c| c.account);
            let mates = live.book.mates.values().map(|m| m.account);
            contacts.chain(mates).collect()
        };
        let accounts: Vec<_> = accounts.into_iter().collect();
        if self.refresh_all(&accounts).await.is_err() {
            return;
        }
        let mut live = self.inner.live.lock().await;
        let seen = self
            .step(&mut live, |live, ctx, _| {
                let tick = |account| {
                    let info = ctx.chain.account(account);
                    info.is_some_and(|i| i.verified && i.person.is_some())
                };
                for c in live.book.contacts.values_mut() {
                    c.verified = tick(&c.account);
                }
                for m in live.book.mates.values_mut() {
                    m.verified = tick(&m.account);
                }
                Self::sweep_all(live, ctx)
            })
            .await;
        if seen.is_ok() {
            *looked() = hour;
        }
    }

    /// Leaves the network (the app closes, the phone signs out).
    pub async fn go_offline(&self) {
        let node = self
            .inner
            .node
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(node) = node {
            node.shutdown().await;
        }
    }

    // ---------------------------------------------------- what the screens show

    /// This phone.
    pub async fn myself(&self) -> Result<Me, Refused> {
        let live = self.inner.live.lock().await;
        let identity = live.book.identity.as_ref();
        let name = identity
            .and_then(|i| i.name.as_ref())
            .map(|n| n.name.clone());
        let chosen = identity
            .and_then(|i| i.chosen.as_ref())
            .map(|n| n.name.clone());
        let verified = identity.is_some_and(|i| {
            let account = &i.cert.cert.account;
            let today = self.inner.checker.today();
            may_receive(&*self.inner.checker.chain, account, today).is_ok_and(|w| w.verified)
        });
        let mailbox = self.node().and_then(|n| n.reach().reach.mailbox);
        let code = match (identity, mailbox) {
            (Some(i), Some(mailbox)) => Some(Code {
                account: i.cert.cert.account,
                chat_key: live.device.chat_key()?,
                mailbox,
                invitation: Some(live.book.invitation()),
                name: name.clone().or(chosen.clone()).unwrap_or_default(),
            }),
            _ => None,
        };
        Ok(Me {
            account: identity.map(|i| i.cert.cert.account),
            name,
            chosen,
            verified,
            only_verified: live.book.only_verified,
            until_day: identity.map(|i| i.cert.cert.until_day),
            today: self.inner.checker.today(),
            code,
        })
    }

    /// Whether the service that signed the name still counts: one that was
    /// withdrawn stands for no name any more.
    pub(crate) fn counts(&self, identity: Option<&Identity>) -> bool {
        let card = identity.and_then(|i| i.name.as_ref());
        self.inner
            .checker
            .with(|ctx| card.is_some_and(|n| ctx.trusted.issuers.contains(&n.issuer)))
    }

    /// Whom the phone knows.
    pub async fn people(&self) -> Vec<Person> {
        let live = self.inner.live.lock().await;
        live.book
            .contacts
            .iter()
            .map(|(chat, c)| Person {
                chat: *chat,
                account: c.account,
                name: c.name.clone(),
                named: c.named && self.counts(c.identity.as_ref()),
                verified: c.verified,
                stands: match c.state {
                    State::Asked => Stands::Asked,
                    State::Asking(_) => Stands::Asking,
                    State::Open(_) => Stands::Open,
                },
                again: c.again.is_some(),
            })
            .collect()
    }

    // ---------------------------------------------------- asking and answering

    /// Asks the member of a code for a chat. Asking again sends the request
    /// again.
    ///
    /// # Errors
    /// Why not: [`Refused::Offline`], [`Refused::NotFound`],
    /// [`Refused::Them`] …
    pub async fn ask(&self, code: &Code) -> Result<(), Refused> {
        let me = self.me().await?;
        if code.account == me {
            return Err(Refused::Myself);
        }
        {
            let live = self.inner.live.lock().await;
            match live.book.contacts.get(&code.chat_key).map(|c| &c.state) {
                Some(State::Open(_)) => return Err(Refused::Known),
                Some(State::Asking(_)) => {
                    drop(live);
                    return self.accept(&code.chat_key).await;
                }
                _ => {}
            }
        }
        self.refresh(&code.account).await?;
        let (chain, today) = (&*self.inner.checker.chain, self.inner.checker.today());
        let them = may_chat(chain, &code.account, today).map_err(Refused::Them)?;
        let mine = may_chat(chain, &me, today).map_err(Refused::Me)?;
        may_meet(&mine, &them).map_err(Refused::Them)?;
        let node = self.node().ok_or(Refused::Offline)?;
        let reach = node.lookup(&code.mailbox, code.chat_key).await?;
        self.inner
            .checker
            .reach(&code.chat_key, &reach)
            .map_err(|_| Refused::NotFound)?;
        let mine = node.reach();
        let mut live = self.inner.live.lock().await;
        // Their request or welcome may have come while this phone looked.
        match live.book.contacts.get(&code.chat_key).map(|c| &c.state) {
            Some(State::Open(_)) => return Err(Refused::Known),
            Some(State::Asking(_)) => {
                drop(live);
                return self.accept(&code.chat_key).await;
            }
            _ => {}
        }
        self.step(&mut live, |live, _, _| {
            let door = Door::Phone(code.invitation);
            let request = request(live, &code.chat_key, mine, false, door)?;
            live.book.declined.remove(&code.account);
            live.book.contacts.insert(
                code.chat_key,
                Contact {
                    account: code.account,
                    name: code.name.clone(),
                    named: false,
                    verified: them.verified,
                    identity: None,
                    reach: Some(reach),
                    mailbox: code.mailbox.clone(),
                    state: State::Asked,
                    since: 0,
                    again: None,
                    card_day: 0,
                },
            );
            live.book.drop_pair(&code.chat_key);
            live.book.post(code.chat_key, request, false);
            Ok(())
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(())
    }

    /// Says yes to a request.
    ///
    /// # Errors
    /// [`Refused::Unknown`]; [`Refused::TooOld`]; [`Refused::Them`] when
    /// they may not write (any more).
    pub async fn accept(&self, chat: &[u8; 32]) -> Result<(), Refused> {
        self.me().await?;
        let account = self.contact(chat).await.ok_or(Refused::Unknown)?.account;
        self.refresh(&account).await?;
        let mut live = self.inner.live.lock().await;
        let now = self.inner.checker.now();
        self.step(&mut live, |live, ctx, _| {
            Self::open_chat(live, ctx, chat, now)
        })
        .await?;
        drop(live);
        self.flush_later();
        Ok(())
    }

    fn open_chat(
        live: &mut Live,
        ctx: &Context<'_, C>,
        chat: &[u8; 32],
        now: u64,
    ) -> Result<(), Refused> {
        let old = live.book.contacts.get(chat).ok_or(Refused::Unknown)?;
        let key_package = match (&old.state, &old.again) {
            (State::Asking(k), _) | (State::Open(_), Some(k)) => k.clone(),
            _ => return Err(Refused::Unknown),
        };
        Self::end(live, old)?;
        // What waited was written for the old chat.
        live.book.drop_pair(chat);
        let contact = live.book.contacts.get_mut(chat).ok_or(Refused::Unknown)?;
        contact.again = None;
        contact.since = now;
        live.device.own_right(ctx).map_err(Refused::from)?;
        let them = may_chat(ctx.chain, &contact.account, ctx.today).map_err(Refused::Them)?;
        contact.verified = them.verified;
        meets(live, ctx, &them)?;
        let contact = live.book.contacts.get_mut(chat).ok_or(Refused::Unknown)?;
        let (group, welcome) = live.device.create_pair(ctx, &key_package).map_err(theirs)?;
        contact.state = State::Open(group.id());
        // The welcome shows this phone's identity; the first card is due
        // tomorrow.
        contact.card_day = ctx.today;
        live.book
            .post(*chat, Letter::new(LetterKind::Welcome, welcome), false);
        Ok(())
    }

    /// Says no to a request. They are not told; the account's further
    /// requests are not shown – until this phone asks them itself.
    ///
    /// # Errors
    /// [`Refused::Unknown`].
    pub async fn decline(&self, chat: &[u8; 32]) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            match live.book.contacts.get_mut(chat) {
                Some(c) if c.again.is_some() => {
                    c.again = None;
                    Ok(())
                }
                Some(c) if matches!(c.state, State::Asking(_)) => {
                    live.book.declined.insert(c.account);
                    live.book.contacts.remove(chat);
                    Ok(())
                }
                _ => Err(Refused::Unknown),
            }
        })
        .await
    }

    /// Ends a chat, or takes a request back: keys and letters are deleted
    /// here. They are not told; what they still write is not read.
    ///
    /// # Errors
    /// [`Refused::Unknown`].
    pub async fn forget(&self, chat: &[u8; 32]) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, news| {
            let c = live.book.contacts.remove(chat).ok_or(Refused::Unknown)?;
            Self::end(live, &c)?;
            live.book.drop_pair(chat);
            live.book.ratings.forget(&c.account);
            news.push(News::Gone(*chat));
            Ok(())
        })
        .await
    }

    fn end(live: &Live, contact: &Contact) -> Result<(), Refused> {
        if let State::Open(id) = &contact.state {
            if let Some(group) = live.device.chat(id)? {
                group.forget(&live.device)?;
            }
        }
        Ok(())
    }

    async fn contact(&self, chat: &[u8; 32]) -> Option<Contact> {
        let live = self.inner.live.lock().await;
        live.book.contacts.get(chat).cloned()
    }

    // ---------------------------------------------------- writing

    /// Writes a message (or a comment under `parent`). It is kept and leaves
    /// as soon as it can; answers its id.
    ///
    /// # Errors
    /// [`Refused::Text`], [`Refused::SignIn`], [`Refused::Me`],
    /// [`Refused::Unknown`], [`Refused::Later`].
    pub async fn write(
        &self,
        chat: &[u8; 32],
        parent: Option<[u8; 32]>,
        text: &str,
    ) -> Result<[u8; 32], Refused> {
        let message = ChatMessage {
            parent,
            text: text.to_owned(),
        };
        self.post(chat, Body::Text(message)).await
    }

    /// Sends a step of a video call, as [`Chat::write`] sends a message;
    /// answers its id – a ring's names the call. The text of a step is what
    /// the phone's WebRTC says (SDP).
    ///
    /// # Errors
    /// As [`Chat::write`].
    pub async fn call(&self, chat: &[u8; 32], step: CallStep) -> Result<[u8; 32], Refused> {
        let at = self.inner.checker.now();
        self.post(chat, Body::Call(CallSignal { at, step })).await
    }

    async fn post(&self, chat: &[u8; 32], body: Body) -> Result<[u8; 32], Refused> {
        body.to_bytes().map_err(|_| Refused::Text)?;
        if self.inner.live.lock().await.book.rooms.contains_key(chat) {
            return self.post_room(chat, body).await;
        }
        // A ring is a line in the chat, the other steps are not.
        let (shown, call) = match &body {
            Body::Text(_) => (true, false),
            Body::Call(c) => (matches!(c.step, CallStep::Ring(_)), true),
            Body::Room(_) => return Err(Refused::Unknown),
        };
        self.me().await?;
        let account = self.contact(chat).await.ok_or(Refused::Unknown)?.account;
        self.refresh(&account).await?;
        let at = self.inner.checker.now();
        let mine = self.node().map(|n| n.reach());
        let mut live = self.inner.live.lock().await;
        let id = self
            .step(&mut live, |live, ctx, news| {
                let me = live.device.own_right(ctx)?;
                let them = may_receive(ctx.chain, &account, ctx.today).map_err(Refused::Them)?;
                may_meet(&me, &them).map_err(Refused::Them)?;
                // A video call shows a face: verified people only, until the
                // owner says otherwise (ADR 0110).
                if call && !me.verified {
                    return Err(Refused::Me(Denied::NotVerified));
                }
                if call && !them.verified {
                    return Err(Refused::Them(Denied::NotVerified));
                }
                let identity = live.book.identity.clone().ok_or(Refused::SignIn)?;
                let contact = live.book.contacts.get_mut(chat).ok_or(Refused::Unknown)?;
                contact.verified = them.verified;
                let State::Open(group) = &contact.state else {
                    return Err(Refused::Unknown);
                };
                let mut group = live.device.chat(group)?.ok_or(Refused::Unknown)?;
                let out = group.send_body(&live.device, ctx, &body)?;
                let show = match mine {
                    Some(reach) if contact.card_day != ctx.today => {
                        contact.card_day = ctx.today;
                        Some(card(&identity, &reach)?)
                    }
                    _ => None,
                };
                if let Some(card) = show {
                    live.book.post(*chat, card, false);
                }
                live.book
                    .post(*chat, Letter::new(LetterKind::Mls, out.wire), shown);
                if !shown {
                    return Ok(out.id);
                }
                let (parent, text) = match body {
                    Body::Text(m) => (m.parent, m.text),
                    _ => (None, String::new()),
                };
                news.push(News::Message(Message {
                    chat: *chat,
                    from: None,
                    id: out.id,
                    mine: true,
                    at,
                    parent,
                    text,
                    call,
                    status: Status::Waiting,
                }));
                Ok(out.id)
            })
            .await?;
        drop(live);
        self.flush_later();
        Ok(id)
    }

    // ---------------------------------------------------- ratings

    /// Rates a message of somebody else, by the number of the kind
    /// (`ratings.kinds`); `None` takes the rating back. It stays on this
    /// phone: nobody is told. Only verified people rate (ADR 0173).
    ///
    /// # Errors
    /// [`Refused::Unknown`]: ratings are off, there is no such kind, or the
    /// message is not (or no longer) to be rated; [`Refused::Enough`];
    /// [`Refused::Me`]; [`Refused::NotKept`].
    pub async fn rate(&self, message: &[u8; 32], kind: Option<u8>) -> Result<(), Refused> {
        self.me().await?;
        let now = self.inner.checker.now();
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, ctx, _| {
            if !Self::i_am_verified(live, ctx) {
                return Err(Refused::Me(Denied::NotVerified));
            }
            live.book
                .ratings
                .rate(message, kind, now)
                .map_err(|e| match e {
                    NoRating::Unknown => Refused::Unknown,
                    NoRating::Enough => Refused::Enough,
                })
        })
        .await
    }

    /// The messages that may be rated now, and how they are.
    pub async fn rated(&self) -> Vec<([u8; 32], Option<u8>)> {
        let now = self.inner.checker.now();
        self.inner.live.lock().await.book.ratings.open(now)
    }

    /// The report of a month to be handed in now, if there is one: numbers
    /// without names. Ask every minute while the app is open; afterwards
    /// [`Chat::ratings_handed_in`]. After a pause it takes some minutes until
    /// there is one: the moment somebody comes back may be seen by others.
    ///
    /// # Errors
    /// [`Refused::NotKept`].
    pub async fn ratings_due(&self) -> Result<Option<Due>, Refused> {
        let now = self.inner.checker.now();
        let dice = seed()?;
        let dice = dice.first_chunk().map_or(0, |d| u64::from_le_bytes(*d));
        let wait = (self.inner.rules.ratings).map_or(1, |r| (r.period_secs / 100).clamp(1, 600));
        let from = {
            let mut asked = (self.inner.asked.lock()).unwrap_or_else(PoisonError::into_inner);
            // Nobody asked for a while, or the clock was changed.
            if now.abs_diff(asked.0) > wait {
                asked.1 = now.saturating_add(dice.checked_rem(wait).unwrap_or(0));
            }
            asked.0 = now;
            asked.1
        };
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            live.book.ratings.turn(now, dice);
            Ok(live
                .book
                .ratings
                .due()
                .filter(|due| now >= due.at.max(from)))
        })
        .await
    }

    /// The report about `month` was handed in, or the ledger will never take
    /// it.
    ///
    /// # Errors
    /// [`Refused::NotKept`].
    pub async fn ratings_handed_in(&self, month: u32) -> Result<(), Refused> {
        let mut live = self.inner.live.lock().await;
        self.step(&mut live, |live, _, _| {
            live.book.ratings.handed_in(month);
            Ok(())
        })
        .await
    }

    // ---------------------------------------------------- sending

    pub(crate) fn flush_later(&self) {
        let chat = self.clone();
        n0_future::task::spawn(async move { chat.flush().await });
    }

    /// Sends what waits, to each phone in order.
    pub async fn flush(&self) {
        let Some(node) = self.node() else { return };
        let _one = self.inner.sending.lock().await;
        let to: BTreeSet<[u8; 32]> = {
            let live = self.inner.live.lock().await;
            live.book.out.values().map(|o| o.to).collect()
        };
        n0_future::join_all(to.iter().map(|to| self.flush_to(&node, to))).await;
    }

    async fn flush_to(&self, node: &Node<T, C>, to: &[u8; 32]) {
        // Ways in and changes of a room that are refused for now: without
        // them a phone would stay behind for good, so they are kept.
        let mut held = BTreeSet::new();
        loop {
            let next = {
                let live = self.inner.live.lock().await;
                let mut waits = live.book.out.iter();
                let first = waits.find(|(n, o)| o.to == *to && !held.contains(*n));
                first.map(|(n, o)| (*n, o.clone(), live.book.way_to(to)))
            };
            let Some((n, out, way)) = next else {
                return;
            };
            let result = match way {
                Some((reach, mailbox)) => self.send(node, to, reach, &mailbox, &out.letter).await,
                None => Err(Stuck::Never),
            };
            if result == Err(Stuck::Denied) {
                let live = self.inner.live.lock().await;
                if crate::rooms::still_for(&live, &out.letter, to) {
                    held.insert(n);
                    continue;
                }
            }
            let (status, gone) = match result {
                Ok(Delivery::Direct) => (Status::Delivered, true),
                Ok(Delivery::Mailbox(_)) => (Status::Left, true),
                Err(Stuck::Denied | Stuck::Never) => (Status::Refused, true),
                Err(Stuck::Waits(status)) => (status, false),
            };
            let mut live = self.inner.live.lock().await;
            let kept = self
                .step(&mut live, |live, _, news| {
                    // The number may be another letter's by now, if this one
                    // was given up meanwhile.
                    if gone && live.book.out.get(&n) == Some(&out) {
                        live.book.out.remove(&n);
                    }
                    // In a room the message is gone once it is gone to
                    // everybody.
                    let room = out.shown && live.book.room_of(&out.letter).is_some();
                    let more = |o: &Out| o.shown && o.letter == out.letter;
                    let status = match status {
                        Status::Delivered | Status::Refused if room => Status::Left,
                        other => other,
                    };
                    if room && gone && live.book.out.values().any(more) {
                        return Ok(());
                    }
                    if out.shown && (gone || status != Status::Waiting) {
                        news.push(News::Mark {
                            id: out.letter.id(),
                            status,
                        });
                    }
                    // What stands behind it waits for the same reason.
                    if status == Status::Quota {
                        let behind = live
                            .book
                            .out
                            .iter()
                            .filter(|(k, o)| **k > n && o.to == *to && o.shown);
                        news.extend(behind.map(|(_, o)| News::Mark {
                            id: o.letter.id(),
                            status,
                        }));
                    }
                    Ok(())
                })
                .await;
            // Not kept: the same letter goes again next time, and is dropped
            // there as one that came twice.
            if !gone || kept.is_err() {
                return;
            }
        }
    }

    /// Sends one letter.
    async fn send(
        &self,
        node: &Node<T, C>,
        to: &[u8; 32],
        reach: Option<SignedReach>,
        mailbox: &Hop,
        letter: &Letter,
    ) -> Result<Delivery, Stuck> {
        let known = reach.filter(|r| self.inner.checker.reach(to, r).is_ok());
        let fresh = known.is_none();
        let reach = match known {
            Some(r) => r,
            None => self
                .look_up(node, to, mailbox)
                .await
                .ok_or(Stuck::Waits(Status::Waiting))?,
        };
        let mut result = node.send(&reach, letter).await;
        // An old card: they moved since. Once more with the new one.
        if !fresh
            && matches!(
                result,
                Err(NetError::Refused(Refusal::Reach) | NetError::Chat(_))
            )
        {
            if let Some(newer) = self.look_up(node, to, mailbox).await {
                if newer != reach {
                    result = node.send(&newer, letter).await;
                }
            }
        }
        match result {
            Ok(d) => Ok(d),
            Err(NetError::Refused(Refusal::Quota)) => Err(Stuck::Waits(Status::Quota)),
            Err(NetError::Refused(Refusal::Denied)) => Err(Stuck::Denied),
            Err(NetError::Refused(Refusal::TooLarge) | NetError::TooLarge) => Err(Stuck::Never),
            Err(e) => {
                tracing::debug!("a letter waits: {e}");
                Err(Stuck::Waits(Status::Waiting))
            }
        }
    }

    /// Asks the contact's mailbox where their phone waits now.
    async fn look_up(
        &self,
        node: &Node<T, C>,
        to: &[u8; 32],
        mailbox: &Hop,
    ) -> Option<SignedReach> {
        let reach = node.lookup(mailbox, *to).await.ok()?;
        self.inner.checker.reach(to, &reach).ok()?;
        let mut live = self.inner.live.lock().await;
        let _ = self
            .step(&mut live, |live, _, _| {
                if let Some(c) = live.book.contacts.get_mut(to) {
                    c.reach = Some(reach.clone());
                }
                if let Some(m) = live.book.mates.get_mut(to) {
                    m.reach = reach.clone();
                }
                Ok(())
            })
            .await;
        Some(reach)
    }

    // ---------------------------------------------------- receiving

    /// Deals with a letter that came; `true` once nobody needs to keep it.
    async fn take(&self, id: [u8; 32], letter: Letter, via: &Via) -> bool {
        let (accounts, room) = {
            let live = self.inner.live.lock().await;
            if live.book.has_taken(&id) {
                return true;
            }
            let room = live.book.room_of(&letter).is_some();
            (Self::about(&live, &letter), room)
        };
        let Some(accounts) = accounts else {
            // Nothing this phone can do anything with.
            return true;
        };
        // The own right to write counts for a welcome, and may have changed.
        let mut unsure = self.me().await.is_err();
        unsure |= self.refresh_all(&accounts).await.is_err();
        let mut live = self.inner.live.lock().await;
        if live.book.has_taken(&id) {
            return true;
        }
        let at = self.inner.checker.now();
        let mine = self.node().map(|n| n.reach());
        let rules = self.inner.rules;
        let result = self
            .step(&mut live, |live, ctx, news| {
                let fate = match letter.kind {
                    LetterKind::Request => {
                        Self::take_request(live, ctx, &letter.body, at, mine, &rules)
                    }
                    LetterKind::Welcome => Self::take_welcome(live, ctx, &letter.body, at),
                    LetterKind::Card => Self::take_card(live, ctx, &letter.body),
                    LetterKind::Mls if room => {
                        Self::take_room_message(live, ctx, &letter.body, id, at, news)
                    }
                    LetterKind::Mls => Self::take_message(live, ctx, &letter.body, id, at, news),
                    LetterKind::RoomWelcome => {
                        Self::take_room_welcome(live, ctx, &letter.body, &rules)
                    }
                    LetterKind::RoomChange => {
                        Self::take_room_change(live, ctx, &letter.body, &rules)
                    }
                    _ => Ok(Fate::Done),
                }?;
                match fate {
                    Fate::Later => Err(Refused::Later),
                    Fate::Done => {
                        live.book.take(id);
                        Ok(())
                    }
                }
            })
            .await;
        drop(live);
        match result {
            Ok(()) => {
                // An answer may wait (two that asked each other).
                self.flush_later();
                true
            }
            Err(Refused::Later)
                if matches!(letter.kind, LetterKind::Mls | LetterKind::RoomChange) && !unsure =>
            {
                // No chat known here, or a room's letter before its time. A
                // phone that sends directly keeps the letter itself.
                let rounds = if room { ROOM_WAITS } else { 1 };
                matches!(via, Via::Mailbox(_))
                    && !self.waits().may_wait(id, letter.body.len(), rounds)
            }
            Err(Refused::Later | Refused::NotKept) => self.stays(&letter),
            Err(why) => {
                tracing::debug!("a letter does not count: {why}");
                !unsure || self.stays(&letter)
            }
        }
    }

    /// The letter comes again; `false`, as [`Chat::take`] says it.
    fn stays(&self, letter: &Letter) -> bool {
        if letter.kind == LetterKind::Welcome {
            self.waits().welcome.0 = true;
        }
        false
    }

    /// Whose accounts have to be known to deal with the letter; `None`: it
    /// is nothing for this phone.
    fn about(live: &Live, letter: &Letter) -> Option<Vec<AccountBytes>> {
        let contacts = &live.book.contacts;
        let asked = |e: &crate::book::RoomEntry| e.state == InRoom::Asked;
        match letter.kind {
            LetterKind::Mls if live.book.room_of(letter).is_some() => {
                Some(live.device.account_of(&letter.body).into_iter().collect())
            }
            LetterKind::RoomWelcome | LetterKind::RoomChange => Self::about_room(live, letter),
            LetterKind::Request => {
                let request = SignedRequest::from_bytes(&letter.body).ok()?;
                let account = live.device.account_in(&request.key_package).ok()?;
                (!live.book.declined.contains(&account)).then(|| vec![account])
            }
            LetterKind::Welcome => Some(
                contacts
                    .values()
                    .filter(|c| c.state == State::Asked)
                    .map(|c| c.account)
                    .collect(),
            ),
            LetterKind::Card => {
                let (identity, _) = read_card(&letter.body).ok()?;
                let cert = &identity.cert.cert;
                let contact = contacts.get(&cert.chat_key).map(|c| c.account);
                let mate = live.book.mates.get(&cert.chat_key).map(|m| m.account);
                (contact.or(mate)? == cert.account).then(|| vec![cert.account])
            }
            LetterKind::Mls => {
                let chat = chat_of(&letter.body).ok()?;
                match live.book.whose(&chat) {
                    Some(key) => Some(vec![contacts.get(&key)?.account]),
                    // The welcome may be on its way.
                    None => contacts
                        .values()
                        .any(|c| c.state == State::Asked)
                        .then(Vec::new)
                        .or_else(|| live.book.rooms.values().any(asked).then(Vec::new)),
                }
            }
            _ => None,
        }
    }

    fn take_request(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        now: u64,
        mine: Option<SignedReach>,
        rules: &ChatRules,
    ) -> Result<Fate, Refused> {
        let request = SignedRequest::from_bytes(body)?;
        let asks = live
            .device
            .owner_of(ctx, &request.key_package)
            .map_err(theirs)?;
        // Meant for this phone, not handed on by one that got it.
        request.verify(&asks.chat_key, &live.device.chat_key()?)?;
        let SignedRequest {
            reach,
            key_package,
            answer,
            door,
            ..
        } = request;
        let who = ctx.writer(&asks.checked).map_err(theirs)?;
        reach
            .verify(&asks.chat_key, ctx.today, ctx.cert_days)
            .map_err(theirs)?;
        let account = asks.checked.account;
        let me = live.book.identity.as_ref().ok_or(Refused::Later)?;
        if account == me.cert.cert.account {
            return Ok(Fate::Done);
        }
        let mailbox = reach
            .reach
            .mailbox
            .clone()
            .ok_or_else(|| Refused::Other("a request without a mailbox".into()))?;
        let invitation = match door {
            Door::Room(id) => {
                return Self::take_knock(
                    live,
                    &id,
                    asks,
                    &who,
                    reach,
                    mailbox,
                    key_package,
                    now,
                    rules,
                )
            }
            Door::Phone(invitation) => invitation,
        };
        meets(live, ctx, &who)?;
        // Who is not verified comes by invitation: with this phone's code,
        // or because this phone asked them or chats with them.
        let known = live.book.contacts.get(&asks.chat_key);
        let known = known.is_some_and(|c| !matches!(c.state, State::Asking(_)));
        let invited = invitation == Some(live.book.invitation()) && !live.book.only_verified;
        if !who.verified && !known && !invited {
            return Ok(Fate::Done);
        }
        let mut asked_too = false;
        match live.book.contacts.get_mut(&asks.chat_key) {
            Some(c) if c.account != account => return Ok(Fate::Done),
            // Their phone lost the chat, or ended it, and asks anew – or an
            // old request comes late. The chat stays either way: only a yes
            // here starts it afresh.
            Some(c) if matches!(c.state, State::Open(_)) => {
                if !answer && live.device.made_at(&key_package)? > c.since {
                    c.again = Some(key_package);
                    c.identity = Some(asks.identity);
                    c.reach = Some(reach);
                    c.mailbox = mailbox;
                }
                return Ok(Fate::Done);
            }
            Some(c) => asked_too = c.state == State::Asked,
            None => {
                // One request each: with a new phone the newer one counts.
                live.book
                    .contacts
                    .retain(|_, c| c.account != account || !matches!(c.state, State::Asking(_)));
                // Verified people have room of their own.
                let waits = |c: &&Contact| {
                    matches!(c.state, State::Asking(_)) && c.verified == who.verified
                };
                let most = if who.verified {
                    MAX_ASKING
                } else {
                    rules.unverified_asking
                };
                if live.book.contacts.values().filter(waits).count() >= most {
                    return Ok(Fate::Done);
                }
            }
        }
        // Both asked: both said yes. The one with the smaller key opens the
        // chat, the other waits for the welcome – and asks once more, for
        // theirs may have dropped the first request (they said no then).
        if asked_too && live.device.chat_key()? > asks.chat_key {
            let mine = mine.ok_or(Refused::Later)?;
            let again = self::request(live, &asks.chat_key, mine, true, Door::Phone(None))?;
            live.book.post(asks.chat_key, again, false);
            return Ok(Fate::Done);
        }
        live.book.contacts.insert(
            asks.chat_key,
            Contact {
                account,
                name: asks.checked.shown().0.unwrap_or_default().to_owned(),
                named: asks.checked.shown().1,
                verified: who.verified,
                identity: Some(asks.identity),
                reach: Some(reach),
                mailbox,
                state: State::Asking(key_package),
                since: 0,
                again: None,
                card_day: 0,
            },
        );
        if asked_too {
            Self::open_chat(live, ctx, &asks.chat_key, now)?;
        }
        Ok(Fate::Done)
    }

    fn take_welcome(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        now: u64,
    ) -> Result<Fate, Refused> {
        let contacts = &live.book.contacts;
        let (group, partner) = live
            .device
            .join_pair(ctx, body, |account, chat_key| {
                contacts
                    .get(chat_key)
                    .is_some_and(|c| c.state == State::Asked && c.account == *account)
            })
            .map_err(theirs)?;
        let who = ctx.writer(&partner.checked).map_err(theirs)?;
        meets(live, ctx, &who)?;
        if let Some(c) = live.book.contacts.get_mut(&partner.chat_key) {
            c.state = State::Open(group.id());
            c.since = now;
            c.verified = who.verified;
            c.named = false;
            call_them(&mut c.name, &mut c.named, &partner.checked);
            c.identity = Some(partner.identity);
            // The request showed this phone's identity today or earlier.
            c.card_day = 0;
        }
        live.book.drop_pair(&partner.chat_key);
        Ok(Fate::Done)
    }

    fn take_card(live: &mut Live, ctx: &Context<'_, C>, body: &[u8]) -> Result<Fate, Refused> {
        let (identity, reach) = read_card(body)?;
        let chat_key = identity.cert.cert.chat_key;
        let who = ctx.identity(&identity, &chat_key).map_err(theirs)?;
        reach
            .verify(&chat_key, ctx.today, ctx.cert_days)
            .map_err(theirs)?;
        if let Some(m) = live.book.mates.get_mut(&chat_key) {
            if m.account == who.account && newer(m.identity.as_ref(), &identity) {
                call_them(&mut m.name, &mut m.named, &who);
                m.identity = Some(identity.clone());
                if reach.reach.until_day >= m.reach.reach.until_day {
                    if let Some(mailbox) = &reach.reach.mailbox {
                        m.mailbox = mailbox.clone();
                    }
                    m.reach = reach.clone();
                }
            }
        }
        let Some(c) = live.book.contacts.get_mut(&chat_key) else {
            return Ok(Fate::Done);
        };
        if who.account != c.account || !newer(c.identity.as_ref(), &identity) {
            return Ok(Fate::Done);
        }
        call_them(&mut c.name, &mut c.named, &who);
        c.identity = Some(identity);
        if c.reach
            .as_ref()
            .is_none_or(|old| reach.reach.until_day >= old.reach.until_day)
        {
            if let Some(mailbox) = &reach.reach.mailbox {
                c.mailbox = mailbox.clone();
            }
            c.reach = Some(reach);
        }
        Ok(Fate::Done)
    }

    /// Notes a text of somebody else: it may be rated.
    pub(crate) fn rateable(live: &mut Live, id: [u8; 32], from: &Checked, verified: bool, at: u64) {
        let writer = from.account;
        let mine = live.book.identity.as_ref();
        // Another phone of the own account rates nobody.
        if mine.is_none_or(|me| me.cert.cert.account != writer) {
            live.book.ratings.came(id, writer, verified, at);
        }
    }

    /// Whether this phone's owner is verified today.
    fn i_am_verified(live: &Live, ctx: &Context<'_, C>) -> bool {
        live.book.identity.as_ref().is_some_and(|i| {
            may_receive(ctx.chain, &i.cert.cert.account, ctx.today).is_ok_and(|w| w.verified)
        })
    }

    /// Who wrote in a chat of two, as the chain sees them today; they may
    /// not, if one of the two is a minor and the other not verified.
    fn heard(
        live: &mut Live,
        ctx: &Context<'_, C>,
        chat: &[u8; 32],
        got: &Read,
    ) -> Result<Writer, Refused> {
        let who = ctx.writer(&got.from).map_err(theirs)?;
        meets(live, ctx, &who)?;
        if let Some(c) = live.book.contacts.get_mut(chat) {
            c.verified = who.verified;
        }
        Ok(who)
    }

    fn take_message(
        live: &mut Live,
        ctx: &Context<'_, C>,
        body: &[u8],
        id: [u8; 32],
        at: u64,
        news: &mut Vec<News>,
    ) -> Result<Fate, Refused> {
        let chat_id = chat_of(body)?;
        let Some(chat) = live.book.whose(&chat_id) else {
            return Ok(Fate::Later);
        };
        let before = live.device.kept();
        let identity = live
            .book
            .contacts
            .get(&chat)
            .and_then(|c| c.identity.clone())
            .ok_or(Refused::Unknown)?;
        let mut group = live.device.chat(&chat_id)?.ok_or(Refused::Unknown)?;
        let mut message = Message {
            chat,
            from: None,
            id,
            mine: false,
            at,
            parent: None,
            text: String::new(),
            call: false,
            status: Status::Unreadable,
        };
        let read = group.take(&live.device, ctx, body, |_| Some(identity.clone()));
        match read {
            Ok(got) => {
                let who = Self::heard(live, ctx, &chat, &got)?;
                message.status = Status::Received;
                match got.message {
                    Body::Text(m) => {
                        message.parent = m.parent;
                        message.text = m.text;
                        Self::rateable(live, id, &got.from, who.verified, at);
                    }
                    // Nothing for a chat of two.
                    Body::Room(_) => return Ok(Fate::Done),
                    Body::Call(_) if !who.verified || !Self::i_am_verified(live, ctx) => {
                        return Ok(Fate::Done);
                    }
                    Body::Call(c) => {
                        let ring = match &c.step {
                            CallStep::Ring(_) => None,
                            CallStep::Answer(ring, _) | CallStep::End(ring) => Some(*ring),
                        };
                        news.push(News::Call {
                            chat,
                            ring: ring.unwrap_or(id),
                            at: c.at,
                            age: at.saturating_sub(c.at),
                            step: c.step,
                        });
                        if ring.is_some() {
                            return Ok(Fate::Done);
                        }
                        message.call = true;
                    }
                }
            }
            // Their new card comes with the next letters.
            Err(ChatError::Expired) => return Ok(Fate::Later),
            Err(ChatError::Denied(d)) => return Err(Refused::Them(d)),
            Err(e) => {
                tracing::debug!("a message could not be read: {e}");
                live.device.put_back(before);
            }
        }
        news.push(News::Message(message));
        Ok(Fate::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters that only look like a room's next ones fill no phone's time.
    #[test]
    fn only_so_many_letters_wait_for_long() {
        let id = |n: usize| {
            let mut id = [0; 32];
            id.iter_mut().zip(n.to_be_bytes()).for_each(|(a, b)| *a = b);
            id
        };
        let round = |w: &mut Waits, size: usize| {
            w.next_round();
            (0..100).filter(|n| w.may_wait(id(*n), size, 200)).count()
        };
        let mut w = Waits::default();
        assert_eq!(round(&mut w, 100), 100);
        assert!((WAITING..=WAITING.saturating_add(1)).contains(&round(&mut w, 100)));
        let mut w = Waits::default();
        assert_eq!(round(&mut w, WAITING_BYTES / 4), 100);
        assert!(round(&mut w, WAITING_BYTES / 4) <= 4);
        // A single one stays as long as before.
        let mut w = Waits::default();
        for _ in 0..200 {
            w.next_round();
            assert!(w.may_wait(id(1), 100, 200));
        }
        w.next_round();
        assert!(!w.may_wait(id(1), 100, 200));
    }
}
