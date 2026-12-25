// SPDX-License-Identifier: AGPL-3.0-only
//! The byte streams of a bridge, the same on both sides.

use std::any::Any;
use std::collections::BTreeMap;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, watch};

use super::{Frame, MAX_DATA, WINDOW};
use crate::node::lock;
use crate::transport::{Reader, Writer};
use crate::NetError;

/// Most streams at a time.
pub const MAX_STREAMS: usize = 1024;

/// What the other side of the bridge does not do any more.
#[derive(Clone, Copy, Debug, Default)]
struct Left {
    reads: bool,
    writes: bool,
}

/// Knows when nobody on the other side of the bridge uses a stream any more.
#[derive(Clone, Debug)]
pub struct Leaving(watch::Receiver<Left>);

impl Leaving {
    /// Waits until it neither reads nor writes, or the connection is gone.
    pub async fn left(&mut self) {
        let _ = self.0.wait_for(|l| l.reads && l.writes).await;
    }
}

/// What the writing half waits for.
#[derive(Default)]
struct Room {
    bytes: u32,
    gone: bool,
    waker: Option<Waker>,
}

impl Room {
    fn wake(&mut self) {
        if let Some(w) = self.waker.take() {
            w.wake();
        }
    }
}

enum In {
    Bytes(Vec<u8>),
    End,
}

struct One {
    conn: u32,
    /// `None`: the other side ended it.
    inbox: Option<mpsc::UnboundedSender<In>>,
    /// Bytes the other side may still send.
    may_come: Arc<Mutex<u32>>,
    room: Arc<Mutex<Room>>,
    /// Halves in use here.
    halves: u8,
    left: watch::Sender<Left>,
}

/// All streams of one side of a bridge.
pub struct Streams {
    out: mpsc::UnboundedSender<Frame>,
    all: Mutex<BTreeMap<u32, One>>,
}

impl core::fmt::Debug for Streams {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Streams")
    }
}

impl Streams {
    /// None yet; what they say goes to `out`.
    #[must_use]
    pub fn new(out: mpsc::UnboundedSender<Frame>) -> Arc<Self> {
        Arc::new(Self {
            out,
            all: Mutex::new(BTreeMap::new()),
        })
    }

    fn say(&self, frame: Frame) {
        let _ = self.out.send(frame);
    }

    /// Notes a stream; the other side may send once it is taken
    /// ([`Pair::take`]). `first` is said right after it is noted, before
    /// anything else about it.
    ///
    /// # Errors
    /// The number is taken, or there are too many.
    pub fn open(
        self: &Arc<Self>,
        conn: u32,
        stream: u32,
        first: Option<Frame>,
    ) -> Result<Pair, NetError> {
        let (tx, inbox) = mpsc::unbounded_channel();
        let may_come = Arc::new(Mutex::new(0));
        let room = Arc::new(Mutex::new(Room::default()));
        let (left, leaving) = watch::channel(Left::default());
        {
            let mut all = lock(&self.all);
            if all.contains_key(&stream) || all.len() >= MAX_STREAMS {
                return Err(NetError::Transport("streams of the bridge".into()));
            }
            all.insert(
                stream,
                One {
                    conn,
                    inbox: Some(tx),
                    may_come: may_come.clone(),
                    room: room.clone(),
                    halves: 2,
                    left,
                },
            );
            if let Some(first) = first {
                self.say(first);
            }
        }
        let half = || Half {
            streams: self.clone(),
            stream,
            hold: None,
        };
        Ok(Pair {
            writing: Writing {
                half: half(),
                room,
                ended: false,
            },
            reading: Reading {
                half: half(),
                inbox,
                may_come,
                chunk: Vec::new(),
                at: 0,
                eaten: 0,
                ended: false,
            },
            leaving: Leaving(leaving),
        })
    }

    /// How many are in use.
    #[must_use]
    pub fn count(&self) -> usize {
        lock(&self.all).len()
    }

    /// A frame about a stream. One that is not known any more is no fault:
    /// it was let go while the frame was on its way.
    ///
    /// # Errors
    /// More bytes than were allowed; bytes after the end; no such frame here.
    pub fn heard(&self, frame: Frame) -> Result<(), NetError> {
        const BAD: NetError = NetError::Malformed("stream of the bridge");
        let mut all = lock(&self.all);
        match frame {
            Frame::Credit { stream, bytes } => {
                if let Some(one) = all.get(&stream) {
                    let mut room = lock(&one.room);
                    room.bytes = room.bytes.checked_add(bytes).ok_or(BAD)?;
                    if room.bytes > WINDOW {
                        return Err(BAD);
                    }
                    room.wake();
                }
            }
            Frame::Data { stream, bytes } => {
                if let Some(one) = all.get(&stream) {
                    let inbox = one.inbox.as_ref().ok_or(BAD)?;
                    let n = u32::try_from(bytes.len()).map_err(|_| BAD)?;
                    let mut may = lock(&one.may_come);
                    *may = may.checked_sub(n).ok_or(BAD)?;
                    // Nobody reads any more: gone.
                    let _ = inbox.send(In::Bytes(bytes));
                }
            }
            Frame::End { stream } => {
                if let Some(one) = all.get_mut(&stream) {
                    let _ = one.inbox.take().ok_or(BAD)?.send(In::End);
                    one.left.send_modify(|l| l.writes = true);
                }
            }
            Frame::Stop { stream } => {
                if let Some(one) = all.get(&stream) {
                    let mut room = lock(&one.room);
                    room.gone = true;
                    room.wake();
                    drop(room);
                    one.left.send_modify(|l| l.reads = true);
                }
            }
            _ => return Err(BAD),
        }
        Ok(())
    }

    /// The connection is gone, and its streams with it; `None`: all of them.
    pub fn broken(&self, conn: Option<u32>) {
        lock(&self.all).retain(|_, one| {
            let gone = conn.is_none_or(|c| c == one.conn);
            if gone {
                let mut room = lock(&one.room);
                room.gone = true;
                room.wake();
            }
            !gone
        });
    }
}

/// A stream that nobody uses yet. Let go of, it ends.
pub struct Pair {
    writing: Writing,
    reading: Reading,
    leaving: Leaving,
}

impl core::fmt::Debug for Pair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Pair")
            .field(&self.reading.half.stream)
            .finish()
    }
}

impl Pair {
    /// Tells when the other side let go of it.
    #[must_use]
    pub fn leaving(&self) -> Leaving {
        self.leaving.clone()
    }

    /// Takes it into use: from now on the other side may send. `hold` lives
    /// as long as one of the halves.
    #[must_use]
    pub fn take(mut self, hold: Option<Arc<dyn Any + Send + Sync>>) -> (Writer, Reader) {
        self.writing.half.hold.clone_from(&hold);
        self.reading.half.hold = hold;
        self.reading.allow(WINDOW);
        (Box::new(self.writing), Box::new(self.reading))
    }
}

/// One half in use; the stream is forgotten with the second.
struct Half {
    streams: Arc<Streams>,
    stream: u32,
    hold: Option<Arc<dyn Any + Send + Sync>>,
}

impl Drop for Half {
    fn drop(&mut self) {
        let mut all = lock(&self.streams.all);
        if let Some(one) = all.get_mut(&self.stream) {
            one.halves = one.halves.saturating_sub(1);
            if one.halves == 0 {
                all.remove(&self.stream);
            }
        }
    }
}

struct Writing {
    half: Half,
    room: Arc<Mutex<Room>>,
    ended: bool,
}

impl Writing {
    fn end(&mut self) {
        if !self.ended {
            self.ended = true;
            let stream = self.half.stream;
            self.half.streams.say(Frame::End { stream });
        }
    }
}

impl AsyncWrite for Writing {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut room = lock(&self.room);
        if room.gone || self.ended {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if room.bytes == 0 {
            room.waker = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let most = usize::try_from(room.bytes)
            .unwrap_or(MAX_DATA)
            .min(MAX_DATA);
        let bytes: Vec<u8> = buf.iter().take(most).copied().collect();
        let n = bytes.len();
        room.bytes = room
            .bytes
            .saturating_sub(u32::try_from(n).unwrap_or(u32::MAX));
        drop(room);
        let stream = self.half.stream;
        self.half.streams.say(Frame::Data { stream, bytes });
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.end();
        Poll::Ready(Ok(()))
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        self.end();
    }
}

struct Reading {
    half: Half,
    inbox: mpsc::UnboundedReceiver<In>,
    may_come: Arc<Mutex<u32>>,
    chunk: Vec<u8>,
    at: usize,
    /// Read and not yet told.
    eaten: u32,
    ended: bool,
}

impl Reading {
    /// The other side may send this many more bytes.
    fn allow(&self, bytes: u32) {
        let mut may = lock(&self.may_come);
        *may = may.saturating_add(bytes);
        drop(may);
        let stream = self.half.stream;
        self.half.streams.say(Frame::Credit { stream, bytes });
    }

    /// There is room again: said in steps, not for every byte.
    fn tell(&mut self) {
        if self.eaten >= WINDOW / 4 {
            let eaten = core::mem::take(&mut self.eaten);
            self.allow(eaten);
        }
    }
}

impl AsyncRead for Reading {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let rest = self.chunk.get(self.at..).unwrap_or_default();
            if !rest.is_empty() || buf.remaining() == 0 {
                let n = rest.len().min(buf.remaining());
                buf.put_slice(rest.get(..n).unwrap_or_default());
                self.at = self.at.saturating_add(n);
                self.eaten = self
                    .eaten
                    .saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
                self.tell();
                return Poll::Ready(Ok(()));
            }
            if self.ended {
                return Poll::Ready(Ok(()));
            }
            match self.inbox.poll_recv(cx) {
                Poll::Ready(Some(In::Bytes(bytes))) => {
                    self.chunk = bytes;
                    self.at = 0;
                }
                Poll::Ready(Some(In::End)) => self.ended = true,
                Poll::Ready(None) => {
                    return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()))
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        if !self.ended {
            let stream = self.half.stream;
            self.half.streams.say(Frame::Stop { stream });
        }
    }
}
