// SPDX-License-Identifier: AGPL-3.0-only
//! The interface: JSON over HTTP, the file as it is.
//!
//! ```text
//! GET  /v1/info          number and public key of the service
//! POST /v1/check/<case>  the file of a case of the ledger → what was found
//! ```
//!
//! The app calls from an origin of its own (ADR 0151): every answer may be
//! read there. No cookies and no credentials are involved, and a file is sent
//! without a type of content, so the browser asks nothing first.
//!
//! TLS and limits by caller address are the web server's in front. The log
//! names cases, never files.

use capita_goods::case::Finding;
use capita_http::{Lane, Refused, Request, Response, Rule, Server, Service};
use serde_json::{json, Value};

use crate::chain::Ledger;
use crate::check::{Checker, Refusal};
use crate::hex;
use crate::reader::Reader;

/// Largest file: 100 MiB. Longer videos need another way in (ADR 0058).
pub const MAX_FILE: usize = 100 * 1024 * 1024;

fn refuse(status: u16, code: &str, message: &str) -> (u16, Value) {
    (status, json!({ "error": code, "message": message }))
}

impl<L: Ledger, R: Reader> Checker<L, R> {
    /// Answers one request.
    pub fn handle(&self, method: &str, path: &str, body: Vec<u8>) -> (u16, Value) {
        match (method, path) {
            ("GET", "/v1/info") => (
                200,
                json!({ "service": self.number(), "key": hex(&self.public_key()) }),
            ),
            ("POST", _) => {
                let case = path
                    .strip_prefix("/v1/check/")
                    .and_then(|n| n.parse::<u64>().ok());
                match case {
                    Some(case) => self.answer_check(case, body),
                    None => refuse(404, "not-found", "no such address"),
                }
            }
            _ => refuse(404, "not-found", "no such address"),
        }
    }

    fn answer_check(&self, case: u64, file: Vec<u8>) -> (u16, Value) {
        match self.check(case, file) {
            Ok(found) => {
                let mut answer = json!({
                    "transaction": found.transaction,
                    "brought": found.brought,
                });
                if let Some(answer) = answer.as_object_mut() {
                    match found.check.finding {
                        Finding::New => answer.insert("found".into(), json!("new")),
                        Finding::Alike(earlier) => {
                            answer.insert("earlier".into(), json!(hex(&earlier.0)));
                            answer.insert(
                                "alikePercent".into(),
                                json!(found.alike.map(|s| s.ppm() / 10_000)),
                            );
                            if !found.outside.is_empty() {
                                let hits = found.outside.iter().map(|h| {
                                    json!({
                                        "source": h.source,
                                        "id": h.id,
                                        "alikePercent": h.alike.ppm() / 10_000,
                                        "links": h.links,
                                    })
                                });
                                answer.insert("outside".into(), hits.collect());
                            }
                            answer.insert("found".into(), json!("alike"))
                        }
                    };
                }
                (200, answer)
            }
            Err(Refusal::NoCase) => refuse(404, "no-case", "nothing waits for a check here"),
            Err(Refusal::OtherFile) => {
                refuse(409, "other-file", "this is not the file that was offered")
            }
            Err(Refusal::Forbidden) => refuse(451, "forbidden", "this file must not be passed on"),
            Err(Refusal::Unreadable(why)) => refuse(422, "unreadable", &why),
            Err(Refusal::Tomorrow) => refuse(
                429,
                "tomorrow",
                "too many files that could not be read; try again tomorrow",
            ),
            Err(Refusal::Later(why)) => {
                eprintln!("capita-works: case {case}: {why}");
                refuse(503, "later", "not possible now, try again")
            }
        }
    }
}

fn answered(status: u16, answer: &Value) -> Response {
    Response::json(status, answer).header("access-control-allow-origin", "*")
}

impl<L: Ledger + Sync, R: Reader + Sync> Service for Checker<L, R> {
    fn rule(_: &str, target: &str) -> Rule {
        let file = target.starts_with("/v1/check/");
        Rule {
            body_limit: if file { MAX_FILE } else { 0 },
            lane: if file { Lane::Outside } else { Lane::Own },
        }
    }

    fn refusal(why: Refused) -> Response {
        let (status, answer) = refuse(why.status(), "request", why.message());
        answered(status, &answer)
    }

    fn answer(&self, request: Request) -> Response {
        let path = request.path().to_owned();
        let (status, answer) = self.handle(&request.method, &path, request.body);
        eprintln!("{} {path} {status}", request.method);
        answered(status, &answer)
    }
}

/// Listens until the process ends.
///
/// # Errors
/// If it cannot listen there.
pub fn serve<L, R>(checker: &Checker<L, R>, listen: &str) -> Result<(), String>
where
    L: Ledger + Sync,
    R: Reader + Sync,
{
    let limits = capita_http::Limits {
        // Reading takes memory and a processor each: two files at a time.
        threads: [2, 2, 1],
        bodies: MAX_FILE.saturating_mul(3),
        ..Default::default()
    };
    let server = Server::bind(listen)
        .map_err(|e| format!("{listen}: {e}"))?
        .with_limits(limits);
    eprintln!("capita-works: listening on {listen}");
    server.serve(checker).map_err(|e| format!("{listen}: {e}"))
}
