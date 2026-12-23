// Capita Money – capita-http
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The HTTP server of the services (door, issuer, key shares), ADR 0040.
//!
//! The callers are apps and browsers nobody here controls: one may be slow,
//! silent or hostile, and the others must not notice. So one thread does all
//! the reading and writing without ever waiting for a single caller, and a
//! thread of a service only gets a request that has arrived whole. Where a
//! request begins and ends (lengths, chunks, line ends) is judged by `hyper`.
//!
//! The limits, for every service alike ([`Limits`]):
//!
//! - a head that does not arrive, and a connection left idle, are closed;
//! - a body has a time to arrive that grows with its length, and gets no
//!   memory before it arrives;
//! - an answer nobody reads is given up;
//! - connections, and the bytes of bodies held, are bounded – and when either
//!   runs out, the caller waited on longest makes way, so that no number of
//!   silent ones keeps a new one out. A request a thread works on stays.
//!
//! Not done here: TLS, and limits by caller address – the web server in
//! front does both.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::Future;
use std::io::{self, Read};
use std::net::{SocketAddr, TcpListener as StdListener, ToSocketAddrs};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::StatusCode;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch, Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout, Sleep};

/// Largest head (request line and headers), in bytes.
const HEAD_LIMIT: usize = 16 * 1024;
/// A file is sent in pieces of this size.
const PIECE: u64 = 64 * 1024;

/// Which threads answer a request. Each lane has threads of its own, so a
/// request that takes long delays its own lane only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Answered from what the service holds.
    Own,
    /// Asks another server, or computes for long.
    Outside,
    /// Waits on purpose for something to happen (a long poll).
    Waiting,
}

/// What a request may cost, settled before its body is read.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    /// Longest body, in bytes.
    pub body_limit: usize,
    /// Which threads answer.
    pub lane: Lane,
}

/// Why the server answers a request itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The body is longer than the rule allows.
    TooLong,
    /// The body did not arrive in time.
    Late,
    /// The body broke off or was garbled.
    Unreadable,
    /// Too many bytes of bodies are held at once.
    Busy,
    /// The service failed on the request.
    Failed,
}

impl Refused {
    /// The HTTP status that says so.
    #[must_use]
    pub const fn status(self) -> u16 {
        match self {
            Self::TooLong => 413,
            Self::Late => 408,
            Self::Unreadable => 400,
            Self::Busy => 503,
            Self::Failed => 500,
        }
    }

    /// In words.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::TooLong => "request too long",
            Self::Late => "request came too slowly",
            Self::Unreadable => "unreadable request",
            Self::Busy => "too busy, try again",
            Self::Failed => "internal fault",
        }
    }
}

/// A request that has arrived whole.
#[derive(Debug)]
pub struct Request {
    /// `GET`, `POST`, …
    pub method: String,
    /// Path and query as sent.
    pub target: String,
    /// The body.
    pub body: Vec<u8>,
    /// How long it waited for a thread.
    pub queued: Duration,
    headers: HeaderMap,
}

impl Request {
    /// Path without the query.
    #[must_use]
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    /// The first header of this name, if it is text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

/// An answer. Header names and values are fixed text of the program: nothing
/// a caller sent can become a header.
#[derive(Debug)]
pub struct Response {
    status: u16,
    headers: Vec<(&'static str, &'static str)>,
    location: Option<HeaderValue>,
    body: Payload,
}

impl Response {
    /// A status and a body (empty: `""`).
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        let body = Bytes::from(body.into());
        Self {
            status,
            headers: Vec::new(),
            location: None,
            body: Payload::Whole((!body.is_empty()).then_some(body)),
        }
    }

    /// A JSON answer; `json` is the text (or a value that prints as it).
    #[must_use]
    pub fn json(status: u16, json: &impl ToString) -> Self {
        Self::new(status, json.to_string())
            .header("content-type", "application/json; charset=utf-8")
    }

    /// A file, sent piece by piece as the caller takes it.
    ///
    /// # Errors
    /// If the length of the file cannot be read.
    pub fn file(file: std::fs::File) -> io::Result<Self> {
        let left = file.metadata()?.len();
        Ok(Self {
            status: 200,
            headers: Vec::new(),
            location: None,
            body: Payload::File { file, left },
        })
    }

    /// Sends the browser on to another address.
    #[must_use]
    pub fn go_to(address: &str) -> Self {
        let mut out = Self::new(303, "").header("cache-control", "no-store");
        out.location = HeaderValue::from_str(address).ok();
        out
    }

    /// The same with one more header.
    #[must_use]
    pub fn header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }

    /// The HTTP status.
    #[must_use]
    pub const fn status(&self) -> u16 {
        self.status
    }

    fn wire(self) -> hyper::Response<Payload> {
        let mut out = hyper::Response::new(self.body);
        *out.status_mut() =
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if let Some(address) = self.location {
            out.headers_mut().insert("location", address);
        }
        for (name, value) in self.headers {
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                out.headers_mut().append(name, value);
            }
        }
        out
    }
}

/// What a service tells the server.
pub trait Service: Sync {
    /// What a request may cost. Asked before its body is read.
    fn rule(method: &str, target: &str) -> Rule;

    /// The answer to a request the server refuses itself, in the service's
    /// own form.
    fn refusal(why: Refused) -> Response;

    /// Answers one request, on a thread of the lane its rule names.
    fn answer(&self, request: Request) -> Response;
}

/// The limits of a server.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Connections open at once. A further caller takes the place of the one
    /// waited on longest.
    pub connections: usize,
    /// Time for a head to arrive – and so for which an idle connection is
    /// kept. Longer than a web server in front keeps one (nginx: 60 s), so
    /// that it is the one to close.
    pub head: Duration,
    /// Time for a body to arrive, plus a second for every `body_rate` bytes
    /// of it. A body older than this makes way when the room runs out.
    pub body: Duration,
    /// Slowest pace a long body may come at, in bytes a second.
    pub body_rate: usize,
    /// Longest an answer may make no progress.
    pub stall: Duration,
    /// Bytes of request bodies held at once, over all connections.
    pub bodies: usize,
    /// Threads of the lanes: own, outside, waiting.
    pub threads: [usize; 3],
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 512,
            head: Duration::from_secs(75),
            body: Duration::from_secs(20),
            body_rate: 32 * 1024,
            stall: Duration::from_secs(60),
            bodies: 128 * 1024 * 1024,
            threads: [4, 8, 64],
        }
    }
}

impl Limits {
    fn time_for_body(&self, length: usize) -> Duration {
        let extra = length.checked_div(self.body_rate).unwrap_or(0);
        self.body
            .saturating_add(Duration::from_secs(u64::try_from(extra).unwrap_or(0)))
    }
}

/// A listening server.
#[derive(Debug)]
pub struct Server {
    listener: StdListener,
    limits: Limits,
    stop: watch::Sender<bool>,
}

impl Server {
    /// Listens on `address`.
    ///
    /// # Errors
    /// If it cannot listen there.
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        Ok(Self {
            listener: StdListener::bind(address)?,
            limits: Limits::default(),
            stop: watch::channel(false).0,
        })
    }

    /// The same with other limits.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The address it listens on.
    ///
    /// # Errors
    /// If the system cannot tell.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Makes [`Server::serve`] return.
    pub fn stop(&self) {
        self.stop.send_replace(true);
    }

    /// Answers requests until [`Server::stop`].
    ///
    /// # Errors
    /// If the network side cannot be set up.
    pub fn serve<S: Service>(&self, service: &S) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let threads = self.limits.threads.map(|threads| threads.max(1));
        let [own, outside, waiting] = threads.map(|threads| {
            let (jobs, taken) = mpsc::channel();
            let free = Arc::new(Semaphore::new(threads));
            (Queue { free, jobs }, Mutex::new(taken))
        });
        let front = Arc::new(Front {
            rule: S::rule,
            refusal: S::refusal,
            own: own.0,
            outside: outside.0,
            waiting: waiting.0,
            held: Arc::new(AtomicUsize::new(0)),
            line: Mutex::default(),
            limits: self.limits,
        });
        let lanes = [own.1, outside.1, waiting.1];
        std::thread::scope(|scope| {
            for (jobs, threads) in lanes.iter().zip(threads) {
                for _ in 0..threads {
                    scope.spawn(move || work(service, jobs));
                }
            }
            let done = runtime.block_on(accept(listener, front, self.stop.subscribe()));
            // Ends the connections and with them the senders of the lanes:
            // the threads above finish.
            drop(runtime);
            done
        })
    }
}

/// The way to the threads of one lane.
struct Queue {
    /// As many turns as the lane has threads.
    free: Arc<Semaphore>,
    jobs: mpsc::Sender<Job>,
}

/// One request on its way to a thread.
struct Job {
    request: Request,
    held: Held,
    turn: OwnedSemaphorePermit,
    reply: oneshot::Sender<Response>,
}

/// The work of one thread of a lane.
fn work<S: Service>(service: &S, jobs: &Mutex<mpsc::Receiver<Job>>) {
    // One thread waits at the queue, the others behind it for their turn.
    let next = || jobs.lock().ok()?.recv().ok();
    while let Some(job) = next() {
        let Job {
            request,
            held,
            turn,
            reply,
        } = job;
        // The caller is gone: nothing to do.
        if reply.is_closed() {
            continue;
        }
        let answer = catch_unwind(AssertUnwindSafe(|| service.answer(request)))
            .unwrap_or_else(|_| S::refusal(Refused::Failed));
        drop((held, turn));
        let _ = reply.send(answer);
    }
}

/// The network side of a server.
struct Front {
    rule: fn(&str, &str) -> Rule,
    refusal: fn(Refused) -> Response,
    own: Queue,
    outside: Queue,
    waiting: Queue,
    held: Arc<AtomicUsize>,
    line: Mutex<Line>,
    limits: Limits,
}

/// One connection, as seen when places or room run out.
#[derive(Default)]
struct Caller {
    /// Its number in the line, 0 while it is not in it.
    number: AtomicU64,
    /// Bytes of its body held.
    bytes: AtomicUsize,
    /// Told to go.
    close: Notify,
}

/// The connections no thread works for, the longest waiting first.
#[derive(Default)]
struct Line {
    last: u64,
    waiting: BTreeMap<u64, (Arc<Caller>, Instant)>,
}

async fn accept(
    listener: StdListener,
    front: Arc<Front>,
    mut stop: watch::Receiver<bool>,
) -> io::Result<()> {
    let listener = TcpListener::from_std(listener)?;
    let places = Arc::new(Semaphore::new(front.limits.connections.max(1)));
    let accepting = async {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let Some(place) = front.place(&places).await else {
                        return;
                    };
                    tokio::spawn(connection(stream, Arc::clone(&front), place));
                }
                // No file handle free, or a caller gone before it was taken:
                // never a reason to stop listening.
                Err(_) => sleep(Duration::from_millis(50)).await,
            }
        }
    };
    tokio::select! {
        () = accepting => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
    Ok(())
}

/// Serves one connection, request after request.
async fn connection(stream: TcpStream, front: Arc<Front>, _place: OwnedSemaphorePermit) {
    let limits = front.limits;
    let stream = TokioIo::new(Stalling {
        stream,
        patience: limits.stall,
        stalled: None,
    });
    let caller = Arc::new(Caller::default());
    front.join(&caller);
    let service = {
        let (front, caller) = (Arc::clone(&front), Arc::clone(&caller));
        service_fn(move |request| {
            let (front, caller) = (Arc::clone(&front), Arc::clone(&caller));
            async move { Ok::<_, Infallible>(front.respond(request, &caller).await) }
        })
    };
    let served = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(limits.head)
        .max_buf_size(HEAD_LIMIT)
        .serve_connection(stream, service);
    tokio::select! {
        // An error here is the caller's (gone, too slow, malformed); what
        // could be answered, hyper has answered.
        _ = served => {}
        // Its place or its room is needed.
        () = caller.close.notified() => {}
    }
    front.leave(&caller);
}

impl Front {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts a caller at the end of the line.
    fn join(&self, caller: &Arc<Caller>) {
        let mut line = self.line();
        line.waiting.remove(&caller.number.load(Ordering::Relaxed));
        line.last = line.last.saturating_add(1);
        let number = line.last;
        line.waiting
            .insert(number, (Arc::clone(caller), Instant::now()));
        caller.number.store(number, Ordering::Relaxed);
    }

    /// Takes a caller out: it is gone, or a thread works for it.
    fn leave(&self, caller: &Caller) {
        self.line()
            .waiting
            .remove(&caller.number.swap(0, Ordering::Relaxed));
    }

    /// Tells the first in the line that `fits` to go; whether there was one.
    fn make_way(&self, fits: impl Fn(&Arc<Caller>, Instant) -> bool) -> bool {
        let mut line = self.line();
        let first = line
            .waiting
            .iter()
            .find(|(_, (caller, since))| fits(caller, *since))
            .map(|(number, _)| *number);
        let gone = first.and_then(|number| line.waiting.remove(&number));
        gone.map(|(caller, _)| caller.close.notify_one()).is_some()
    }

    /// A place for one more connection.
    async fn place(&self, places: &Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
        loop {
            if let Ok(place) = Arc::clone(places).try_acquire_owned() {
                return Some(place);
            }
            self.make_way(|_, _| true);
            // Until the one told to go has gone – or, if a thread works for
            // every one of them, until one is done.
            let next = Arc::clone(places).acquire_owned();
            if let Ok(place) = timeout(Duration::from_millis(10), next).await {
                return place.ok();
            }
        }
    }

    async fn respond(
        &self,
        request: hyper::Request<Incoming>,
        caller: &Arc<Caller>,
    ) -> hyper::Response<Payload> {
        // A request begins here: its caller starts again at the end.
        self.join(caller);
        let (head, body) = request.into_parts();
        let method = head.method.as_str().to_owned();
        let target = head
            .uri
            .path_and_query()
            .map_or("/", |target| target.as_str())
            .to_owned();
        let rule = (self.rule)(&method, &target);
        let mut held = Held {
            all: Arc::clone(&self.held),
            caller: Arc::clone(caller),
            mine: 0,
        };
        let body = match self.read(body, rule.body_limit, &mut held).await {
            Ok(body) => body,
            Err(why) => {
                // Path without query: a query may hold a code.
                let path = target.split('?').next().unwrap_or_default();
                eprintln!("{method} {path} {}", why.status());
                // The rest of the body is not read: the connection ends here.
                return (self.refusal)(why).header("connection", "close").wire();
            }
        };
        let request = Request {
            method,
            target,
            body,
            queued: Duration::ZERO,
            headers: head.headers,
        };
        self.answer(rule.lane, request, held, caller)
            .await
            .unwrap_or_else(|| (self.refusal)(Refused::Failed))
            .wire()
    }

    /// The answer of a thread of the lane; `None` if there is none.
    ///
    /// A request waits for its turn here, on its connection, and not among
    /// the threads: who leaves while waiting is gone with everything held for
    /// them.
    async fn answer(
        &self,
        lane: Lane,
        mut request: Request,
        held: Held,
        caller: &Arc<Caller>,
    ) -> Option<Response> {
        let queue = match lane {
            Lane::Own => &self.own,
            Lane::Outside => &self.outside,
            Lane::Waiting => &self.waiting,
        };
        let since = Instant::now();
        let turn = Arc::clone(&queue.free).acquire_owned().await.ok()?;
        request.queued = since.elapsed();
        // A thread works for this caller now: its place is its own.
        self.leave(caller);
        let (reply, answer) = oneshot::channel();
        let job = Job {
            request,
            held,
            turn,
            reply,
        };
        queue.jobs.send(job).ok()?;
        let answer = answer.await.ok();
        self.join(caller);
        answer
    }

    /// The whole body, or why it is refused.
    async fn read(
        &self,
        mut body: Incoming,
        limit: usize,
        held: &mut Held,
    ) -> Result<Vec<u8>, Refused> {
        // What the caller announces (nothing for chunks) sets the time, never
        // the room taken.
        let announced = body
            .size_hint()
            .exact()
            .map(|length| usize::try_from(length).unwrap_or(usize::MAX));
        if announced.is_some_and(|length| length > limit) {
            return Err(Refused::TooLong);
        }
        let arriving = async {
            let mut bytes = Vec::new();
            while let Some(frame) = body.frame().await {
                // Trailers are dropped.
                let Ok(piece) = frame.map_err(|_| Refused::Unreadable)?.into_data() else {
                    continue;
                };
                if piece.len() > limit.saturating_sub(bytes.len()) {
                    return Err(Refused::TooLong);
                }
                while !held.add(piece.len(), self.limits.bodies) {
                    // A body that has been coming for long makes room.
                    let made = self.make_way(|other, since| {
                        !Arc::ptr_eq(other, &held.caller)
                            && other.bytes.load(Ordering::Relaxed) > 0
                            && since.elapsed() >= self.limits.body
                    });
                    if !made {
                        return Err(Refused::Busy);
                    }
                    sleep(Duration::from_millis(1)).await;
                }
                bytes.extend_from_slice(&piece);
            }
            Ok(bytes)
        };
        let time = self.limits.time_for_body(announced.unwrap_or(limit));
        timeout(time, arriving).await.unwrap_or(Err(Refused::Late))
    }
}

/// The bytes of one body, counted in the room all bodies share; given back
/// when dropped.
struct Held {
    all: Arc<AtomicUsize>,
    caller: Arc<Caller>,
    mine: usize,
}

impl Held {
    fn add(&mut self, bytes: usize, room: usize) -> bool {
        let taken = self
            .all
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |all| {
                all.checked_add(bytes).filter(|all| *all <= room)
            })
            .is_ok();
        if taken {
            self.mine = self.mine.saturating_add(bytes);
            self.caller.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
        taken
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.all.fetch_sub(self.mine, Ordering::Relaxed);
        self.caller.bytes.fetch_sub(self.mine, Ordering::Relaxed);
    }
}

/// A connection that fails when writing to it makes no progress.
struct Stalling {
    stream: TcpStream,
    patience: Duration,
    stalled: Option<Pin<Box<Sleep>>>,
}

impl AsyncRead for Stalling {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}

impl AsyncWrite for Stalling {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.stream).poll_write(cx, data);
        if polled.is_ready() {
            self.stalled = None;
            return polled;
        }
        let patience = self.patience;
        let stalled = self
            .stalled
            .get_or_insert_with(|| Box::pin(sleep(patience)));
        stalled
            .as_mut()
            .poll(cx)
            .map(|()| Err(io::ErrorKind::TimedOut.into()))
    }

    // A TCP stream has nothing of its own to flush, and closing does not wait.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The body of an answer.
#[derive(Debug)]
enum Payload {
    Whole(Option<Bytes>),
    File { file: std::fs::File, left: u64 },
}

/// The next piece of a file. Read on the network thread: from a local disk,
/// and only when the caller has taken the one before.
fn piece(file: &mut std::fs::File, left: &mut u64) -> io::Result<Bytes> {
    let mut buffer = vec![0; usize::try_from((*left).min(PIECE)).unwrap_or(0)];
    let read = file.read(&mut buffer)?;
    if read == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    buffer.truncate(read);
    *left = left.saturating_sub(u64::try_from(read).unwrap_or(u64::MAX));
    Ok(buffer.into())
}

impl Body for Payload {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        Poll::Ready(match self.get_mut() {
            Self::Whole(bytes) => bytes.take().map(|bytes| Ok(Frame::data(bytes))),
            Self::File { left: 0, .. } => None,
            Self::File { file, left } => Some(piece(file, left).map(Frame::data)),
        })
    }

    fn is_end_stream(&self) -> bool {
        match self {
            Self::Whole(bytes) => bytes.is_none(),
            Self::File { left, .. } => *left == 0,
        }
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(match self {
            Self::Whole(bytes) => bytes
                .as_ref()
                .map_or(0, |bytes| u64::try_from(bytes.len()).unwrap_or(u64::MAX)),
            Self::File { left, .. } => *left,
        })
    }
}
