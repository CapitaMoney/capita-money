// SPDX-License-Identifier: AGPL-3.0-only
//! The one swappable trait between the chat and a network (ADR 0034
//! point 3: an outside service is an adapter behind an interface).
//!
//! Everything above this trait – who a peer is, what a letter is, mailboxes,
//! forums – does not know which network carries it. What a network must
//! give:
//!
//! | Need | iroh ([`crate::iroh_net`]) | libp2p (fallback, not built) | memory ([`crate::memory`], tests) |
//! |---|---|---|---|
//! | a device = a key; dialing a key | endpoint id (Ed25519), `Endpoint::connect` | `PeerId` from an Ed25519 key, `Swarm::dial` | the key in a map |
//! | the handshake proves the key | QUIC + TLS with raw public keys | Noise XX | – |
//! | many byte streams per connection | QUIC bi-streams | yamux streams (`libp2p-stream`) | in-memory pipes |
//! | through NAT | hole punching, else relay | DCUtR, else circuit relay v2 | – |
//! | relays members can run (rule 43) | `iroh-relay` (our `capita-chat-relay`) | circuit relay v2 server | – |
//! | gossip topics | `iroh-gossip` (HyParView + PlumTree) | `gossipsub` | fan-out to subscribers |
//! | browsers | WebAssembly, relay path over WebSocket | `webrtc` / `webtransport` transports | – |
//!
//! libp2p stays the fallback (ADR 0032, rules diary): it is in the Substrate
//! node already. Switching means one new implementation of [`Transport`] and
//! [`Connection`]; the formats, checks and protocols stay as they are. The
//! network key of a reach card is an Ed25519 key in both.
//!
//! The streams carry **frames**: a `u32` length (little-endian), then the
//! bytes ([`write_frame`], [`read_frame`]).

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use capita_chat::reach::Hop;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::mpsc;

use crate::NetError;

/// A network key: an Ed25519 public key (with iroh: the endpoint id).
pub type NetKey = [u8; 32];

/// The sending half of a byte stream.
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;
/// The receiving half of a byte stream.
pub type Reader = Box<dyn AsyncRead + Send + Unpin>;

/// What is given to anybody who asks, each over a protocol of its own.
/// Nobody shows a Capita identity for it, and the connection carries
/// nothing of the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Public {
    /// Texts ([`crate::content`]).
    Texts,
    /// The offers of the market (`capita-market`).
    Market,
    /// Large files in pieces ([`crate::files`]).
    Files,
}

impl Public {
    /// All of them.
    pub const ALL: [Self; 3] = [Self::Texts, Self::Market, Self::Files];

    /// The protocol's name on every transport (QUIC ALPN with iroh).
    #[must_use]
    pub const fn alpn(self) -> &'static [u8] {
        match self {
            Self::Texts => crate::CONTENT_ALPN,
            Self::Market => crate::MARKET_ALPN,
            Self::Files => crate::FILES_ALPN,
        }
    }
}

/// A future that can be stored.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Asked before a gossip connection to a key that has not shown who it is:
/// shows it ([`crate::hello`]) and says whether it holds. Gossip runs only
/// between keys that are Capita accounts (ADR 0039).
pub type Admit = Arc<dyn Fn(Hop) -> BoxFuture<bool> + Send + Sync>;

/// One message of a gossip topic, as the network hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gossip {
    /// The neighbour that passed it on (not necessarily its writer).
    pub from: NetKey,
    /// Whether `from` sent it itself (it did not pass on another's).
    pub direct: bool,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// A joined gossip topic.
#[derive(Debug)]
pub struct Topic {
    /// Bytes to spread to everybody in the topic.
    pub send: mpsc::Sender<Vec<u8>>,
    /// What arrives.
    pub recv: mpsc::Receiver<Gossip>,
}

/// A network for the chat. Cloning gives another handle to the same
/// network.
pub trait Transport: Clone + Send + Sync + 'static {
    /// A connection of this network.
    type Conn: Connection;

    /// Where this device can be reached, as of now: its key, its relays,
    /// its direct addresses (for the reach card).
    fn hop(&self) -> Hop;

    /// Notes where a key may be found (from a reach card), so that dialing
    /// it and gossip with it work.
    fn learn(&self, hop: &Hop);

    /// Opens a connection to `to`. Its key is checked by the handshake.
    fn dial(&self, to: &Hop) -> impl Future<Output = Result<Self::Conn, NetError>> + Send;

    /// The next incoming connection; `None` once the network is shut down.
    fn incoming(&self) -> impl Future<Output = Option<Self::Conn>> + Send;

    /// Opens a connection to `to` for something public ([`Public`]): a
    /// protocol of its own, without a hello.
    fn dial_public(
        &self,
        to: &Hop,
        what: Public,
    ) -> impl Future<Output = Result<Self::Conn, NetError>> + Send;

    /// The next incoming connection for something public. A device that
    /// never asks for one gives nothing and lets nobody in.
    fn incoming_public(&self, what: Public) -> impl Future<Output = Option<Self::Conn>> + Send;

    /// Joins a gossip topic; `peers` are the first neighbours to try.
    fn join(
        &self,
        topic: [u8; 32],
        peers: Vec<Hop>,
    ) -> impl Future<Output = Result<Topic, NetError>> + Send;

    /// Lets `key` take part in gossip with this device (it has shown who it
    /// is), or takes the permission away.
    fn allow(&self, key: NetKey, allowed: bool);

    /// Names a host this device asks for things: its mailbox, or another's
    /// for as long as it leaves something there (`false`: done with it; the
    /// connection ends). Only a network that keeps to itself needs to know
    /// ([`Transport::friends`]).
    fn host(&self, _key: NetKey, _on: bool) {}

    /// Whether it is one that keeps to itself.
    fn reserved(&self) -> bool {
        false
    }

    /// The devices of all people this device chats with; replaces those
    /// named before. A network with direct ways shows its internet addresses
    /// to whoever it is connected to; one set up to keep to itself then
    /// is called only by these, and calls only them and its hosts.
    /// Everybody else finds the device away and leaves the letter at its
    /// mailbox.
    fn friends(&self, _keys: BTreeSet<NetKey>) {}

    /// Sets what is asked before a gossip connection to an unknown key.
    fn set_admit(&self, admit: Admit);

    /// Closes the network.
    fn shutdown(&self) -> impl Future<Output = ()> + Send;
}

/// A connection to one key.
pub trait Connection: Clone + Send + Sync + 'static {
    /// The other side's key, proven by the handshake.
    fn remote(&self) -> NetKey;

    /// Opens a new stream.
    fn open(&self) -> impl Future<Output = Result<(Writer, Reader), NetError>> + Send;

    /// Waits for the next stream the other side opens.
    fn accept(&self) -> impl Future<Output = Result<(Writer, Reader), NetError>> + Send;

    /// Whether the connection is closed.
    fn is_closed(&self) -> bool;

    /// Closes the connection.
    fn close(&self);

    /// Whether data goes through a relay now (`Some(true)`), directly
    /// (`Some(false)`), or the network cannot tell (`None`).
    fn relayed(&self) -> Option<bool>;
}

/// Writes one frame: `u32` length, then the bytes.
///
/// # Errors
/// [`NetError::TooLarge`] beyond 4 GiB; [`NetError::Closed`] when the
/// stream is gone.
pub async fn write_frame(w: &mut Writer, bytes: &[u8]) -> Result<(), NetError> {
    let n = u32::try_from(bytes.len()).map_err(|_| NetError::TooLarge)?;
    w.write_all(&n.to_le_bytes())
        .await
        .map_err(|_| NetError::Closed)?;
    w.write_all(bytes).await.map_err(|_| NetError::Closed)?;
    w.flush().await.map_err(|_| NetError::Closed)
}

/// Reads one frame of at most `max` bytes.
///
/// # Errors
/// [`NetError::Closed`] when the stream ends first; [`NetError::TooLarge`]
/// for a longer frame (nothing of it is read into memory). Memory grows
/// with the bytes that really arrive, not with the length announced: a
/// peer that announces 8 MiB and sends nothing holds no 8 MiB.
pub async fn read_frame(r: &mut Reader, max: usize) -> Result<Vec<u8>, NetError> {
    /// What is set aside before the bytes come.
    const FIRST: usize = 64 * 1024;
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await.map_err(|_| NetError::Closed)?;
    let n = u32::from_le_bytes(len);
    let size = usize::try_from(n).map_err(|_| NetError::TooLarge)?;
    if size > max {
        return Err(NetError::TooLarge);
    }
    let mut buf = Vec::with_capacity(size.min(FIRST));
    (&mut *r)
        .take(u64::from(n))
        .read_to_end(&mut buf)
        .await
        .map_err(|_| NetError::Closed)?;
    if buf.len() != size {
        return Err(NetError::Closed);
    }
    Ok(buf)
}

/// Ends the sending side of a stream.
pub async fn finish(w: &mut Writer) {
    let _ = w.shutdown().await;
}
