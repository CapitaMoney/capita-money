// SPDX-License-Identifier: AGPL-3.0-only
//! A network in memory, for tests: many devices in one process, each can
//! be switched off and on. No handshake, no NAT: what is tested here is the
//! chat above the transport. The real network is tested with iroh.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use capita_chat::reach::Hop;
use tokio::sync::{mpsc, watch};

use crate::transport::{
    Admit, Connection, Gossip, NetKey, Public, Reader, Topic, Transport, Writer,
};
use crate::NetError;

/// Size of the in-memory pipes.
const PIPE: usize = 64 * 1024;

#[derive(Default)]
struct State {
    online: BTreeMap<NetKey, bool>,
    incoming: BTreeMap<NetKey, mpsc::Sender<MemoryConn>>,
    readers: BTreeMap<(NetKey, Public), mpsc::Sender<MemoryConn>>,
    topics: BTreeMap<[u8; 32], Vec<(NetKey, mpsc::Sender<Gossip>)>>,
    alive: BTreeMap<NetKey, watch::Sender<bool>>,
    friends: BTreeMap<NetKey, BTreeSet<NetKey>>,
}

/// The network: create one per test, then one transport per device.
#[derive(Clone, Default)]
pub struct MemoryNet {
    state: Arc<Mutex<State>>,
}

impl core::fmt::Debug for MemoryNet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MemoryNet")
    }
}

impl MemoryNet {
    /// An empty network.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A device with network key `key`, online.
    #[must_use]
    pub fn transport(&self, key: NetKey) -> MemoryTransport {
        let (tx, rx) = mpsc::channel(64);
        let mut s = self.lock();
        let mut readers = BTreeMap::new();
        for what in Public::ALL {
            let (tx, rx) = mpsc::channel(64);
            s.readers.insert((key, what), tx);
            readers.insert(what, tokio::sync::Mutex::new(rx));
        }
        s.online.insert(key, true);
        s.incoming.insert(key, tx);
        let (alive, _) = watch::channel(true);
        s.alive.insert(key, alive);
        MemoryTransport {
            net: self.clone(),
            key,
            incoming: Arc::new(tokio::sync::Mutex::new(rx)),
            readers: Arc::new(readers),
        }
    }

    /// Switches a device off (its connections end, nobody reaches it, it
    /// gets no gossip) or on again.
    pub fn set_online(&self, key: &NetKey, online: bool) {
        let mut s = self.lock();
        s.online.insert(*key, online);
        if let Some(alive) = s.alive.get(key) {
            let _ = alive.send(online);
        }
        if !online {
            let (fresh, _) = watch::channel(true);
            s.alive.insert(*key, fresh);
        }
    }

    /// Whom a device named last with [`Transport::friends`].
    #[must_use]
    pub fn friends_of(&self, key: &NetKey) -> BTreeSet<NetKey> {
        self.lock().friends.get(key).cloned().unwrap_or_default()
    }

    fn is_online(&self, key: &NetKey) -> bool {
        self.lock().online.get(key).copied().unwrap_or(false)
    }

    fn alive(&self, key: &NetKey) -> Option<watch::Receiver<bool>> {
        self.lock().alive.get(key).map(watch::Sender::subscribe)
    }
}

/// One device of a [`MemoryNet`].
#[derive(Clone)]
pub struct MemoryTransport {
    net: MemoryNet,
    key: NetKey,
    incoming: Arc<tokio::sync::Mutex<mpsc::Receiver<MemoryConn>>>,
    readers: Arc<BTreeMap<Public, tokio::sync::Mutex<mpsc::Receiver<MemoryConn>>>>,
}

impl core::fmt::Debug for MemoryTransport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MemoryTransport")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

type Pipe = (Writer, Reader);

/// A connection in memory.
#[derive(Clone)]
pub struct MemoryConn {
    remote: NetKey,
    out: mpsc::Sender<Pipe>,
    inc: Arc<tokio::sync::Mutex<mpsc::Receiver<Pipe>>>,
    alive_here: watch::Receiver<bool>,
    alive_there: watch::Receiver<bool>,
    closed: Arc<std::sync::atomic::AtomicBool>,
}

impl core::fmt::Debug for MemoryConn {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MemoryConn")
            .field("remote", &self.remote)
            .finish_non_exhaustive()
    }
}

fn pipe() -> (Pipe, Pipe) {
    let (a, b) = tokio::io::duplex(PIPE);
    let (ar, aw) = tokio::io::split(a);
    let (br, bw) = tokio::io::split(b);
    ((Box::new(aw), Box::new(ar)), (Box::new(bw), Box::new(br)))
}

impl Connection for MemoryConn {
    fn remote(&self) -> NetKey {
        self.remote
    }

    async fn open(&self) -> Result<(Writer, Reader), NetError> {
        if self.is_closed() {
            return Err(NetError::Closed);
        }
        let (mine, theirs) = pipe();
        self.out.send(theirs).await.map_err(|_| NetError::Closed)?;
        Ok(mine)
    }

    async fn accept(&self) -> Result<(Writer, Reader), NetError> {
        let mut here = self.alive_here.clone();
        let mut there = self.alive_there.clone();
        let mut inc = self.inc.lock().await;
        tokio::select! {
            p = inc.recv() => p.ok_or(NetError::Closed),
            _ = here.wait_for(|a| !*a) => Err(NetError::Closed),
            _ = there.wait_for(|a| !*a) => Err(NetError::Closed),
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
            || !*self.alive_here.borrow()
            || !*self.alive_there.borrow()
    }

    fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn relayed(&self) -> Option<bool> {
        None
    }
}

impl MemoryTransport {
    async fn connect(
        &self,
        to: &Hop,
        target: Option<mpsc::Sender<MemoryConn>>,
    ) -> Result<MemoryConn, NetError> {
        if !self.net.is_online(&self.key) {
            return Err(NetError::Unreachable("this device is offline".into()));
        }
        if !self.net.is_online(&to.key) {
            return Err(NetError::Unreachable("offline".into()));
        }
        let target = target.ok_or_else(|| NetError::Unreachable("unknown key".into()))?;
        let (here, there) = match (self.net.alive(&self.key), self.net.alive(&to.key)) {
            (Some(h), Some(t)) => (h, t),
            _ => return Err(NetError::Unreachable("offline".into())),
        };
        let (a_tx, a_rx) = mpsc::channel(16);
        let (b_tx, b_rx) = mpsc::channel(16);
        let mine = MemoryConn {
            remote: to.key,
            out: b_tx,
            inc: Arc::new(tokio::sync::Mutex::new(a_rx)),
            alive_here: here.clone(),
            alive_there: there.clone(),
            closed: Arc::default(),
        };
        let theirs = MemoryConn {
            remote: self.key,
            out: a_tx,
            inc: Arc::new(tokio::sync::Mutex::new(b_rx)),
            alive_here: there,
            alive_there: here,
            closed: Arc::default(),
        };
        target
            .send(theirs)
            .await
            .map_err(|_| NetError::Unreachable("gone".into()))?;
        Ok(mine)
    }
}

impl Transport for MemoryTransport {
    type Conn = MemoryConn;

    fn hop(&self) -> Hop {
        Hop::key(self.key)
    }

    fn learn(&self, _hop: &Hop) {}

    fn friends(&self, keys: BTreeSet<NetKey>) {
        self.net.lock().friends.insert(self.key, keys);
    }

    async fn dial(&self, to: &Hop) -> Result<MemoryConn, NetError> {
        let target = self.net.lock().incoming.get(&to.key).cloned();
        self.connect(to, target).await
    }

    async fn incoming(&self) -> Option<MemoryConn> {
        self.incoming.lock().await.recv().await
    }

    async fn dial_public(&self, to: &Hop, what: Public) -> Result<MemoryConn, NetError> {
        let target = self.net.lock().readers.get(&(to.key, what)).cloned();
        self.connect(to, target).await
    }

    async fn incoming_public(&self, what: Public) -> Option<MemoryConn> {
        self.readers.get(&what)?.lock().await.recv().await
    }

    async fn join(&self, topic: [u8; 32], _peers: Vec<Hop>) -> Result<Topic, NetError> {
        let (in_tx, in_rx) = mpsc::channel(256);
        let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(256);
        self.net
            .lock()
            .topics
            .entry(topic)
            .or_default()
            .push((self.key, in_tx));
        let net = self.net.clone();
        let me = self.key;
        n0_future::task::spawn(async move {
            while let Some(bytes) = out_rx.recv().await {
                if !net.is_online(&me) {
                    continue;
                }
                let subs: Vec<_> = net
                    .lock()
                    .topics
                    .get(&topic)
                    .map(|v| {
                        v.iter()
                            .filter(|(k, _)| *k != me)
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (k, tx) in subs {
                    if net.is_online(&k) {
                        let _ = tx
                            .send(Gossip {
                                from: me,
                                direct: true,
                                bytes: bytes.clone(),
                            })
                            .await;
                    }
                }
            }
        });
        Ok(Topic {
            send: out_tx,
            recv: in_rx,
        })
    }

    fn allow(&self, _key: NetKey, _allowed: bool) {}

    fn set_admit(&self, _admit: Admit) {}

    async fn shutdown(&self) {
        self.net.set_online(&self.key, false);
    }
}

/// The keys that subscribed to a topic (tests).
#[must_use]
pub fn subscribers(net: &MemoryNet, topic: &[u8; 32]) -> BTreeSet<NetKey> {
    net.lock()
        .topics
        .get(topic)
        .map(|v| v.iter().map(|(k, _)| *k).collect())
        .unwrap_or_default()
}
