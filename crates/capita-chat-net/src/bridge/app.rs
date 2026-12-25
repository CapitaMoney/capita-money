// SPDX-License-Identifier: AGPL-3.0-only
//! The web view's side of the bridge: a [`Line`] to the native part, and
//! over it a [`Transport`] for the chat.
//!
//! Only the chat goes this way. Texts and the market's offers are asked for
//! under a key made for one use, over a relay, so that nobody can tell who
//! asks (ADR 0055, 0090); a direct way would show the address.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::reach::Hop;
use tokio::sync::{mpsc, oneshot};

use super::streams::{Pair, Streams};
use super::{Counter, Frame, Outbox, Secret, ALIVE, MAX_KEYS, PHONES};
use crate::files::FileId;
use crate::node::lock;
use crate::transport::{Admit, Connection, NetKey, Public, Reader, Topic, Transport, Writer};
use crate::NetError;

/// How long the phone may take to go on the network.
const OPENING: Duration = Duration::from_secs(15);

/// How the phone is connected, and whether it passes files on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhoneState {
    /// Wi-Fi (or cable) that costs nothing by the byte.
    pub wifi: bool,
    /// On power.
    pub power: bool,
    /// Passing files on at this moment.
    pub passing: bool,
}

struct Net {
    opened: Option<oneshot::Sender<Hop>>,
    incoming: mpsc::UnboundedSender<BridgeConn>,
    knock: mpsc::Sender<()>,
}

/// What is known of a connection.
#[derive(Debug)]
struct Status {
    closed: AtomicBool,
    relayed: AtomicBool,
}

struct Conn {
    net: u32,
    status: Arc<Status>,
    dialed: Option<oneshot::Sender<()>>,
    streams: mpsc::UnboundedSender<Pair>,
}

#[derive(Default)]
struct Inner {
    counter: Counter,
    nets: BTreeMap<u32, Net>,
    conns: BTreeMap<u32, Conn>,
    loads: BTreeMap<FileId, Vec<oneshot::Sender<bool>>>,
    state: PhoneState,
}

/// The line to the native part.
pub struct Line {
    out: mpsc::UnboundedSender<Frame>,
    streams: Arc<Streams>,
    ids: AtomicU32,
    broken: AtomicBool,
    inner: Mutex<Inner>,
}

impl core::fmt::Debug for Line {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Line")
    }
}

const GONE: NetError = NetError::Closed;

impl Line {
    /// A new line, and what is to be handed to the native part.
    #[must_use]
    pub fn new() -> (Arc<Self>, Outbox) {
        let (out, frames) = mpsc::unbounded_channel();
        let line = Arc::new(Self {
            streams: Streams::new(out.clone()),
            out,
            ids: AtomicU32::new(1),
            broken: AtomicBool::new(false),
            inner: Mutex::new(Inner::default()),
        });
        (line, Outbox::new(frames, Some(ALIVE)))
    }

    fn say(&self, frame: Frame) {
        let _ = self.out.send(frame);
    }

    fn fresh(&self) -> u32 {
        self.ids.fetch_add(1, Ordering::SeqCst) & !PHONES
    }

    /// A batch of the native part. One that does not hold breaks the line.
    pub fn heard(self: &Arc<Self>, batch: &[u8]) {
        if self.is_broken() {
            return;
        }
        let frames = lock(&self.inner).counter.read(batch);
        let done = frames.and_then(|list| list.into_iter().try_for_each(|f| self.one(f)));
        if let Err(e) = done {
            tracing::warn!("the native network part does not speak as it should: {e}");
            self.give_up();
        }
    }

    /// The native part is gone: everything over it ends.
    pub fn give_up(&self) {
        self.broken.store(true, Ordering::SeqCst);
        let gone = core::mem::take(&mut *lock(&self.inner));
        for conn in gone.conns.values() {
            conn.status.closed.store(true, Ordering::SeqCst);
        }
        self.streams.broken(None);
    }

    /// Whether the native part is gone.
    #[must_use]
    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::SeqCst)
    }

    /// What the phone said last about itself.
    #[must_use]
    pub fn state(&self) -> PhoneState {
        lock(&self.inner).state
    }

    fn one(self: &Arc<Self>, frame: Frame) -> Result<(), NetError> {
        const BAD: NetError = NetError::Malformed("word of the native part");
        let mut inner = lock(&self.inner);
        match frame {
            Frame::Alive => {}
            Frame::State {
                wifi,
                power,
                passing,
            } => {
                inner.state = PhoneState {
                    wifi,
                    power,
                    passing,
                }
            }
            Frame::Opened { net, hop } => {
                let opened = inner.nets.get_mut(&net).and_then(|n| n.opened.take());
                if let Some(tell) = opened {
                    let _ = tell.send(hop);
                }
            }
            Frame::Shut { net } => {
                inner.nets.remove(&net);
                let of_net: Vec<u32> = inner
                    .conns
                    .iter()
                    .filter_map(|(id, c)| (c.net == net).then_some(*id))
                    .collect();
                for id in of_net {
                    self.end(&mut inner, id);
                }
            }
            Frame::Knock { net } => {
                if let Some(n) = inner.nets.get(&net) {
                    // One that waits is enough.
                    let _ = n.knock.try_send(());
                }
            }
            Frame::Connected { conn, relayed } => {
                if let Some(c) = inner.conns.get_mut(&conn) {
                    c.status.relayed.store(relayed, Ordering::SeqCst);
                    let _ = c.dialed.take().ok_or(BAD)?.send(());
                }
            }
            Frame::Incoming {
                net,
                conn,
                key,
                relayed,
            } => {
                if conn & PHONES == 0 || inner.conns.contains_key(&conn) {
                    return Err(BAD);
                }
                if !inner.nets.contains_key(&net) {
                    // Shut here, and the phone did not know it yet.
                    self.say(Frame::Closed { conn });
                    return Ok(());
                }
                let new = self.conn(&mut inner, net, conn, key, relayed, None);
                let sent = inner.nets.get(&net).map(|n| n.incoming.send(new));
                // Who did not get it lets go of it, which takes the lock.
                drop(inner);
                drop(sent);
            }
            Frame::Path { conn, relayed } => {
                if let Some(c) = inner.conns.get(&conn) {
                    c.status.relayed.store(relayed, Ordering::SeqCst);
                }
            }
            Frame::Closed { conn } => self.end(&mut inner, conn),
            Frame::Stream { conn, stream } => {
                if stream & PHONES == 0 {
                    return Err(BAD);
                }
                // Nobody there: the phone hears that the connection closed.
                if let Some(c) = inner.conns.get(&conn) {
                    match self.streams.open(conn, stream, None) {
                        Ok(pair) => drop(c.streams.send(pair)),
                        // Too many here.
                        Err(_) => {
                            self.say(Frame::End { stream });
                            self.say(Frame::Stop { stream });
                        }
                    }
                }
            }
            Frame::Loaded { id, there } => {
                for tell in inner.loads.remove(&id).unwrap_or_default() {
                    let _ = tell.send(there);
                }
            }
            other => {
                drop(inner);
                self.streams.heard(other)?;
            }
        }
        Ok(())
    }

    /// The phone says that a connection is over.
    fn end(&self, inner: &mut Inner, conn: u32) {
        if let Some(c) = inner.conns.remove(&conn) {
            c.status.closed.store(true, Ordering::SeqCst);
            self.streams.broken(Some(conn));
        }
    }

    fn conn(
        self: &Arc<Self>,
        inner: &mut Inner,
        net: u32,
        id: u32,
        remote: NetKey,
        relayed: bool,
        dialed: Option<oneshot::Sender<()>>,
    ) -> BridgeConn {
        let (streams, accept) = mpsc::unbounded_channel();
        let status = Arc::new(Status {
            closed: AtomicBool::new(false),
            relayed: AtomicBool::new(relayed),
        });
        inner.conns.insert(
            id,
            Conn {
                net,
                status: status.clone(),
                dialed,
                streams,
            },
        );
        BridgeConn(Arc::new(Held {
            line: self.clone(),
            id,
            remote,
            status,
            accept: tokio::sync::Mutex::new(accept),
        }))
    }

    /// Asks the phone for a network for the chat, waiting at `relays` with
    /// the network key of `secret`.
    ///
    /// # Errors
    /// The native part is gone, does not answer, or cannot.
    pub async fn open(
        self: &Arc<Self>,
        secret: [u8; 32],
        relays: Vec<String>,
    ) -> Result<BridgeTransport, NetError> {
        let net = self.fresh();
        let (opened, wait) = oneshot::channel();
        let (tx, incoming) = mpsc::unbounded_channel();
        let (knocks, knock) = mpsc::channel(1);
        {
            let mut inner = lock(&self.inner);
            if self.is_broken() {
                return Err(GONE);
            }
            let one = Net {
                opened: Some(opened),
                incoming: tx,
                knock: knocks,
            };
            inner.nets.insert(net, one);
        }
        // Whoever stops waiting closes it again.
        let held = Arc::new(HeldNet {
            line: self.clone(),
            net,
        });
        self.say(Frame::Open {
            net,
            secret: Secret(secret),
            relays,
        });
        let hop = n0_future::time::timeout(OPENING, wait)
            .await
            .map_err(|_| NetError::Timeout)?
            .map_err(|_| GONE)?;
        Ok(BridgeTransport {
            held,
            hop: Arc::new(hop),
            incoming: Arc::new(tokio::sync::Mutex::new(incoming)),
            knock: Arc::new(tokio::sync::Mutex::new(knock)),
        })
    }

    /// Passes files on while the phone is on Wi-Fi and power, or not any
    /// more; the native part starts with no.
    pub fn pass_on(&self, on: bool, hosts: Vec<Hop>) {
        self.say(Frame::PassOn { on, hosts });
    }

    /// Loads a file into the store of files for passing on; answers whether
    /// it is there.
    ///
    /// # Errors
    /// The native part is gone.
    pub async fn load(&self, id: FileId, bytes: u64, hosts: Vec<Hop>) -> Result<bool, NetError> {
        let (tell, wait) = oneshot::channel();
        {
            let mut inner = lock(&self.inner);
            if self.is_broken() {
                return Err(GONE);
            }
            inner.loads.entry(id).or_default().push(tell);
        }
        self.say(Frame::Load { id, bytes, hosts });
        wait.await.map_err(|_| GONE)
    }
}

struct HeldNet {
    line: Arc<Line>,
    net: u32,
}

impl HeldNet {
    fn shut(&self) {
        let here = {
            let mut inner = lock(&self.line.inner);
            let here = inner.nets.remove(&self.net);
            let of_net: Vec<u32> = inner
                .conns
                .iter()
                .filter_map(|(id, c)| (c.net == self.net).then_some(*id))
                .collect();
            for id in of_net {
                self.line.end(&mut inner, id);
            }
            here
        };
        // Connections nobody took let go now, without the lock.
        if here.is_some() {
            self.line.say(Frame::Shut { net: self.net });
        }
    }
}

impl Drop for HeldNet {
    fn drop(&mut self) {
        self.shut();
    }
}

/// The network of the native part, for the chat.
#[derive(Clone)]
pub struct BridgeTransport {
    held: Arc<HeldNet>,
    hop: Arc<Hop>,
    incoming: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<BridgeConn>>>,
    knock: Arc<tokio::sync::Mutex<mpsc::Receiver<()>>>,
}

impl core::fmt::Debug for BridgeTransport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BridgeTransport")
            .field("net", &self.held.net)
            .finish_non_exhaustive()
    }
}

impl BridgeTransport {
    /// Whether the network is still there.
    #[must_use]
    pub fn is_up(&self) -> bool {
        !self.held.line.is_broken()
            && lock(&self.held.line.inner)
                .nets
                .contains_key(&self.held.net)
    }

    /// Waits until the phone turned a stranger away: their letter comes to
    /// the mailbox next. `false`: the network is gone.
    pub async fn knocked(&self) -> bool {
        self.knock.lock().await.recv().await.is_some()
    }

    fn say(&self, frame: Frame) {
        self.held.line.say(frame);
    }
}

fn not_here(what: &str) -> NetError {
    NetError::Transport(format!("{what} do not go over the bridge"))
}

impl Transport for BridgeTransport {
    type Conn = BridgeConn;

    fn hop(&self) -> Hop {
        (*self.hop).clone()
    }

    fn learn(&self, hop: &Hop) {
        self.say(Frame::Learn {
            net: self.held.net,
            hop: hop.clone(),
        });
    }

    async fn dial(&self, to: &Hop) -> Result<BridgeConn, NetError> {
        let line = &self.held.line;
        let id = line.fresh();
        let (dialed, wait) = oneshot::channel();
        let conn = {
            let mut inner = lock(&line.inner);
            if line.is_broken() || !inner.nets.contains_key(&self.held.net) {
                return Err(NetError::Unreachable("off the network".into()));
            }
            line.conn(&mut inner, self.held.net, id, to.key, true, Some(dialed))
        };
        self.say(Frame::Dial {
            net: self.held.net,
            conn: id,
            hop: to.clone(),
        });
        // Given up while waiting: letting go of `conn` tells the phone.
        match wait.await {
            Ok(()) => Ok(conn),
            Err(_) => Err(NetError::Unreachable("not reached".into())),
        }
    }

    async fn incoming(&self) -> Option<BridgeConn> {
        self.incoming.lock().await.recv().await
    }

    async fn dial_public(&self, _: &Hop, _: Public) -> Result<BridgeConn, NetError> {
        Err(not_here("public things"))
    }

    async fn incoming_public(&self, _: Public) -> Option<BridgeConn> {
        None
    }

    async fn join(&self, _: [u8; 32], _: Vec<Hop>) -> Result<Topic, NetError> {
        Err(not_here("forums"))
    }

    fn allow(&self, _: NetKey, _: bool) {}

    fn host(&self, key: NetKey, on: bool) {
        self.say(Frame::Host {
            net: self.held.net,
            key,
            on,
        });
    }

    fn reserved(&self) -> bool {
        true
    }

    fn friends(&self, keys: BTreeSet<NetKey>) {
        self.say(Frame::Friends {
            net: self.held.net,
            keys: keys.into_iter().take(MAX_KEYS).collect(),
        });
    }

    fn set_admit(&self, _: Admit) {}

    async fn shutdown(&self) {
        self.held.shut();
    }
}

struct Held {
    line: Arc<Line>,
    id: u32,
    remote: NetKey,
    status: Arc<Status>,
    accept: tokio::sync::Mutex<mpsc::UnboundedReceiver<Pair>>,
}

impl Held {
    fn close(&self) {
        let here = {
            let mut inner = lock(&self.line.inner);
            let here = inner.conns.contains_key(&self.id);
            self.line.end(&mut inner, self.id);
            here
        };
        if here {
            self.line.say(Frame::Closed { conn: self.id });
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.close();
    }
}

/// A connection of the native part.
#[derive(Clone)]
pub struct BridgeConn(Arc<Held>);

impl core::fmt::Debug for BridgeConn {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("BridgeConn").field(&self.0.id).finish()
    }
}

impl Connection for BridgeConn {
    fn remote(&self) -> NetKey {
        self.0.remote
    }

    async fn open(&self) -> Result<(Writer, Reader), NetError> {
        if self.is_closed() {
            return Err(NetError::Closed);
        }
        let (line, conn) = (&self.0.line, self.0.id);
        let stream = line.fresh();
        let first = Frame::Stream { conn, stream };
        let pair = line.streams.open(conn, stream, Some(first))?;
        Ok(pair.take(Some(self.0.clone())))
    }

    async fn accept(&self) -> Result<(Writer, Reader), NetError> {
        let next = self.0.accept.lock().await.recv().await;
        let pair = next.ok_or(NetError::Closed)?;
        Ok(pair.take(Some(self.0.clone())))
    }

    fn is_closed(&self) -> bool {
        self.0.status.closed.load(Ordering::SeqCst)
    }

    fn close(&self) {
        self.0.close();
    }

    fn relayed(&self) -> Option<bool> {
        Some(self.0.status.relayed.load(Ordering::SeqCst))
    }
}
