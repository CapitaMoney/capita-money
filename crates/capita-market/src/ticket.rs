// SPDX-License-Identifier: AGPL-3.0-only
//! Listening tickets (rule 37, `docs/adr/0154-listening-tickets.md`): a
//! time of listening to one seller, paid before, in one payment.
//!
//! - **What is heard is a copy** of each song in lesser quality
//!   ([`crate::offer::Offer::listen`]), locked with a key of its own. A
//!   ticket never opens a work that is on sale.
//! - **The ring** ([`Ring`]) has the keys of all these copies. It is a
//!   locked file, one for each ticket on sale, and what the ticket sells is
//!   its key. New songs
//!   make a new ring with a new key, so an old ticket does not open them.
//! - **The time** ([`Ear`]) begins with the first song that plays and runs
//!   by the clock. The listener's app keeps to it; nothing else does.

use capita_chat_net::files::locked::FileKey;

use crate::bytes::{flag, put_long, u64_of, Reader};
use crate::offer::FileRef;
use crate::order::WorkKey;
use crate::{Fault, Hash};

/// The largest ring, locked: one piece, room for about 1 900 songs.
pub const MAX_RING: usize = 256 * 1024;
/// The song that plays when the time is over may play on for so many
/// seconds.
const PLAY_OUT: i64 = 15 * 60;
const TAG: &[u8] = b"capita/listening-ring/v1";
const VERSION: u8 = 1;

/// The key of one copy for listening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    /// The work it is of ([`crate::offer::Offer::id`]).
    pub item: [u8; 32],
    /// The locked copy and its key.
    pub key: WorkKey,
}

/// The keys of all songs a ticket is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ring {
    /// The ticket's offer. Two tickets never share a file: one that is
    /// taken down takes nothing from the other.
    ticket: [u8; 32],
    copies: Vec<Copy>,
}

impl Ring {
    /// A ring, in the order of the works: the same keys are the same bytes.
    #[must_use]
    pub fn new(ticket: [u8; 32], mut copies: Vec<Copy>) -> Self {
        copies.sort_unstable_by_key(|c| c.item);
        copies.dedup_by_key(|c| c.item);
        Self { ticket, copies }
    }

    /// The ticket it belongs to.
    #[must_use]
    pub fn ticket(&self) -> &[u8; 32] {
        &self.ticket
    }

    /// The key of the copy of a work.
    #[must_use]
    pub fn copy(&self, item: &[u8; 32]) -> Option<&WorkKey> {
        let at = self.copies.binary_search_by_key(item, |c| c.item).ok()?;
        self.copies.get(at).map(|c| &c.key)
    }

    /// The ring as bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = TAG.to_vec();
        out.extend_from_slice(&self.ticket);
        for c in &self.copies {
            out.extend_from_slice(&c.item);
            out.extend_from_slice(&c.key.file.id);
            out.extend_from_slice(&c.key.file.bytes.to_le_bytes());
            out.extend_from_slice(&c.key.key.0);
        }
        out
    }

    /// Reads what [`Ring::to_bytes`] wrote; one text for each ring.
    ///
    /// # Errors
    /// Bytes that are no ring.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        const BAD: Fault = Fault::Malformed("ring");
        if bytes.len() > MAX_RING {
            return Err(BAD);
        }
        let mut r = Reader::new(bytes.strip_prefix(TAG).ok_or(BAD)?);
        let ticket = r.array("ring")?;
        let mut out: Vec<Copy> = Vec::new();
        while r.remaining() > 0 {
            let copy = Copy {
                item: r.array("ring")?,
                key: WorkKey {
                    file: FileRef {
                        id: r.array("ring")?,
                        bytes: r.u32("ring")?,
                    },
                    key: FileKey(r.array("ring")?),
                },
            };
            if out.last().is_some_and(|last| last.item >= copy.item) {
                return Err(BAD);
            }
            out.push(copy);
        }
        Ok(Self {
            ticket,
            copies: out,
        })
    }
}

/// A ticket as the listener's phone keeps it once the key is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ear {
    /// What can be heard.
    pub ring: Ring,
    /// Seconds that are left; below zero the last song plays out.
    left: i64,
    /// When the phone looked last (seconds since 1970-01-01); `None` until
    /// the first song played.
    seen: Option<u64>,
    /// The song that played last.
    last: Hash,
}

impl Ear {
    /// A fresh ticket for so many minutes.
    #[must_use]
    pub fn new(ring: Ring, minutes: u16) -> Self {
        Self {
            ring,
            left: i64::from(minutes).saturating_mul(60),
            seen: None,
            last: [0; 32],
        }
    }

    /// Whether a song has played with it.
    #[must_use]
    pub fn begun(&self) -> bool {
        self.seen.is_some()
    }

    /// Seconds left at `now`. `ran`: how long the app has been running since
    /// a song played last, if it has; nobody can set that back as they can
    /// the clock. The longer one of the two counts.
    #[must_use]
    pub fn left(&self, now: u64, ran: u64) -> u32 {
        u32::try_from(self.rest(now, ran)).unwrap_or(0)
    }

    fn rest(&self, now: u64, ran: u64) -> i64 {
        let passed = |seen| now.saturating_sub(seen).max(ran);
        let passed = self.seen.map_or(0, passed);
        self.left
            .saturating_sub(i64::try_from(passed).unwrap_or(i64::MAX))
    }

    /// Whether pieces from `from` on of this song may play now: while there
    /// is time, and then the song that is playing to its end.
    ///
    /// # Errors
    /// [`Fault::Ticket`] („over").
    pub fn may_play(&self, item: &Hash, from: u32, now: u64, ran: u64) -> Result<(), Fault> {
        let rest = self.rest(now, ran);
        let plays_out = from > 0 && self.last == *item && rest > PLAY_OUT.saturating_neg();
        if rest > 0 || plays_out {
            Ok(())
        } else {
            Err(Fault::Ticket("over"))
        }
    }

    /// Notes that this song plays at `now`: the first one begins the time.
    pub fn plays(&mut self, item: &Hash, now: u64, ran: u64) {
        self.left = self.rest(now, ran);
        self.seen = Some(now);
        self.last = *item;
    }

    /// As the phone keeps it.
    ///
    /// # Errors
    /// Longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.left.to_le_bytes());
        out.push(u8::from(self.seen.is_some()));
        out.extend_from_slice(&self.seen.unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&self.last);
        put_long(&mut out, &self.ring.to_bytes(), "ring")?;
        Ok(out)
    }

    /// Reads what [`Ear::to_bytes`] wrote.
    ///
    /// # Errors
    /// Other bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        if r.u8("version")? != VERSION {
            return Err(Fault::Malformed("version"));
        }
        let left = i64::from_le_bytes(r.array("left")?);
        let begun = flag(&mut r, "begun")?;
        let seen = u64_of(&mut r, "seen")?;
        let ear = Self {
            left,
            seen: begun.then_some(seen),
            last: r.array("last")?,
            ring: Ring::from_bytes(r.long("ring")?)?,
        };
        r.end("ticket")?;
        Ok(ear)
    }
}
