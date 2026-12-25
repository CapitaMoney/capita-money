// SPDX-License-Identifier: AGPL-3.0-only
//! The transport on iroh (ADR 0039): QUIC with raw public keys (the
//! endpoint id is the network key of the reach card), hole punching, and
//! relays the members run themselves (rule 43, `capita-chat-relay`).
//!
//! - **No n0 services by default.** Address lookup is a memory address book
//!   filled from reach cards ([`Transport::learn`]); relays are the ones
//!   named in the configuration (our own). Nothing is published to n0's
//!   DNS. The relay sees which keys talk, when and how much – not what
//!   (everything is end-to-end encrypted by QUIC, letters a second time by
//!   the seal).
//! - **Gossip only among Capita accounts.** A hook in front of the gossip
//!   protocol lets a key in only once it showed who it is
//!   ([`crate::hello`]): before dialing out, [`Transport::set_admit`] is
//!   asked; an incoming gossip connection from a key that has not shown
//!   itself is closed right after the handshake. A key taken out
//!   ([`Transport::allow`] with `false`) loses its gossip connections.
//! - **Direct ways show addresses.** iroh tells the other side of every
//!   connection all addresses of this device as soon as the handshake is
//!   done, before anything here can look at who it is. So a phone with
//!   direct ways ([`IrohConfig::known_only`]) answers nobody it does not
//!   know: the relay names the caller, and a stranger is turned away before
//!   the handshake (ADR 0150).
//! - **Browsers:** iroh compiles to WebAssembly; there it only has the
//!   relay path (WebSocket), no UDP. The same code then runs in the web
//!   app (ADR 0039 "App side").

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::str::FromStr as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use capita_chat::reach::{Hop, MAX_ADDRS};
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::{
    presets, AfterHandshakeOutcome, BeforeConnectOutcome, Connection as IrohConnection,
    EndpointHooks, Incoming, IncomingAddr, PortmapperConfig, QuicTransportConfig, Side, VarInt,
    WeakConnectionHandle,
};
use iroh::protocol::{AcceptError, IncomingFilterOutcome, ProtocolHandler, Router};
use iroh::tls::CaTlsConfig;
use iroh::{
    Endpoint, EndpointAddr, PublicKey, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr,
};
use iroh_gossip::{Event, Gossip as IrohGossip, TopicId};
use n0_future::StreamExt as _;
use tokio::sync::mpsc;

use crate::node::lock;
use crate::transport::{
    Admit, Connection, Gossip, NetKey, Public, Reader, Topic, Transport, Writer,
};
use crate::{NetError, CHAT_ALPN, CONTENT_ALPN, FILES_ALPN, GOSSIP_ALPN, MARKET_ALPN};

/// Largest gossip message: a post (32 KiB) and room for the envelope.
pub const MAX_GOSSIP: usize = 64 * 1024;
/// Bytes on their way in one connection, sent and not yet confirmed: what a
/// reader who takes them slowly, or never, can hold of this device's memory
/// (large files, ADR 0130). Enough for 160 Mbit/s at 100 ms there and back.
const SEND_WINDOW: u64 = 2 * 1024 * 1024;
/// The other way round: bytes that came in one connection and were not read
/// yet. Without it somebody could fill the memory with what nobody asked
/// for.
const RECEIVE_WINDOW: u32 = 2 * 1024 * 1024;
/// How long the admission check before a gossip connection may take.
const ADMIT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long joining a topic waits for a first neighbour.
const JOIN_TIMEOUT: Duration = Duration::from_secs(10);
/// Close code for a gossip connection of a key that has not shown itself.
const NOT_ADMITTED: u32 = 403;
/// Close code for whoever asks for something public that is not given here.
const NOT_HERE: u32 = 404;

/// How an iroh device is set up.
#[derive(Clone, Debug, Default)]
pub struct IrohConfig {
    /// The network secret key (32 bytes). Its public half is the network
    /// key in the reach card.
    pub secret: [u8; 32],
    /// Relay URLs (own relays, rule 43). Empty: no relay at all, only
    /// direct connections (a LAN, tests).
    pub relays: Vec<String>,
    /// Where to bind the UDP sockets, at most one address per IP family
    /// (default: any port on all addresses, IPv4 and IPv6). A family not
    /// named keeps its default socket on a random port.
    pub bind: Vec<SocketAddr>,
    /// `false`: relay only, no UDP sockets (what a browser has).
    pub direct: bool,
    /// Whether [`Transport::hop`] names direct addresses. Phones: no (an IP
    /// address says where somebody is; hole punching finds the direct path
    /// through the relay anyway). Always-on hosts: yes.
    pub publish_direct: bool,
    /// Speaks only with hosts and friends named by [`Transport::host`] and
    /// [`Transport::friends`]. Phones with direct ways: yes.
    pub known_only: bool,
    /// Does not ask the home router for an open port (UPnP, NAT-PMP).
    /// Phones: it wakes them, and iPhones ask their owner about it.
    pub no_port_mapping: bool,
    /// More root certificates (DER) to trust for relays, e.g. the alpha's
    /// own CA (mini server).
    pub extra_roots: Vec<Vec<u8>>,
    /// Tests only: relay certificates are not checked.
    pub insecure_relay_tls: bool,
}

/// What may take part in gossip.
#[derive(Default)]
struct Gate {
    allowed: Mutex<BTreeSet<NetKey>>,
    denied: Mutex<BTreeSet<NetKey>>,
    admit: RwLock<Option<Admit>>,
    /// Gossip connections, to close them when a key is taken out.
    gossip: Mutex<BTreeMap<NetKey, Vec<WeakConnectionHandle>>>,
}

impl core::fmt::Debug for Gate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Gate")
    }
}

impl Gate {
    fn is_allowed(&self, key: &NetKey) -> bool {
        !lock(&self.denied).contains(key) && lock(&self.allowed).contains(key)
    }

    fn admit(&self) -> Option<Admit> {
        self.admit
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Whom a device speaks with that keeps to itself.
#[derive(Default)]
struct Known {
    only: bool,
    hosts: Mutex<BTreeSet<NetKey>>,
    friends: Mutex<BTreeSet<NetKey>>,
    /// Connections, to end those of somebody who is no friend any more.
    open: Mutex<BTreeMap<NetKey, Vec<WeakConnectionHandle>>>,
    /// A stranger was turned away.
    knock: tokio::sync::Notify,
}

impl core::fmt::Debug for Known {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Known")
    }
}

impl Known {
    /// Whom this device calls.
    fn may(&self, key: &NetKey) -> bool {
        self.may_call(key) || lock(&self.hosts).contains(key)
    }

    /// Who may call this device: hosts never need to.
    fn may_call(&self, key: &NetKey) -> bool {
        !self.only || lock(&self.friends).contains(key)
    }

    /// Before the handshake: the relay says who calls. Were that a lie, only
    /// somebody the relay works with would learn what the relay knows
    /// anyway. Who comes without a relay knows the address already; the key
    /// is looked at after the handshake.
    fn filter(&self, incoming: &Incoming) -> IncomingFilterOutcome {
        match incoming.remote_addr() {
            IncomingAddr::Relay { endpoint_id, .. } if !self.may_call(endpoint_id.as_bytes()) => {
                self.knock.notify_one();
                IncomingFilterOutcome::Reject
            }
            _ => IncomingFilterOutcome::Accept,
        }
    }

    fn note(&self, conn: &IrohConnection) {
        if self.only {
            let mut open = lock(&self.open);
            open.retain(|_, list| {
                list.retain(|w| w.upgrade().is_some_and(|c| c.close_reason().is_none()));
                !list.is_empty()
            });
            open.entry(*conn.remote_id().as_bytes())
                .or_default()
                .push(conn.weak_handle());
        }
    }

    fn befriend(&self, keys: BTreeSet<NetKey>) {
        *lock(&self.friends) = keys;
        self.part();
    }

    fn host(&self, key: NetKey, on: bool) {
        if on {
            lock(&self.hosts).insert(key);
        } else {
            lock(&self.hosts).remove(&key);
            self.part();
        }
    }

    /// Ends the connections with everybody who is neither friend nor host.
    fn part(&self) {
        let open: Vec<_> = {
            let mut open = lock(&self.open);
            let gone: Vec<NetKey> = open.keys().filter(|k| !self.may(k)).copied().collect();
            gone.iter().filter_map(|k| open.remove(k)).collect()
        };
        for conn in open
            .iter()
            .flatten()
            .filter_map(WeakConnectionHandle::upgrade)
        {
            conn.close(VarInt::from_u32(0), b"bye");
        }
    }
}

#[derive(Debug, Clone)]
struct Hooks {
    gate: Arc<Gate>,
    known: Arc<Known>,
}

impl EndpointHooks for Hooks {
    async fn before_connect<'a>(
        &'a self,
        remote: &'a EndpointAddr,
        alpn: &'a [u8],
    ) -> BeforeConnectOutcome {
        if !self.known.may(remote.id.as_bytes()) {
            return BeforeConnectOutcome::Reject;
        }
        if alpn != GOSSIP_ALPN {
            return BeforeConnectOutcome::Accept;
        }
        let key = *remote.id.as_bytes();
        if lock(&self.gate.denied).contains(&key) {
            return BeforeConnectOutcome::Reject;
        }
        if self.gate.is_allowed(&key) {
            return BeforeConnectOutcome::Accept;
        }
        let Some(admit) = self.gate.admit() else {
            return BeforeConnectOutcome::Reject;
        };
        match n0_future::time::timeout(ADMIT_TIMEOUT, admit(hop_of(remote))).await {
            Ok(true) if self.gate.is_allowed(&key) => BeforeConnectOutcome::Accept,
            _ => BeforeConnectOutcome::Reject,
        }
    }

    async fn after_handshake<'a>(&'a self, conn: &'a IrohConnection) -> AfterHandshakeOutcome {
        // Noted first: who is unfriended in between is closed by one of both.
        self.known.note(conn);
        let key = conn.remote_id();
        let fine = match conn.side() {
            Side::Client => self.known.may(key.as_bytes()),
            Side::Server => self.known.may_call(key.as_bytes()),
        };
        if !fine {
            return AfterHandshakeOutcome::Reject {
                error_code: VarInt::from_u32(NOT_ADMITTED),
                reason: b"not admitted".to_vec(),
            };
        }
        if conn.alpn() != GOSSIP_ALPN {
            return AfterHandshakeOutcome::Accept;
        }
        let key = *conn.remote_id().as_bytes();
        if self.gate.is_allowed(&key) {
            let mut map = lock(&self.gate.gossip);
            let list = map.entry(key).or_default();
            list.retain(|w| w.upgrade().is_some());
            list.push(conn.weak_handle());
            AfterHandshakeOutcome::Accept
        } else {
            AfterHandshakeOutcome::Reject {
                error_code: VarInt::from_u32(NOT_ADMITTED),
                reason: b"not admitted".to_vec(),
            }
        }
    }
}

/// Hands incoming chat connections to [`Transport::incoming`].
#[derive(Debug, Clone)]
struct ChatAccept {
    tx: mpsc::Sender<IrohConn>,
}

impl ProtocolHandler for ChatAccept {
    async fn accept(&self, connection: IrohConnection) -> Result<(), AcceptError> {
        // The handle sent on keeps the connection open; the node closes it.
        self.tx
            .send(IrohConn { conn: connection })
            .await
            .map_err(|_| AcceptError::from_err(std::io::Error::other("shut down")))
    }
}

/// Hands whoever asks for something public to
/// [`Transport::incoming_public`], once this device gives any of it.
#[derive(Debug, Clone)]
struct PublicAccept {
    tx: mpsc::Sender<IrohConn>,
    gives: Arc<AtomicBool>,
}

impl ProtocolHandler for PublicAccept {
    async fn accept(&self, connection: IrohConnection) -> Result<(), AcceptError> {
        if self.gives.load(Ordering::SeqCst) {
            // Too many at once: the reader asks somebody else.
            if let Err(e) = self.tx.try_send(IrohConn { conn: connection }) {
                e.into_inner().close();
            }
        } else {
            connection.close(VarInt::from_u32(NOT_HERE), b"none here");
        }
        Ok(())
    }
}

/// Where the askers of one [`Public`] arrive.
struct Door {
    askers: tokio::sync::Mutex<mpsc::Receiver<IrohConn>>,
    gives: Arc<AtomicBool>,
}

/// A device on iroh.
#[derive(Clone)]
pub struct IrohTransport {
    endpoint: Endpoint,
    router: Router,
    gossip: IrohGossip,
    lookup: MemoryLookup,
    incoming: Arc<tokio::sync::Mutex<mpsc::Receiver<IrohConn>>>,
    public: Arc<BTreeMap<Public, Door>>,
    gate: Arc<Gate>,
    known: Arc<Known>,
    publish_direct: bool,
}

impl core::fmt::Debug for IrohTransport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("IrohTransport")
            .field("id", &self.endpoint.id())
            .finish_non_exhaustive()
    }
}

fn hop_of(addr: &EndpointAddr) -> Hop {
    Hop {
        key: *addr.id.as_bytes(),
        relays: addr
            .relay_urls()
            .take(MAX_ADDRS)
            .map(|u| u.to_string())
            .collect(),
        direct: addr
            .ip_addrs()
            .take(MAX_ADDRS)
            .map(ToString::to_string)
            .collect(),
    }
}

fn addr_of(hop: &Hop) -> Result<EndpointAddr, NetError> {
    let id = PublicKey::from_bytes(&hop.key).map_err(|_| NetError::Malformed("network key"))?;
    let mut addrs = Vec::new();
    for r in &hop.relays {
        if let Ok(url) = RelayUrl::from_str(r) {
            addrs.push(TransportAddr::Relay(url));
        }
    }
    for d in &hop.direct {
        if let Ok(a) = d.parse::<SocketAddr>() {
            addrs.push(TransportAddr::Ip(a));
        }
    }
    Ok(EndpointAddr::from_parts(id, addrs))
}

impl IrohTransport {
    /// Binds a device: the endpoint, the chat protocol, gossip.
    ///
    /// # Errors
    /// A relay URL or root certificate is not valid; the socket cannot be
    /// bound.
    pub async fn bind(config: IrohConfig) -> Result<Self, NetError> {
        let relay_mode = if config.relays.is_empty() {
            RelayMode::Disabled
        } else {
            let urls = config
                .relays
                .iter()
                .map(|r| RelayUrl::from_str(r).map_err(|_| NetError::Malformed("relay url")))
                .collect::<Result<Vec<_>, _>>()?;
            RelayMode::Custom(urls.into_iter().collect::<RelayMap>())
        };
        Self::bind_with(config, relay_mode).await
    }

    /// Binds with a relay map made elsewhere (tests: a local relay).
    ///
    /// # Errors
    /// As [`Self::bind`].
    pub async fn bind_with(config: IrohConfig, relay_mode: RelayMode) -> Result<Self, NetError> {
        let gate = Arc::new(Gate::default());
        let known = Arc::new(Known {
            only: config.known_only,
            ..Known::default()
        });
        let lookup = MemoryLookup::new();
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::from_bytes(&config.secret))
            .alpns(vec![
                CHAT_ALPN.to_vec(),
                GOSSIP_ALPN.to_vec(),
                CONTENT_ALPN.to_vec(),
                MARKET_ALPN.to_vec(),
                FILES_ALPN.to_vec(),
            ])
            .transport_config(
                QuicTransportConfig::builder()
                    .send_window(SEND_WINDOW)
                    .receive_window(VarInt::from_u32(RECEIVE_WINDOW))
                    .build(),
            )
            .address_lookup(lookup.clone())
            .relay_mode(relay_mode)
            .hooks(Hooks {
                gate: gate.clone(),
                known: known.clone(),
            });
        if config.no_port_mapping {
            builder = builder.portmapper_config(PortmapperConfig::Disabled);
        }
        let mut tls = tls_config(&config);
        if !config.extra_roots.is_empty() {
            tls = tls.with_extra_roots(
                config
                    .extra_roots
                    .iter()
                    .map(|der| rustls_pki_types::CertificateDer::from(der.clone())),
            );
        }
        builder = builder.ca_tls_config(tls);
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        {
            builder = builder.dns_resolver(system::resolver());
        }
        // In a browser there is no UDP: the relay path is all there is.
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        if !config.direct {
            builder = builder.clear_ip_transports();
        } else {
            let v4 = config.bind.iter().filter(|a| a.is_ipv4()).count();
            if v4 > 1 || config.bind.len().saturating_sub(v4) > 1 {
                return Err(NetError::Transport(
                    "bind: at most one address per IP family".to_string(),
                ));
            }
            for addr in &config.bind {
                builder = builder
                    .bind_addr(*addr)
                    .map_err(|e| NetError::Transport(e.to_string()))?;
            }
        }
        let endpoint = builder
            .bind()
            .await
            .map_err(|e| NetError::Transport(e.to_string()))?;
        let gossip = IrohGossip::builder()
            .alpn(GOSSIP_ALPN)
            .max_message_size(MAX_GOSSIP)
            .spawn(endpoint.clone());
        let (tx, rx) = mpsc::channel(64);
        let door = known.clone();
        let mut router = Router::builder(endpoint.clone())
            .incoming_filter(Arc::new(move |incoming| door.filter(incoming)))
            .accept(CHAT_ALPN, ChatAccept { tx })
            .accept(GOSSIP_ALPN, gossip.clone());
        let mut public = BTreeMap::new();
        for what in Public::ALL {
            let (tx, askers) = mpsc::channel(16);
            let gives = Arc::new(AtomicBool::new(false));
            let accept = PublicAccept {
                tx,
                gives: gives.clone(),
            };
            router = router.accept(what.alpn(), accept);
            let askers = tokio::sync::Mutex::new(askers);
            public.insert(what, Door { askers, gives });
        }
        let router = router.spawn();
        Ok(Self {
            endpoint,
            router,
            gossip,
            lookup,
            incoming: Arc::new(tokio::sync::Mutex::new(rx)),
            public: Arc::new(public),
            gate,
            known,
            publish_direct: config.publish_direct,
        })
    }

    async fn connect(&self, to: &Hop, alpn: &[u8]) -> Result<IrohConn, NetError> {
        let addr = addr_of(to)?;
        if !addr.is_empty() {
            self.lookup.add_endpoint_info(addr.clone());
        }
        let conn = self
            .endpoint
            .connect(addr, alpn)
            .await
            .map_err(|e| NetError::Unreachable(e.to_string()))?;
        Ok(IrohConn { conn })
    }

    /// Waits until a relay is reached (or `wait` is over); answers whether
    /// it was. Without relays: at once, `true`.
    pub async fn online(&self, wait: Duration) -> bool {
        n0_future::time::timeout(wait, self.endpoint.online())
            .await
            .is_ok()
    }

    /// Waits until somebody this device does not know was turned away
    /// ([`IrohConfig::known_only`]): their letter comes to the mailbox next.
    pub async fn knocked(&self) {
        self.known.knock.notified().await;
    }

    /// The phone has another network now (Wi-Fi, mobile): Android tells only
    /// apps, not programs.
    pub async fn network_changed(&self) {
        self.endpoint.network_change().await;
    }

    /// The iroh endpoint (tests, diagnostics).
    #[must_use]
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

#[cfg(any(test, feature = "test-utils"))]
fn tls_config(config: &IrohConfig) -> CaTlsConfig {
    if config.insecure_relay_tls {
        CaTlsConfig::insecure_skip_verify()
    } else {
        CaTlsConfig::default()
    }
}

#[cfg(not(any(test, feature = "test-utils")))]
fn tls_config(config: &IrohConfig) -> CaTlsConfig {
    if config.insecure_relay_tls {
        tracing::warn!(
            "insecure_relay_tls needs the test-utils feature; relay certificates are checked"
        );
    }
    CaTlsConfig::default()
}

/// A connection on iroh.
#[derive(Clone, Debug)]
pub struct IrohConn {
    conn: IrohConnection,
}

impl IrohConn {
    /// The iroh connection (tests, diagnostics).
    #[must_use]
    pub fn inner(&self) -> &IrohConnection {
        &self.conn
    }
}

impl Connection for IrohConn {
    fn remote(&self) -> NetKey {
        *self.conn.remote_id().as_bytes()
    }

    async fn open(&self) -> Result<(Writer, Reader), NetError> {
        let (w, r) = self.conn.open_bi().await.map_err(|_| NetError::Closed)?;
        Ok((Box::new(w), Box::new(r)))
    }

    async fn accept(&self) -> Result<(Writer, Reader), NetError> {
        let (w, r) = self.conn.accept_bi().await.map_err(|_| NetError::Closed)?;
        Ok((Box::new(w), Box::new(r)))
    }

    fn is_closed(&self) -> bool {
        self.conn.close_reason().is_some()
    }

    fn close(&self) {
        self.conn.close(VarInt::from_u32(0), b"bye");
    }

    fn relayed(&self) -> Option<bool> {
        let paths = self.conn.paths();
        let selected = paths.iter().find(|p| p.is_selected());
        // None chosen yet: not direct so far.
        Some(selected.is_none_or(|p| p.is_relay()))
    }
}

impl Transport for IrohTransport {
    type Conn = IrohConn;

    fn hop(&self) -> Hop {
        let mut hop = hop_of(&self.endpoint.addr());
        if !self.publish_direct {
            hop.direct.clear();
        }
        hop
    }

    fn learn(&self, hop: &Hop) {
        if let Ok(addr) = addr_of(hop) {
            if !addr.is_empty() {
                self.lookup.add_endpoint_info(addr);
            }
        }
    }

    async fn dial(&self, to: &Hop) -> Result<IrohConn, NetError> {
        self.connect(to, CHAT_ALPN).await
    }

    async fn dial_public(&self, to: &Hop, what: Public) -> Result<IrohConn, NetError> {
        self.connect(to, what.alpn()).await
    }

    async fn incoming_public(&self, what: Public) -> Option<IrohConn> {
        let door = self.public.get(&what)?;
        door.gives.store(true, Ordering::SeqCst);
        door.askers.lock().await.recv().await
    }

    async fn incoming(&self) -> Option<IrohConn> {
        self.incoming.lock().await.recv().await
    }

    async fn join(&self, topic: [u8; 32], peers: Vec<Hop>) -> Result<Topic, NetError> {
        let mut ids = Vec::with_capacity(peers.len());
        for p in &peers {
            self.learn(p);
            if p.key != *self.endpoint.id().as_bytes() {
                ids.push(
                    PublicKey::from_bytes(&p.key)
                        .map_err(|_| NetError::Malformed("network key"))?,
                );
            }
        }
        let mut sub = self
            .gossip
            .subscribe(TopicId::from_bytes(topic), ids.clone())
            .await
            .map_err(|e| NetError::Transport(e.to_string()))?;
        if !ids.is_empty()
            && n0_future::time::timeout(JOIN_TIMEOUT, sub.joined())
                .await
                .is_err()
        {
            tracing::debug!("no gossip neighbour yet; staying subscribed");
        }
        let (sender, mut receiver) = sub.split();
        let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(256);
        let (in_tx, in_rx) = mpsc::channel(256);
        n0_future::task::spawn(async move {
            while let Some(bytes) = out_rx.recv().await {
                if let Err(e) = sender.broadcast(bytes.into()).await {
                    tracing::debug!("gossip broadcast failed: {e}");
                    break;
                }
            }
        });
        n0_future::task::spawn(async move {
            loop {
                // Ends when the follower lets go (unfollow): the topic is
                // left at once, not at the next message.
                let event = tokio::select! {
                    () = in_tx.closed() => break,
                    event = receiver.next() => event,
                };
                let Some(event) = event else { break };
                match event {
                    Ok(Event::Received(m)) => {
                        let g = Gossip {
                            from: *m.delivered_from.as_bytes(),
                            direct: m.scope.is_direct(),
                            bytes: m.content.to_vec(),
                        };
                        if in_tx.send(g).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::debug!("gossip topic ended: {e}");
                        break;
                    }
                }
            }
        });
        Ok(Topic {
            send: out_tx,
            recv: in_rx,
        })
    }

    fn allow(&self, key: NetKey, allowed: bool) {
        if allowed {
            if !lock(&self.gate.denied).contains(&key) {
                lock(&self.gate.allowed).insert(key);
            }
        } else {
            lock(&self.gate.allowed).remove(&key);
            lock(&self.gate.denied).insert(key);
            let handles = lock(&self.gate.gossip).remove(&key).unwrap_or_default();
            for h in handles {
                if let Some(c) = h.upgrade() {
                    c.close(VarInt::from_u32(NOT_ADMITTED), b"taken out");
                }
            }
        }
    }

    fn host(&self, key: NetKey, on: bool) {
        self.known.host(key, on);
    }

    fn reserved(&self) -> bool {
        self.known.only
    }

    fn friends(&self, keys: BTreeSet<NetKey>) {
        self.known.befriend(keys);
    }

    fn set_admit(&self, admit: Admit) {
        *self
            .gate
            .admit
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(admit);
    }

    async fn shutdown(&self) {
        if let Err(e) = self.router.shutdown().await {
            tracing::debug!("router shutdown: {e}");
        }
        self.endpoint.close().await;
    }
}

/// Host names of relays through the operating system's resolver
/// (`getaddrinfo`), as every other program on the device: `/etc/hosts`,
/// mDNS names of the home network (`talerserver.local`), VPNs, the
/// router's names. iroh's own resolver reads only the name servers of
/// `/etc/resolv.conf` and would miss them. Answers `0.0.0.0` / `::` (some
/// routers give them for names they do not know) are dropped. TXT records
/// are not used (no DNS address lookup, ADR 0039) and not answered: iroh's
/// own resolver would want Android's Java side for its settings.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod system {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use iroh::dns::{BoxIter, DnsError, DnsResolver, Resolver, TxtRecordData};
    use n0_future::boxed::BoxFuture;

    #[derive(Debug, Clone)]
    struct System;

    pub(super) fn resolver() -> DnsResolver {
        DnsResolver::custom(System)
    }

    async fn addrs(host: String) -> Result<Vec<IpAddr>, DnsError> {
        let found = tokio::net::lookup_host((host.as_str(), 0))
            .await
            .map_err(|e| DnsError::from(n0_error::AnyError::from_std(e)))?;
        let mut ips: Vec<IpAddr> = Vec::new();
        for ip in found.map(|a| a.ip()) {
            if !ip.is_unspecified() && !ips.contains(&ip) {
                ips.push(ip);
            }
        }
        Ok(ips)
    }

    fn none(host: &str) -> DnsError {
        DnsError::from(n0_error::AnyError::from_std(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no address for {host}"),
        )))
    }

    impl Resolver for System {
        fn lookup_ipv4(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv4Addr>, DnsError>> {
            Box::pin(async move {
                let v4: Vec<Ipv4Addr> = addrs(host.clone())
                    .await?
                    .into_iter()
                    .filter_map(|ip| match ip {
                        IpAddr::V4(a) => Some(a),
                        IpAddr::V6(_) => None,
                    })
                    .collect();
                if v4.is_empty() {
                    return Err(none(&host));
                }
                let it: BoxIter<Ipv4Addr> = Box::new(v4.into_iter());
                Ok(it)
            })
        }

        fn lookup_ipv6(&self, host: String) -> BoxFuture<Result<BoxIter<Ipv6Addr>, DnsError>> {
            Box::pin(async move {
                let v6: Vec<Ipv6Addr> = addrs(host.clone())
                    .await?
                    .into_iter()
                    .filter_map(|ip| match ip {
                        IpAddr::V6(a) => Some(a),
                        IpAddr::V4(_) => None,
                    })
                    .collect();
                if v6.is_empty() {
                    return Err(none(&host));
                }
                let it: BoxIter<Ipv6Addr> = Box::new(v6.into_iter());
                Ok(it)
            })
        }

        fn lookup_txt(&self, host: String) -> BoxFuture<Result<BoxIter<TxtRecordData>, DnsError>> {
            Box::pin(async move { Err(none(&host)) })
        }

        fn clear_cache(&self) {}

        fn reset(&self) -> Box<dyn Resolver> {
            Box::new(self.clone())
        }
    }

    #[cfg(test)]
    mod tests {
        #![allow(clippy::unwrap_used, clippy::expect_used)]
        use std::time::Duration;

        use super::*;

        #[tokio::test]
        async fn localhost_through_the_system() {
            let r = resolver();
            let v4: Vec<IpAddr> = r
                .lookup_ipv4("localhost", Duration::from_secs(5))
                .await
                .expect("localhost resolves")
                .collect();
            assert!(v4.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST)), "{v4:?}");
            assert!(r
                .lookup_ipv4("no-such-host.invalid", Duration::from_secs(5))
                .await
                .is_err());
        }
    }
}
