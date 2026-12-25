// SPDX-License-Identifier: AGPL-3.0-only
//! Comparison with collections of others: recordings the registry never saw
//! (ADR 0162).
//!
//! A hit is a question, never an answer: the owner of a song finds it there
//! as well. So it holds the work and asks the seller; if the seller objects,
//! a person decides; if not, the offer lapses without a sanction.

use std::io::Read as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use capita_core::types::Share;
use capita_goods::fingerprint::{ContentHash, TextPrint};
use capita_prints::{AcoustPrint, ImagePrint};
use serde::Deserialize;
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The collection.
    pub source: &'static str,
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
    /// service can show that it was meant.
    #[must_use]
    pub fn mark(&self) -> ContentHash {
        let mut hash = Sha256::new();
        hash.update(b"capita-outside-v1\0");
        hash.update(self.source);
        hash.update(b"\0");
        hash.update(&self.id);
        ContentHash(hash.finalize().into())
    }
}

/// A collection of others.
pub trait Outside {
    /// Whether it knows works of this kind.
    fn knows(&self, asked: Asked<'_>) -> bool;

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
/// Longest a question may wait for its turn.
const TURN: Duration = Duration::from_secs(10);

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
}

#[derive(Deserialize)]
struct Answer {
    status: String,
    #[serde(default)]
    results: Vec<Found>,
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
        let here = ["http://127.0.0.1:", "http://[::1]:"];
        if !url.starts_with("https://") && !here.iter().any(|h| url.starts_with(h)) {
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
                .timeout(Duration::from_secs(20))
                // keys go to this address only
                .redirects(0)
                .user_agent("capita-works")
                .build(),
        })
    }

    /// Waits until this service may ask again.
    fn turn(&self) -> Result<(), String> {
        let now = Instant::now();
        let wait = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let wait = next.saturating_duration_since(now);
            if wait > TURN {
                return Err("too many questions wait for AcoustID".into());
            }
            let mine = (*next).max(now);
            *next = mine.checked_add(self.pause).unwrap_or(mine);
            wait
        };
        std::thread::sleep(wait);
        Ok(())
    }

    /// After „too many questions" nobody asks for a while.
    fn rest(&self) {
        let until = Instant::now().checked_add(Duration::from_secs(60));
        let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        *next = until.unwrap_or(*next).max(*next);
    }

    fn hits(&self, answer: Answer) -> Result<Vec<Hit>, String> {
        if answer.status != "ok" {
            let code = answer.error.map_or(0, |e| e.code);
            if code == 14 {
                self.rest();
            }
            return Err(format!("AcoustID refused the question, code {code}"));
        }
        let mut hits = Vec::new();
        for found in answer.results {
            let alike = share(found.score).ok_or("AcoustID gave a share that is none")?;
            if !is_name(&found.id) || !found.recordings.iter().all(|r| is_name(&r.id)) {
                return Err("AcoustID gave a name that is none".into());
            }
            if alike < self.least {
                continue;
            }
            let track = format!("https://acoustid.org/track/{}", found.id);
            let named = found.recordings.iter().take(HITS);
            let named = named.map(|r| format!("https://musicbrainz.org/recording/{}", r.id));
            hits.push(Hit {
                source: "acoustid",
                links: named.chain([track]).collect(),
                id: found.id,
                alike,
            });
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

    fn ask(&self, asked: Asked<'_>) -> Result<Vec<Hit>, String> {
        let Asked::Sound(print) = asked else {
            return Ok(Vec::new());
        };
        self.turn()?;
        let seconds = print.seconds.to_string();
        let mut words = vec![
            ("format", "json"),
            ("client", self.client.as_str()),
            ("duration", seconds.as_str()),
            ("fingerprint", print.print.as_str()),
            ("meta", "recordingids"),
        ];
        words.extend(self.user.as_deref().map(|u| ("user", u)));
        // never the error itself: it may repeat what was sent
        let answer = match self.agent.post(&self.url).send_form(&words) {
            Ok(answer) => answer,
            Err(ureq::Error::Status(429, _)) => {
                self.rest();
                return Err("AcoustID: too many questions".into());
            }
            // an error has its reason in the answer, if it is one of theirs
            Err(ureq::Error::Status(_, answer)) => answer,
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
        let answer: Answer = serde_json::from_slice(&body)
            .map_err(|_| format!("AcoustID answered {status} with something else"))?;
        // „nothing alike" counts only as a proper answer
        if status != 200 && answer.status == "ok" {
            return Err(format!("AcoustID answered {status}"));
        }
        self.hits(answer)
    }
}
