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
/// Pieces asked for at first; then as many as would come in [`RUN_TIME`].
const FIRST_RUN: u32 = 1;
/// Most pieces asked of a host at once (8 MiB).
const HOST_RUN: u32 = 32;
/// Most pieces asked of a device at once: it may go any moment.
const DEVICE_RUN: u32 = 4;
/// How long the pieces asked for at once should take.
const RUN_TIME: Duration = Duration::from_secs(4);
/// A piece asked of somebody this long ago is asked of somebody else too:
/// much longer than a run should take, or slow lines would load it twice.
const SLOW: Duration = Duration::from_secs(20);
/// At the end, when every piece is asked of somebody, a second one is asked
/// after this time.
const HURRY: Duration = Duration::from_secs(5);
/// Devices asked at the same time.
const DEVICES: usize = 4;
/// How often it is looked how fast the pieces come.
const WINDOW: Duration = Duration::from_secs(4);
/// Fewer pieces than these in a [`WINDOW`] (2 Mbit/s): the next host is
/// asked too, so a slow host, or one that holds back on purpose, cannot stop
/// the file. It may be the reader's own line that is slow: each time twice
/// as long passes before one more is asked.
const TOO_FEW: u32 = 4;
/// When devices bring this many in a [`WINDOW`] (4 Mbit/s), the hosts are
/// left alone.
const ENOUGH: u32 = 8;
/// A place not asked for this long is left; it would close the connection
/// soon itself.
const IDLE: Duration = Duration::from_secs(20);
/// How often one host is asked again after it broke off.
const RETRIES: usize = 5;
/// The pause before that, and before a device is asked for more.
const PATIENCE: Duration = Duration::from_secs(2);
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
#[derive(Default)]
struct Plan {
    missing: BTreeMap<u32, Missing>,
    came: Came,
    /// Hosts and devices being asked just now.
    hosts: usize,
    devices: usize,
    /// The devices bring enough: hosts pause.
    carried: bool,
    /// A host broke off.
    broke: bool,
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
            return self.hurry(held);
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

    /// Everything is asked for: one piece that only one place is asked for,
    /// and that takes a while.
    fn hurry(&mut self, held: &Held) -> Next {
        let late = |m: &Missing| m.asked < 2 && m.since.is_none_or(|at| at.elapsed() > HURRY);
        let mut there = self.missing.iter_mut().filter(|(i, _)| held.has(**i));
        let Some((index, m)) = there.find(|(_, m)| late(m)) else {
            return Next::Wait;
        };
        m.asked = m.asked.saturating_add(1);
        m.since = Some(Instant::now());
        Next::Ask(*index, 1)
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
            true => &mut self.came.from_devices,
            false => &mut self.came.from_hosts,
        };
        *count = count.saturating_add(1);
    }
}

/// One place, and what is known about it.
struct Place<C> {
    from: Asking<C>,
    held: Held,
    /// Pieces to ask for at once.
    run: u32,
    device: bool,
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

    async fn reach<T: Transport>(
        &self,
        transport: &T,
        hop: &Hop,
        device: bool,
    ) -> Result<Place<T::Conn>, NetError> {
        let from = Asking::from(transport, hop).await?;
        if device && !is_direct(&from.conn).await {
            from.close();
            return Err(NetError::Unreachable("only through a relay".into()));
        }
        let held = from.held(&self.id, &self.list).await?;
        let run = FIRST_RUN;
        Ok(Place {
            from,
            held,
            run,
            device,
        })
    }

    /// Asks one place for one run.
    async fn run<C: Connection>(&self, place: &mut Place<C>) -> Result<Next, NetError> {
        let next = lock(&self.plan).next(&place.held, place.run);
        let Next::Ask(first, count) = next else {
            return Ok(next);
        };
        let (device, begin) = (place.device, Instant::now());
        let take = |index, bytes: Vec<u8>| async move {
            let (store, id) = (self.store.clone(), self.id);
            aside(move || store.put(&id, index, &bytes))
                .await?
                .map_err(|e| NetError::Transport(e.to_string()))?;
            lock(&self.plan).arrived(index, device);
            Ok(())
        };
        let (id, list) = (&self.id, &self.list);
        let came = place.from.pieces(id, list, first, count, take).await;
        lock(&self.plan).give_back(first..first.saturating_add(count));
        let came = came?;
        if came < count {
            // It does not have the next one after all.
            place.held.set(first.saturating_add(came), false);
        }
        let most = if device { DEVICE_RUN } else { HOST_RUN };
        let took = begin.elapsed().as_millis().max(1);
        let run = u128::from(came)
            .saturating_mul(RUN_TIME.as_millis())
            .checked_div(took)
            .unwrap_or(0);
        place.run = u32::try_from(run).unwrap_or(most).clamp(1, most);
        Ok(next)
    }

    /// Takes pieces from one host until none is missing, or it has none of
    /// the missing ones. Counts in `runs` how often it delivered.
    async fn ask_host<T: Transport>(
        &self,
        transport: &T,
        host: &Hop,
        runs: &mut usize,
    ) -> Result<(), NetError> {
        let mut place = None;
        let mut asked = Instant::now();
        while !self.done() {
            if !lock(&self.plan).carried {
                if place.is_none() {
                    place = Some(self.reach(transport, host, false).await?);
                    asked = Instant::now();
                }
                let next = match &mut place {
                    Some(p) => self.run(p).await?,
                    None => Next::Wait,
                };
                match next {
                    Next::Ask(..) => {
                        *runs = runs.saturating_add(1);
                        asked = Instant::now();
                        continue;
                    }
                    Next::Wait => {}
                    Next::Nothing => break,
                }
            }
            if asked.elapsed() > IDLE {
                if let Some(p) = place.take() {
                    p.from.close();
                }
            }
            sleep(TICK).await;
        }
        if let Some(p) = place {
            p.from.close();
        }
        Ok(())
    }

    /// The same, a few times over if the host breaks off after it brought
    /// something.
    async fn stay_with<T: Transport>(&self, transport: &T, host: &Hop) -> Result<(), NetError> {
        let mut tries = 0..RETRIES;
        loop {
            let mut runs = 0;
            let Err(e) = self.ask_host(transport, host, &mut runs).await else {
                return Ok(());
            };
            lock(&self.plan).broke = true;
            if !e.is_unreachable() || runs == 0 || tries.next().is_none() {
                return Err(e);
            }
            sleep(PATIENCE).await;
        }
    }

    /// Takes pieces from one device, over a direct way only.
    async fn ask_device<T: Transport>(&self, transport: &T, device: &Hop) -> Result<(), NetError> {
        let mut place = self.reach(transport, device, true).await?;
        while !self.done() {
            while let Next::Ask(..) = self.run(&mut place).await? {}
            if !self.done() {
                sleep(PATIENCE).await;
                // It may be fetching the file too.
                place.held = place.from.held(&self.id, &self.list).await?;
            }
        }
        place.from.close();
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
    devices: &[Hop],
    store: &Arc<S>,
) -> Result<PieceList, NetError> {
    let (here, id) = (store.clone(), wish.id);
    if let Some(list) = aside(move || here.list(&id)).await? {
        return Ok(list);
    }
    let mut why = NetError::Unreachable("nobody to ask".into());
    let mut places = wish.hosts.iter().chain(devices);
    let mut all = JoinSet::new();
    loop {
        // One after the other, but nobody waits long for a slow one.
        if let Some(hop) = places.next() {
            let (hop, transport) = (hop.clone(), transport.clone());
            all.spawn(async move {
                let from = Asking::from(&transport, &hop).await?;
                let list = from.list(&id).await;
                from.close();
                list
            });
        } else if all.is_empty() {
            return Err(why);
        }
        match timeout(WINDOW, all.join_next()).await {
            Ok(Some(Ok(Ok(Some(list))))) if list.bytes() == wish.bytes => {
                let (here, new) = (store.clone(), list.clone());
                aside(move || here.begin(&new))
                    .await?
                    .map_err(|e| NetError::Transport(e.to_string()))?;
                return Ok(list);
            }
            Ok(Some(Ok(Ok(Some(_))))) => return Err(NetError::Malformed("size of the file")),
            Ok(Some(Ok(Ok(None)))) => why = NetError::Unreachable("no host has the file".into()),
            Ok(Some(Ok(Err(e)))) => why = e,
            Ok(Some(Err(_)) | None) | Err(_) => {}
        }
    }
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
    // Only these, from the first question on: a stranger may have named them.
    let devices = devices(transport, wish);
    let list = begin(transport, wish, &devices, store).await?;
    let (here, id) = (store.clone(), wish.id);
    let held = aside(move || here.held(&id)).await?;
    let held = held.unwrap_or_else(|| Held::none(list.count()));
    let missing = held.missing().filter(|i| wish.pieces.contains(i));
    let job = Arc::new(Job {
        id: wish.id,
        store: store.clone(),
        plan: Mutex::new(Plan {
            missing: missing.map(|i| (i, Missing::default())).collect(),
            devices: devices.len(),
            ..Plan::default()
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
    let mut hosts = wish.hosts.iter();
    let mut why = Ok(());
    let (mut window, mut before) = (Instant::now(), Came::default());
    // The next host comes in when the ones before fail or are slow.
    let mut more = true;
    let (mut added, mut patience) = (Instant::now(), WINDOW);
    let mut quiet = Instant::now();
    while !job.done() {
        let next = (more || all.is_empty()).then(|| hosts.next()).flatten();
        if let Some(host) = next {
            let (job, transport, host) = (job.clone(), transport.clone(), host.clone());
            {
                let mut plan = lock(&job.plan);
                plan.hosts = plan.hosts.saturating_add(1);
            }
            all.spawn(async move {
                let done = job.stay_with(&transport, &host).await;
                let mut plan = lock(&job.plan);
                plan.hosts = plan.hosts.saturating_sub(1);
                plan.broke = true;
                drop(plan);
                done
            });
            added = Instant::now();
        } else if all.is_empty() {
            break;
        }
        if let Ok(Some(Ok(Err(e)))) = timeout(TICK, all.join_next()).await {
            why = Err(e);
        }
        let mut plan = lock(&job.plan);
        more = core::mem::take(&mut plan.broke);
        if window.elapsed() >= WINDOW {
            let devices = plan.came.from_devices.saturating_sub(before.from_devices);
            let hosts = plan.came.from_hosts.saturating_sub(before.from_hosts);
            plan.carried = devices >= ENOUGH;
            if devices.saturating_add(hosts) < TOO_FEW && added.elapsed() >= patience {
                more = true;
                patience = patience.saturating_mul(2);
            }
            if plan.hosts > 0 || devices > 0 {
                quiet = Instant::now();
            }
            (window, before) = (Instant::now(), plan.came);
        }
        if quiet.elapsed() > GIVE_UP {
            break;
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
