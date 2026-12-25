// SPDX-License-Identifier: AGPL-3.0-only
//! Does what the page asks: one word after the other, what takes time in
//! tasks of its own.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use capita_chat::reach::Hop;
use capita_chat_net::bridge::streams::{Leaving, Streams, MAX_STREAMS};
use capita_chat_net::bridge::{Counter, Frame, MAX_DATA, PHONES};
use capita_chat_net::iroh_net::{IrohConfig, IrohConn, IrohTransport};
use capita_chat_net::transport::{Reader, Writer};
use capita_chat_net::{Connection as _, NetError, NetKey, Transport as _};
use n0_future::StreamExt as _;
use tokio::io::{AsyncWriteExt as _, BufReader};
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::Instant;

use crate::files::Files;
use crate::{Setup, Word};

/// How long to wait for a relay when going on the network.
const RELAY: Duration = Duration::from_secs(8);
/// Most connections at a time.
const MAX_CONNS: usize = 256;
/// Of them, begun by others: the page always has room for its own.
const CALLED: usize = MAX_CONNS / 2;
/// Most connections somebody else may have to this phone.
const PER_CALLER: usize = 4;
/// Most streams others may have open here, all together and on one
/// connection. Whoever has more waits.
const ASKED: usize = MAX_STREAMS / 2;
const PER_CONN: usize = 32;
/// What the page wrote last still goes out for this long after it left.
const LAST: Duration = Duration::from_secs(3);

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

const fn bad(what: &'static str) -> NetError {
    NetError::Malformed(what)
}

/// A connection, or somebody being called.
enum Conn {
    Dialing(AbortHandle),
    Open(IrohConn),
}

/// What the tasks share.
struct Shared {
    out: mpsc::UnboundedSender<Frame>,
    streams: Arc<Streams>,
    conns: Mutex<BTreeMap<u32, Conn>>,
    ids: AtomicU32,
    asked: Arc<Semaphore>,
}

impl Shared {
    fn say(&self, frame: Frame) {
        let _ = self.out.send(frame);
    }

    fn fresh(&self) -> u32 {
        self.ids.fetch_add(1, Ordering::SeqCst) | PHONES
    }

    /// A connection is over; the page hears of it once.
    fn over(&self, id: u32) {
        let gone = lock(&self.conns).remove(&id);
        self.streams.broken(Some(id));
        match gone {
            Some(Conn::Dialing(task)) => task.abort(),
            Some(Conn::Open(conn)) => conn.close(),
            None => return,
        }
        self.say(Frame::Closed { conn: id });
    }

    /// Follows a connection until it is over: its way, and the streams the
    /// other side opens.
    async fn follow(self: Arc<Self>, id: u32, conn: IrohConn) {
        let way = async {
            let mut before = conn.relayed();
            let mut paths = conn.inner().paths_stream();
            while paths.next().await.is_some() {
                let now = conn.relayed();
                if now != before {
                    before = now;
                    self.say(Frame::Path {
                        conn: id,
                        relayed: now.unwrap_or(true),
                    });
                }
            }
        };
        let streams = async {
            let here = Arc::new(Semaphore::new(PER_CONN));
            loop {
                let Ok(mine) = here.clone().acquire_owned().await else {
                    break;
                };
                let Ok((w, r)) = conn.accept().await else {
                    break;
                };
                // Too many of all: this one is dropped, which they see.
                let Ok(one) = self.asked.clone().try_acquire_owned() else {
                    continue;
                };
                let stream = self.fresh();
                let first = Frame::Stream { conn: id, stream };
                if let Ok(pair) = self.streams.open(id, stream, Some(first)) {
                    let leaving = pair.leaving();
                    let (bw, br) = pair.take(None);
                    tokio::spawn(async move {
                        carry(w, r, bw, br, leaving).await;
                        drop((mine, one));
                    });
                }
            }
        };
        tokio::join!(way, streams);
        self.over(id);
    }
}

/// Carries a stream of the network and its likeness on the bridge into each
/// other, each way until it ends or breaks, and no longer than the page has
/// use for it.
async fn carry(w: Writer, r: Reader, bw: Writer, br: Reader, mut leaving: Leaving) {
    async fn one(from: Reader, mut to: Writer) {
        let mut from = BufReader::with_capacity(MAX_DATA, from);
        if tokio::io::copy_buf(&mut from, &mut to).await.is_ok() {
            let _ = to.shutdown().await;
        }
    }
    let out = tokio::spawn(one(br, w));
    let stop = out.abort_handle();
    tokio::select! {
        _ = async { tokio::join!(one(r, bw), out) } => {}
        () = async {
            leaving.left().await;
            tokio::time::sleep(LAST).await;
        } => stop.abort(),
    }
}

/// The chat's network.
struct Chat {
    net: u32,
    transport: IrohTransport,
    tasks: Vec<JoinHandle<()>>,
}

impl Chat {
    async fn open(
        shared: &Arc<Shared>,
        network: &IrohConfig,
        net: u32,
        secret: [u8; 32],
        relays: Vec<String>,
    ) -> Result<Self, NetError> {
        let transport = IrohTransport::bind(IrohConfig {
            secret,
            relays: relays.clone(),
            direct: true,
            publish_direct: false,
            known_only: true,
            no_port_mapping: true,
            ..network.clone()
        })
        .await?;
        let mut tasks = Vec::new();
        let (t, all) = (transport.clone(), shared.clone());
        tasks.push(tokio::spawn(async move {
            t.online(RELAY).await;
            // Where this phone waits: at the relays it was given, also when
            // none was reached yet.
            let mut hop = t.hop();
            if hop.relays.is_empty() {
                hop.relays = relays;
            }
            all.say(Frame::Opened { net, hop });
        }));
        let (t, all) = (transport.clone(), shared.clone());
        tasks.push(tokio::spawn(async move {
            while let Some(conn) = t.incoming().await {
                let id = all.fresh();
                {
                    let mut conns = lock(&all.conns);
                    let (mut called, mut theirs) = (0_usize, 0_usize);
                    for (n, c) in conns.iter() {
                        if let (true, Conn::Open(c)) = (n & PHONES != 0, c) {
                            called = called.saturating_add(1);
                            theirs =
                                theirs.saturating_add(usize::from(c.remote() == conn.remote()));
                        }
                    }
                    if called >= CALLED || theirs >= PER_CALLER {
                        conn.close();
                        continue;
                    }
                    conns.insert(id, Conn::Open(conn.clone()));
                }
                all.say(Frame::Incoming {
                    net,
                    conn: id,
                    key: conn.remote(),
                    relayed: conn.relayed().unwrap_or(true),
                });
                tokio::spawn(all.clone().follow(id, conn));
            }
        }));
        let (t, all) = (transport.clone(), shared.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                t.knocked().await;
                all.say(Frame::Knock { net });
            }
        }));
        Ok(Self {
            net,
            transport,
            tasks,
        })
    }

    async fn shut(self, shared: &Shared) {
        self.tasks.iter().for_each(JoinHandle::abort);
        let all: Vec<u32> = lock(&shared.conns).keys().copied().collect();
        all.into_iter().for_each(|id| shared.over(id));
        self.transport.shutdown().await;
        shared.say(Frame::Shut { net: self.net });
    }
}

struct Desk {
    shared: Arc<Shared>,
    network: IrohConfig,
    counter: Counter,
    chat: Option<Chat>,
    files: Files,
}

impl Desk {
    /// The network the page speaks of. One that is over: it hears so again.
    fn chat(&self, net: u32) -> Option<&IrohTransport> {
        let chat = self.chat.as_ref().filter(|c| c.net == net);
        if chat.is_none() {
            self.shared.say(Frame::Shut { net });
        }
        chat.map(|c| &c.transport)
    }

    async fn shut(&mut self) {
        if let Some(chat) = self.chat.take() {
            chat.shut(&self.shared).await;
        }
    }

    async fn heard(&mut self, frame: Frame) -> Result<(), NetError> {
        match frame {
            Frame::Alive => self.shared.say(Frame::Alive),
            Frame::Open {
                net,
                secret,
                relays,
            } => {
                // One at a time: a relay knows only one place for a key.
                self.shut().await;
                match Chat::open(&self.shared, &self.network, net, secret.0, relays).await {
                    Ok(chat) => self.chat = Some(chat),
                    Err(e) => {
                        tracing::warn!("no network: {e}");
                        self.shared.say(Frame::Shut { net });
                    }
                }
            }
            Frame::Shut { net } => {
                if self.chat.as_ref().is_some_and(|c| c.net == net) {
                    self.shut().await;
                }
            }
            Frame::Friends { net, keys } => {
                if let Some(t) = self.chat(net) {
                    t.friends(keys.into_iter().collect());
                }
            }
            Frame::Host { net, key, on } => {
                if let Some(t) = self.chat(net) {
                    t.host(key, on);
                }
            }
            Frame::Learn { net, hop } => {
                if let Some(t) = self.chat(net) {
                    t.learn(&hop);
                }
            }
            Frame::Dial { net, conn, hop } => self.dial(net, conn, hop)?,
            Frame::Closed { conn } => self.shared.over(conn),
            Frame::Stream { conn, stream } => self.stream(conn, stream)?,
            Frame::PassOn { on, hosts } => self.files.want(on, hosts),
            Frame::Load { id, bytes, hosts } => self.files.load(id, bytes, hosts),
            Frame::Credit { .. } | Frame::Data { .. } | Frame::End { .. } | Frame::Stop { .. } => {
                self.shared.streams.heard(frame)?;
            }
            Frame::State { .. }
            | Frame::Opened { .. }
            | Frame::Knock { .. }
            | Frame::Connected { .. }
            | Frame::Incoming { .. }
            | Frame::Path { .. }
            | Frame::Loaded { .. } => return Err(bad("a word only the phone says")),
        }
        Ok(())
    }

    fn dial(&self, net: u32, id: u32, hop: Hop) -> Result<(), NetError> {
        let Some(t) = self.chat(net) else {
            return Ok(());
        };
        let (t, all) = (t.clone(), self.shared.clone());
        let mut conns = lock(&self.shared.conns);
        if id & PHONES != 0 || conns.contains_key(&id) {
            return Err(bad("number of a connection"));
        }
        if conns.len() >= MAX_CONNS {
            self.shared.say(Frame::Closed { conn: id });
            return Ok(());
        }
        // The task waits for the lock before it changes anything.
        let task = tokio::spawn(async move {
            match t.dial(&hop).await {
                Ok(conn) => {
                    {
                        let mut conns = lock(&all.conns);
                        // Given up meanwhile.
                        let Some(here) = conns.get_mut(&id) else {
                            conn.close();
                            return;
                        };
                        *here = Conn::Open(conn.clone());
                    }
                    all.say(Frame::Connected {
                        conn: id,
                        relayed: conn.relayed().unwrap_or(true),
                    });
                    tokio::spawn(all.clone().follow(id, conn));
                }
                Err(e) => {
                    tracing::debug!("not reached: {e}");
                    all.over(id);
                }
            }
        });
        conns.insert(id, Conn::Dialing(task.abort_handle()));
        Ok(())
    }

    fn stream(&self, id: u32, stream: u32) -> Result<(), NetError> {
        if stream & PHONES != 0 {
            return Err(bad("number of a stream"));
        }
        let conn = match lock(&self.shared.conns).get(&id) {
            Some(Conn::Open(conn)) => conn.clone(),
            Some(Conn::Dialing(_)) => return Err(bad("a stream before the connection")),
            // Closed while the word was on its way; the page hears of it.
            None => return Ok(()),
        };
        let all = &self.shared;
        let Ok(pair) = all.streams.open(id, stream, None) else {
            // Too many: the page reads the end of a stream that never was.
            all.say(Frame::End { stream });
            all.say(Frame::Stop { stream });
            return Ok(());
        };
        tokio::spawn(async move {
            let mut leaving = pair.leaving();
            let open = tokio::select! {
                biased;
                open = conn.open() => open,
                () = leaving.left() => return,
            };
            if let Ok((w, r)) = open {
                let (bw, br) = pair.take(None);
                carry(w, r, bw, br, leaving).await;
            }
        });
        Ok(())
    }
}

/// Runs until the line is closed or the page says something that does not
/// hold.
pub(crate) async fn run(
    mut words: mpsc::Receiver<Word>,
    out: mpsc::UnboundedSender<Frame>,
    mut closing: watch::Receiver<bool>,
    setup: Setup,
) {
    let mut desk = Desk {
        shared: Arc::new(Shared {
            streams: Streams::new(out.clone()),
            out: out.clone(),
            conns: Mutex::new(BTreeMap::new()),
            ids: AtomicU32::new(1),
            asked: Arc::new(Semaphore::new(ASKED)),
        }),
        counter: Counter::default(),
        chat: None,
        files: Files::new(out, setup.dir, setup.network.clone()),
        network: setup.network,
    };
    let mut last = Instant::now();
    let mut there = true;
    loop {
        let quiet = last.checked_add(setup.silence).unwrap_or_else(Instant::now);
        let word = tokio::select! {
            biased;
            () = async { let _ = closing.wait_for(|c| *c).await; } => break,
            word = words.recv() => word,
            () = tokio::time::sleep_until(quiet), if there => {
                there = false;
                desk.files.page(false);
                desk.shut().await;
                continue;
            }
        };
        match word {
            Some(Word::Batch(batch)) => {
                last = Instant::now();
                if !there {
                    there = true;
                    desk.files.page(true);
                }
                let frames = match desk.counter.read(&batch) {
                    Ok(frames) => frames,
                    Err(e) => {
                        tracing::warn!("the page does not speak as it should: {e}");
                        break;
                    }
                };
                let mut all = Ok(());
                for frame in frames {
                    all = desk.heard(frame).await;
                    if all.is_err() {
                        break;
                    }
                }
                if let Err(e) = all {
                    tracing::warn!("the page does not speak as it should: {e}");
                    break;
                }
            }
            Some(Word::State { wifi, power }) => desk.files.state(wifi, power),
            Some(Word::Changed) => {
                if let Some(chat) = &desk.chat {
                    chat.transport.network_changed().await;
                }
                desk.files.changed().await;
            }
            None => break,
        }
    }
    desk.files.close().await;
    desk.shut().await;
}

/// A fresh network key, for one use.
pub(crate) fn fresh_secret() -> Result<NetKey, NetError> {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).map_err(|e| NetError::Transport(e.to_string()))?;
    Ok(secret)
}
