// SPDX-License-Identifier: AGPL-3.0-only
//! What every node checks about a peer, with the chain view it owns.
//!
//! `capita_chat::Context` borrows the chain for one check; a node lives long
//! and runs on many tasks, so it keeps a [`Checker`] that owns its parts and
//! makes a fresh `Context` for each check, with today's day.

use std::sync::Arc;

use capita_chat::chain::{ChainView, Trusted};
use capita_chat::check::{Checked, Identity};
use capita_chat::reach::SignedReach;
use capita_chat::rights::{may_meet, may_receive, Writer};
use capita_chat::{ChatError, Context};
use capita_keys::types::{AccountBytes, Audience};

use crate::error::Refusal;
use crate::transport::NetKey;
use crate::DAY_SECS;

/// The time: seconds since 1970-01-01 (UTC). Tests turn it forward.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The clock of the system.
#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        // n0-future's clock: the browser's in WebAssembly, where
        // `std::time::SystemTime::now` would panic.
        n0_future::time::SystemTime::now()
            .duration_since(n0_future::time::SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    })
}

/// A member a node met: whose account, which name, and the card it showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The checked identity (account and name).
    pub checked: Checked,
    /// The identity as shown.
    pub identity: Identity,
    /// The reach card as shown.
    pub reach: SignedReach,
}

impl Member {
    /// The device's chat key (its box at a mailbox has this id).
    #[must_use]
    pub fn chat_key(&self) -> [u8; 32] {
        self.identity.cert.cert.chat_key
    }
}

/// Everything a node needs to check others.
pub struct Checker<C> {
    /// The chain (the app's light client; a host's own view).
    pub chain: Arc<C>,
    /// The chain's audience (ADR 0020).
    pub audience: Audience,
    /// Whose signatures count until the chain view says it
    /// ([`ChainView::trusted`]).
    pub trusted: Arc<Trusted>,
    /// Days a certificate and a reach card may hold at most
    /// (`chat.cert_days`).
    pub cert_days: u32,
    /// The time.
    pub clock: Clock,
}

impl<C> Clone for Checker<C> {
    fn clone(&self) -> Self {
        Self {
            chain: self.chain.clone(),
            audience: self.audience,
            trusted: self.trusted.clone(),
            cert_days: self.cert_days,
            clock: self.clock.clone(),
        }
    }
}

impl<C> core::fmt::Debug for Checker<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Checker")
            .field("cert_days", &self.cert_days)
            .finish_non_exhaustive()
    }
}

impl<C: ChainView> Checker<C> {
    /// Seconds since 1970-01-01.
    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    /// Today: days since 1970-01-01 (UTC).
    #[must_use]
    pub fn today(&self) -> u32 {
        u32::try_from(self.now() / DAY_SECS).unwrap_or(u32::MAX)
    }

    /// Brings what the chain view knows of `account` up to date
    /// ([`ChainView::refresh`]): before each check of somebody's rights.
    ///
    /// # Errors
    /// [`Refusal::NotNow`]: the chain cannot be read, so nothing can be said
    /// about the account – neither yes nor no.
    pub async fn refresh(&self, account: &AccountBytes) -> Result<(), Refusal> {
        self.chain.refresh(*account).await;
        if self.chain.knows(account) {
            Ok(())
        } else {
            Err(Refusal::NotNow)
        }
    }

    /// Runs `f` with a check context for today.
    pub fn with<R>(&self, f: impl FnOnce(&Context<'_, C>) -> R) -> R {
        let said = self.chain.trusted();
        let ctx = Context {
            chain: &*self.chain,
            audience: self.audience,
            trusted: said.as_deref().unwrap_or(&self.trusted),
            today: self.today(),
            cert_days: self.cert_days,
        };
        f(&ctx)
    }

    /// Checks a member as met on a connection from `remote`: the identity
    /// holds on the chain, the reach card is signed by its chat key and
    /// valid today, and it names `remote` as the device's network key. Says
    /// nothing about rights ([`Self::writer`], [`Self::receiver`]).
    ///
    /// # Errors
    /// Why not; [`ChatError::KeyMismatch`] when the card names another
    /// network key.
    pub fn member(
        &self,
        identity: &Identity,
        reach: &SignedReach,
        remote: &NetKey,
    ) -> Result<Member, ChatError> {
        let chat_key = identity.cert.cert.chat_key;
        let checked = self.with(|ctx| ctx.identity(identity, &chat_key))?;
        self.reach(&chat_key, reach)?;
        if &reach.reach.device.key != remote {
            return Err(ChatError::KeyMismatch);
        }
        Ok(Member {
            checked,
            identity: identity.clone(),
            reach: reach.clone(),
        })
    }

    /// Checks a reach card for the chat key of a member checked elsewhere
    /// (in an MLS group): signature, days.
    ///
    /// # Errors
    /// Why the card does not hold.
    pub fn reach(&self, chat_key: &[u8; 32], reach: &SignedReach) -> Result<(), ChatError> {
        reach.verify(chat_key, self.today(), self.cert_days)
    }

    /// Whether a checked member may write in chats today.
    ///
    /// # Errors
    /// [`ChatError::Denied`].
    pub fn writer(&self, member: &Member) -> Result<Writer, ChatError> {
        self.with(|ctx| ctx.writer(&member.checked))
    }

    /// Whether `writer` may write to `account`: unverified people do not
    /// reach minors ([`may_meet`]). Asks the chain only if it matters.
    ///
    /// # Errors
    /// [`Refusal::Denied`]; [`Refusal::NotNow`]: the chain cannot be read.
    pub async fn reaches(&self, writer: &Writer, account: &AccountBytes) -> Result<(), Refusal> {
        if writer.verified {
            return Ok(());
        }
        self.refresh(account).await?;
        let to = may_receive(&*self.chain, account, self.today()).map_err(|_| Refusal::Denied)?;
        may_meet(writer, &to).map_err(|_| Refusal::Denied)
    }

    /// Whether a checked member may receive private chats today (keep a
    /// box).
    ///
    /// # Errors
    /// [`ChatError::Denied`].
    pub fn receiver(&self, member: &Member) -> Result<Writer, ChatError> {
        Ok(may_receive(
            &*self.chain,
            &member.checked.account,
            self.today(),
        )?)
    }
}
