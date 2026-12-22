// SPDX-License-Identifier: AGPL-3.0-only
//! The work registry: first registration wins (concept L2).
//!
//! A new upload is compared with every registered work. The same file, or
//! one alike enough (each kind of [`Print`] says how), of another seller →
//! the listing is held, the seller asked, the earlier registrant told. The
//! same seller uploading a new edition of their own work is no conflict.
//! First registration is evidence, not a verdict: older dated public
//! evidence (publication, ISBN, timestamped drafts) beats it, and in alpha
//! the board of the Verein decides (rules diary 27).

use crate::fingerprint::Fingerprint;
use crate::GoodsParams;
use capita_core::types::{AccountId, Share, Timestamp};

/// Why an upload counts as a registered work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Match {
    /// The very same file.
    SameFile,
    /// The prints agree this much.
    Similar(Share),
}

/// What is left of a file to compare it with others.
pub trait Print {
    /// How this file matches the `other`, if at all.
    fn matches(&self, other: &Self, params: &GoodsParams) -> Option<Match>;
}

impl Print for Fingerprint {
    fn matches(&self, other: &Self, params: &GoodsParams) -> Option<Match> {
        if self.hash == other.hash {
            return Some(Match::SameFile);
        }
        let s = self.text.as_ref()?.similarity(other.text.as_ref()?);
        (s >= params.match_threshold).then_some(Match::Similar(s))
    }
}

/// One registered work (no buyer, no sale).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Work<P = Fingerprint> {
    /// Its print, from the file as first uploaded.
    pub print: P,
    /// Account of the seller who registered it.
    pub seller: AccountId,
    /// When it was registered.
    pub registered: Timestamp,
}

/// What happens to an upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision<'a, P = Fingerprint> {
    /// No conflict: the work is registered.
    Register,
    /// The same seller registered this very file already.
    AlreadyYours(&'a Work<P>),
    /// Another seller registered it earlier: listing held.
    Hold {
        /// The earliest registered work it matches.
        earlier: &'a Work<P>,
        /// Why.
        why: Match,
    },
}

/// The decision for an upload by `seller` with the print `print`.
///
/// A seller whose own work matches and is older than every other match goes
/// on with it: somebody who copied it later does not stop its next edition.
pub fn judge<'a, P: Print>(
    params: &GoodsParams,
    print: &P,
    seller: &AccountId,
    works: impl IntoIterator<Item = &'a Work<P>>,
) -> Decision<'a, P> {
    let mut held: Option<(&'a Work<P>, Match)> = None;
    let mut same: Option<&'a Work<P>> = None;
    let mut mine: Option<Timestamp> = None;
    for work in works {
        let Some(why) = print.matches(&work.print, params) else {
            continue;
        };
        if work.seller == *seller {
            if why == Match::SameFile {
                same = Some(work);
            }
            mine = Some(mine.map_or(work.registered, |m| m.min(work.registered)));
        } else if held.is_none_or(|(w, _)| work.registered < w.registered) {
            held = Some((work, why));
        }
    }
    match (held, same) {
        (Some((earlier, why)), _) if mine.is_none_or(|m| earlier.registered < m) => {
            Decision::Hold { earlier, why }
        }
        (_, Some(work)) => Decision::AlreadyYours(work),
        _ => Decision::Register,
    }
}
