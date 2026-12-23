// SPDX-License-Identifier: AGPL-3.0-only
//! Everything one seller offers, as one signed list.
//!
//! One signature for all: a seller with a hundred songs confirms once, not
//! a hundred times. To create, change or end an offer is a new version of
//! the list; what is not on the newest list is not offered. An empty list
//! ends everything. There is nothing to delete at a host: a newer list
//! takes the place of the older one, and the bytes only the older one named
//! are dropped.
//!
//! The list is signed by a key of the account itself (ADR 0020), not by the
//! chat key: a leaked chat key must not be able to sell in somebody's name.

use capita_keys::encoding::blake2_256;
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{Decode, Encode as _};

use crate::bytes::{put_short, u64_of, Reader};
use crate::rules::MarketRules;
use crate::{Account, Fault, Hash};

/// Domain tag of what the seller's key signs.
pub const SHELF_TAG: &[u8] = b"capita/market-shelf/v1";
/// Version byte of the encoding.
const VERSION: u8 = 1;
/// Devices of one seller that read orders.
pub const MAX_DESKS: usize = 4;
/// Offers on one shelf, whatever the rules allow.
pub const MAX_LISTED: usize = 10_000;
/// Earlier lists a list names ([`Shelf::trail`]).
pub const MAX_TRAIL: usize = 64;
/// How far ahead of the clock a version may be (another device's clock).
const AHEAD_SECS: u64 = 86_400;
/// Seconds of a day.
const DAY: u64 = 86_400;

/// One offer on the shelf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    /// [`crate::offer::Category::code`], so that a phone fetches only what
    /// it wants to look through.
    pub category: u8,
    /// [`crate::offer::Offer::hash`].
    pub offer: Hash,
}

/// A device of the seller that takes orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desk {
    /// Orders are sealed to this key (X25519).
    pub box_key: [u8; 32],
    /// Answers to buyers are signed with this one (Ed25519).
    pub answer_key: [u8; 32],
}

/// The list a seller signs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelf {
    /// The seller.
    pub account: Account,
    /// The key of the account that signs.
    pub signer: DeviceKey,
    /// Rises with every change: the time of the change in seconds, or one
    /// more than the version before.
    pub version: u64,
    /// The list this one changes (all zero: the first one). A host that
    /// holds a newer one says so instead of dropping what another phone of
    /// the same person added.
    pub after: Head,
    /// The lists it was built on, the newest last ([`Head::mark`]; at most
    /// [`MAX_TRAIL`]). So another phone of the same person knows whether its
    /// own changes are in here.
    pub trail: Vec<[u8; 8]>,
    /// First day it holds (days since 1970-01-01, UTC).
    pub from_day: u32,
    /// Last day it holds: whoever does not open the app for that long is
    /// not selling any more.
    pub until_day: u32,
    /// The devices that read orders.
    pub desks: Vec<Desk>,
    /// What is offered.
    pub offers: Vec<Listed>,
}

impl Shelf {
    fn bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = Vec::with_capacity(self.offers.len().saturating_mul(33).saturating_add(256));
        out.push(VERSION);
        out.extend_from_slice(&self.account);
        put_short(&mut out, &self.signer.encode(), "signer")?;
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.after.version.to_le_bytes());
        out.extend_from_slice(&self.after.digest);
        out.push(u8::try_from(self.trail.len()).map_err(|_| Fault::Field("after"))?);
        for mark in &self.trail {
            out.extend_from_slice(mark);
        }
        out.extend_from_slice(&self.from_day.to_le_bytes());
        out.extend_from_slice(&self.until_day.to_le_bytes());
        out.push(u8::try_from(self.desks.len()).map_err(|_| Fault::Field("desks"))?);
        for d in &self.desks {
            out.extend_from_slice(&d.box_key);
            out.extend_from_slice(&d.answer_key);
        }
        let count = u32::try_from(self.offers.len()).map_err(|_| Fault::TooMuch)?;
        out.extend_from_slice(&count.to_le_bytes());
        for l in &self.offers {
            out.push(l.category);
            out.extend_from_slice(&l.offer);
        }
        Ok(out)
    }

    /// The 32 bytes the seller's key signs.
    ///
    /// # Errors
    /// A shelf that cannot be written down.
    pub fn challenge(&self, audience: &Audience) -> Result<[u8; 32], Fault> {
        let mut m = SHELF_TAG.to_vec();
        m.extend_from_slice(&audience.0);
        m.extend_from_slice(&self.bytes()?);
        Ok(blake2_256(&m))
    }

    /// Everything about the shelf the clock and the rules decide.
    ///
    /// # Errors
    /// Not valid today, or more than one seller may show.
    pub fn check(&self, rules: &MarketRules, now: u64) -> Result<(), Fault> {
        let today = now.checked_div(DAY).unwrap_or(0);
        let (from, until) = (u64::from(self.from_day), u64::from(self.until_day));
        // „From" is yesterday, so that a phone east of here has begun too;
        // from today on it holds `days` days.
        let longest = from.saturating_add(u64::from(rules.days));
        if today < from || today > until || until > longest {
            return Err(Fault::Expired);
        }
        if self.version > now.saturating_add(AHEAD_SECS) {
            return Err(Fault::Field("version"));
        }
        if self.version <= self.after.version {
            return Err(Fault::Field("after"));
        }
        if self.trail.len() > MAX_TRAIL {
            return Err(Fault::Field("after"));
        }
        if self.offers.len() > rules.most.min(MAX_LISTED) {
            return Err(Fault::TooMuch);
        }
        let mut hashes: Vec<&Hash> = self.offers.iter().map(|l| &l.offer).collect();
        hashes.sort_unstable();
        hashes.dedup();
        if hashes.len() != self.offers.len() {
            return Err(Fault::Field("offers"));
        }
        // Without a desk nobody could order.
        if self.desks.len() > MAX_DESKS || (self.desks.is_empty() && !self.offers.is_empty()) {
            return Err(Fault::Field("desks"));
        }
        Ok(())
    }
}

/// A shelf with its seller's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedShelf {
    /// The list.
    pub shelf: Shelf,
    /// The signature of `shelf.signer` over [`Shelf::challenge`].
    pub proof: Proof,
}

impl SignedShelf {
    /// The largest shelf as bytes under these rules.
    #[must_use]
    pub fn max_bytes(rules: &MarketRules) -> usize {
        rules
            .most
            .min(MAX_LISTED)
            .saturating_mul(33)
            .saturating_add(8 * 1024)
    }

    /// The shelf as bytes, to spread.
    ///
    /// # Errors
    /// As [`Shelf::challenge`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.shelf.bytes()?;
        put_short(&mut out, &self.proof.encode(), "proof")?;
        Ok(out)
    }

    /// Reads what [`SignedShelf::to_bytes`] wrote; checks nothing yet.
    ///
    /// # Errors
    /// Bytes that are no shelf.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        fn whole<T: Decode>(mut bytes: &[u8], what: &'static str) -> Result<T, Fault> {
            let v = T::decode(&mut bytes).map_err(|_| Fault::Malformed(what))?;
            if bytes.is_empty() {
                Ok(v)
            } else {
                Err(Fault::Malformed(what))
            }
        }
        let mut r = Reader::new(bytes);
        if r.u8("shelf version")? != VERSION {
            return Err(Fault::Malformed("shelf version"));
        }
        let account = r.array("account")?;
        let signer = whole(r.short("signer")?, "signer")?;
        let version = u64_of(&mut r, "version")?;
        let after = Head {
            version: u64_of(&mut r, "after")?,
            digest: r.array("after")?,
        };
        let mut trail = Vec::new();
        for _ in 0..r.u8("trail")? {
            trail.push(r.array("trail")?);
        }
        let from_day = r.u32("from")?;
        let until_day = r.u32("until")?;
        let mut desks = Vec::new();
        for _ in 0..r.u8("desks")? {
            desks.push(Desk {
                box_key: r.array("desk")?,
                answer_key: r.array("desk")?,
            });
        }
        let mut offers = Vec::new();
        for _ in 0..r.u32("offers")? {
            // Ends at the last byte, whatever the count says.
            offers.push(Listed {
                category: r.u8("offers")?,
                offer: r.array("offers")?,
            });
        }
        let proof = whole(r.short("proof")?, "proof")?;
        r.end("shelf")?;
        Ok(Self {
            shelf: Shelf {
                account,
                signer,
                version,
                after,
                trail,
                from_day,
                until_day,
                desks,
                offers,
            },
            proof,
        })
    }

    /// How it stands beside another shelf of the same seller. Two lists of
    /// the same version (two phones in the same second): the higher digest
    /// wins, everywhere the same.
    ///
    /// # Errors
    /// As [`Shelf::challenge`].
    pub fn head(&self) -> Result<Head, Fault> {
        Ok(Head {
            version: self.shelf.version,
            digest: blake2_256(&self.shelf.bytes()?),
        })
    }
}

/// Which of two shelves of one seller is the newer one: the greater head.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Head {
    /// [`Shelf::version`].
    pub version: u64,
    /// The digest of the list, without the signature.
    pub digest: [u8; 32],
}

impl Head {
    /// The head in short, for [`Shelf::trail`].
    #[must_use]
    pub fn mark(&self) -> [u8; 8] {
        self.digest.first_chunk().copied().unwrap_or_default()
    }
}

impl Shelf {
    /// Whether this list was built on the one with this head, as far as it
    /// tells: a trail that is full may have begun before it.
    #[must_use]
    pub fn follows(&self, head: &Head) -> bool {
        *head == Head::default()
            || self.trail.contains(&head.mark())
            || (self.trail.len() >= MAX_TRAIL && self.after >= *head)
    }
}
