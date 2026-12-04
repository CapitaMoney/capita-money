// Capita Money – capita-keyshare-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The holder's interface (JSON over HTTP).
//!
//! ```text
//! GET  /v1/info              who it is; whether it holds a share, of which key
//! POST /v1/evaluate          an identity service's ask → its answer with proofs
//! POST /v1/board             open a board (plan signed by this holder)
//! GET  /v1/board/<id>        what the board shows
//! POST /v1/board/<id>        a post: {"deal": …} | {"complaints": …} | {"confirm": …}
//! ```
//!
//! The log names the client and the number of inputs, never an input (they
//! are blinded anyway).

use std::io::Read;
use std::sync::{Mutex, RwLock};

use capita_keyshare::{answer, Gate, Holder, HolderSecret, KeyRecord, KeyShare, Refused};
use rand_core::OsRng;
use serde_json::{json, Value};

use crate::board::{Board, Opening, Post};
use crate::{hex, unhex_n};

/// Largest request body: 256 KiB (a deal for 64 holders is about 30 KiB).
pub const MAX_BODY: u64 = 256 * 1024;

struct Keyed {
    share: KeyShare,
    record: KeyRecord,
    key_id: [u8; 16],
    gate: Mutex<Gate>,
}

/// A share holder.
pub struct Node {
    me: HolderSecret,
    url: String,
    keyed: RwLock<Option<Keyed>>,
    board: Option<Mutex<Board>>,
    clock: fn() -> u64,
}

/// The status of a refused ask.
#[must_use]
pub const fn status_of(refused: Refused) -> u16 {
    match refused {
        Refused::UnknownClient | Refused::Signature => 403,
        Refused::Stale | Refused::Replayed => 409,
        Refused::OverQuota => 429,
        Refused::WrongKey | Refused::Malformed => 400,
    }
}

fn refuse(status: u16, code: &str) -> (u16, Value) {
    (status, json!({ "error": code }))
}

impl Node {
    /// A holder without a share yet (it may host a board).
    #[must_use]
    pub fn new(me: HolderSecret, url: String, board: bool) -> Self {
        let own = me.public(0, &url);
        Self {
            me,
            url,
            keyed: RwLock::new(None),
            board: board.then(|| Mutex::new(Board::new(own))),
            clock: crate::now,
        }
    }

    /// The same with another clock (tests).
    #[must_use]
    pub fn with_clock(mut self, clock: fn() -> u64) -> Self {
        self.clock = clock;
        self
    }

    /// Puts the holder's share in, with the record it belongs to and the
    /// gate in front of it.
    ///
    /// # Errors
    /// If the share is not this holder's share of the record.
    pub fn put_key(&self, share: KeyShare, record: KeyRecord, gate: Gate) -> Result<(), String> {
        let mine = record
            .holders
            .iter()
            .any(|h| h.holder.index == share.index && h.holder.sign == self.me.verifying_key());
        if !mine || !share.fits(&record) {
            return Err("the share is not this holder's share of the record".into());
        }
        let key_id = record.key_id();
        let mut keyed = self.keyed.write().map_err(|_| "lock poisoned")?;
        *keyed = Some(Keyed {
            share,
            record,
            key_id,
            gate: Mutex::new(gate),
        });
        Ok(())
    }

    /// A new gate in front of the share (another list of clients), the
    /// counts starting afresh.
    ///
    /// # Errors
    /// If the holder has no share yet.
    pub fn replace_gate(&self, gate: Gate) -> Result<(), String> {
        let keyed = self.keyed.read().map_err(|_| "lock poisoned")?;
        let k = keyed.as_ref().ok_or("no share yet")?;
        let mut old = k.gate.lock().map_err(|_| "lock poisoned")?;
        *old = gate;
        Ok(())
    }

    /// This holder as the board knows it.
    #[must_use]
    pub fn public(&self) -> Holder {
        self.me.public(0, &self.url)
    }

    fn info(&self) -> (u16, Value) {
        let me = self.public();
        let mut out = serde_json::Map::new();
        out.insert("sign".into(), json!(hex(&me.sign)));
        out.insert("seal".into(), json!(hex(&me.seal)));
        out.insert("url".into(), json!(self.url));
        out.insert("board".into(), json!(self.board.is_some()));
        let keyed = self.keyed.read().ok();
        let k = keyed.as_ref().and_then(|k| k.as_ref());
        out.insert("ready".into(), json!(k.is_some()));
        if let Some(k) = k {
            out.insert("index".into(), json!(k.share.index));
            out.insert("keyId".into(), json!(hex(&k.key_id)));
            out.insert("threshold".into(), json!(k.record.threshold));
            out.insert("holders".into(), json!(k.record.holders.len()));
        }
        (200, Value::Object(out))
    }

    fn evaluate(&self, body: &[u8]) -> (u16, Value) {
        let Ok(keyed) = self.keyed.read() else {
            return refuse(500, "internal");
        };
        let Some(k) = keyed.as_ref() else {
            return refuse(503, "no-key");
        };
        let Ok(ask) = serde_json::from_slice::<capita_keyshare::Ask>(body) else {
            return refuse(400, "malformed");
        };
        let now = (self.clock)();
        let admitted = match k.gate.lock() {
            Ok(mut gate) => {
                let name = gate.client(&ask.client).unwrap_or("unknown").to_owned();
                (gate.admit(&ask, &k.key_id, now), name)
            }
            Err(_) => return refuse(500, "internal"),
        };
        let (admitted, client) = admitted;
        let result = admitted.and_then(|()| answer(&k.share, &k.record, &ask, &mut OsRng));
        let inputs = ask.blinded.len();
        match result {
            Ok(answer) => {
                eprintln!("evaluate {client}: {inputs} inputs");
                (200, serde_json::to_value(answer).unwrap_or(Value::Null))
            }
            Err(refused) => {
                eprintln!(
                    "evaluate {client}: {inputs} inputs refused ({})",
                    refused.code()
                );
                refuse(status_of(refused), refused.code())
            }
        }
    }

    fn board(&self, method: &str, rest: &str, body: &[u8]) -> (u16, Value) {
        let Some(board) = &self.board else {
            return refuse(404, "no-board");
        };
        let Ok(mut board) = board.lock() else {
            return refuse(500, "internal");
        };
        let now = (self.clock)();
        match (method, rest) {
            ("POST", "") => {
                let Ok(opening) = serde_json::from_slice::<Opening>(body) else {
                    return refuse(400, "malformed");
                };
                match board.open(&opening, now) {
                    Ok(id) => {
                        eprintln!("board {} opened", hex(&id));
                        (200, json!({ "id": hex(&id) }))
                    }
                    Err(r) => refuse(r.status(), r.code()),
                }
            }
            (method, id) => {
                let Some(id) = id.strip_prefix('/').and_then(unhex_n::<32>) else {
                    return refuse(404, "not-found");
                };
                match method {
                    "GET" => match board.view(&id, now) {
                        Some(view) => (200, serde_json::to_value(view).unwrap_or(Value::Null)),
                        None => refuse(404, "unknown"),
                    },
                    "POST" => {
                        let Ok(post) = serde_json::from_slice::<Post>(body) else {
                            return refuse(400, "malformed");
                        };
                        let what = match &post {
                            Post::Deal(d) => format!("deal of dealer {}", d.dealer),
                            Post::Complaints(c) => format!("complaints of holder {}", c.holder),
                            Post::Confirm(c) => format!("confirmation of holder {}", c.holder),
                        };
                        match board.post(&id, post, now) {
                            Ok(()) => {
                                eprintln!("board {}: {what}", hex(&id));
                                (200, json!({ "ok": true }))
                            }
                            Err(r) => {
                                eprintln!("board {}: {what} refused ({r})", hex(&id));
                                refuse(r.status(), r.code())
                            }
                        }
                    }
                    _ => refuse(405, "method"),
                }
            }
        }
    }

    /// Answers one request: status and JSON.
    #[must_use]
    pub fn handle(&self, method: &str, url: &str, body: &[u8]) -> (u16, Value) {
        let path = url.split('?').next().unwrap_or_default();
        match (method, path) {
            ("GET", "/v1/info") => self.info(),
            ("POST", "/v1/evaluate") => self.evaluate(body),
            (method, path) => match path.strip_prefix("/v1/board") {
                Some(rest) => self.board(method, rest, body),
                None => refuse(404, "not-found"),
            },
        }
    }
}

/// Serves on `listen` until the process ends.
///
/// # Errors
/// If it cannot listen there.
pub fn serve(node: &Node, listen: &str) -> Result<(), String> {
    let server = tiny_http::Server::http(listen).map_err(|e| format!("{listen}: {e}"))?;
    eprintln!("capita-keyshare: listening on {listen}");
    serve_on(node, &server);
    Ok(())
}

/// Serves on a server already listening (tests: port 0), with four
/// threads, until the server is unblocked.
pub fn serve_on(node: &Node, server: &tiny_http::Server) {
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Ok(mut request) = server.recv() {
                    let mut body = Vec::new();
                    let read = request
                        .as_reader()
                        .take(MAX_BODY.saturating_add(1))
                        .read_to_end(&mut body);
                    let too_big = u64::try_from(body.len()).map_or(true, |n| n > MAX_BODY);
                    let (status, value) = if read.is_err() || too_big {
                        refuse(413, "too-large")
                    } else {
                        node.handle(request.method().as_str(), request.url(), &body)
                    };
                    let mut response = tiny_http::Response::from_string(value.to_string())
                        .with_status_code(status);
                    if let Ok(h) = tiny_http::Header::from_bytes(
                        &b"Content-Type"[..],
                        &b"application/json"[..],
                    ) {
                        response.add_header(h);
                    }
                    let _ = request.respond(response);
                }
            });
        }
    });
}
