// SPDX-License-Identifier: AGPL-3.0-only
//! One of two networks behind one interface: the app takes the native part's
//! where there is one, else the web view's own.

use std::collections::BTreeSet;

use capita_chat::reach::Hop;

use crate::transport::{Admit, Connection, NetKey, Public, Reader, Topic, Transport, Writer};
use crate::NetError;

/// The one or the other; also for their connections.
#[derive(Clone, Debug)]
pub enum Either<A, B> {
    /// The one.
    A(A),
    /// The other.
    B(B),
}

/// The same question to whichever it is.
macro_rules! ask {
    ($me:expr, $x:ident => $what:expr) => {
        match $me {
            Self::A($x) => $what,
            Self::B($x) => $what,
        }
    };
}

/// The same, and the connection in the answer wrapped again.
macro_rules! conn {
    ($me:expr, $x:ident => $what:expr) => {
        match $me {
            Self::A($x) => $what.map(Either::A),
            Self::B($x) => $what.map(Either::B),
        }
    };
}

impl<A: Transport, B: Transport> Transport for Either<A, B> {
    type Conn = Either<A::Conn, B::Conn>;

    fn hop(&self) -> Hop {
        ask!(self, x => x.hop())
    }
    fn learn(&self, hop: &Hop) {
        ask!(self, x => x.learn(hop));
    }
    async fn dial(&self, to: &Hop) -> Result<Self::Conn, NetError> {
        conn!(self, x => x.dial(to).await)
    }
    async fn incoming(&self) -> Option<Self::Conn> {
        conn!(self, x => x.incoming().await)
    }
    async fn dial_public(&self, to: &Hop, what: Public) -> Result<Self::Conn, NetError> {
        conn!(self, x => x.dial_public(to, what).await)
    }
    async fn incoming_public(&self, what: Public) -> Option<Self::Conn> {
        conn!(self, x => x.incoming_public(what).await)
    }
    async fn join(&self, topic: [u8; 32], peers: Vec<Hop>) -> Result<Topic, NetError> {
        ask!(self, x => x.join(topic, peers).await)
    }
    fn allow(&self, key: NetKey, allowed: bool) {
        ask!(self, x => x.allow(key, allowed));
    }
    fn host(&self, key: NetKey, on: bool) {
        ask!(self, x => x.host(key, on));
    }
    fn reserved(&self) -> bool {
        ask!(self, x => x.reserved())
    }
    fn friends(&self, keys: BTreeSet<NetKey>) {
        ask!(self, x => x.friends(keys));
    }
    fn set_admit(&self, admit: Admit) {
        ask!(self, x => x.set_admit(admit));
    }
    async fn shutdown(&self) {
        ask!(self, x => x.shutdown().await);
    }
}

impl<A: Connection, B: Connection> Connection for Either<A, B> {
    fn remote(&self) -> NetKey {
        ask!(self, x => x.remote())
    }
    async fn open(&self) -> Result<(Writer, Reader), NetError> {
        ask!(self, x => x.open().await)
    }
    async fn accept(&self) -> Result<(Writer, Reader), NetError> {
        ask!(self, x => x.accept().await)
    }
    fn is_closed(&self) -> bool {
        ask!(self, x => x.is_closed())
    }
    fn close(&self) {
        ask!(self, x => x.close());
    }
    fn relayed(&self) -> Option<bool> {
        ask!(self, x => x.relayed())
    }
}
