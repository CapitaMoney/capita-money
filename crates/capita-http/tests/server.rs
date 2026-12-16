// Capita Money – capita-http
// SPDX-License-Identifier: AGPL-3.0-only

//! The server against callers who are slow, silent, hostile or many, on real
//! connections.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use capita_http::{Lane, Limits, Refused, Request, Response, Rule, Server, Service};

const BIG: usize = 32 * 1024 * 1024;
const FILE: usize = 300_000;

#[derive(Default)]
struct Probe {
    /// Lets the requests to `/wait` go.
    released: AtomicBool,
    /// Requests to `/wait` that reached a thread.
    waiting: AtomicUsize,
}

impl Service for Probe {
    fn rule(_method: &str, target: &str) -> Rule {
        let (body_limit, lane) = match target {
            "/small" => (100, Lane::Own),
            "/wait" => (0, Lane::Waiting),
            "/outside" => (0, Lane::Outside),
            "/hold" => (1000, Lane::Waiting),
            _ => (64 * 1024, Lane::Own),
        };
        Rule { body_limit, lane }
    }

    fn refusal(why: Refused) -> Response {
        Response::new(why.status(), why.message())
    }

    fn answer(&self, request: Request) -> Response {
        match request.path() {
            "/wait" => {
                self.waiting.fetch_add(1, Ordering::SeqCst);
                while !self.released.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Response::new(200, format!("queued {}", request.queued.as_millis()))
            }
            "/hold" => {
                self.waiting.fetch_add(1, Ordering::SeqCst);
                while !self.released.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Response::new(200, "")
            }
            "/panic" => panic!("a fault in the service"),
            "/big" => Response::new(200, vec![b'x'; BIG]),
            "/file" => {
                let path = std::env::temp_dir().join(format!(
                    "capita-http-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                std::fs::write(&path, vec![b'f'; FILE]).unwrap();
                let file = std::fs::File::open(&path).unwrap();
                std::fs::remove_file(&path).unwrap();
                Response::file(file).unwrap()
            }
            _ => Response::new(
                200,
                format!(
                    "{} {} {}",
                    request.method,
                    request.target,
                    String::from_utf8_lossy(&request.body)
                ),
            )
            .header("x-probe", "yes"),
        }
    }
}

/// Short times, so that the tests of them end soon.
fn limits() -> Limits {
    Limits {
        connections: 64,
        head: Duration::from_secs(10),
        body: Duration::from_secs(10),
        body_rate: 1024 * 1024,
        stall: Duration::from_secs(10),
        bodies: 1024 * 1024,
        threads: [2, 2, 2],
    }
}

struct Running {
    server: Arc<Server>,
    probe: Arc<Probe>,
    address: SocketAddr,
    thread: Option<std::thread::JoinHandle<std::io::Result<()>>>,
}

impl Running {
    fn start(limits: Limits) -> Self {
        let server = Arc::new(Server::bind("127.0.0.1:0").unwrap().with_limits(limits));
        let probe = Arc::new(Probe::default());
        let address = server.local_addr().unwrap();
        let (s, p) = (server.clone(), probe.clone());
        let thread = Some(std::thread::spawn(move || s.serve(&*p)));
        Self {
            server,
            probe,
            address,
            thread,
        }
    }

    /// A connection with `bytes` already sent.
    fn send(&self, bytes: &str) -> TcpStream {
        let mut caller = TcpStream::connect(self.address).unwrap();
        caller
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        caller.write_all(bytes.as_bytes()).unwrap();
        caller
    }

    /// Everything the server says to `bytes` until it closes.
    fn exchange(&self, bytes: &str) -> String {
        everything(self.send(bytes))
    }

    /// One `GET`, answered and closed.
    fn get(&self, path: &str) -> String {
        self.exchange(&format!(
            "GET {path} HTTP/1.1\r\nHost: s\r\nConnection: close\r\n\r\n"
        ))
    }

    fn post(&self, path: &str, body: &str) -> String {
        self.exchange(&format!(
            "POST {path} HTTP/1.1\r\nHost: s\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.probe.released.store(true, Ordering::SeqCst);
        self.server.stop();
        let done = self.thread.take().unwrap().join();
        if !std::thread::panicking() {
            done.unwrap().unwrap();
        }
    }
}

fn everything(mut caller: TcpStream) -> String {
    let mut all = Vec::new();
    // a reset after the answer is an end like any other
    let _ = caller.read_to_end(&mut all);
    String::from_utf8_lossy(&all).into_owned()
}

/// The statuses of all answers in `text`.
fn statuses(text: &str) -> Vec<u16> {
    text.match_indices("HTTP/1.1 ")
        .map(|(at, lead)| text[at + lead.len()..][..3].parse().unwrap())
        .collect()
}

/// The status of the next answer on an open connection, its body read.
fn next_answer(reader: &mut BufReader<&TcpStream>) -> (u16, String) {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let status = line.split(' ').nth(1).unwrap_or("0").parse().unwrap();
    let mut length = 0;
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (status, String::from_utf8(body).unwrap())
}

fn soon<T>(what: &str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = run();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{what} took {:?}",
        start.elapsed()
    );
    out
}

#[test]
fn a_request_and_its_answer() {
    let s = Running::start(limits());
    let answer = s.post("/echo?a=1", "hello");
    assert_eq!(statuses(&answer), [200]);
    assert!(answer.contains("x-probe: yes"), "{answer}");
    assert!(answer.ends_with("POST /echo?a=1 hello"), "{answer}");
}

/// Task A.10: a caller who announces a body and never sends it.
#[test]
fn callers_who_never_send_their_body_hold_no_thread() {
    let s = Running::start(limits());
    let silent: Vec<TcpStream> = (0..40)
        .map(|_| s.send("POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 2000\r\n\r\n"))
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    for _ in 0..4 {
        assert_eq!(statuses(&soon("a request", || s.get("/quick"))), [200]);
        assert_eq!(statuses(&soon("a body", || s.post("/echo", "x"))), [200]);
    }
    drop(silent);
}

#[test]
fn a_body_that_does_not_arrive_in_time_is_refused() {
    let s = Running::start(Limits {
        body: Duration::from_millis(500),
        ..limits()
    });
    let answer = soon("the refusal", || {
        s.exchange("POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 100\r\n\r\nten bytes!")
    });
    assert_eq!(statuses(&answer), [408], "{answer}");
}

#[test]
fn a_slow_body_within_its_time_arrives() {
    let s = Running::start(limits());
    let mut caller =
        s.send("POST /echo HTTP/1.1\r\nHost: s\r\nConnection: close\r\nContent-Length: 9\r\n\r\n");
    for piece in ["one", "two", "333"] {
        std::thread::sleep(Duration::from_millis(100));
        caller.write_all(piece.as_bytes()).unwrap();
    }
    assert!(everything(caller).ends_with("onetwo333"));
}

#[test]
fn a_head_that_never_ends_and_an_idle_connection_are_closed() {
    let s = Running::start(Limits {
        head: Duration::from_millis(500),
        ..limits()
    });
    assert_eq!(
        soon("half a head", || s.exchange("GET /quick HTTP/1.1\r\nHo")),
        ""
    );
    assert_eq!(soon("silence", || s.exchange("")), "");
    let kept = soon("an idle connection", || {
        s.exchange("GET /quick HTTP/1.1\r\nHost: s\r\n\r\n")
    });
    assert_eq!(statuses(&kept), [200]);
}

#[test]
fn an_announced_length_costs_nothing() {
    let s = Running::start(limits());
    // the second is past what `hyper` counts to, and refused by it
    for (length, status) in [("1000000000000000", 413), ("18446744073709551614", 431)] {
        let answer = soon("the refusal", || {
            s.exchange(&format!(
                "POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: {length}\r\n\r\nabc"
            ))
        });
        assert_eq!(statuses(&answer), [status], "{answer}");
    }
    assert_eq!(statuses(&s.get("/quick")), [200]);
}

#[test]
fn a_body_longer_than_its_rule_is_refused() {
    let s = Running::start(limits());
    assert_eq!(statuses(&s.post("/small", &"a".repeat(100))), [200]);
    assert_eq!(statuses(&s.post("/small", &"a".repeat(101))), [413]);
}

/// What follows a body that was not read is never read as a request.
#[test]
fn the_rest_of_a_body_is_never_a_request() {
    let s = Running::start(limits());
    let hidden = "GET /hidden HTTP/1.1\r\nHost: s\r\n\r\n";
    let body = format!("{}{hidden}", "a".repeat(101));
    let answer = s.exchange(&format!(
        "POST /small HTTP/1.1\r\nHost: s\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
        body.len()
    ));
    assert_eq!(statuses(&answer), [413], "{answer}");
}

/// Where a request ends must not be a matter of opinion (request smuggling,
/// CVE-2026-66752 and -66753 of the library used before).
#[test]
fn a_request_framed_in_doubt_is_refused_or_ends_the_connection() {
    let s = Running::start(limits());
    let hidden = "GET /hidden HTTP/1.1\r\nHost: s\r\n\r\n";
    for (version, headers) in [
        ("1.1", "Transfer-Encoding: gzip\r\nContent-Length: 0\r\n"),
        ("1.1", "Transfer-Encoding: chunked, gzip\r\n"),
        ("1.1", "Transfer-Encoding: xchunked\r\n"),
        ("1.0", "Transfer-Encoding: chunked\r\n"),
        ("1.1", "Content-Length: 0\r\nContent-Length: 5\r\n"),
        ("1.1", "Content-Length: +5\r\n"),
        ("1.1", "X-Probe: a\rContent-Length: 5\r\n"),
        ("1.1", "X-Probe : a\r\n"),
    ] {
        let answer = soon(headers, || {
            s.exchange(&format!(
                "POST /echo HTTP/{version}\r\nHost: s\r\n{headers}\r\n{hidden}"
            ))
        });
        assert_eq!(
            statuses_of_any_version(&answer),
            [400],
            "{headers:?}: {answer}"
        );
    }
    // Both lengths: the chunks count, and nothing after them is read.
    let answer = soon("both lengths", || {
        s.exchange(&format!(
            "POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n{hidden}"
        ))
    });
    assert_eq!(statuses(&answer), [200], "{answer}");
    assert!(answer.ends_with("POST /echo hi"), "{answer}");
}

fn statuses_of_any_version(text: &str) -> Vec<u16> {
    statuses(&text.replace("HTTP/1.0 ", "HTTP/1.1 "))
}

#[test]
fn requests_on_one_connection_are_answered_in_order() {
    let s = Running::start(limits());
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: s\r\n\r\n");
    let caller = s.send(&format!("{}{}{}", get("/a"), get("/outside"), get("/b")));
    let mut reader = BufReader::new(&caller);
    for path in ["/a", "/outside", "/b"] {
        assert_eq!(next_answer(&mut reader), (200, format!("GET {path} ")));
    }
}

/// Long polls have threads of their own: however many wait, the rest is
/// answered; those in the queue learn how long they were there.
#[test]
fn long_waits_do_not_delay_the_others() {
    let s = Running::start(limits());
    let waiting: Vec<TcpStream> = (0..6)
        .map(|_| s.send("GET /wait HTTP/1.1\r\nHost: s\r\nConnection: close\r\n\r\n"))
        .collect();
    while s.probe.waiting.load(Ordering::SeqCst) < 2 {
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..4 {
        assert_eq!(statuses(&soon("own", || s.get("/quick"))), [200]);
        assert_eq!(statuses(&soon("outside", || s.get("/outside"))), [200]);
    }
    assert_eq!(s.probe.waiting.load(Ordering::SeqCst), 2);
    std::thread::sleep(Duration::from_millis(200));
    s.probe.released.store(true, Ordering::SeqCst);
    let queued: Vec<u64> = waiting
        .into_iter()
        .map(|caller| {
            let answer = everything(caller);
            answer.rsplit(' ').next().unwrap().parse().unwrap()
        })
        .collect();
    assert_eq!(
        queued.iter().filter(|ms| **ms >= 200).count(),
        4,
        "{queued:?}"
    );
}

#[test]
fn the_bodies_held_together_have_bounded_room() {
    let s = Running::start(Limits {
        bodies: 1000,
        ..limits()
    });
    let head = "POST /echo HTTP/1.1\r\nHost: s\r\nConnection: close\r\nContent-Length: 700\r\n\r\n";
    let mut first = s.send(&format!("{head}{}", "a".repeat(600)));
    std::thread::sleep(Duration::from_millis(200));
    let second = soon("no room", || {
        s.exchange(&format!("{head}{}", "b".repeat(600)))
    });
    assert_eq!(statuses(&second), [503], "{second}");
    first.write_all("a".repeat(100).as_bytes()).unwrap();
    assert_eq!(statuses(&everything(first)), [200]);
    // the room is free again
    assert_eq!(statuses(&s.post("/echo", &"c".repeat(900))), [200]);
}

#[test]
fn a_fault_in_the_service_costs_one_answer() {
    let s = Running::start(limits());
    for _ in 0..6 {
        assert_eq!(statuses(&s.get("/panic")), [500]);
    }
    assert_eq!(statuses(&s.get("/quick")), [200]);
}

#[test]
fn an_answer_nobody_reads_is_given_up() {
    let s = Running::start(Limits {
        stall: Duration::from_millis(500),
        ..limits()
    });
    let mut silent: Vec<TcpStream> = (0..4)
        .map(|_| s.send("GET /big HTTP/1.1\r\nHost: s\r\n\r\n"))
        .collect();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(statuses(&soon("others", || s.get("/quick"))), [200]);
    for caller in &mut silent {
        let mut got = Vec::new();
        let _ = caller.read_to_end(&mut got);
        assert!(got.len() < BIG, "the whole answer was kept: {}", got.len());
    }
}

/// The idle time does not cut a caller who takes an answer slowly.
#[test]
fn a_slow_reader_gets_the_whole_answer() {
    let s = Running::start(Limits {
        head: Duration::from_millis(500),
        ..limits()
    });
    let mut caller = s.send("GET /big HTTP/1.1\r\nHost: s\r\n\r\n");
    std::thread::sleep(Duration::from_millis(1500));
    let mut got = Vec::new();
    let _ = caller.read_to_end(&mut got);
    assert!(got.len() > BIG, "cut off after {} bytes", got.len());
}

/// Who leaves while waiting for a thread leaves nothing behind.
#[test]
fn a_caller_who_leaves_the_queue_is_not_answered() {
    let s = Running::start(Limits {
        threads: [2, 2, 1],
        ..limits()
    });
    let wait = "GET /wait HTTP/1.1\r\nHost: s\r\nConnection: close\r\n\r\n";
    let first = s.send(wait);
    while s.probe.waiting.load(Ordering::SeqCst) < 1 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let left: Vec<TcpStream> = (0..5).map(|_| s.send(wait)).collect();
    std::thread::sleep(Duration::from_millis(100));
    drop(left);
    std::thread::sleep(Duration::from_millis(100));
    let last = s.send(wait);
    std::thread::sleep(Duration::from_millis(100));
    s.probe.released.store(true, Ordering::SeqCst);
    assert_eq!(statuses(&everything(first)), [200]);
    assert_eq!(statuses(&everything(last)), [200]);
    assert_eq!(s.probe.waiting.load(Ordering::SeqCst), 2);
}

#[test]
fn a_caller_who_leaves_the_queue_gives_back_the_room_of_the_body() {
    let s = Running::start(Limits {
        bodies: 1000,
        threads: [2, 2, 1],
        ..limits()
    });
    let hold = |bytes: usize| {
        s.send(&format!(
            "POST /hold HTTP/1.1\r\nHost: s\r\nConnection: close\r\nContent-Length: {bytes}\r\n\r\n{}",
            "h".repeat(bytes)
        ))
    };
    let first = hold(600);
    while s.probe.waiting.load(Ordering::SeqCst) < 1 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let second = hold(300);
    std::thread::sleep(Duration::from_millis(100));
    drop(second);
    std::thread::sleep(Duration::from_millis(100));
    // 600 of 1000 are still held
    assert_eq!(statuses(&s.post("/echo", &"e".repeat(400))), [200]);
    s.probe.released.store(true, Ordering::SeqCst);
    assert_eq!(statuses(&everything(first)), [200]);
}

#[test]
fn a_caller_who_asks_first_is_told_to_go_on() {
    let s = Running::start(limits());
    let mut caller = s.send(
        "POST /echo HTTP/1.1\r\nHost: s\r\nConnection: close\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\n",
    );
    let mut line = [0; 25];
    caller.read_exact(&mut line).unwrap();
    assert_eq!(&line, b"HTTP/1.1 100 Continue\r\n\r\n");
    caller.write_all(b"ok").unwrap();
    assert!(everything(caller).ends_with("POST /echo ok"));
    // too long: refused before a byte of it is sent
    let answer = s.exchange(
        "POST /small HTTP/1.1\r\nHost: s\r\nExpect: 100-continue\r\nContent-Length: 101\r\n\r\n",
    );
    assert_eq!(statuses(&answer), [413], "{answer}");
}

#[test]
fn a_file_is_sent_whole() {
    let s = Running::start(limits());
    let answer = s.get("/file");
    assert_eq!(statuses(&answer), [200]);
    assert!(answer.contains(&format!("content-length: {FILE}")));
    let (_, body) = answer.split_once("\r\n\r\n").unwrap();
    assert_eq!(body.len(), FILE);
    assert!(body.bytes().all(|b| b == b'f'));
}

/// Browsers and proxies open several connections at once and keep them open;
/// every one is answered (task A.9).
#[test]
fn callers_who_connect_at_once_and_stay_connected_are_all_answered() {
    let s = Running::start(limits());
    let mut callers: Vec<TcpStream> = (0..32).map(|_| s.send("")).collect();
    for caller in &mut callers {
        caller
            .write_all(b"GET /quick HTTP/1.1\r\nHost: s\r\n\r\n")
            .unwrap();
    }
    for caller in &callers {
        assert_eq!(next_answer(&mut BufReader::new(caller)).0, 200);
    }
}

/// However many callers stay silent: a new one gets in, in place of the one
/// waited on longest.
#[test]
fn silent_callers_never_keep_a_new_one_out() {
    let s = Running::start(Limits {
        connections: 8,
        head: Duration::from_secs(60),
        body: Duration::from_secs(60),
        ..limits()
    });
    let mut first = s.send("");
    let silent: Vec<TcpStream> = (0..24)
        .map(|n| {
            s.send(
                [
                    "",
                    "GET /quick HTTP/1.1\r\nHo",
                    "POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 9\r\n\r\nhalf",
                ][n % 3],
            )
        })
        .collect();
    for _ in 0..3 {
        assert_eq!(statuses(&soon("a new caller", || s.get("/quick"))), [200]);
    }
    let mut byte = [0];
    assert!(
        !matches!(first.read(&mut byte), Ok(1..)),
        "the oldest was not closed"
    );
    drop(silent);
}

#[test]
fn a_caller_a_thread_works_for_keeps_its_place() {
    let s = Running::start(Limits {
        connections: 2,
        ..limits()
    });
    let wait = "GET /wait HTTP/1.1\r\nHost: s\r\nConnection: close\r\n\r\n";
    let polls = [s.send(wait), s.send(wait)];
    while s.probe.waiting.load(Ordering::SeqCst) < 2 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let third = s.send("GET /quick HTTP/1.1\r\nHost: s\r\nConnection: close\r\n\r\n");
    std::thread::sleep(Duration::from_millis(200));
    s.probe.released.store(true, Ordering::SeqCst);
    for caller in polls {
        assert_eq!(statuses(&everything(caller)), [200]);
    }
    assert_eq!(statuses(&everything(third)), [200]);
}

/// A few large bodies that stop coming do not keep the room for ever.
#[test]
fn an_old_body_makes_room_for_a_new_one() {
    let s = Running::start(Limits {
        bodies: 1000,
        body: Duration::from_millis(500),
        body_rate: 50,
        ..limits()
    });
    let head = "POST /echo HTTP/1.1\r\nHost: s\r\nConnection: close\r\nContent-Length: 700\r\n\r\n";
    let stuck = s.send(&format!("{head}{}", "a".repeat(600)));
    std::thread::sleep(Duration::from_millis(700));
    let answer = soon("room", || s.exchange(&format!("{head}{}", "b".repeat(700))));
    assert_eq!(statuses(&answer), [200], "{answer}");
    assert_eq!(everything(stuck), "");
}
