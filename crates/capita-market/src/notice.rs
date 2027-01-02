// SPDX-License-Identifier: AGPL-3.0-only
//! The team takes an offer down (rule 13: „report button; the team removes
//! reported offers").
//!
//! There is no server to remove it from, so the removal is a signed note
//! every host passes on and every phone obeys. The keys whose notes count
//! are named in the rules file (`market.offers.guards`), as the publishers
//! of texts are (ADR 0041). A note names the offer by its seller and its
//! id, so a changed description does not bring it back, and it can be taken
//! back by a newer note. It removes an offer, never a person: that is the
//! ladder's (rule 36), on the ledger.

use capita_keys::types::Audience;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};

use crate::banned::Reason;
use crate::bytes::{flag, u64_of, Reader};
use crate::rules::MarketRules;
use crate::{Account, Fault};

/// Domain tag of what a guard signs.
pub const NOTICE_TAG: &[u8] = b"capita/market-notice/v1";
/// The length of a notice as bytes.
pub const NOTICE_BYTES: usize = 1 + 32 + 32 + 1 + 1 + 8 + 32 + 64;
const VERSION: u8 = 1;
/// How far ahead of the clock a note may be dated.
const AHEAD_SECS: u64 = 86_400;

/// Who took an offer down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    /// A guard, and why: every version of it.
    Guard(Reason),
    /// Those who decide, on the ledger (`Deciders.Offers`): this version.
    Board,
}

impl Down {
    /// The name; the app has the words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Guard(reason) => reason.name(),
            Self::Board => "board",
        }
    }
}

/// A note about one offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The seller.
    pub account: Account,
    /// [`crate::offer::Offer::id`].
    pub offer: [u8; 32],
    /// Taken down, or allowed again.
    pub removed: bool,
    /// Why.
    pub reason: Reason,
    /// When (seconds since 1970-01-01); the newest note counts.
    pub at: u64,
    /// The guard who says so.
    pub guard: [u8; 32],
    /// Their Ed25519 signature.
    pub signature: [u8; 64],
}

impl Notice {
    fn body(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(NOTICE_BYTES);
        out.push(VERSION);
        out.extend_from_slice(&self.account);
        out.extend_from_slice(&self.offer);
        out.push(u8::from(self.removed));
        out.push(self.reason.byte());
        out.extend_from_slice(&self.at.to_le_bytes());
        out.extend_from_slice(&self.guard);
        out
    }

    fn signed(&self, audience: &Audience) -> Vec<u8> {
        let mut m = NOTICE_TAG.to_vec();
        m.extend_from_slice(&audience.0);
        m.extend_from_slice(&self.body());
        m
    }

    /// A guard's note about an offer.
    #[must_use]
    pub fn sign(
        key: &SigningKey,
        audience: &Audience,
        (account, offer): (Account, [u8; 32]),
        removed: bool,
        reason: Reason,
        at: u64,
    ) -> Self {
        let mut n = Self {
            account,
            offer,
            removed,
            reason,
            at,
            guard: key.verifying_key().to_bytes(),
            signature: [0; 64],
        };
        n.signature = key.sign(&n.signed(audience)).to_bytes();
        n
    }

    /// Whether the note counts.
    ///
    /// # Errors
    /// Not a guard's, not signed, or from the future.
    pub fn verify(&self, rules: &MarketRules, audience: &Audience, now: u64) -> Result<(), Fault> {
        if !rules.guards.contains(&self.guard) {
            return Err(Fault::BadSignature);
        }
        if self.at > now.saturating_add(AHEAD_SECS) {
            return Err(Fault::Expired);
        }
        VerifyingKey::from_bytes(&self.guard)
            .and_then(|k| {
                k.verify_strict(
                    &self.signed(audience),
                    &Signature::from_bytes(&self.signature),
                )
            })
            .map_err(|_| Fault::BadSignature)
    }

    /// Whether this note takes the place of `other` about the same offer.
    #[must_use]
    pub fn beats(&self, other: &Self) -> bool {
        // At the same second the one that takes down wins, everywhere.
        (self.at, self.removed, self.signature) > (other.at, other.removed, other.signature)
    }

    /// The note as bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.body();
        out.extend_from_slice(&self.signature);
        out
    }

    /// Reads what [`Notice::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no notice.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        if r.u8("notice version")? != VERSION {
            return Err(Fault::Malformed("notice version"));
        }
        let n = Self {
            account: r.array("account")?,
            offer: r.array("offer")?,
            removed: flag(&mut r, "removed")?,
            reason: Reason::of(r.u8("reason")?).ok_or(Fault::Malformed("reason"))?,
            at: u64_of(&mut r, "at")?,
            guard: r.array("guard")?,
            signature: r.array("signature")?,
        };
        r.end("notice")?;
        Ok(n)
    }
}
