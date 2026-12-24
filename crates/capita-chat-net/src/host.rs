// SPDX-License-Identifier: AGPL-3.0-only
//! A host: an always-on device that keeps **mailboxes** for devices that
//! are offline and **forums** for devices that were (ADR 0039). Alpha: the
//! owner's mini server, test data only (rule 31); later always-on member
//! devices – the same code, in the desktop app.
//!
//! What a host learns: which account keeps a box here, who leaves how many
//! letters of which size for which box and when, and the public forum
//! posts. What it never learns: the content of a letter – every letter is
//! sealed to the receiving device's box key ([`capita_chat::seal`]); the
//! host cannot even tell an MLS message from a welcome.
//!
//! The rules it keeps:
//! - a **box** only for a device whose own reach card names this host
//!   ([`Request::Register`]), of an account that may receive private chats
//!   ([`capita_chat::rights::may_receive`]); it ends with the card.
//!   Unverified accounts have fewer, and all of them together at most half
//!   of the host's boxes;
//! - a **letter** only from a member who may write today, within the daily
//!   quota (`chat.messages_per_day`, `chat.unverified_messages_per_day`; one
//!   letter id counts once for as many boxes as a room has phones, and once
//!   more whenever it is put into the same box again), at most
//!   `chat.mailbox_item_bytes`, while the box holds less than `chat.mailbox_box_bytes`, and one sender fills at
//!   most a quarter of a box a day ([`SENDER_SHARE`]). What unverified
//!   people send goes into the first half of a box only, a sixteenth each
//!   ([`UNVERIFIED_SHARE`]), and never to a minor;
//! - letters go **after fetch** (the device says which ones it took) or
//!   after `chat.mailbox_keep_days`;
//! - **forums** kept for verified persons; posts checked like any reader
//!   checks them, within
//!   `chat.posts_per_day`, kept `chat.forum_keep_days`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use capita_chat::chain::ChainView;
use capita_chat::post::SignedPost;
use capita_chat::quota::{Limits, Quota};
use capita_chat::reach::{Hop, SignedReach};
use capita_keys::types::AccountBytes;
use tokio::sync::mpsc;

use crate::check::{Checker, Member};
use crate::error::Refusal;
use crate::forum::{topic_of, MAX_POST};
use crate::hello::{self, Peer, Role};
use crate::node::{lock, Seen};
use crate::transport::{
    finish, read_frame, write_frame, Connection, NetKey, Reader, Transport, Writer,
};
use crate::wire::{Item, Reply, Request, MAX_DEPOSIT_BYTES, MAX_SMALL};
use crate::{NetError, DAY_SECS};

/// Most letters a fetch answer holds, whatever the device asks.
pub const MAX_FETCH: u32 = 256;

/// One sender may fill at most this part of a box a day (1/4): the quota
/// counts a letter to a whole group once, so without it one member could
/// fill every box of a host with a few letters.
pub const SENDER_SHARE: u64 = 4;

/// One unverified sender may fill at most this part of a box a day (1/16),
/// and only while the box is less than half full: throwaway accounts never
/// close a box to verified people.
pub const UNVERIFIED_SHARE: u64 = 16;

/// Unverified accounts have at most this part of a host's boxes (1/2).
const UNVERIFIED_BOXES: usize = 2;

/// A box at a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    /// The account that keeps it.
    pub account: AccountBytes,
    /// Last day it holds (the reach card's last day).
    pub until_day: u32,
    /// The device's reach card (bytes), for lookups.
    pub reach: Vec<u8>,
}

/// An error of a store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreError(pub String);

/// Where a host keeps boxes, letters and posts. In memory for tests
/// ([`MemoryStore`]), on disk for a service (`store_fs::FsStore`).
pub trait Store: Send + Sync + 'static {
    /// Opens or renews a box.
    ///
    /// # Errors
    /// The store failed.
    fn register(&self, box_id: &[u8; 32], reg: &Registration) -> Result<(), StoreError>;
    /// The box, if there is one.
    fn registration(&self, box_id: &[u8; 32]) -> Option<Registration>;
    /// How many boxes there are.
    fn box_count(&self) -> usize;
    /// The boxes of an account with their last day.
    fn boxes_of(&self, account: &AccountBytes) -> Vec<([u8; 32], u32)>;
    /// Closes a box; its letters go with it.
    fn close(&self, box_id: &[u8; 32]);
    /// Keeps a letter in a box.
    ///
    /// # Errors
    /// The store failed.
    fn put(&self, box_id: &[u8; 32], item: &Item) -> Result<(), StoreError>;
    /// Whether a box holds a letter with this id.
    fn has(&self, box_id: &[u8; 32], id: &[u8; 32]) -> bool;
    /// Bytes of letters in a box.
    fn box_bytes(&self, box_id: &[u8; 32]) -> u64;
    /// The oldest letters of a box after the first `skip`, at most `max`.
    fn list(&self, box_id: &[u8; 32], skip: usize, max: usize) -> Vec<Item>;
    /// Deletes letters of a box; answers how many went.
    fn remove(&self, box_id: &[u8; 32], ids: &[[u8; 32]]) -> usize;
    /// Drops letters that arrived before `before` (seconds) and boxes whose
    /// last day is before `today`; answers how many letters went.
    fn expire(&self, before: u64, today: u32) -> usize;
    /// Notes a forum to keep; `false` if it was kept already.
    fn keep_forum(&self, forum: &[u8; 32]) -> bool;
    /// The forums kept.
    fn forums(&self) -> Vec<[u8; 32]>;
    /// Keeps a post; `false` if it was kept already.
    fn put_post(&self, forum: &[u8; 32], id: &[u8; 32], day: u32, bytes: &[u8]) -> bool;
    /// The posts of a forum from `since_day` on, oldest first.
    fn posts_since(&self, forum: &[u8; 32], since_day: u32) -> Vec<Vec<u8>>;
    /// Drops posts of days before `before_day`; answers how many went.
    fn expire_posts(&self, before_day: u32) -> usize;
}

/// What was counted for a letter id. The host cannot see whether two sealed
/// letters are the same one: the id is what the sender says.
#[derive(Default)]
struct Spent {
    /// Times it was counted.
    paid: usize,
    /// The boxes it was put into.
    boxes: BTreeSet<[u8; 32]>,
    /// Times it was put into a box it had been in before.
    again: usize,
}

impl Spent {
    /// How often it has to be counted for this and what it did before, when
    /// it is now put into `boxes`.
    fn due(&self, boxes: &[[u8; 32]], room: usize) -> usize {
        let new: BTreeSet<_> = boxes.iter().filter(|b| !self.boxes.contains(*b)).collect();
        let again = boxes.len().saturating_sub(new.len());
        let all = self.boxes.len().saturating_add(new.len());
        all.div_ceil(room.max(1))
            .max(1)
            .saturating_add(self.again)
            .saturating_add(again)
    }

    fn put(&mut self, id: [u8; 32]) {
        if !self.boxes.insert(id) {
            self.again = self.again.saturating_add(1);
        }
    }
}

/// By (sender, day, letter id).
type Counted = BTreeMap<([u8; 32], u32, [u8; 32]), Spent>;

/// Bytes per (sender, day, box).
type Shares = BTreeMap<([u8; 32], u32, [u8; 32]), u64>;

/// The posts of one forum by (day, id).
type Posts = BTreeMap<(u32, [u8; 32]), Vec<u8>>;

#[derive(Default)]
struct Mem {
    regs: BTreeMap<[u8; 32], Registration>,
    items: BTreeMap<[u8; 32], Vec<Item>>,
    forums: BTreeSet<[u8; 32]>,
    posts: BTreeMap<[u8; 32], Posts>,
}

/// A store in memory (tests; a host that may forget on restart).
#[derive(Default)]
pub struct MemoryStore {
    mem: Mutex<Mem>,
}

impl core::fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MemoryStore")
    }
}

impl Store for MemoryStore {
    fn register(&self, box_id: &[u8; 32], reg: &Registration) -> Result<(), StoreError> {
        lock(&self.mem).regs.insert(*box_id, reg.clone());
        Ok(())
    }
    fn registration(&self, box_id: &[u8; 32]) -> Option<Registration> {
        lock(&self.mem).regs.get(box_id).cloned()
    }
    fn box_count(&self) -> usize {
        lock(&self.mem).regs.len()
    }
    fn boxes_of(&self, account: &AccountBytes) -> Vec<([u8; 32], u32)> {
        let m = lock(&self.mem);
        let mine = m.regs.iter().filter(|(_, r)| &r.account == account);
        mine.map(|(k, r)| (*k, r.until_day)).collect()
    }
    fn close(&self, box_id: &[u8; 32]) {
        let mut m = lock(&self.mem);
        m.regs.remove(box_id);
        m.items.remove(box_id);
    }
    fn put(&self, box_id: &[u8; 32], item: &Item) -> Result<(), StoreError> {
        lock(&self.mem)
            .items
            .entry(*box_id)
            .or_default()
            .push(item.clone());
        Ok(())
    }
    fn has(&self, box_id: &[u8; 32], id: &[u8; 32]) -> bool {
        lock(&self.mem)
            .items
            .get(box_id)
            .is_some_and(|v| v.iter().any(|i| &i.id == id))
    }
    fn box_bytes(&self, box_id: &[u8; 32]) -> u64 {
        lock(&self.mem).items.get(box_id).map_or(0, |v| {
            v.iter()
                .map(|i| u64::try_from(i.sealed.len()).unwrap_or(u64::MAX))
                .fold(0u64, u64::saturating_add)
        })
    }
    fn list(&self, box_id: &[u8; 32], skip: usize, max: usize) -> Vec<Item> {
        lock(&self.mem)
            .items
            .get(box_id)
            .map(|v| v.iter().skip(skip).take(max).cloned().collect())
            .unwrap_or_default()
    }
    fn remove(&self, box_id: &[u8; 32], ids: &[[u8; 32]]) -> usize {
        let mut m = lock(&self.mem);
        let Some(v) = m.items.get_mut(box_id) else {
            return 0;
        };
        let before = v.len();
        v.retain(|i| !ids.contains(&i.id));
        before.saturating_sub(v.len())
    }
    fn expire(&self, before: u64, today: u32) -> usize {
        let mut m = lock(&self.mem);
        let mut gone = 0usize;
        for v in m.items.values_mut() {
            let n = v.len();
            v.retain(|i| i.at >= before);
            gone = gone.saturating_add(n.saturating_sub(v.len()));
        }
        let ended: Vec<[u8; 32]> = m
            .regs
            .iter()
            .filter(|(_, r)| r.until_day < today)
            .map(|(k, _)| *k)
            .collect();
        for k in ended {
            m.regs.remove(&k);
            if let Some(v) = m.items.remove(&k) {
                gone = gone.saturating_add(v.len());
            }
        }
        gone
    }
    fn keep_forum(&self, forum: &[u8; 32]) -> bool {
        lock(&self.mem).forums.insert(*forum)
    }
    fn forums(&self) -> Vec<[u8; 32]> {
        lock(&self.mem).forums.iter().copied().collect()
    }
    fn put_post(&self, forum: &[u8; 32], id: &[u8; 32], day: u32, bytes: &[u8]) -> bool {
        lock(&self.mem)
            .posts
            .entry(*forum)
            .or_default()
            .insert((day, *id), bytes.to_vec())
            .is_none()
    }
    fn posts_since(&self, forum: &[u8; 32], since_day: u32) -> Vec<Vec<u8>> {
        lock(&self.mem)
            .posts
            .get(forum)
            .map(|p| {
                p.range((since_day, [0; 32])..)
                    .map(|(_, b)| b.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    fn expire_posts(&self, before_day: u32) -> usize {
        let mut m = lock(&self.mem);
        let mut gone = 0usize;
        for p in m.posts.values_mut() {
            let keep = p.split_off(&(before_day, [0; 32]));
            gone = gone.saturating_add(p.len());
            *p = keep;
        }
        gone
    }
}

/// Settings of a host: the rules file's values (`chat.*`) and the
/// operator's own limits.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// `chat.mailbox_keep_days`.
    pub keep_days: u32,
    /// `chat.mailbox_item_bytes`.
    pub item_bytes: usize,
    /// `chat.mailbox_box_bytes`.
    pub box_bytes: u64,
    /// `chat.mailbox_boxes_per_person`.
    pub boxes_per_account: usize,
    /// `chat.unverified_boxes_per_person`.
    pub unverified_boxes: usize,
    /// `chat.room_members`.
    pub room_members: usize,
    /// `chat.forum_keep_days`.
    pub forum_keep_days: u32,
    /// `chat.messages_per_day`, `chat.unverified_messages_per_day`,
    /// `chat.posts_per_day`.
    pub limits: Limits,
    /// Most boxes this host keeps (operator).
    pub max_boxes: usize,
    /// Most forums this host keeps (operator).
    pub max_forums: usize,
    /// How long one request may take.
    pub request_timeout: Duration,
    /// How often old letters and posts are swept away.
    pub sweep_every: Duration,
}

impl HostConfig {
    /// The settings with the values of the rules file and small operator
    /// limits for the alpha.
    #[must_use]
    pub fn new(
        keep_days: u32,
        item_bytes: u32,
        box_bytes: u32,
        forum_keep_days: u32,
        limits: Limits,
    ) -> Self {
        Self {
            keep_days,
            item_bytes: usize::try_from(item_bytes).unwrap_or(usize::MAX),
            box_bytes: u64::from(box_bytes),
            boxes_per_account: 8,
            unverified_boxes: 2,
            room_members: 30,
            forum_keep_days,
            limits,
            max_boxes: 10_000,
            max_forums: 1_000,
            request_timeout: Duration::from_secs(30),
            sweep_every: Duration::from_secs(3600),
        }
    }
}

struct HostInner<T: Transport, C, S> {
    transport: T,
    checker: Checker<C>,
    store: S,
    config: HostConfig,
    quota: Mutex<Quota>,
    counted: Mutex<Counted>,
    /// Bytes each sender left in each box today; also keeps deposits one
    /// at a time (a letter id is put once per box).
    shares: Mutex<Shares>,
    peers: Mutex<BTreeMap<NetKey, (T::Conn, Peer)>>,
    topics: Mutex<BTreeMap<[u8; 32], mpsc::Sender<Vec<u8>>>>,
    seen: Mutex<Seen>,
}

/// A host of mailboxes and forums. Cloning gives another handle.
pub struct Host<T: Transport, C, S> {
    inner: Arc<HostInner<T, C, S>>,
}

impl<T: Transport, C, S> Clone for Host<T, C, S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: Transport, C, S> core::fmt::Debug for Host<T, C, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Host")
            .field("key", &self.inner.transport.hop().key)
            .finish_non_exhaustive()
    }
}

fn never_trusted(_: &NetKey) -> bool {
    false
}

impl<T: Transport, C: ChainView + Send + Sync + 'static, S: Store> Host<T, C, S> {
    /// Starts a host on `transport`: answers devices, sweeps old letters
    /// and posts, rejoins the forums it keeps.
    pub async fn start(transport: T, checker: Checker<C>, store: S, config: HostConfig) -> Self {
        let host = Self {
            inner: Arc::new(HostInner {
                transport,
                checker,
                store,
                config,
                quota: Mutex::new(Quota::new()),
                counted: Mutex::new(BTreeMap::new()),
                shares: Mutex::new(BTreeMap::new()),
                peers: Mutex::new(BTreeMap::new()),
                topics: Mutex::new(BTreeMap::new()),
                seen: Mutex::new(Seen::default()),
            }),
        };
        let weak = Arc::downgrade(&host.inner);
        host.inner.transport.set_admit(Arc::new(
            move |hop: Hop| -> crate::transport::BoxFuture<bool> {
                let weak: Weak<HostInner<T, C, S>> = weak.clone();
                Box::pin(async move {
                    match weak.upgrade() {
                        Some(inner) => Host { inner }.connect(&hop).await.is_ok(),
                        None => false,
                    }
                })
            },
        ));
        for forum in host.inner.store.forums() {
            if let Err(e) = host.join_forum(forum, Vec::new()).await {
                tracing::warn!("forum not rejoined: {e}");
            }
        }
        let accept = host.clone();
        n0_future::task::spawn(async move { accept.accept_loop().await });
        let weak = Arc::downgrade(&host.inner);
        let every = host.inner.config.sweep_every;
        n0_future::task::spawn(async move {
            loop {
                n0_future::time::sleep(every).await;
                let Some(inner) = weak.upgrade() else { break };
                Host { inner }.sweep();
            }
        });
        host
    }

    /// Where this host can be reached (for the devices' reach cards).
    #[must_use]
    pub fn hop(&self) -> Hop {
        self.inner.transport.hop()
    }

    /// The store (for the service and tests).
    #[must_use]
    pub fn store(&self) -> &S {
        &self.inner.store
    }

    /// Drops letters older than `chat.mailbox_keep_days`, boxes whose card
    /// ended, posts older than `chat.forum_keep_days`. Runs by itself every
    /// [`HostConfig::sweep_every`]; answers letters and posts dropped.
    pub fn sweep(&self) -> (usize, usize) {
        let c = &self.inner.config;
        let now = self.inner.checker.now();
        let today = self.inner.checker.today();
        let keep = u64::from(c.keep_days).saturating_mul(DAY_SECS);
        let letters = self.inner.store.expire(now.saturating_sub(keep), today);
        let posts = self
            .inner
            .store
            .expire_posts(today.saturating_sub(c.forum_keep_days));
        lock(&self.inner.counted).retain(|(_, d, _), _| *d >= today);
        lock(&self.inner.shares).retain(|(_, d, _), _| *d >= today);
        (letters, posts)
    }

    async fn accept_loop(&self) {
        while let Some(conn) = self.inner.transport.incoming().await {
            let host = self.clone();
            n0_future::task::spawn(async move {
                let peer = n0_future::time::timeout(
                    host.inner.config.request_timeout,
                    hello::answer(&conn, &Role::Host, &host.inner.checker, &never_trusted),
                )
                .await;
                match peer {
                    Ok(Ok(peer)) => host.adopt(conn, peer).await,
                    _ => conn.close(),
                }
            });
        }
    }

    /// Shows this host to a device (gossip asks it before connecting).
    async fn connect(&self, hop: &Hop) -> Result<(), NetError> {
        if let Some((c, _)) = lock(&self.inner.peers).get(&hop.key) {
            if !c.is_closed() {
                return Ok(());
            }
        }
        self.inner.transport.learn(hop);
        let conn = n0_future::time::timeout(
            self.inner.config.request_timeout,
            self.inner.transport.dial(hop),
        )
        .await
        .map_err(|_| NetError::Timeout)??;
        let peer = n0_future::time::timeout(
            self.inner.config.request_timeout,
            hello::dial(&conn, &Role::Host, &self.inner.checker, &never_trusted),
        )
        .await
        .map_err(|_| NetError::Timeout)??;
        let host = self.clone();
        n0_future::task::spawn(async move { host.adopt(conn, peer).await });
        Ok(())
    }

    async fn adopt(&self, conn: T::Conn, peer: Peer) {
        let key = conn.remote();
        self.inner.transport.allow(key, true);
        lock(&self.inner.peers).insert(key, (conn.clone(), peer.clone()));
        while let Ok((w, r)) = conn.accept().await {
            let host = self.clone();
            let peer = peer.clone();
            n0_future::task::spawn(async move {
                let (mut w, mut r) = (w, r);
                let res = n0_future::time::timeout(
                    host.inner.config.request_timeout,
                    host.serve(&peer, &mut w, &mut r),
                )
                .await;
                if let Ok(Err(e)) = res {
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

    async fn serve(&self, peer: &Peer, w: &mut Writer, r: &mut Reader) -> Result<(), NetError> {
        let frame = match read_frame(r, MAX_DEPOSIT_BYTES).await {
            Ok(f) => f,
            Err(NetError::TooLarge) => {
                return write_frame(w, &Reply::Refused(Refusal::TooLarge).to_bytes()?).await
            }
            Err(e) => return Err(e),
        };
        let Some(member) = peer.member() else {
            return write_frame(w, &Reply::Refused(Refusal::Role).to_bytes()?).await;
        };
        if let Err(why) = self.inner.checker.refresh(&member.checked.account).await {
            return write_frame(w, &Reply::Refused(why).to_bytes()?).await;
        }
        let reply = match Request::from_bytes(&frame) {
            Err(NetError::Refused(why)) => Reply::Refused(why),
            Err(_) => Reply::Refused(Refusal::Malformed),
            Ok(Request::Register(bytes)) => self.register(member, &bytes),
            Ok(Request::Deposit { id, items }) => self.deposit(member, id, &items).await,
            Ok(Request::Fetch { skip, max }) => return self.fetch(member, skip, max, w, r).await,
            Ok(Request::Keep { forum }) => self.keep(member, forum).await,
            Ok(Request::Sync { forum, since_day }) => {
                for post in self.inner.store.posts_since(&forum, since_day) {
                    write_frame(w, &Reply::Post(post).to_bytes()?).await?;
                }
                Reply::End
            }
            Ok(Request::Lookup { chat_key }) => match self.inner.store.registration(&chat_key) {
                Some(reg) if reg.until_day >= self.inner.checker.today() => Reply::Reach(reg.reach),
                _ => Reply::Refused(Refusal::UnknownBox),
            },
            Ok(Request::Letter(_)) => Reply::Refused(Refusal::Role),
        };
        write_frame(w, &reply.to_bytes()?).await
    }

    fn register(&self, member: &Member, bytes: &[u8]) -> Reply {
        let Ok(card) = SignedReach::from_bytes(bytes) else {
            return Reply::Refused(Refusal::Malformed);
        };
        let chat_key = member.chat_key();
        if card.chat_key != chat_key {
            return Reply::Refused(Refusal::NotYours);
        }
        let mine = self.inner.transport.hop().key;
        if self.inner.checker.reach(&chat_key, &card).is_err()
            || card.reach.mailbox.as_ref().map(|m| m.key) != Some(mine)
            || card.reach.device.key != member.reach.reach.device.key
        {
            return Reply::Refused(Refusal::Reach);
        }
        let who = match self.inner.checker.receiver(member) {
            Ok(who) => who,
            Err(e) => return Reply::Refused(Refusal::of(&e)),
        };
        if self.inner.store.registration(&chat_key).is_none() {
            // Every fresh install is a new device: beyond its share an
            // account's own oldest box makes room – nobody can fill the host
            // with boxes, and nobody locks themselves out.
            let mut own = self.inner.store.boxes_of(&member.checked.account);
            own.sort_by_key(|(_, until)| *until);
            let c = &self.inner.config;
            let (share, most) = if who.verified {
                (c.boxes_per_account, c.max_boxes)
            } else {
                (c.unverified_boxes, c.max_boxes / UNVERIFIED_BOXES)
            };
            let share = share.max(1);
            let over = own.len().saturating_add(1).saturating_sub(share);
            for (old, _) in own.iter().take(over) {
                self.inner.store.close(old);
            }
            if self.inner.store.box_count() >= most {
                return Reply::Refused(Refusal::Busy);
            }
        }
        let reg = Registration {
            account: member.checked.account,
            until_day: card.reach.until_day,
            reach: bytes.to_vec(),
        };
        match self.inner.store.register(&chat_key, &reg) {
            Ok(()) => Reply::Ok,
            Err(e) => {
                tracing::warn!("store: {}", e.0);
                Reply::Refused(Refusal::Busy)
            }
        }
    }

    async fn deposit(&self, member: &Member, id: [u8; 32], items: &[([u8; 32], Vec<u8>)]) -> Reply {
        let writer = match self.inner.checker.writer(member) {
            Ok(w) => w,
            Err(e) => return Reply::Refused(Refusal::of(&e)),
        };
        // Whom an unverified sender does not reach, asked before anything
        // is counted or kept.
        let mut reaches = Vec::with_capacity(items.len());
        for (box_id, _) in items {
            reaches.push(match self.inner.store.registration(box_id) {
                Some(reg) => self.inner.checker.reaches(&writer, &reg.account).await,
                // Somebody may register while the others are looked up: whom
                // it belongs to was not asked, so nothing goes in.
                None => Err(Refusal::UnknownBox),
            });
        }
        let who = writer.counted;
        let today = self.inner.checker.today();
        let c = &self.inner.config;
        let mut counted = lock(&self.inner.counted);
        let spent = counted.entry((who, today, id)).or_default();
        let new: Vec<_> = items
            .iter()
            .map(|(box_id, _)| *box_id)
            .filter(|b| !self.inner.store.has(b, &id))
            .collect();
        while !new.is_empty() && spent.paid < spent.due(&new, c.room_members) {
            if lock(&self.inner.quota)
                .message(&c.limits, &writer, today)
                .is_err()
            {
                return Reply::Refused(Refusal::Quota);
            }
            spent.paid = spent.paid.saturating_add(1);
        }
        let now = self.inner.checker.now();
        let (share, room) = if writer.verified {
            (c.box_bytes / SENDER_SHARE, c.box_bytes)
        } else {
            (c.box_bytes / UNVERIFIED_SHARE, c.box_bytes / 2)
        };
        let mut shares = lock(&self.inner.shares);
        let statuses = items
            .iter()
            .zip(reaches)
            .map(|((box_id, sealed), reaches)| {
                if let Err(why) = reaches {
                    return Some(why);
                }
                if sealed.len() > c.item_bytes {
                    return Some(Refusal::TooLarge);
                }
                match self.inner.store.registration(box_id) {
                    Some(reg) if reg.until_day >= today => {}
                    _ => return Some(Refusal::UnknownBox),
                }
                if self.inner.store.has(box_id, &id) {
                    return None;
                }
                let size = u64::try_from(sealed.len()).unwrap_or(u64::MAX);
                if self.inner.store.box_bytes(box_id).saturating_add(size) > room {
                    return Some(Refusal::BoxFull);
                }
                let mine = shares.entry((who, today, *box_id)).or_insert(0);
                if mine.saturating_add(size) > share {
                    return Some(Refusal::BoxFull);
                }
                let item = Item {
                    id,
                    at: now,
                    sealed: sealed.clone(),
                };
                match self.inner.store.put(box_id, &item) {
                    Ok(()) => {
                        *mine = mine.saturating_add(size);
                        spent.put(*box_id);
                        None
                    }
                    Err(e) => {
                        tracing::warn!("store: {}", e.0);
                        Some(Refusal::Busy)
                    }
                }
            })
            .collect();
        Reply::Deposited(statuses)
    }

    async fn fetch(
        &self,
        member: &Member,
        skip: u32,
        max: u32,
        w: &mut Writer,
        r: &mut Reader,
    ) -> Result<(), NetError> {
        let box_id = member.chat_key();
        if self.inner.store.registration(&box_id).is_none() {
            return write_frame(w, &Reply::Refused(Refusal::UnknownBox).to_bytes()?).await;
        }
        let n = usize::try_from(max.clamp(1, MAX_FETCH)).unwrap_or(1);
        let skip = usize::try_from(skip).unwrap_or(usize::MAX);
        let items = self.inner.store.list(&box_id, skip, n);
        let listed: BTreeSet<[u8; 32]> = items.iter().map(|i| i.id).collect();
        for item in items {
            write_frame(w, &Reply::Item(item).to_bytes()?).await?;
        }
        write_frame(w, &Reply::End.to_bytes()?).await?;
        let ack = Reply::from_bytes(&read_frame(r, MAX_SMALL.saturating_mul(2)).await?)?;
        let Reply::Ack(ids) = ack else {
            return Err(NetError::Malformed("ack"));
        };
        let ids: Vec<[u8; 32]> = ids.into_iter().filter(|i| listed.contains(i)).collect();
        self.inner.store.remove(&box_id, &ids);
        write_frame(w, &Reply::Ok.to_bytes()?).await
    }

    async fn keep(&self, member: &Member, forum: [u8; 32]) -> Reply {
        if let Err(e) = self.inner.checker.with(|ctx| ctx.poster(&member.checked)) {
            return Reply::Refused(Refusal::of(&e));
        }
        if lock(&self.inner.topics).contains_key(&forum) {
            return Reply::Ok;
        }
        if self.inner.store.forums().len() >= self.inner.config.max_forums {
            return Reply::Refused(Refusal::Busy);
        }
        match self
            .join_forum(forum, vec![member.reach.reach.device.clone()])
            .await
        {
            // Noted on disk only once joined: a failed join keeps nothing.
            Ok(()) => {
                self.inner.store.keep_forum(&forum);
                Reply::Ok
            }
            Err(e) => {
                tracing::warn!("forum not joined: {e}");
                Reply::Refused(Refusal::Busy)
            }
        }
    }

    async fn join_forum(&self, forum: [u8; 32], peers: Vec<Hop>) -> Result<(), NetError> {
        let topic = self.inner.transport.join(topic_of(&forum), peers).await?;
        lock(&self.inner.topics).insert(forum, topic.send);
        let weak = Arc::downgrade(&self.inner);
        let mut recv = topic.recv;
        n0_future::task::spawn(async move {
            while let Some(g) = recv.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                Host { inner }.keep_post(forum, &g.bytes).await;
            }
        });
        Ok(())
    }

    /// Checks a post like a reader and keeps it; `true` if it was new.
    async fn keep_post(&self, forum: [u8; 32], bytes: &[u8]) -> bool {
        if bytes.len() > MAX_POST {
            return false;
        }
        let Ok(post) = SignedPost::from_bytes(bytes) else {
            return false;
        };
        if post.post.forum != forum {
            return false;
        }
        let account = post.identity.cert.cert.account;
        if self.inner.checker.refresh(&account).await.is_err() {
            return false;
        }
        let Ok(writer) = self.inner.checker.with(|ctx| post.verify(ctx)) else {
            return false;
        };
        let today = self.inner.checker.today();
        if post.post.day > today.saturating_add(1) || post.post.day.saturating_add(1) < today {
            return false;
        }
        let Ok(id) = post.id() else { return false };
        if !lock(&self.inner.seen).first(id) {
            return false;
        }
        let Ok(person) = self.inner.checker.with(|ctx| ctx.poster(&writer)) else {
            return false;
        };
        if lock(&self.inner.quota)
            .post(&self.inner.config.limits, &person, post.post.day)
            .is_err()
        {
            return false;
        }
        self.inner.store.put_post(&forum, &id, post.post.day, bytes)
    }

    /// Closes the host.
    pub async fn shutdown(&self) {
        for (conn, _) in lock(&self.inner.peers).values() {
            conn.close();
        }
        self.inner.transport.shutdown().await;
    }
}
