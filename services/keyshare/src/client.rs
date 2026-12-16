// Capita Money – capita-keyshare-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The holders and the board as clients reach them, over HTTP.

use std::io::Read;
use std::time::Duration;

use capita_keyshare::{Answer, Ask, Holder, Holders};
use serde::de::DeserializeOwned;

use crate::board::{Opening, Post, View};
use crate::ceremony::{Link, LinkError};
use crate::hex;

/// Largest answer read: 1 MiB (a board's view of 64 deals is about 2 MiB
/// at most, see [`BOARD_LIMIT`]).
pub const LIMIT: u64 = 1024 * 1024;
/// Largest view of a board read: 8 MiB.
pub const BOARD_LIMIT: u64 = 8 * 1024 * 1024;

fn read_json<T: DeserializeOwned>(response: ureq::Response, limit: u64) -> Result<T, String> {
    let mut body = Vec::new();
    response
        .into_reader()
        .take(limit)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

fn error_code(response: ureq::Response) -> String {
    read_json::<serde_json::Value>(response, 4096)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
        .unwrap_or_default()
}

/// Every request on a connection of its own: the server (`tiny_http`) can
/// leave a new connection waiting behind ones kept open, never answering it.
fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(timeout)
        .max_idle_connections(0)
        .build()
}

/// The share holders of a key over HTTP, asked all at once.
pub struct HttpHolders {
    agent: ureq::Agent,
}

impl HttpHolders {
    /// With a timeout per holder.
    #[must_use]
    pub fn new(timeout: Duration) -> Self {
        Self {
            agent: agent(timeout),
        }
    }

    fn ask_one(&self, holder: &Holder, ask: &Ask) -> Result<Answer, String> {
        let url = format!("{}/v1/evaluate", holder.url.trim_end_matches('/'));
        match self.agent.post(&url).send_json(ask) {
            Ok(response) => {
                let answer: Answer = read_json(response, LIMIT)
                    .map_err(|e| format!("holder {}: {e}", holder.index))?;
                if answer.holder == holder.index {
                    Ok(answer)
                } else {
                    Err(format!(
                        "holder {} answered as holder {}",
                        holder.index, answer.holder
                    ))
                }
            }
            Err(ureq::Error::Status(status, response)) => Err(format!(
                "holder {}: {status} {}",
                holder.index,
                error_code(response)
            )),
            Err(e) => Err(format!("holder {}: {e}", holder.index)),
        }
    }
}

impl Holders for HttpHolders {
    fn ask_all(&self, holders: &[&Holder], ask: &Ask) -> Vec<Result<Answer, String>> {
        std::thread::scope(|scope| {
            let asked: Vec<_> = holders
                .iter()
                .map(|h| scope.spawn(move || self.ask_one(h, ask)))
                .collect();
            asked
                .into_iter()
                .map(|t| t.join().unwrap_or_else(|_| Err("failed".to_owned())))
                .collect()
        })
    }
}

/// The board of a ceremony over HTTP.
pub struct HttpBoard {
    url: String,
    agent: ureq::Agent,
}

impl HttpBoard {
    /// The board at `url` (the hosting holder's address).
    #[must_use]
    pub fn new(url: &str, timeout: Duration) -> Self {
        Self {
            url: url.trim_end_matches('/').to_owned(),
            agent: agent(timeout),
        }
    }
}

fn link_error(e: ureq::Error) -> LinkError {
    match e {
        ureq::Error::Status(status, response) if status < 500 => {
            LinkError::Refused(format!("{status} {}", error_code(response)))
        }
        other => LinkError::Unreachable(other.to_string()),
    }
}

impl Link for HttpBoard {
    fn open(&self, opening: &Opening) -> Result<(), LinkError> {
        self.agent
            .post(&format!("{}/v1/board", self.url))
            .send_json(opening)
            .map(|_| ())
            .map_err(link_error)
    }

    fn post(&self, id: &[u8; 32], post: &Post) -> Result<(), LinkError> {
        self.agent
            .post(&format!("{}/v1/board/{}", self.url, hex(id)))
            .send_json(post)
            .map(|_| ())
            .map_err(link_error)
    }

    fn view(&self, id: &[u8; 32]) -> Result<Option<View>, LinkError> {
        match self
            .agent
            .get(&format!("{}/v1/board/{}", self.url, hex(id)))
            .call()
        {
            Ok(response) => read_json(response, BOARD_LIMIT)
                .map(Some)
                .map_err(LinkError::Unreachable),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(link_error(e)),
        }
    }
}
