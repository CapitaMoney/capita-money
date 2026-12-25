// SPDX-License-Identifier: AGPL-3.0-only
//! Comparison with collections of others: recordings the registry never saw
//! (ADR 0162).
//!
//! A hit is a question, never an answer: the owner of a song finds it there
//! as well. So it holds the work and asks the seller; if the seller objects,
//! a person decides; if not, the offer lapses without a sanction.

use std::io::Read as _;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use capita_core::types::Share;
use capita_goods::fingerprint::{ContentHash, TextPrint};
use capita_prints::{AcoustPrint, ImagePrint};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What is asked about: a print, never the file, never the seller.
#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    /// A sound, or the sound of a film.
    Sound(&'a AcoustPrint),
    /// A picture.
    Picture(&'a ImagePrint),
    /// A text.
    Text(&'a TextPrint),
}

/// Something alike in a collection of others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    /// The collection.
    pub source: String,
    /// The name it has there.
    pub id: String,
    /// How much alike.
    pub alike: Share,
    /// Pages where a person can look at it.
    pub links: Vec<String>,
}

impl Hit {
    /// What stands on the ledger in place of an earlier work: the hash of
    /// the collection and the name in it. Whoever got the answer of the
    /// service can show that it was meant. Hashed twice: no file has it, so
    /// nobody can register one.
    #[must_use]
    pub fn mark(&self) -> ContentHash {
        let mut hash = Sha256::new();
        hash.update(b"capita-outside-v1\0");
        hash.update(&self.source);
        hash.update(b"\0");
        hash.update(&self.id);
        ContentHash(Sha256::digest(hash.finalize()).into())
    }
}

/// A collection of others.
pub trait Outside {
    /// Whether it knows works of this kind.
    fn knows(&self, asked: Asked<'_>) -> bool;

    /// Whether it is asked about sound at all: some sound is too short to
    /// ask about.
    fn hears(&self) -> bool {
        false
    }

    /// What is alike there, most alike first.
    ///
    /// # Errors
    /// It cannot be asked now, and why.
    fn ask(&self, asked: Asked<'_>) -> Result<Vec<Hit>, String>;
}

/// Nobody is asked.
pub struct Nobody;

impl Outside for Nobody {
    fn knows(&self, _: Asked<'_>) -> bool {
        false
    }
    fn ask(&self, _: Asked<'_>) -> Result<Vec<Hit>, String> {
        Ok(Vec::new())
    }
}

/// Longest an answer may be; the usual has 1 KB.
const ANSWER: u64 = 1024 * 1024;
/// Most hits that are kept: they are for a person to read.
const HITS: usize = 5;
/// Longest a question may wait for its turn: it holds one of the few places
/// where files are read.
const TURN: Duration = Duration::from_secs(2);
/// Longest a question may take, whatever it hangs on.
const LIMIT: Duration = Duration::from_secs(10);
/// After an error nobody asks for so long.
const REST: Duration = Duration::from_secs(60);
/// Most questions still open after their time.
const OPEN: usize = 4;
/// Errors about the one print that was sent: it cannot be compared there,
/// today or tomorrow. (AcoustID: `invalid_fingerprint`, `invalid_duration`.)
const THIS_PRINT: [u32; 2] = [3, 8];

/// AcoustID: recordings of music, entered by volunteers and tied to their
/// names at MusicBrainz.
pub struct AcoustId {
    url: String,
    client: String,
    user: Option<String>,
    /// Alike from here on.
    least: Share,
    /// Time between two questions.
    pause: Duration,
    next: Mutex<Instant>,
    agent: ureq::Agent,
    limit: Duration,
    rest: Duration,
    /// Held by every question that is on its way.
    open: Arc<()>,
}

#[derive(Deserialize)]
struct Answer {
    status: String,
    results: Option<Vec<Found>>,
    #[serde(default)]
    error: Option<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    code: u32,
}

#[derive(Deserialize)]
struct Found {
    id: String,
    score: f64,
    #[serde(default)]
    recordings: Vec<Recording>,
}

#[derive(Deserialize)]
struct Recording {
    id: String,
}

/// `true` for `01234567-89ab-cdef-0123-456789abcdef`: names become part of
/// links.
fn is_name(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(at, c)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                matches!(c, '0'..='9' | 'a'..='f')
            }
        })
}

/// 0.0 to 1.0 as a share.
#[allow(
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)] // between 0 and a million after the check
fn share(score: f64) -> Option<Share> {
    let ppm = (0.0..=1.0)
        .contains(&score)
        .then(|| (score * 1_000_000.0).round() as u32)?;
    Share::from_ppm(ppm).ok()
}

/// `true` if keys may go there: over a locked line, or to this very
/// computer.
fn is_safe(url: &str) -> bool {
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '@' | '\\');
    if url.contains(odd) {
        return false;
    }
    let host = |rest: &str| rest.split(['/', '?', '#']).next().map(str::to_owned);
    if let Some(rest) = url.strip_prefix("https://") {
        return host(rest).is_some_and(|h| !h.is_empty());
    }
    ["http://127.0.0.1:", "http://[::1]:"]
        .iter()
        .filter_map(|here| url.strip_prefix(here))
        .filter_map(host)
        .any(|port| port.parse::<u16>().is_ok())
}

/// Sends the question. Never the error itself: it may repeat what was sent.
fn send(
    agent: &ureq::Agent,
    url: &str,
    words: &[(&str, String)],
) -> Result<(u16, Vec<u8>), String> {
    let words: Vec<(&str, &str)> = words.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let answer = match agent.post(url).send_form(&words) {
        // an error has its reason in the answer, if it is one of theirs
        Ok(answer) | Err(ureq::Error::Status(_, answer)) => answer,
        Err(ureq::Error::Transport(e)) => {
            return Err(format!("AcoustID cannot be reached: {}", e.kind()))
        }
    };
    let status = answer.status();
    let mut body = Vec::new();
    answer
        .into_reader()
        .take(ANSWER)
        .read_to_end(&mut body)
        .map_err(|_| "AcoustID stopped in the middle of its answer")?;
    Ok((status, body))
}

impl AcoustId {
    /// The address of the service.
    pub const URL: &'static str = "https://api.acoustid.org/v2/lookup";

    /// `client`: the key of the program; `user`: of whoever runs it, needed
    /// from 2027 on; `each_second`: most questions.
    ///
    /// # Errors
    /// An address that is not locked, or a number that makes no sense.
    pub fn new(
        url: &str,
        client: String,
        user: Option<String>,
        least: Share,
        each_second: u32,
    ) -> Result<Self, String> {
        if !is_safe(url) {
            return Err("acoustid.url: only https".into());
        }
        let key = |k: &String| {
            (1..=100).contains(&k.len())
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        if !key(&client) || !user.iter().all(key) {
            return Err("a key of AcoustID is letters and digits".into());
        }
        let pause = Duration::from_secs(1)
            .checked_div(each_second)
            .ok_or("at least one question a second")?;
        Ok(Self {
            url: url.into(),
            client,
            user,
            least,
            pause,
            next: Mutex::new(Instant::now()),
            agent: ureq::AgentBuilder::new()
                .timeout(LIMIT)
                // keys go to this address only
                .redirects(0)
                .user_agent("capita-works")
                .build(),
            limit: LIMIT,
            rest: REST,
            open: Arc::default(),
        })
    }

    /// Other times than the usual ones: how long a question may take, how
    /// long it is quiet after an error.
    #[must_use]
    pub const fn with_times(mut self, limit: Duration, rest: Duration) -> Self {
        self.limit = limit;
        self.rest = rest;
        self
    }

    /// Waits until this service may ask again.
    fn turn(&self) -> Result<(), String> {
        let now = Instant::now();
        let wait = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let wait = next.saturating_duration_since(now);
            if wait > TURN {
                return Err("AcoustID is not asked for a while".into());
            }
            let mine = (*next).max(now);
            *next = mine.checked_add(self.pause).unwrap_or(mine);
            wait
        };
        std::thread::sleep(wait);
        Ok(())
    }

    /// After an error nobody asks for a while: whoever tries again and again
    /// neither blocks the service nor hurries the other side.
    fn rest(&self) {
        let until = Instant::now().checked_add(self.rest);
        let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        *next = until.unwrap_or(*next).max(*next);
    }

    /// The whole question in a time that holds: looking up the name and
    /// locking the line know no limit of their own.
    fn sent(&self, words: Vec<(&'static str, String)>) -> Result<(u16, Vec<u8>), String> {
        if Arc::strong_count(&self.open) > OPEN {
            return Err("AcoustID has not answered several questions".into());
        }
        let (tell, hear) = mpsc::sync_channel(1);
        let (agent, url, open) = (self.agent.clone(), self.url.clone(), Arc::clone(&self.open));
        std::thread::Builder::new()
            .spawn(move || {
                let _ = tell.send(send(&agent, &url, &words));
                drop(open);
            })
            .map_err(|e| e.to_string())?;
        hear.recv_timeout(self.limit)
            .map_err(|_| "AcoustID takes too long")?
    }

    fn hits(&self, status: u16, body: &[u8]) -> Result<Vec<Hit>, String> {
        let answer: Answer = serde_json::from_slice(body)
            .map_err(|_| format!("AcoustID answered {status} with something else"))?;
        if answer.status != "ok" {
            let code = answer.error.map_or(0, |e| e.code);
            if THIS_PRINT.contains(&code) {
                eprintln!("capita-works: AcoustID cannot compare this sound, code {code}");
                return Ok(Vec::new());
            }
            return Err(format!("AcoustID refused the question, code {code}"));
        }
        // „nothing alike" counts only as a proper answer
        let results = answer.results.filter(|_| status == 200);
        let results = results.ok_or(format!("AcoustID answered {status} and nothing else"))?;
        let (mut hits, mut odd) = (Vec::new(), false);
        for found in results {
            let Some(alike) = share(found.score) else {
                odd = true;
                continue;
            };
            if alike < self.least {
                continue;
            }
            if !is_name(&found.id) {
                odd = true;
                continue;
            }
            let track = format!("https://acoustid.org/track/{}", found.id);
            let named = found.recordings.iter().filter(|r| is_name(&r.id));
            let named = named
                .take(HITS)
                .map(|r| format!("https://musicbrainz.org/recording/{}", r.id));
            hits.push(Hit {
                source: "acoustid".into(),
                links: named.chain([track]).collect(),
                id: found.id,
                alike,
            });
        }
        // one odd entry takes nothing from a good one, but is no „nothing"
        if odd && hits.is_empty() {
            return Err("AcoustID gave a share or a name that is none".into());
        }
        hits.sort_by(|a, b| b.alike.cmp(&a.alike).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(HITS);
        Ok(hits)
    }
}

impl Outside for AcoustId {
    fn knows(&self, asked: Asked<'_>) -> bool {
        matches!(asked, Asked::Sound(_))
    }

    fn hears(&self) -> bool {
        true
    }

    fn ask(&self, asked: Asked<'_>) -> Result<Vec<Hit>, String> {
        let Asked::Sound(print) = asked else {
            return Ok(Vec::new());
        };
        self.turn()?;
        let mut words = vec![
            ("format", "json".to_owned()),
            ("client", self.client.clone()),
            ("duration", print.seconds.to_string()),
            ("fingerprint", print.print.clone()),
            ("meta", "recordingids".to_owned()),
        ];
        words.extend(self.user.clone().map(|u| ("user", u)));
        let hits = self
            .sent(words)
            .and_then(|(status, body)| self.hits(status, &body));
        if hits.is_err() {
            self.rest();
        }
        hits
    }
}
