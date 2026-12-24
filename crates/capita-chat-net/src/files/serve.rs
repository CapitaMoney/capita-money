// SPDX-License-Identifier: AGPL-3.0-only
//! Giving files, and taking those one wants to keep.
//!
//! One question per stream: the list of a file, which pieces are here, some
//! pieces in a row, and – where the [`Gate`] wants the file – a list or a
//! piece to keep. A host also remembers for a few minutes which devices
//! pass a file on, and names some of them to who asks.
//!
//! All answers share the speed the operator allows, one piece at a time for
//! each connection, so a hundred readers are equally fast.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::codec::{put_long, Reader as Bytes};
use capita_chat::reach::Hop;
use n0_future::time::{sleep, sleep_until, timeout, Instant};
use tokio::sync::Semaphore;

use super::store::{good_piece, FileStore, StoreError};
use super::{FileId, PieceList, MAX_LIST, PIECE};
use crate::node::lock;
use crate::transport::{
    finish, read_frame, write_frame, Connection, Public, Reader, Transport, Writer,
};
use crate::{NetError, NetKey, Refusal};

pub(super) const ASK_LIST: u8 = 1;
pub(super) const ASK_HELD: u8 = 2;
pub(super) const ASK_PIECES: u8 = 3;
pub(super) const PUT_LIST: u8 = 4;
pub(super) const PUT_PIECE: u8 = 5;
pub(super) const PUT_SHARED: u8 = 6;
pub(super) const ASK_SHARED: u8 = 7;

pub(super) const HAVE_NOT: u8 = 0;
pub(super) const HAVE: u8 = 1;
pub(super) const REFUSED: u8 = 2;

/// Longest question without its body: kind, name, two numbers.
const MAX_ASK: usize = 41;
/// Most pieces in one answer: 16 MiB.
pub const MAX_RUN: u32 = 64;
/// Questions answered per connection; then the place goes to somebody else.
const MAX_ASKS: usize = 4096;
/// How long an asker may be silent between two questions.
const ASK_TIME: Duration = Duration::from_secs(30);
/// How long one piece may take: whoever is slower than 35 kbit/s is let go.
pub(super) const PIECE_TIME: Duration = Duration::from_secs(60);
/// How long a piece may wait for its turn. With a small speed fewer readers
/// get a place: better a few who hear something than many who wait.
const TURN: u64 = 30;
/// How long a way through a relay may take to become a direct one.
const DIRECT_TIME: Duration = Duration::from_secs(5);

/// Devices remembered for one file.
const SHARERS: usize = 64;
/// Devices remembered in all.
const ALL_SHARERS: usize = 10_000;
/// Files one device may say it passes on.
pub(super) const MAX_SHARED: usize = 200;
/// Devices named in one answer.
pub(super) const NAMED: usize = 8;
/// How long a device is remembered; it says so again before
/// ([`super::share`]).
const SHARED_TIME: Duration = Duration::from_secs(600);
/// The largest device address in an answer.
pub(super) const MAX_HOP: usize = 2048;

/// What a device gives and takes. Asked at every piece.
pub trait Gate: Send + Sync + 'static {
    /// Whether it gives anything at all just now.
    fn is_open(&self) -> bool {
        true
    }
    /// Whether it gives this file.
    fn gives(&self, id: &FileId) -> bool;
    /// Whether it wants to keep this file; with `bytes`, whether a file of
    /// this size is the one; what has to go for it goes then.
    fn wants(&self, _id: &FileId, _bytes: Option<u64>) -> bool {
        false
    }
}

/// How much at once. The operator's own, no rule of the money.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Connections at the same time; more are sent away.
    pub readers: usize,
    /// Of these, connections of one device.
    pub of_one: usize,
    /// Bytes a second for all together, given and taken.
    pub speed: Option<u64>,
    /// Only over direct ways: through a relay a device that passes files on
    /// would save nobody anything.
    pub direct_only: bool,
    /// Whether it remembers which devices pass a file on.
    pub names_sharers: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            readers: 256,
            of_one: 4,
            speed: None,
            direct_only: false,
            names_sharers: true,
        }
    }
}

/// Shares a speed between everybody who waits, in the order they came. Who
/// went away meanwhile costs the others nothing.
#[derive(Debug)]
struct Pace {
    speed: Option<u64>,
    free_at: tokio::sync::Mutex<Option<Instant>>,
}

impl Pace {
    async fn wait<C: Connection>(&self, conn: &C, bytes: usize) -> Result<(), NetError> {
        let Some(speed) = self.speed else {
            return Ok(());
        };
        let mut free_at = self.free_at.lock().await;
        if let Some(at) = *free_at {
            sleep_until(at).await;
        }
        if conn.is_closed() {
            return Err(NetError::Closed);
        }
        let micros = u64::try_from(bytes)
            .unwrap_or(u64::MAX)
            .saturating_mul(1_000_000)
            .checked_div(speed)
            .unwrap_or(u64::MAX)
            .min(60_000_000);
        // Counted from when the last piece should have ended: waking up a
        // little late does not add up.
        let now = Instant::now();
        let late = Duration::from_millis(50);
        let from = free_at.map_or(now, |at| {
            now.checked_sub(late).map_or(at, |least| at.max(least))
        });
        *free_at = from.checked_add(Duration::from_micros(micros));
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Sharer {
    hop: Hop,
    until: Instant,
}

/// Which devices pass which file on.
#[derive(Debug, Default)]
struct Board {
    files: BTreeMap<FileId, BTreeMap<NetKey, Sharer>>,
    turn: usize,
}

impl Board {
    fn note(&mut self, hop: &Hop, ids: impl Iterator<Item = FileId>) {
        let now = Instant::now();
        self.files.retain(|_, sharers| {
            sharers.retain(|key, s| s.until > now && *key != hop.key);
            !sharers.is_empty()
        });
        let Some(until) = now.checked_add(SHARED_TIME) else {
            return;
        };
        let mut all: usize = self.files.values().map(BTreeMap::len).sum();
        for id in ids {
            if all >= ALL_SHARERS {
                return;
            }
            let sharers = self.files.entry(id).or_default();
            if sharers.len() < SHARERS {
                let hop = hop.clone();
                sharers.insert(hop.key, Sharer { hop, until });
                all = all.saturating_add(1);
            }
        }
    }

    /// Some of them, others each time.
    fn some(&mut self, id: &FileId, but: &NetKey) -> Vec<Hop> {
        let now = Instant::now();
        let Some(sharers) = self.files.get(id) else {
            return Vec::new();
        };
        self.turn = self.turn.wrapping_add(NAMED);
        let start = self.turn.checked_rem(sharers.len()).unwrap_or(0);
        let round = sharers.values().chain(sharers.values()).skip(start);
        round
            .take(sharers.len())
            .filter(|s| s.until > now && s.hop.key != *but)
            .take(NAMED)
            .map(|s| s.hop.clone())
            .collect()
    }
}

struct Here<S, G> {
    store: Arc<S>,
    gate: Arc<G>,
    limits: Limits,
    pace: Pace,
    board: Mutex<Board>,
}

/// Runs what reads or writes the disk beside everything else that waits.
pub(super) async fn aside<R: Send + 'static>(
    f: impl FnOnce() -> R + Send + 'static,
) -> Result<R, NetError> {
    #[cfg(all(feature = "fs", not(target_family = "wasm")))]
    return tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| NetError::Transport(e.to_string()));
    #[cfg(not(all(feature = "fs", not(target_family = "wasm"))))]
    Ok(f())
}

/// Whether the way to the other side is direct now, or becomes so soon. A
/// network that cannot tell counts as direct.
pub(super) async fn is_direct<C: Connection>(conn: &C) -> bool {
    let end = Instant::now().checked_add(DIRECT_TIME);
    while conn.relayed() == Some(true) {
        if conn.is_closed() || end.is_none_or(|end| Instant::now() >= end) {
            return false;
        }
        sleep(Duration::from_millis(100)).await;
    }
    true
}

/// Gives and takes files until the network is shut down.
pub async fn serve<T: Transport, S: FileStore, G: Gate>(
    transport: T,
    store: Arc<S>,
    gate: Arc<G>,
    limits: Limits,
) {
    let piece = u64::try_from(PIECE).unwrap_or(u64::MAX);
    let turns = limits.speed.map(|s| {
        let pieces = s.saturating_mul(TURN).checked_div(piece).unwrap_or(0);
        usize::try_from(pieces).unwrap_or(usize::MAX).max(1)
    });
    let readers = turns.map_or(limits.readers, |t| t.min(limits.readers));
    let places = Arc::new(Semaphore::new(readers));
    let here = Arc::new(Here {
        store,
        gate,
        pace: Pace {
            speed: limits.speed.map(|s| s.max(1)),
            free_at: tokio::sync::Mutex::default(),
        },
        board: Mutex::default(),
        limits,
    });
    let who: Arc<Mutex<BTreeMap<NetKey, usize>>> = Arc::default();
    while let Some(conn) = transport.incoming_public(Public::Files).await {
        let place = places.clone().try_acquire_owned();
        let (Ok(place), true) = (place, here.gate.is_open()) else {
            conn.close();
            continue;
        };
        let key = conn.remote();
        {
            let mut who = lock(&who);
            let n = who.entry(key).or_insert(0);
            if *n >= limits.of_one {
                conn.close();
                continue;
            }
            *n = n.saturating_add(1);
        }
        let (here, who) = (here.clone(), who.clone());
        n0_future::task::spawn(async move {
            if !here.limits.direct_only || is_direct(&conn).await {
                for _ in 0..MAX_ASKS {
                    if one(&conn, &here).await.is_err() {
                        break;
                    }
                }
            }
            conn.close();
            let mut who = lock(&who);
            if let Some(n) = who.get_mut(&key) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    who.remove(&key);
                }
            }
            drop(place);
        });
    }
}

/// Bytes, nothing here, or a refusal.
type Answer = Result<Option<Vec<u8>>, Refusal>;

/// `HAVE` and bytes, or why not, as one frame.
async fn say(w: &mut Writer, answer: Answer) -> Result<(), NetError> {
    let out = match answer {
        Ok(Some(bytes)) => [&[HAVE], bytes.as_slice()].concat(),
        Ok(None) => vec![HAVE_NOT],
        Err(refusal) => vec![REFUSED, refusal.byte()],
    };
    timeout(PIECE_TIME, write_frame(w, &out))
        .await
        .map_err(|_| NetError::Timeout)?
}

fn refusal(e: &StoreError) -> Refusal {
    match e {
        StoreError::Full => Refusal::Busy,
        StoreError::Broken(why) => {
            tracing::warn!("a file was not kept: {why}");
            Refusal::NotNow
        }
    }
}

/// One question and its answer.
async fn one<C: Connection, S: FileStore, G: Gate>(
    conn: &C,
    here: &Here<S, G>,
) -> Result<(), NetError> {
    let asked = async {
        let (w, mut r) = conn.accept().await?;
        let ask = read_frame(&mut r, MAX_ASK).await?;
        Ok::<_, NetError>((w, r, ask))
    };
    let (mut w, mut r, ask) = timeout(ASK_TIME, asked)
        .await
        .map_err(|_| NetError::Timeout)??;
    if !here.gate.is_open() || (here.limits.direct_only && conn.relayed() == Some(true)) {
        return Err(NetError::Closed);
    }
    let mut q = Bytes::new(&ask);
    let kind = q.u8("question")?;
    if kind == PUT_SHARED {
        let body = timeout(ASK_TIME, read_frame(&mut r, MAX_HOP + MAX_SHARED * 32));
        let body = body.await.map_err(|_| NetError::Timeout)??;
        let answer = shared(here, conn.remote(), &body).await?;
        say(&mut w, answer).await?;
        finish(&mut w).await;
        return Ok(());
    }
    let id: FileId = q.array("file")?;
    if kind == ASK_PIECES {
        let (first, count) = (q.u32("first piece")?, q.u32("pieces")?);
        q.end("question")?;
        give_run(conn, here, &mut w, id, first, count.min(MAX_RUN)).await?;
        finish(&mut w).await;
        return Ok(());
    }
    let index = match kind {
        PUT_PIECE => q.u32("piece")?,
        _ => 0,
    };
    q.end("question")?;
    let answer = match kind {
        ASK_LIST | ASK_HELD => Ok(look(here, kind, id).await?),
        PUT_LIST => take_list(conn, here, &mut r, id).await?,
        PUT_PIECE => take_piece(conn, here, &mut r, id, index).await?,
        ASK_SHARED => {
            let mut out = Vec::new();
            for hop in lock(&here.board).some(&id, &conn.remote()) {
                put_long(&mut out, &hop.to_bytes()?, "device")?;
            }
            Ok(Some(out))
        }
        _ => return Err(NetError::Malformed("question")),
    };
    let bytes = answer
        .as_ref()
        .map_or(0, |a| a.as_ref().map_or(0, Vec::len));
    here.pace.wait(conn, bytes).await?;
    say(&mut w, answer).await?;
    finish(&mut w).await;
    Ok(())
}

/// The list of a file, or which pieces of it are here.
async fn look<S: FileStore, G: Gate>(
    here: &Here<S, G>,
    kind: u8,
    id: FileId,
) -> Result<Option<Vec<u8>>, NetError> {
    if !here.gate.gives(&id) && !here.gate.wants(&id, None) {
        return Ok(None);
    }
    let store = here.store.clone();
    aside(move || match kind {
        ASK_LIST => store.list(&id).map(|l| l.to_bytes()),
        _ => store.held(&id).map(|h| h.to_bytes().to_vec()),
    })
    .await
}

/// The list of a file this side wants; the answer: which pieces are here.
async fn take_list<C: Connection, S: FileStore, G: Gate>(
    conn: &C,
    here: &Here<S, G>,
    r: &mut Reader,
    id: FileId,
) -> Result<Answer, NetError> {
    if !here.gate.wants(&id, None) {
        return Ok(Err(Refusal::Denied));
    }
    let bytes = body(r, MAX_LIST).await?;
    here.pace.wait(conn, bytes.len()).await?;
    let list = PieceList::named(&id, &bytes)?;
    let (store, gate) = (here.store.clone(), here.gate.clone());
    let begun = aside(move || {
        if !gate.wants(&id, Some(list.bytes())) {
            return Err(Refusal::TooLarge);
        }
        store.begin(&list).map_err(|e| refusal(&e))?;
        Ok(store.held(&id).map(|h| h.to_bytes().to_vec()))
    });
    begun.await
}

/// A piece of a file that was begun.
async fn take_piece<C: Connection, S: FileStore, G: Gate>(
    conn: &C,
    here: &Here<S, G>,
    r: &mut Reader,
    id: FileId,
    index: u32,
) -> Result<Answer, NetError> {
    let store = here.store.clone();
    let begun = aside(move || Some((store.list(&id)?, store.held(&id)?)));
    let begun = begun.await?.filter(|_| here.gate.wants(&id, None));
    let Some((list, held)) = begun else {
        return Ok(Err(Refusal::Denied));
    };
    if held.has(index) {
        return Ok(Ok(Some(Vec::new())));
    }
    let bytes = body(r, PIECE).await?;
    // Counted once it came: a promise costs the others nothing.
    here.pace.wait(conn, bytes.len()).await?;
    if !list.holds(index, &bytes) {
        return Err(NetError::Malformed("another piece"));
    }
    let store = here.store.clone();
    let put = aside(move || store.put(&id, index, &bytes)).await?;
    Ok(put.map(|()| Some(Vec::new())).map_err(|e| refusal(&e)))
}

async fn body(r: &mut Reader, max: usize) -> Result<Vec<u8>, NetError> {
    timeout(PIECE_TIME, read_frame(r, max))
        .await
        .map_err(|_| NetError::Timeout)?
}

/// Pieces in a row, a frame each, up to the first that is not here.
async fn give_run<C: Connection, S: FileStore, G: Gate>(
    conn: &C,
    here: &Here<S, G>,
    w: &mut Writer,
    id: FileId,
    first: u32,
    count: u32,
) -> Result<(), NetError> {
    let store = here.store.clone();
    let list = here.gate.gives(&id).then(|| aside(move || store.list(&id)));
    let list = match list {
        Some(list) => list.await?.map(Arc::new),
        None => None,
    };
    let Some(list) = list else {
        return say(w, Ok(None)).await;
    };
    for index in first..first.saturating_add(count) {
        // Asked again at each piece: Wi-Fi ends, an offer is taken down.
        if !here.gate.is_open() || !here.gate.gives(&id) || index >= list.count() {
            return say(w, Ok(None)).await;
        }
        here.pace.wait(conn, list.len_of(index)).await?;
        let (store, known) = (here.store.clone(), list.clone());
        let piece = aside(move || good_piece(&*store, &id, &known, index)).await?;
        let there = piece.is_some();
        say(w, Ok(piece)).await?;
        if !there {
            break;
        }
    }
    Ok(())
}

/// A device passes on these files; only what is here counts.
async fn shared<S: FileStore, G: Gate>(
    here: &Here<S, G>,
    who: NetKey,
    body: &[u8],
) -> Result<Answer, NetError> {
    if !here.limits.names_sharers {
        return Ok(Err(Refusal::Unsupported));
    }
    let mut r = Bytes::new(body);
    let relays = r.u8("relays")?;
    let mut hop = Hop::key(who);
    for _ in 0..relays {
        let url = r.short("relay")?.to_vec();
        hop.relays
            .push(String::from_utf8(url).map_err(|_| NetError::Malformed("relay"))?);
    }
    let mut ids = Vec::new();
    while r.remaining() > 0 && ids.len() < MAX_SHARED {
        ids.push(r.array("file")?);
    }
    // The key is the one the handshake proved: nobody names somebody else.
    // An address that cannot be written cannot be passed on.
    if hop.to_bytes()?.len() > MAX_HOP {
        return Err(NetError::TooLarge);
    }
    ids.retain(|id| here.gate.gives(id));
    let store = here.store.clone();
    let ids = aside(move || {
        ids.retain(|id| store.held(id).is_some());
        ids
    });
    let ids = ids.await?;
    lock(&here.board).note(&hop, ids.into_iter());
    Ok(Ok(Some(Vec::new())))
}
