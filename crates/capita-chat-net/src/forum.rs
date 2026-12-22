// SPDX-License-Identifier: AGPL-3.0-only
//! Public forums over gossip (ADR 0032 "Forums", ADR 0039).
//!
//! Each forum is one gossip topic: `BLAKE2b-256("capita/forum-topic/v1" ‖
//! forum id)`. Posts are signed, not encrypted (everybody may read them,
//! rule 5); every device checks every post before it shows it – identity on
//! the chain, signature, right to write today, the daily quota (diary 32).
//! A post that fails is dropped and never shown.
//!
//! Gossip passes a message on before the app sees it, so a bad post can
//! travel. What limits that: only keys that showed a Capita identity take
//! part in gossip at all (the transport asks [`crate::hello`] first), and a
//! neighbour that itself sends posts that cannot hold (bad signature, bad
//! bytes) three times is not let in again.
//!
//! Devices that were offline catch up from **forum keepers** (always-on
//! hosts, [`crate::host`]) which keep the posts of the forums they were
//! asked to keep for `chat.forum_keep_days`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use capita_chat::chain::ChainView;
use capita_chat::post::SignedPost;
use capita_chat::quota::What;
use capita_chat::reach::Hop;
use capita_chat::ChatError;
use capita_keys::encoding::blake2_256;
use tokio::sync::mpsc;

use crate::node::{lock, Incoming, Node};
use crate::transport::{finish, read_frame, write_frame, Connection, NetKey, Transport};
use crate::wire::{Reply, Request, MAX_SMALL};
use crate::NetError;

/// Domain tag of forum topics.
pub const FORUM_TOPIC_TAG: &[u8] = b"capita/forum-topic/v1";
/// Largest post, in bytes: the longest text (16 KiB) with identity and
/// signature.
pub const MAX_POST: usize = 32 * 1024;
/// Posts that cannot hold a neighbour may send itself before it is not let
/// in again.
pub const STRIKES: u32 = 3;

/// The gossip topic of a forum.
#[must_use]
pub fn topic_of(forum: &[u8; 32]) -> [u8; 32] {
    let mut m = Vec::with_capacity(FORUM_TOPIC_TAG.len().saturating_add(32));
    m.extend_from_slice(FORUM_TOPIC_TAG);
    m.extend_from_slice(forum);
    blake2_256(&m)
}

/// The forums a device follows.
/// A followed forum.
pub(crate) struct Joined {
    send: mpsc::Sender<Vec<u8>>,
    _taking: n0_future::task::AbortOnDropHandle<()>,
}

#[derive(Default)]
pub(crate) struct Forums {
    /// Per forum: where posts go out, and the task taking posts in
    /// (dropping it leaves the topic).
    joined: Mutex<BTreeMap<[u8; 32], Joined>>,
    strikes: Mutex<BTreeMap<NetKey, u32>>,
}

/// Where a post came from.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Source {
    /// Live gossip from a neighbour (`direct`: it wrote it itself).
    Gossip { from: NetKey, direct: bool },
    /// A keeper's catch-up.
    Keeper,
}

/// Whether a failed check shows that the sender itself sent nonsense
/// (rather than an honest device with an old certificate).
fn is_foul(e: &ChatError) -> bool {
    matches!(
        e,
        ChatError::BadSignature
            | ChatError::Malformed(_)
            | ChatError::KindNotAllowed
            | ChatError::KeyNotOnAccount
            | ChatError::BadNameCard
    )
}

impl<T: Transport, C: ChainView + Send + Sync + 'static> Node<T, C> {
    /// Follows a forum: joins its gossip topic with the keepers as first
    /// neighbours, asks each keeper to keep it, and catches up on what was
    /// posted since `since_day` (default: as far back as keepers keep).
    /// Answers how many posts the catch-up brought.
    ///
    /// # Errors
    /// The topic could not be joined.
    pub async fn follow(
        &self,
        forum: [u8; 32],
        keepers: &[Hop],
        since_day: Option<u32>,
    ) -> Result<usize, NetError> {
        for k in keepers {
            self.trust_host(k);
            match self.connect_host(k).await {
                Ok((conn, _)) => {
                    if let Err(e) = self.ask(&conn, &Request::Keep { forum }, MAX_SMALL).await {
                        tracing::debug!("keeper does not keep the forum: {e}");
                    }
                }
                Err(e) => tracing::debug!("keeper not reached: {e}"),
            }
        }
        if !lock(&self.inner.forums.joined).contains_key(&forum) {
            let topic = self
                .inner
                .transport
                .join(topic_of(&forum), keepers.to_vec())
                .await?;
            let weak = Arc::downgrade(&self.inner);
            let mut recv = topic.recv;
            let taking = n0_future::task::spawn(async move {
                while let Some(g) = recv.recv().await {
                    let Some(inner) = Weak::upgrade(&weak) else {
                        break;
                    };
                    let node = Node { inner };
                    let _ = node
                        .take_post(
                            forum,
                            &g.bytes,
                            Source::Gossip {
                                from: g.from,
                                direct: g.direct,
                            },
                        )
                        .await;
                }
            });
            lock(&self.inner.forums.joined).insert(
                forum,
                Joined {
                    send: topic.send,
                    _taking: n0_future::task::AbortOnDropHandle::new(taking),
                },
            );
        }
        let since = since_day.unwrap_or_else(|| {
            self.inner
                .checker
                .today()
                .saturating_sub(self.inner.config.forum_keep_days)
        });
        let mut got = 0usize;
        for k in keepers {
            match self.catch_up(forum, k, since).await {
                Ok(n) => got = got.saturating_add(n),
                Err(e) => tracing::debug!("catch-up failed: {e}"),
            }
        }
        Ok(got)
    }

    /// Stops following a forum: no more posts of it come in, and the
    /// gossip topic is left (both of its halves are dropped).
    pub fn unfollow(&self, forum: &[u8; 32]) {
        lock(&self.inner.forums.joined).remove(forum);
    }

    /// Asks a keeper for the posts of a forum since a day; answers how many
    /// were new.
    ///
    /// # Errors
    /// Not reached; refused.
    pub async fn catch_up(
        &self,
        forum: [u8; 32],
        keeper: &Hop,
        since_day: u32,
    ) -> Result<usize, NetError> {
        let (conn, _) = self.connect_host(keeper).await?;
        let (mut w, mut r) = conn.open().await?;
        write_frame(&mut w, &Request::Sync { forum, since_day }.to_bytes()?).await?;
        let mut new = 0usize;
        loop {
            match Reply::from_bytes(&read_frame(&mut r, MAX_POST.saturating_add(16)).await?)?
                .ok()?
            {
                Reply::Post(bytes) => {
                    if self.take_post(forum, &bytes, Source::Keeper).await == Ok(true) {
                        new = new.saturating_add(1);
                    }
                }
                Reply::End => break,
                _ => return Err(NetError::Malformed("sync answer")),
            }
        }
        finish(&mut w).await;
        Ok(new)
    }

    /// Writes a post into a forum this device follows. Checked here first
    /// as every reader will (the app greys out what this refuses).
    /// Answers the post's id.
    ///
    /// # Errors
    /// Not following the forum; the post does not hold; quota used up.
    pub async fn publish(&self, post: &SignedPost) -> Result<[u8; 32], NetError> {
        let send = lock(&self.inner.forums.joined)
            .get(&post.post.forum)
            .map(|j| j.send.clone())
            .ok_or_else(|| NetError::Unreachable("not following this forum".into()))?;
        let account = post.identity.cert.cert.account;
        self.inner
            .checker
            .refresh(&account)
            .await
            .map_err(NetError::Refused)?;
        let writer = self.inner.checker.with(|ctx| post.verify(ctx))?;
        let person = self.inner.checker.with(|ctx| ctx.writer(&writer))?;
        let today = self.inner.checker.today();
        lock(&self.inner.quota).count(&self.inner.config.limits, &person, today, What::Post)?;
        let id = post.id()?;
        lock(&self.inner.seen).first(id);
        send.send(post.to_bytes()?)
            .await
            .map_err(|_| NetError::Closed)?;
        Ok(id)
    }

    /// Checks a post as a reader and hands it to the app if it is new.
    pub(crate) async fn take_post(
        &self,
        forum: [u8; 32],
        bytes: &[u8],
        source: Source,
    ) -> Result<bool, ChatError> {
        if let Ok(post) = SignedPost::from_bytes(bytes) {
            let account = post.identity.cert.cert.account;
            // Not known now: the check below says no, a keeper has the post.
            let _ = self.inner.checker.refresh(&account).await;
        }
        let result = self.check_post(forum, bytes, source);
        match result {
            Ok(Some((id, post, writer))) => {
                let _ = (self.inner.sink)(Incoming::Post {
                    forum,
                    id,
                    post,
                    writer,
                })
                .await;
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(e) => {
                if let Source::Gossip { from, direct: true } = source {
                    if is_foul(&e) {
                        self.strike(from);
                    }
                }
                Err(e)
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn check_post(
        &self,
        forum: [u8; 32],
        bytes: &[u8],
        source: Source,
    ) -> Result<Option<([u8; 32], SignedPost, capita_chat::check::Checked)>, ChatError> {
        if bytes.len() > MAX_POST {
            return Err(ChatError::Malformed("post too long"));
        }
        let post = SignedPost::from_bytes(bytes)?;
        if post.post.forum != forum {
            return Err(ChatError::Malformed("post of another forum"));
        }
        let writer = self.inner.checker.with(|ctx| post.verify(ctx))?;
        let today = self.inner.checker.today();
        if post.post.day > today.saturating_add(1) {
            return Err(ChatError::Expired);
        }
        let id = post.id()?;
        if !lock(&self.inner.seen).first(id) {
            return Ok(None);
        }
        if let Source::Gossip { .. } = source {
            // Live posts are of today (a day of slack around midnight) and
            // count against the writer's daily quota.
            if post.post.day.saturating_add(1) < today {
                return Err(ChatError::Expired);
            }
            let person = self.inner.checker.with(|ctx| ctx.writer(&writer))?;
            lock(&self.inner.quota).count(
                &self.inner.config.limits,
                &person,
                post.post.day,
                What::Post,
            )?;
        }
        Ok(Some((id, post, writer)))
    }

    fn strike(&self, from: NetKey) {
        let mut strikes = lock(&self.inner.forums.strikes);
        let n = strikes.entry(from).or_insert(0);
        *n = n.saturating_add(1);
        if *n >= STRIKES {
            tracing::info!("gossip neighbour sent posts that cannot hold; not let in again");
            self.inner.transport.allow(from, false);
        }
    }

    /// How many times a neighbour sent posts that cannot hold (tests).
    #[must_use]
    pub fn strikes(&self, key: &NetKey) -> u32 {
        lock(&self.inner.forums.strikes)
            .get(key)
            .copied()
            .unwrap_or(0)
    }
}
