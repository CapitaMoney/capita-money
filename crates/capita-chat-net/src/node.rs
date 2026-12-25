// SPDX-License-Identifier: AGPL-3.0-only
//! A member's device on the network.
//!
//! **Sending** a letter to another device: seal it to the receiver's box key
//! (from its reach card), try to hand it over directly; when the receiver is
//! not there (phone off, no path), leave it at the receiver's mailbox, named
//! in the same reach card. One letter to many devices goes to each one
//! directly at the same time; the rest go to their mailboxes, one deposit
//! per mailbox (counted once in the quota).
//!
//! **Receiving**: letters from members who may write, within the daily quota
//! (diary 32), opened with the own box key, each id once – the same letter
//! may come directly and through the mailbox. Everything arrives on one
//! channel ([`Incoming`]); the app hands MLS messages to `capita-chat`.
//!
//! **Fetching**: at start and whenever the app likes (later on a push
//! message), the device asks its mailbox for what waits, takes it and tells
//! the mailbox which letters to delete. A letter the app did not get stays
//! in the mailbox (at least once, never lost on the way).
//!
//! An app that keeps its chats over a restart takes what arrives with a
//! [`Sink`] ([`Node::start_with`]): a letter counts as taken – the sender's
//! device or the mailbox is told so – only once the sink has kept it.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::Duration;

use capita_chat::chain::ChainView;
use capita_chat::check::{Checked, Identity};
use capita_chat::post::SignedPost;
use capita_chat::quota::{Limits, Quota};
use capita_chat::reach::{Hop, Reach, SignedReach};
use capita_chat::seal::{BoxKey, Letter};
use capita_chat::ChatError;
use capita_keys::types::AccountBytes;
use tokio::sync::mpsc;

use crate::check::Checker;
use crate::error::Refusal;
use crate::forum::Forums;
use crate::hello::{self, Peer, Role};
use crate::transport::{finish, read_frame, write_frame, Connection, NetKey, Transport};
use crate::wire::{Item, Reply, Request, MAX_DEPOSIT_BYTES, MAX_DEPOSIT_ITEMS, MAX_SMALL};
use crate::NetError;

/// How many letter and post ids a device remembers to drop doubles.
const SEEN: usize = 20_000;

/// Settings of a device's network side. The limits come from the rules
/// file (`chat.*`); the times are the app's.
#[derive(Clone, Debug)]
pub struct NodeConfig {
    /// Largest sealed letter (`chat.mailbox_item_bytes`).
    pub item_bytes: usize,
    /// Letters a person may send this device per day
    /// (`chat.messages_per_day`) and posts per day (`chat.posts_per_day`).
    pub limits: Limits,
    /// Days a forum keeper keeps posts (`chat.forum_keep_days`): how far
    /// back a catch-up asks.
    pub forum_keep_days: u32,
    /// How long to try a receiver directly before its mailbox.
    pub dial_timeout: Duration,
    /// How long one request may take.
    pub request_timeout: Duration,
    /// Most letters per fetch answer.
    pub fetch_batch: u32,
}

impl NodeConfig {
    /// The settings with the values of the rules file (`chat.*`).
    #[must_use]
    pub fn new(item_bytes: u32, limits: Limits) -> Self {
        Self {
            item_bytes: usize::try_from(item_bytes).unwrap_or(usize::MAX),
            limits,
            forum_keep_days: 30,
            dial_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(20),
            fetch_batch: 64,
        }
    }
}

/// How a letter came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// Directly from this account's device.
    Direct(AccountBytes),
    /// From the mailbox with this network key. Who sent it, the letter
    /// itself says (MLS).
    Mailbox(NetKey),
}

/// What arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // made once per connection or message and moved on; a box gains nothing
pub enum Incoming {
    /// A letter for this device, opened.
    Letter {
        /// Its id.
        id: [u8; 32],
        /// The letter.
        letter: Letter,
        /// How it came.
        via: Via,
    },
    /// A forum post that holds (identity, signature, right to write,
    /// quota).
    Post {
        /// The forum.
        forum: [u8; 32],
        /// The post's id.
        id: [u8; 32],
        /// The post.
        post: SignedPost,
        /// Its writer.
        writer: Checked,
    },
}

/// Takes what arrives and answers `true` once it is kept (or needs no
/// keeping). `false`: not now – the sender keeps the letter and tries again,
/// a letter in the mailbox stays there. A letter may come again after
/// `true`, too (the answer got lost): the sink must stand that.
pub type Sink = Arc<dyn Fn(Incoming) -> crate::transport::BoxFuture<bool> + Send + Sync>;

/// Where a letter went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Handed to the receiving device.
    Direct,
    /// Left at the mailbox with this network key.
    Mailbox(NetKey),
}

/// Ids seen lately, oldest dropped first.
#[derive(Default)]
pub(crate) struct Seen {
    set: HashSet<[u8; 32]>,
    order: VecDeque<[u8; 32]>,
}

impl Seen {
    /// Whether an id was seen.
    pub(crate) fn contains(&self, id: &[u8; 32]) -> bool {
        self.set.contains(id)
    }

    /// Notes an id; `false` when it was seen before.
    pub(crate) fn first(&mut self, id: [u8; 32]) -> bool {
        if !self.set.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > SEEN {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        true
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hosts the network was told of.
#[derive(Default)]
struct Visits {
    staying: BTreeSet<NetKey>,
    now: BTreeMap<NetKey, u32>,
}

/// An errand at somebody else's host, over when dropped.
struct Visit<T: Transport, C> {
    node: Node<T, C>,
    key: NetKey,
}

impl<T: Transport, C> Drop for Visit<T, C> {
    fn drop(&mut self) {
        let inner = &self.node.inner;
        let mut visits = lock(&inner.visits);
        if let Some(n) = visits.now.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n > 0 {
                return;
            }
        }
        visits.now.remove(&self.key);
        if !visits.staying.contains(&self.key) && inner.transport.reserved() {
            // Somebody may have named a friend's device as their mailbox:
            // the friend stays.
            let mut peers = lock(&inner.peers);
            if let Some((conn, Peer::Host(_))) = peers.get(&self.key) {
                conn.close();
                peers.remove(&self.key);
            }
            drop(peers);
            inner.transport.host(self.key, false);
        }
    }
}

pub(crate) struct Inner<T: Transport, C> {
    pub(crate) transport: T,
    pub(crate) checker: Checker<C>,
    pub(crate) config: NodeConfig,
    role: RwLock<(Identity, SignedReach)>,
    box_key: BoxKey,
    pub(crate) hosts: Mutex<BTreeSet<NetKey>>,
    visits: Mutex<Visits>,
    peers: Mutex<BTreeMap<NetKey, (T::Conn, Peer)>>,
    pub(crate) sink: Sink,
    pub(crate) seen: Mutex<Seen>,
    pub(crate) quota: Mutex<Quota>,
    pub(crate) forums: Forums,
}

/// A member's device on the network. Cloning gives another handle.
pub struct Node<T: Transport, C> {
    pub(crate) inner: Arc<Inner<T, C>>,
}

impl<T: Transport, C> Clone for Node<T, C> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Transport, C> core::fmt::Debug for Node<T, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Node")
            .field("key", &self.inner.transport.hop().key)
            .finish_non_exhaustive()
    }
}

/// A reach card for a device: its own hop as the transport sees it now,
/// its box key, its mailbox, valid from `today` for `days` days. The app
/// signs it with the chat key (`ChatDevice::sign_reach`).
#[must_use]
pub fn draft_reach(
    hop: Hop,
    box_key: &BoxKey,
    mailbox: Option<Hop>,
    today: u32,
    days: u32,
) -> Reach {
    Reach {
        device: hop,
        box_key: box_key.public(),
        mailbox,
        from_day: today,
        until_day: today.saturating_add(days.saturating_sub(1)),
    }
}

async fn timed<F: core::future::Future<Output = Result<R, NetError>>, R>(
    d: Duration,
    f: F,
) -> Result<R, NetError> {
    n0_future::time::timeout(d, f)
        .await
        .map_err(|_| NetError::Timeout)?
}

impl<T: Transport, C: ChainView + Send + Sync + 'static> Node<T, C> {
    /// Starts a device on `transport`: shows `identity` and `reach` to
    /// everybody it meets, opens letters with `box_key`. Answers the
    /// channel of what arrives.
    ///
    /// # Errors
    /// A reach card that does not fit: another chat key, box key or
    /// network key, or not valid today.
    pub fn start(
        transport: T,
        checker: Checker<C>,
        identity: Identity,
        reach: SignedReach,
        box_key: BoxKey,
        config: NodeConfig,
    ) -> Result<(Self, mpsc::Receiver<Incoming>), NetError> {
        let (tx, rx) = mpsc::channel(1024);
        let sink: Sink = Arc::new(move |incoming| {
            let tx = tx.clone();
            Box::pin(async move { tx.send(incoming).await.is_ok() })
        });
        let node = Self::start_with(transport, checker, identity, reach, box_key, config, sink)?;
        Ok((node, rx))
    }

    /// As [`Node::start`], with a [`Sink`] for what arrives.
    ///
    /// # Errors
    /// As [`Node::start`].
    pub fn start_with(
        transport: T,
        checker: Checker<C>,
        identity: Identity,
        reach: SignedReach,
        box_key: BoxKey,
        config: NodeConfig,
        sink: Sink,
    ) -> Result<Self, NetError> {
        Self::fits(&transport, &checker, &identity, &reach, &box_key)?;
        let mut hosts = BTreeSet::new();
        if let Some(m) = &reach.reach.mailbox {
            transport.learn(m);
            transport.host(m.key, true);
            hosts.insert(m.key);
        }
        let node = Self {
            inner: Arc::new(Inner {
                transport,
                checker,
                config,
                role: RwLock::new((identity, reach)),
                box_key,
                visits: Mutex::new(Visits {
                    staying: hosts.clone(),
                    now: BTreeMap::new(),
                }),
                hosts: Mutex::new(hosts),
                peers: Mutex::new(BTreeMap::new()),
                sink,
                seen: Mutex::new(Seen::default()),
                quota: Mutex::new(Quota::new()),
                forums: Forums::default(),
            }),
        };
        let weak = Arc::downgrade(&node.inner);
        node.inner.transport.set_admit(Arc::new(
            move |hop: Hop| -> crate::transport::BoxFuture<bool> {
                let weak: Weak<Inner<T, C>> = weak.clone();
                Box::pin(async move {
                    match weak.upgrade() {
                        Some(inner) => Node { inner }.connect(&hop).await.is_ok(),
                        None => false,
                    }
                })
            },
        ));
        let accept = node.clone();
        n0_future::task::spawn(async move { accept.accept_loop().await });
        Ok(node)
    }

    fn fits(
        transport: &T,
        checker: &Checker<C>,
        identity: &Identity,
        reach: &SignedReach,
        box_key: &BoxKey,
    ) -> Result<(), NetError> {
        checker.reach(&identity.cert.cert.chat_key, reach)?;
        if reach.reach.box_key != box_key.public() || reach.reach.device.key != transport.hop().key
        {
            return Err(NetError::Chat(ChatError::KeyMismatch));
        }
        Ok(())
    }

    /// This device's current reach card.
    #[must_use]
    pub fn reach(&self) -> SignedReach {
        self.role().1
    }

    fn role(&self) -> (Identity, SignedReach) {
        self.inner
            .role
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn me(&self) -> Role {
        let (identity, reach) = self.role();
        Role::Member { identity, reach }
    }

    /// Replaces the reach card (new relay, new mailbox, renewed days).
    ///
    /// # Errors
    /// A card that does not fit this device.
    pub fn set_reach(&self, reach: SignedReach) -> Result<(), NetError> {
        self.set_role(self.role().0, reach)
    }

    /// Replaces what this device shows: a renewed certificate of the same
    /// chat key, and the reach card.
    ///
    /// # Errors
    /// A card or a certificate that does not fit this device.
    pub fn set_role(&self, identity: Identity, reach: SignedReach) -> Result<(), NetError> {
        Self::fits(
            &self.inner.transport,
            &self.inner.checker,
            &identity,
            &reach,
            &self.inner.box_key,
        )?;
        if let Some(m) = &reach.reach.mailbox {
            self.inner.transport.learn(m);
            self.stay(m.key);
            lock(&self.inner.hosts).insert(m.key);
        }
        *self
            .inner
            .role
            .write()
            .unwrap_or_else(PoisonError::into_inner) = (identity, reach);
        Ok(())
    }

    /// Trusts a host (a forum keeper) by its network key.
    pub fn trust_host(&self, hop: &Hop) {
        self.inner.transport.learn(hop);
        self.stay(hop.key);
        lock(&self.inner.hosts).insert(hop.key);
    }

    /// A host this device goes on using.
    fn stay(&self, key: NetKey) {
        let mut visits = lock(&self.inner.visits);
        visits.staying.insert(key);
        self.inner.transport.host(key, true);
    }

    /// Trusts somebody else's host for one errand: the network forgets it
    /// after the last one.
    fn visit(&self, hop: &Hop) -> Visit<T, C> {
        self.inner.transport.learn(hop);
        lock(&self.inner.hosts).insert(hop.key);
        let mut visits = lock(&self.inner.visits);
        let now = visits.now.entry(hop.key).or_default();
        *now = now.saturating_add(1);
        self.inner.transport.host(hop.key, true);
        drop(visits);
        Visit {
            node: self.clone(),
            key: hop.key,
        }
    }

    /// The transport (for its own hop and for tests).
    #[must_use]
    pub fn transport(&self) -> &T {
        &self.inner.transport
    }

    /// The checker.
    #[must_use]
    pub fn checker(&self) -> &Checker<C> {
        &self.inner.checker
    }

    fn trusted(&self) -> impl Fn(&NetKey) -> bool + Send + Sync + '_ {
        move |k: &NetKey| lock(&self.inner.hosts).contains(k)
    }

    async fn accept_loop(&self) {
        while let Some(conn) = self.inner.transport.incoming().await {
            let node = self.clone();
            n0_future::task::spawn(async move {
                let me = node.me();
                let peer = timed(
                    node.inner.config.request_timeout,
                    hello::answer(&conn, &me, &node.inner.checker, &node.trusted()),
                )
                .await;
                match peer {
                    Ok(peer) => node.adopt(conn, peer).await,
                    Err(e) => {
                        tracing::debug!("hello refused: {e}");
                        conn.close();
                    }
                }
            });
        }
    }

    /// Keeps a connection whose other side showed who it is, and serves
    /// what it asks on it.
    async fn adopt(&self, conn: T::Conn, peer: Peer) {
        let key = conn.remote();
        self.inner.transport.allow(key, true);
        lock(&self.inner.peers).insert(key, (conn.clone(), peer.clone()));
        while let Ok((w, r)) = conn.accept().await {
            let node = self.clone();
            let peer = peer.clone();
            n0_future::task::spawn(async move {
                let mut w = w;
                let mut r = r;
                if let Err(e) = node.serve(&peer, &mut w, &mut r).await {
                    tracing::debug!("request failed: {e}");
                }
                finish(&mut w).await;
            });
        }
        let mut peers = lock(&self.inner.peers);
        if peers.get(&key).is_some_and(|(c, _)| c.is_closed()) {
            peers.remove(&key);
        }
    }

    async fn serve(
        &self,
        peer: &Peer,
        w: &mut crate::transport::Writer,
        r: &mut crate::transport::Reader,
    ) -> Result<(), NetError> {
        let max = self.inner.config.item_bytes.saturating_add(64);
        let reply = match Request::from_bytes(&read_frame(r, max).await?) {
            Ok(Request::Letter(sealed)) => match self.take_letter(peer, &sealed).await {
                Ok(()) => Reply::Ok,
                Err(why) => Reply::Refused(why),
            },
            Ok(_) => Reply::Refused(Refusal::Role),
            Err(NetError::Refused(why)) => Reply::Refused(why),
            Err(_) => Reply::Refused(Refusal::Malformed),
        };
        write_frame(w, &reply.to_bytes()?).await
    }

    async fn take_letter(&self, peer: &Peer, sealed: &[u8]) -> Result<(), Refusal> {
        let member = peer.member().ok_or(Refusal::Role)?;
        self.inner.checker.refresh(&member.checked.account).await?;
        let writer = self
            .inner
            .checker
            .writer(member)
            .map_err(|e| Refusal::of(&e))?;
        let mine = self.role().0.cert.cert.account;
        self.inner.checker.reaches(&writer, &mine).await?;
        if sealed.len() > self.inner.config.item_bytes {
            return Err(Refusal::TooLarge);
        }
        // Not for this box key: the sender holds an old reach card.
        let letter = self
            .inner
            .box_key
            .open(sealed)
            .map_err(|_| Refusal::Reach)?;
        let id = letter.id();
        // A letter taken before (sent again after a lost answer, or come
        // through the mailbox too) costs the sender nothing more.
        if lock(&self.inner.seen).contains(&id) {
            return Ok(());
        }
        let today = self.inner.checker.today();
        lock(&self.inner.quota)
            .message(&self.inner.config.limits, &writer, today)
            .map_err(|_| Refusal::Quota)?;
        if self
            .hand_over(id, letter, Via::Direct(member.checked.account))
            .await
            .is_none()
        {
            return Err(Refusal::NotNow);
        }
        Ok(())
    }

    /// Gives a letter to the sink, once: whether it was new, or `None` when
    /// the sink could not keep it.
    async fn hand_over(&self, id: [u8; 32], letter: Letter, via: Via) -> Option<bool> {
        if lock(&self.inner.seen).contains(&id) {
            return Some(false);
        }
        if !(self.inner.sink)(Incoming::Letter { id, letter, via }).await {
            return None;
        }
        // Remembered only now: a letter that was not kept may come again.
        Some(lock(&self.inner.seen).first(id))
    }

    /// A connection to `hop` whose other side showed who it is: a member's
    /// device, or a host this device trusts. Reused while it lasts.
    ///
    /// # Errors
    /// Not reached, or it did not hold.
    pub async fn connect(&self, hop: &Hop) -> Result<(T::Conn, Peer), NetError> {
        if let Some((conn, peer)) = lock(&self.inner.peers).get(&hop.key).cloned() {
            if !conn.is_closed() {
                return Ok((conn, peer));
            }
        }
        self.inner.transport.learn(hop);
        let conn = timed(
            self.inner.config.dial_timeout,
            self.inner.transport.dial(hop),
        )
        .await?;
        let peer = timed(
            self.inner.config.request_timeout,
            hello::dial(&conn, &self.me(), &self.inner.checker, &self.trusted()),
        )
        .await;
        let peer = match peer {
            Ok(p) => p,
            Err(e) => {
                conn.close();
                return Err(e);
            }
        };
        let node = self.clone();
        let (c2, p2) = (conn.clone(), peer.clone());
        lock(&self.inner.peers).insert(hop.key, (conn.clone(), peer.clone()));
        self.inner.transport.allow(hop.key, true);
        n0_future::task::spawn(async move { node.adopt(c2, p2).await });
        Ok((conn, peer))
    }

    /// Sends one request on a new stream and reads the first answer.
    pub(crate) async fn ask(
        &self,
        conn: &T::Conn,
        req: &Request,
        max_answer: usize,
    ) -> Result<Reply, NetError> {
        timed(self.inner.config.request_timeout, async {
            let (mut w, mut r) = conn.open().await?;
            write_frame(&mut w, &req.to_bytes()?).await?;
            let reply = Reply::from_bytes(&read_frame(&mut r, max_answer).await?)?;
            finish(&mut w).await;
            reply.ok()
        })
        .await
    }

    async fn direct(&self, to: &SignedReach, sealed: &[u8]) -> Result<(), NetError> {
        let (conn, peer) = self.connect(&to.reach.device).await?;
        let Some(member) = peer.member() else {
            return Err(NetError::Refused(Refusal::Role));
        };
        if member.chat_key() != to.chat_key {
            return Err(NetError::Chat(ChatError::KeyMismatch));
        }
        match self
            .ask(&conn, &Request::Letter(sealed.to_vec()), MAX_SMALL)
            .await?
        {
            Reply::Ok => Ok(()),
            _ => Err(NetError::Malformed("answer to a letter")),
        }
    }

    /// Sends a letter to one device: directly, else through its mailbox.
    ///
    /// # Errors
    /// The receiver refused (why); not reachable and no mailbox took it.
    pub async fn send(&self, to: &SignedReach, letter: &Letter) -> Result<Delivery, NetError> {
        self.send_many(core::slice::from_ref(to), letter)
            .await
            .pop()
            .unwrap_or(Err(NetError::Malformed("no receiver")))
    }

    /// Sends one letter to many devices (all members of a chat): each one
    /// directly at the same time; those not reached go to their mailboxes,
    /// one deposit per mailbox. The answer has one result per receiver, in
    /// order.
    pub async fn send_many(
        &self,
        to: &[SignedReach],
        letter: &Letter,
    ) -> Vec<Result<Delivery, NetError>> {
        let id = letter.id();
        let sealed: Vec<Result<Vec<u8>, NetError>> = to
            .iter()
            .map(|r| {
                let s = letter.seal(&r.reach.box_key)?;
                if s.len() > self.inner.config.item_bytes {
                    return Err(NetError::TooLarge);
                }
                Ok(s)
            })
            .collect();
        let tries = to.iter().zip(&sealed).map(|(r, s)| async move {
            match s {
                Ok(s) => self.direct(r, s).await,
                Err(e) => Err(e.clone()),
            }
        });
        let direct = n0_future::join_all(tries).await;
        let mut out: Vec<Result<Delivery, NetError>> = Vec::with_capacity(to.len());
        // Mailbox key → (hop, [(index, box, sealed)]).
        let mut later: BTreeMap<NetKey, (Hop, Vec<Pending>)> = BTreeMap::new();
        for (i, ((r, s), d)) in to.iter().zip(sealed).zip(direct).enumerate() {
            match (d, s, &r.reach.mailbox) {
                (Ok(()), _, _) => out.push(Ok(Delivery::Direct)),
                (Err(e), Ok(s), Some(m)) if e.is_unreachable() => {
                    out.push(Err(e));
                    later
                        .entry(m.key)
                        .or_insert_with(|| (m.clone(), Vec::new()))
                        .1
                        .push((i, r.chat_key, s));
                }
                (Err(e), _, _) => out.push(Err(e)),
            }
        }
        for (key, (hop, items)) in later {
            for chunk in chunks(items) {
                let list: Vec<([u8; 32], Vec<u8>)> =
                    chunk.iter().map(|(_, b, s)| (*b, s.clone())).collect();
                let result = self.deposit(&hop, id, list).await;
                for (n, (i, _, _)) in chunk.iter().enumerate() {
                    let r = match &result {
                        Ok(statuses) => match statuses.get(n) {
                            Some(None) => Ok(Delivery::Mailbox(key)),
                            Some(Some(why)) => Err(NetError::Refused(*why)),
                            None => Err(NetError::Malformed("deposit answer")),
                        },
                        Err(e) => Err(e.clone()),
                    };
                    if let Some(slot) = out.get_mut(*i) {
                        *slot = r;
                    }
                }
            }
        }
        out
    }

    /// Leaves one letter (`id`) at a mailbox for several boxes: `items` =
    /// (box = the receiving device's chat key, the letter sealed for it).
    /// One status per item. A mailbox named here – taken from a receiver's
    /// checked reach card – counts as a host from now on.
    ///
    /// # Errors
    /// The mailbox was not reached or refused the whole deposit.
    pub async fn deposit(
        &self,
        mailbox: &Hop,
        id: [u8; 32],
        items: Vec<([u8; 32], Vec<u8>)>,
    ) -> Result<Vec<Option<Refusal>>, NetError> {
        let n = items.len();
        let _visit = self.visit(mailbox);
        let (conn, _) = self.connect_host(mailbox).await?;
        match self
            .ask(&conn, &Request::Deposit { id, items }, MAX_SMALL)
            .await?
        {
            Reply::Deposited(list) if list.len() == n => Ok(list),
            _ => Err(NetError::Malformed("answer to a deposit")),
        }
    }

    pub(crate) async fn connect_host(&self, hop: &Hop) -> Result<(T::Conn, Peer), NetError> {
        if !lock(&self.inner.hosts).contains(&hop.key) {
            return Err(NetError::Refused(Refusal::Role));
        }
        let (conn, peer) = self.connect(hop).await?;
        match peer {
            Peer::Host(_) => Ok((conn, peer)),
            Peer::Member(_) => Err(NetError::Refused(Refusal::Role)),
        }
    }

    fn my_mailbox(&self) -> Result<Hop, NetError> {
        self.reach()
            .reach
            .mailbox
            .ok_or_else(|| NetError::Unreachable("no mailbox".into()))
    }

    /// Opens (or renews) this device's box at the mailbox its reach card
    /// names.
    ///
    /// # Errors
    /// No mailbox in the card; not reached; refused.
    pub async fn register(&self) -> Result<(), NetError> {
        let mailbox = self.my_mailbox()?;
        let (conn, _) = self.connect_host(&mailbox).await?;
        let reach = self.reach().to_bytes()?;
        self.ask(&conn, &Request::Register(reach), MAX_SMALL)
            .await
            .map(|_| ())
    }

    /// Takes what waits in this device's box: opens each letter, hands new
    /// ones to the channel, then lets the mailbox delete them. Answers how
    /// many new letters arrived.
    ///
    /// # Errors
    /// No mailbox; not reached; refused.
    pub async fn fetch(&self) -> Result<usize, NetError> {
        let mailbox = self.my_mailbox()?;
        let (conn, _) = self.connect_host(&mailbox).await?;
        let batch = self.inner.config.fetch_batch.max(1);
        let mut new = 0usize;
        // What has to stay does not hold up what lies behind it.
        let mut stayed = 0u32;
        loop {
            let (got, kept, fresh) = timed(
                self.inner.config.request_timeout,
                self.fetch_once(&conn, stayed, batch, mailbox.key),
            )
            .await?;
            new = new.saturating_add(fresh);
            stayed = stayed.saturating_add(kept);
            if got < usize::try_from(batch).unwrap_or(usize::MAX) {
                return Ok(new);
            }
        }
    }

    async fn fetch_once(
        &self,
        conn: &T::Conn,
        skip: u32,
        batch: u32,
        mailbox: NetKey,
    ) -> Result<(usize, u32, usize), NetError> {
        let (mut w, mut r) = conn.open().await?;
        let ask = Request::Fetch { skip, max: batch };
        write_frame(&mut w, &ask.to_bytes()?).await?;
        let max = self.inner.config.item_bytes.saturating_add(128);
        let mut items: Vec<Item> = Vec::new();
        loop {
            match Reply::from_bytes(&read_frame(&mut r, max).await?)?.ok()? {
                Reply::Item(item) => items.push(item),
                Reply::End => break,
                _ => return Err(NetError::Malformed("fetch answer")),
            }
            if items.len() > usize::try_from(batch).unwrap_or(usize::MAX) {
                return Err(NetError::Malformed("more items than asked"));
            }
        }
        let mut fresh = 0usize;
        let mut ack = Vec::with_capacity(items.len());
        for item in &items {
            // Unreadable letters are deleted too: nobody can ever open them.
            if let Ok(letter) = self.inner.box_key.open(&item.sealed) {
                let id = letter.id();
                match self.hand_over(id, letter, Via::Mailbox(mailbox)).await {
                    Some(true) => fresh = fresh.saturating_add(1),
                    Some(false) => {}
                    // Not kept: it stays in the mailbox.
                    None => continue,
                }
            }
            ack.push(item.id);
        }
        write_frame(&mut w, &Reply::Ack(ack.clone()).to_bytes()?).await?;
        let done = Reply::from_bytes(&read_frame(&mut r, MAX_SMALL).await?)?.ok()?;
        finish(&mut w).await;
        let stayed = u32::try_from(items.len().saturating_sub(ack.len())).unwrap_or(u32::MAX);
        match done {
            Reply::Ok => Ok((items.len(), stayed, fresh)),
            _ => Err(NetError::Malformed("answer to an ack")),
        }
    }

    /// Asks a mailbox for the reach card registered for a device (its chat
    /// key). The app checks it against the member's identity
    /// ([`Checker::reach`]) before using it.
    ///
    /// # Errors
    /// Not reached; no such box.
    pub async fn lookup(&self, mailbox: &Hop, chat_key: [u8; 32]) -> Result<SignedReach, NetError> {
        let _visit = self.visit(mailbox);
        let (conn, _) = self.connect_host(mailbox).await?;
        match self
            .ask(&conn, &Request::Lookup { chat_key }, MAX_SMALL)
            .await?
        {
            Reply::Reach(bytes) => Ok(SignedReach::from_bytes(&bytes)?),
            _ => Err(NetError::Malformed("answer to a lookup")),
        }
    }

    /// Closes the network side.
    pub async fn shutdown(&self) {
        for (conn, _) in lock(&self.inner.peers).values() {
            conn.close();
        }
        self.inner.transport.shutdown().await;
    }
}

/// Splits deposit items into deposits within the limits.
type Pending = (usize, [u8; 32], Vec<u8>);

fn chunks(items: Vec<Pending>) -> Vec<Vec<Pending>> {
    let mut out = Vec::new();
    let mut cur: Vec<Pending> = Vec::new();
    let mut bytes = 0usize;
    for it in items {
        let size = it.2.len().saturating_add(40);
        if !cur.is_empty()
            && (cur.len() >= MAX_DEPOSIT_ITEMS || bytes.saturating_add(size) > MAX_DEPOSIT_BYTES)
        {
            out.push(core::mem::take(&mut cur));
            bytes = 0;
        }
        bytes = bytes.saturating_add(size);
        cur.push(it);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
