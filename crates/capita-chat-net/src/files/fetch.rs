// SPDX-License-Identifier: AGPL-3.0-only
//! Getting a file, from as many places as have it, and giving one to a
//! host.
//!
//! Nothing that arrived is asked for twice: [`fetch`] begins with what the
//! store holds, so going on after an interruption is calling it again. A
//! place that sends anything false is left for good.

use std::collections::BTreeMap;
use std::future::Future;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::codec::{put_short, Reader as Bytes};
use capita_chat::reach::Hop;
use n0_future::task::JoinSet;
use n0_future::time::{sleep, timeout, Instant};

use super::serve::{
    aside, is_direct, ASK_HELD, ASK_LIST, ASK_PIECES, ASK_SHARED, HAVE, HAVE_NOT, MAX_HOP,
    MAX_SHARED, NAMED, PUT_LIST, PUT_PIECE, PUT_SHARED,
};
use super::store::{good_piece, FileStore};
use super::{FileId, Held, PieceList, MAX_LIST, MAX_PIECES, PIECE};
use crate::node::lock;
use crate::transport::{finish, read_frame, write_frame, Connection, Public, Reader, Transport};
use crate::{NetError, NetKey, Refusal};

/// How long a device waits for a connection.
const DIAL_TIME: Duration = Duration::from_secs(15);
/// How long it waits for an answer or the next piece: longer than the other
/// side may take, and its queue.
const ANSWER_TIME: Duration = Duration::from_secs(90);
/// Pieces asked of a host at once (8 MiB).
const HOST_RUN: u32 = 32;
/// Pieces asked of a device at once: it may go any moment.
const DEVICE_RUN: u32 = 4;
/// Devices asked at the same time.
const DEVICES: usize = 4;
/// While devices deliver, the host is left alone; it is asked again once
/// they have been silent this long.
const PATIENCE: Duration = Duration::from_secs(2);
/// A piece asked of somebody this long ago is asked of somebody else too.
const SLOW: Duration = Duration::from_secs(5);
/// When only devices are left and none delivered this long, it is over.
const GIVE_UP: Duration = Duration::from_secs(30);
/// How often it is looked whether anything can be done.
const TICK: Duration = Duration::from_millis(200);

/// A device or host that is being asked for files.
#[derive(Debug)]
pub struct Asking<C> {
    conn: C,
}

/// The first byte of an answer, and the rest.
fn read_answer(mut frame: Vec<u8>) -> Result<Option<Vec<u8>>, NetError> {
    match frame.first() {
        Some(&HAVE) => {
            frame.remove(0);
            Ok(Some(frame))
        }
        Some(&HAVE_NOT) => Ok(None),
        Some(_) => {
            let why = frame.get(1).copied().unwrap_or_default();
            Err(NetError::Refused(Refusal::from_byte(why)))
        }
        None => Err(NetError::Malformed("answer")),
    }
}

async fn next(r: &mut Reader, most: usize) -> Result<Option<Vec<u8>>, NetError> {
    let frame = timeout(ANSWER_TIME, read_frame(r, most.max(1).saturating_add(1)))
        .await
        .map_err(|_| NetError::Timeout)??;
    read_answer(frame)
}

fn question(kind: u8, id: &FileId, numbers: &[u32]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(id);
    for n in numbers {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out
}

impl<C: Connection> Asking<C> {
    /// Reaches `peer` for its files.
    ///
    /// # Errors
    /// It is not there, or gives none.
    pub async fn from<T: Transport<Conn = C>>(transport: &T, peer: &Hop) -> Result<Self, NetError> {
        let conn = timeout(DIAL_TIME, transport.dial_public(peer, Public::Files))
            .await
            .map_err(|_| NetError::Timeout)??;
        Ok(Self { conn })
    }

    /// Ends the connection.
    pub fn close(&self) {
        self.conn.close();
    }

    /// Asks; the answer is read from what comes back.
    async fn ask(&self, question: &[u8], body: Option<&[u8]>) -> Result<Reader, NetError> {
        let sent = async {
            let (mut w, r) = self.conn.open().await?;
            write_frame(&mut w, question).await?;
            if let Some(body) = body {
                // A refusal comes before the body is read: what counts is
                // the answer.
                let _ = write_frame(&mut w, body).await;
            }
            finish(&mut w).await;
            Ok(r)
        };
        timeout(ANSWER_TIME, sent)
            .await
            .map_err(|_| NetError::Timeout)?
    }

    /// The list of a file, checked; nothing if it does not have it.
    ///
    /// # Errors
    /// It stopped answering, or sent another one.
    pub async fn list(&self, id: &FileId) -> Result<Option<PieceList>, NetError> {
        let mut r = self.ask(&question(ASK_LIST, id, &[]), None).await?;
        let bytes = next(&mut r, MAX_LIST).await?;
        bytes.map(|b| PieceList::named(id, &b)).transpose()
    }

    /// Which pieces of a file it has.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn held(&self, id: &FileId, list: &PieceList) -> Result<Held, NetError> {
        let mut r = self.ask(&question(ASK_HELD, id, &[]), None).await?;
        match next(&mut r, MAX_PIECES / 8).await? {
            Some(bytes) => Held::from_bytes(list.count(), &bytes),
            None => Ok(Held::none(list.count())),
        }
    }

    /// Pieces from `first` on, at most `count`: each is checked and handed
    /// to `take`. Answers how many came.
    ///
    /// # Errors
    /// It stopped answering or sent something else, or `take` failed.
    pub async fn pieces<F: Future<Output = Result<(), NetError>>>(
        &self,
        id: &FileId,
        list: &PieceList,
        first: u32,
        count: u32,
        mut take: impl FnMut(u32, Vec<u8>) -> F,
    ) -> Result<u32, NetError> {
        let ask = question(ASK_PIECES, id, &[first, count]);
        let mut r = self.ask(&ask, None).await?;
        let mut came = 0u32;
        while came < count {
            let Some(bytes) = next(&mut r, PIECE).await? else {
                break;
            };
            let index = first.saturating_add(came);
            if !list.holds(index, &bytes) {
                return Err(NetError::Malformed("another piece"));
            }
            take(index, bytes).await?;
            came = came.saturating_add(1);
        }
        Ok(came)
    }

    /// Gives a file it wants to keep: the list, then the pieces it has not.
    /// After an interruption, call it again.
    ///
    /// # Errors
    /// It does not want the file, has no room, or stopped answering; or a
    /// piece is missing here.
    pub async fn give<S: FileStore>(&self, store: &Arc<S>, id: &FileId) -> Result<(), NetError> {
        let (from, id) = (store.clone(), *id);
        let missing = NetError::Transport("the file is not here".into());
        let list = aside(move || from.list(&id)).await?.ok_or(missing)?;
        let ask = question(PUT_LIST, &id, &[]);
        let mut r = self.ask(&ask, Some(&list.to_bytes())).await?;
        let bytes = next(&mut r, MAX_PIECES / 8).await?.unwrap_or_default();
        let there = Held::from_bytes(list.count(), &bytes)?;
        let list = Arc::new(list);
        for index in there.missing() {
            let (from, known) = (store.clone(), list.clone());
            let piece = aside(move || good_piece(&*from, &id, &known, index)).await?;
            let missing = || NetError::Transport("a piece is not here".into());
            let piece = piece.ok_or_else(missing)?;
            let ask = question(PUT_PIECE, &id, &[index]);
            let mut r = self.ask(&ask, Some(&piece)).await?;
            next(&mut r, 0).await?;
        }
        Ok(())
    }

    /// Tells a host that this device passes these files on, reached through
    /// `relays`.
    ///
    /// # Errors
    /// It stopped answering, or names nobody.
    pub async fn tell_shared(&self, relays: &[String], ids: &[FileId]) -> Result<(), NetError> {
        let relays = relays.get(..relays.len().min(2)).unwrap_or_default();
        let mut body = vec![u8::try_from(relays.len()).unwrap_or(0)];
        for url in relays {
            put_short(&mut body, url.as_bytes(), "relay")?;
        }
        body.extend(ids.iter().take(MAX_SHARED).flatten());
        let mut r = self.ask(&[PUT_SHARED], Some(&body)).await?;
        next(&mut r, 0).await.map(|_| ())
    }

    /// Some devices that pass a file on.
    ///
    /// # Errors
    /// It stopped answering, or sent something else.
    pub async fn sharers(&self, id: &FileId) -> Result<Vec<Hop>, NetError> {
        let mut r = self.ask(&question(ASK_SHARED, id, &[]), None).await?;
        let most = MAX_HOP.saturating_add(4).saturating_mul(NAMED);
        let bytes = next(&mut r, most).await?.unwrap_or_default();
        let mut r = Bytes::new(&bytes);
        let mut out = Vec::new();
        while r.remaining() > 0 && out.len() < NAMED {
            out.push(Hop::from_bytes(r.long("device")?)?);
        }
        Ok(out)
    }
}

/// Where a file came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Came {
    /// Pieces from hosts.
    pub from_hosts: u32,
    /// Pieces from other devices.
    pub from_devices: u32,
}

/// A piece that is missing: how many are asked for it, and since when.
#[derive(Clone, Copy, Debug, Default)]
struct Missing {
    asked: u8,
    since: Option<Instant>,
}

/// What somebody can do next.
enum Next {
    /// Ask for these: the first piece, and how many.
    Ask(u32, u32),
    /// Everything they have is being brought by others.
    Wait,
    /// They have nothing that is missing.
    Nothing,
}

/// What is still to be had, and who is at it.
struct Plan {
    missing: BTreeMap<u32, Missing>,
    came: Came,
    /// When a device last delivered.
    device_at: Option<Instant>,
    /// Devices still asked.
    devices: usize,
}

impl Plan {
    /// The next pieces in a row, the earliest first (a song plays from its
    /// beginning): those nobody is asked for, or somebody slow.
    fn next(&mut self, held: &Held, most: u32) -> Next {
        let free = |m: &Missing| m.asked == 0 || m.since.is_none_or(|at| at.elapsed() > SLOW);
        let mut there = self
            .missing
            .iter()
            .filter(|(i, _)| held.has(**i))
            .peekable();
        if there.peek().is_none() {
            return Next::Nothing;
        }
        let Some(first) = there.find(|(_, m)| free(m)).map(|(i, _)| *i) else {
            return Next::Wait;
        };
        let mut count = 0u32;
        for index in first..first.saturating_add(most) {
            match self.missing.get_mut(&index) {
                Some(m) if free(m) && held.has(index) => {
                    m.asked = m.asked.saturating_add(1);
                    m.since = Some(Instant::now());
                }
                _ => break,
            }
            count = count.saturating_add(1);
        }
        Next::Ask(first, count)
    }

    fn give_back(&mut self, run: Range<u32>) {
        for (_, m) in self.missing.range_mut(run) {
            m.asked = m.asked.saturating_sub(1);
        }
    }

    fn arrived(&mut self, index: u32, device: bool) {
        if self.missing.remove(&index).is_none() {
            return;
        }
        let count = match device {
            true => {
                self.device_at = Some(Instant::now());
                &mut self.came.from_devices
            }
            false => &mut self.came.from_hosts,
        };
        *count = count.saturating_add(1);
    }

    fn devices_deliver(&self) -> bool {
        self.devices > 0 && self.device_at.is_some_and(|at| at.elapsed() < PATIENCE)
    }
}

struct Job<S> {
    id: FileId,
    list: PieceList,
    store: Arc<S>,
    plan: Mutex<Plan>,
}

impl<S: FileStore> Job<S> {
    fn done(&self) -> bool {
        lock(&self.plan).missing.is_empty()
    }

    /// Asks one place for one run.
    async fn run<C: Connection>(
        &self,
        from: &Asking<C>,
        held: &mut Held,
        most: u32,
    ) -> Result<Next, NetError> {
        let next = lock(&self.plan).next(held, most);
        let Next::Ask(first, count) = next else {
            return Ok(next);
        };
        let device = most == DEVICE_RUN;
        let came = from
            .pieces(
                &self.id,
                &self.list,
                first,
                count,
                |index, bytes| async move {
                    let (store, id) = (self.store.clone(), self.id);
                    aside(move || store.put(&id, index, &bytes))
                        .await?
                        .map_err(|e| NetError::Transport(e.to_string()))?;
                    lock(&self.plan).arrived(index, device);
                    Ok(())
                },
            )
            .await;
        lock(&self.plan).give_back(first..first.saturating_add(count));
        let came = came?;
        if came < count {
            // It does not have the next one after all.
            held.set(first.saturating_add(came), false);
        }
        Ok(next)
    }

    /// Takes pieces from one host until none is missing, or it has none of
    /// the missing ones.
    async fn ask_host<T: Transport>(&self, transport: &T, host: &Hop) -> Result<(), NetError> {
        let from = Asking::from(transport, host).await?;
        let mut held = from.held(&self.id, &self.list).await?;
        while !self.done() {
            if lock(&self.plan).devices_deliver() {
                sleep(TICK).await;
                continue;
            }
            match self.run(&from, &mut held, HOST_RUN).await? {
                Next::Ask(..) => {}
                Next::Wait => sleep(TICK).await,
                Next::Nothing => break,
            }
        }
        from.close();
        Ok(())
    }

    /// The hosts one after the other; one that breaks off after it brought
    /// something is asked again.
    async fn ask_hosts<T: Transport>(&self, transport: &T, hosts: &[Hop]) -> Result<(), NetError> {
        let mut why = Ok(());
        for host in hosts {
            loop {
                let before = lock(&self.plan).came.from_hosts;
                let done = self.ask_host(transport, host).await;
                if self.done() {
                    return Ok(());
                }
                let Err(e) = done else { break };
                let again = e.is_unreachable() && lock(&self.plan).came.from_hosts > before;
                why = Err(e);
                if !again {
                    break;
                }
                sleep(PATIENCE).await;
            }
        }
        why
    }

    /// Takes pieces from one device, over a direct way only.
    async fn ask_device<T: Transport>(&self, transport: &T, device: &Hop) -> Result<(), NetError> {
        let from = Asking::from(transport, device).await?;
        if !is_direct(&from.conn).await {
            from.close();
            return Err(NetError::Unreachable("only through a relay".into()));
        }
        while !self.done() {
            // Asked again each time round: it may be fetching the file too.
            let mut held = from.held(&self.id, &self.list).await?;
            while let Next::Ask(..) = self.run(&from, &mut held, DEVICE_RUN).await? {}
            if !self.done() {
                sleep(PATIENCE).await;
            }
        }
        from.close();
        Ok(())
    }
}

/// What to fetch, from where.
#[derive(Clone, Debug)]
pub struct Wish {
    /// The file.
    pub id: FileId,
    /// How large it is, as the offer or book that names it says.
    pub bytes: u64,
    /// Which pieces; [`Wish::whole`] means all. A player asks for the next
    /// minutes.
    pub pieces: Range<u32>,
    /// Hosts that keep it, asked in this order.
    pub hosts: Vec<Hop>,
    /// Devices that pass it on ([`Asking::sharers`]).
    pub devices: Vec<Hop>,
}

impl Wish {
    /// A whole file from hosts.
    #[must_use]
    pub fn whole(id: FileId, bytes: u64, hosts: Vec<Hop>) -> Self {
        Self {
            id,
            bytes,
            pieces: 0..u32::MAX,
            hosts,
            devices: Vec::new(),
        }
    }
}

/// The list of a file: from the store, else from the first place that has
/// it; then there is room for the file.
async fn begin<T: Transport, S: FileStore>(
    transport: &T,
    wish: &Wish,
    store: &Arc<S>,
) -> Result<PieceList, NetError> {
    let (here, id) = (store.clone(), wish.id);
    if let Some(list) = aside(move || here.list(&id)).await? {
        return Ok(list);
    }
    let mut why = NetError::Unreachable("nobody to ask".into());
    for hop in wish.hosts.iter().chain(&wish.devices) {
        let asked = async {
            let from = Asking::from(transport, hop).await?;
            let list = from.list(&wish.id).await;
            from.close();
            list
        };
        match asked.await {
            Ok(Some(list)) if list.bytes() == wish.bytes => {
                let (here, new) = (store.clone(), list.clone());
                aside(move || here.begin(&new))
                    .await?
                    .map_err(|e| NetError::Transport(e.to_string()))?;
                return Ok(list);
            }
            Ok(Some(_)) => return Err(NetError::Malformed("size of the file")),
            Ok(None) => why = NetError::Unreachable("no host has the file".into()),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// Fetches a file into `store`, or the pieces of it that are wished. Devices
/// that pass it on go first where they deliver; hosts begin and fill in.
///
/// # Errors
/// Pieces are still missing and nobody named has them, or the store cannot
/// be written. What came stays; the next call goes on from there.
pub async fn fetch<T: Transport, S: FileStore>(
    transport: &T,
    wish: &Wish,
    store: &Arc<S>,
) -> Result<Came, NetError> {
    let list = begin(transport, wish, store).await?;
    let (here, id) = (store.clone(), wish.id);
    let held = aside(move || here.held(&id)).await?;
    let held = held.unwrap_or_else(|| Held::none(list.count()));
    let missing = held.missing().filter(|i| wish.pieces.contains(i));
    let devices = devices(transport, wish);
    let job = Arc::new(Job {
        id: wish.id,
        store: store.clone(),
        plan: Mutex::new(Plan {
            missing: missing.map(|i| (i, Missing::default())).collect(),
            came: Came::default(),
            device_at: None,
            devices: devices.len(),
        }),
        list,
    });
    let mut all: JoinSet<Result<(), NetError>> = JoinSet::new();
    for device in devices {
        let (job, transport) = (job.clone(), transport.clone());
        all.spawn(async move {
            let done = job.ask_device(&transport, &device).await;
            let mut plan = lock(&job.plan);
            plan.devices = plan.devices.saturating_sub(1);
            drop(plan);
            // A device that went is no reason to fail.
            done.or(Ok(()))
        });
    }
    let (hosts, mine, net) = (wish.hosts.clone(), job.clone(), transport.clone());
    all.spawn(async move { mine.ask_hosts(&net, &hosts).await });
    let mut why = Ok(());
    let mut quiet = Instant::now();
    while !job.done() {
        match timeout(TICK, all.join_next()).await {
            Ok(Some(Ok(Err(e)))) => why = Err(e),
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => {
                let plan = lock(&job.plan);
                if all.len() > plan.devices || plan.devices_deliver() {
                    quiet = Instant::now();
                } else if quiet.elapsed() > GIVE_UP {
                    break;
                }
            }
        }
    }
    all.abort_all();
    let plan = lock(&job.plan);
    if plan.missing.is_empty() {
        return Ok(plan.came);
    }
    why.and_then(|()| Err(NetError::Unreachable("pieces are missing".into())))
}

/// The devices worth asking: a few, only over relays this device or a host
/// uses anyway. (A stranger's relay would learn who asks.)
fn devices<T: Transport>(transport: &T, wish: &Wish) -> Vec<Hop> {
    let me = transport.hop();
    let known: Vec<&String> = wish
        .hosts
        .iter()
        .chain([&me])
        .flat_map(|h| &h.relays)
        .collect();
    let mut keys: Vec<NetKey> = vec![me.key];
    let mut out = Vec::new();
    for hop in &wish.devices {
        if out.len() >= DEVICES || keys.contains(&hop.key) {
            continue;
        }
        keys.push(hop.key);
        let mut hop = hop.clone();
        hop.relays.retain(|r| known.contains(&r));
        hop.direct.clear();
        out.push(hop);
    }
    out
}
