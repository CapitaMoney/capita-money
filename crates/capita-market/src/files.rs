// SPDX-License-Identifier: AGPL-3.0-only
//! The large files of a host (ADR 0130): what it keeps, for how long, and
//! for whom. For everybody: a work is locked, a sample is a gift.
//!
//! Beside each file the host notes which offers ever named it. So a
//! takedown finds the file after the offer ended, also after a restart; and
//! files of ended offers count as their seller's, so that nobody fills a
//! host by changing offers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use capita_chat_net::content::hex;
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::serve::Gate;
use capita_chat_net::files::store::FileStore as _;
use capita_chat_net::files::FileId;

use crate::catalog::FolderKeep;
use crate::net::Host;
use crate::Account;

const DAY: u64 = 86_400;
/// How long a file stays that no offer names any more: whoever bought it on
/// the last day has this long to fetch it. Less if its seller brings others
/// and has no more room.
const KEEP_ENDED: u64 = 30 * DAY;
/// How long a file waits for its next piece before its room is given to
/// others.
const KEEP_BEGUN: Duration = Duration::from_secs(DAY);
/// Offers noted beside a file.
const MAX_NAMES: usize = 256;

/// A seller and the id of an offer.
type Name = (Account, [u8; 32]);

/// What the host noted beside a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Past {
    /// When it was first seen that no offer names it any more (seconds
    /// since 1970-01-01); 0 while one does.
    ended: u64,
    /// Whether it was whole at one time: a piece may have spoilt since.
    whole: bool,
    /// The offers that named it at one time.
    names: BTreeSet<Name>,
}

impl Past {
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.ended.to_le_bytes().to_vec();
        out.push(self.whole.into());
        for (seller, offer) in &self.names {
            out.extend_from_slice(seller);
            out.extend_from_slice(offer);
        }
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (ended, rest) = bytes.split_first_chunk::<8>()?;
        let (whole, names) = rest.split_first()?;
        let name = |c: &[u8]| Some((*c.first_chunk::<32>()?, *c.last_chunk::<32>()?));
        Some(Self {
            ended: u64::from_le_bytes(*ended),
            whole: *whole != 0,
            names: names.chunks_exact(64).filter_map(name).collect(),
        })
    }
}

/// What the offers say about a file.
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    /// Named: how large they say it is, and by whom.
    Named(BTreeSet<u32>, BTreeSet<Account>),
    /// No offer names it (any more).
    Ended,
    /// Nobody names it but sellers who had an offer with it taken down.
    TakenDown,
}

/// What this host gives and takes.
pub struct FileGate {
    store: Arc<FolderFiles>,
    market: Option<Arc<Host<FolderKeep>>>,
    blocked: BTreeSet<FileId>,
    past: Mutex<BTreeMap<FileId, Past>>,
}

impl core::fmt::Debug for FileGate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FileGate").finish_non_exhaustive()
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

impl FileGate {
    /// The files in `store`, for the offers of `market`; `blocked`
    /// (`content.blocked`) never.
    #[must_use]
    pub fn new(
        store: Arc<FolderFiles>,
        market: Option<Arc<Host<FolderKeep>>>,
        blocked: BTreeSet<FileId>,
    ) -> Self {
        let noted = |id: FileId| Some((id, Past::from_bytes(&store.remark(&id)?)?));
        let past = store.remarked().into_iter().filter_map(noted).collect();
        Self {
            store,
            market,
            blocked,
            past: Mutex::new(past),
        }
    }

    fn past(&self) -> MutexGuard<'_, BTreeMap<FileId, Past>> {
        self.past.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What offers say now, and what they said before. A seller who had an
    /// offer with this file taken down does not keep it with another one.
    fn state(&self, id: &FileId, past: Option<&Past>) -> State {
        let Some(market) = &self.market else {
            return State::Ended;
        };
        let catalog = market.catalog();
        let named = catalog.naming(id);
        let ever = named.keys().chain(past.into_iter().flat_map(|p| &p.names));
        let down: BTreeSet<Account> = ever
            .filter(|(seller, offer)| catalog.removed(seller, offer).is_some())
            .map(|(seller, _)| *seller)
            .collect();
        let standing = named.iter().filter(|((s, _), _)| !down.contains(s));
        let (sizes, sellers): (BTreeSet<_>, BTreeSet<_>) =
            standing.map(|((s, _), bytes)| (*bytes, *s)).unzip();
        if !sizes.is_empty() {
            State::Named(sizes, sellers)
        } else if down.is_empty() {
            State::Ended
        } else {
            State::TakenDown
        }
    }

    /// Notes who names a file now.
    fn note(&self, id: &FileId, past: &mut Past) {
        let named = self.market.as_ref().map(|m| m.catalog().naming(id));
        past.names.extend(named.unwrap_or_default().into_keys());
        while past.names.len() > MAX_NAMES {
            past.names.pop_first();
        }
    }

    fn remove(&self, id: &FileId, why: &str) {
        tracing::info!("file {} is not kept any more: {why}", hex(id));
        self.store.remove(id);
        // Who had it taken down does not bring it back with another offer.
        let mut past = self.past();
        if let Some(p) = past.remove(id) {
            if self.state(id, Some(&p)) == State::TakenDown {
                self.write(id, &p);
                past.insert(*id, p);
            }
        }
    }

    fn write(&self, id: &FileId, past: &Past) {
        if let Err(e) = self.store.set_remark(id, &past.to_bytes()) {
            tracing::warn!("a file was not noted: {e}");
        }
    }

    /// Brings the folder in line with the offers: what was taken down or
    /// blocked goes at once, what nobody names any more after a while.
    pub fn tidy(&self) {
        self.store.refresh();
        let ids: BTreeSet<FileId> = self.store.ids().into_iter().collect();
        self.past().retain(|id, p| {
            let stays = ids.contains(id) || self.state(id, Some(p)) == State::TakenDown;
            if !stays {
                self.store.forget_remark(id);
            }
            stays
        });
        for id in ids {
            if let Some(why) = self.over(&id) {
                self.remove(&id, why);
            }
        }
    }

    /// Why a file has to go, if it has to.
    fn over(&self, id: &FileId) -> Option<&'static str> {
        if self.blocked.contains(id) {
            return Some("blocked");
        }
        if self.store.is_own(id) {
            return None;
        }
        let before = self.past().get(id).cloned();
        let waiting = self.store.waiting(id);
        let mut past = before.clone().unwrap_or_default();
        past.whole |= waiting.is_none();
        // Never whole: of no use to anybody yet.
        let begun = waiting.filter(|_| !past.whole);
        match self.state(id, before.as_ref()) {
            State::TakenDown => return Some("taken down"),
            State::Named(..) => {
                if begun.is_some_and(|t| t > KEEP_BEGUN) {
                    return Some("never finished");
                }
                self.note(id, &mut past);
                past.ended = 0;
            }
            State::Ended if begun.is_some() || before.is_none() => return Some("not named"),
            State::Ended if past.ended == 0 => past.ended = now().max(1),
            State::Ended => {
                if now().saturating_sub(past.ended) > KEEP_ENDED {
                    return Some("ended");
                }
            }
        }
        if self.store.remark(id) != Some(past.to_bytes()) {
            self.write(id, &past);
        }
        self.past().insert(*id, past);
        None
    }

    /// Makes room for a file one of these sellers names: together with
    /// files of their ended offers it may not be more than
    /// `market.offers.seller_file_bytes`; the oldest of those go first.
    fn make_room(&self, id: &FileId, sellers: &BTreeSet<Account>) {
        let Some(market) = &self.market else {
            return;
        };
        let most = market.catalog().rules().seller_file_bytes;
        let past = self.past().clone();
        for seller in sellers {
            let mut ended: Vec<(u64, FileId, u64)> = past
                .iter()
                .filter(|(file, p)| *file != id && p.names.iter().any(|(s, _)| s == seller))
                .filter(|(file, p)| self.state(file, Some(p)) == State::Ended)
                .filter(|(file, _)| !self.store.is_own(file))
                .filter_map(|(file, p)| Some((p.ended, *file, self.store.bytes_of(file)?)))
                .collect();
            // Not yet seen as ended: the newest.
            ended.sort_by_key(|(at, ..)| at.checked_sub(1).unwrap_or(u64::MAX));
            let named = market.catalog().files_of(seller);
            let named = named.values().map(|b| u64::from(*b));
            let mut all = named
                .chain(ended.iter().map(|(.., bytes)| *bytes))
                .fold(0, u64::saturating_add);
            for (_, file, bytes) in ended {
                if all <= most {
                    break;
                }
                self.remove(&file, "its seller brings others");
                all = all.saturating_sub(bytes);
            }
        }
    }

    /// Whether a file of ended offers was whole here and is not any more.
    fn mends(&self, id: &FileId, past: Option<&Past>) -> bool {
        past.is_some_and(|p| p.whole)
            && self.store.held(id).is_some_and(|h| !h.is_full())
            && self.state(id, past) == State::Ended
    }

    /// The files offers name that are not whole here, and those to mend.
    #[must_use]
    pub fn missing(&self) -> Vec<(FileId, u64)> {
        let Some(market) = &self.market else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in market.catalog().files() {
            let there = self.store.held(&id).is_some_and(|h| h.is_full());
            if there || self.blocked.contains(&id) {
                continue;
            }
            let past = self.past().get(&id).cloned();
            if let State::Named(sizes, _) = self.state(&id, past.as_ref()) {
                out.extend(sizes.into_iter().map(|b| (id, u64::from(b))));
            }
        }
        let past = self.past().clone();
        let mend = past.iter().filter(|(id, p)| self.mends(id, Some(p)));
        out.extend(mend.filter_map(|(id, _)| Some((*id, self.store.bytes_of(id)?))));
        out
    }
}

impl Gate for FileGate {
    fn gives(&self, id: &FileId) -> bool {
        if self.blocked.contains(id) {
            return false;
        }
        let state = self.state(id, self.past().get(id));
        state != State::TakenDown || self.store.is_own(id)
    }

    fn wants(&self, id: &FileId, bytes: Option<u64>) -> bool {
        if self.blocked.contains(id) {
            return false;
        }
        let past = self.past().get(id).cloned();
        let State::Named(sizes, sellers) = self.state(id, past.as_ref()) else {
            return self.mends(id, past.as_ref())
                && bytes.is_none_or(|b| self.store.bytes_of(id) == Some(b));
        };
        let Some(bytes) = bytes else {
            return true;
        };
        if !sizes.iter().any(|b| u64::from(*b) == bytes) {
            return false;
        }
        self.make_room(id, &sellers);
        let mut past = past.unwrap_or_default();
        self.note(id, &mut past);
        self.past().insert(*id, past);
        true
    }
}
