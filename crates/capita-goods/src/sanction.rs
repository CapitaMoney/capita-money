// SPDX-License-Identifier: AGPL-3.0-only
//! The sanction ladder (rules diary 27 and 28, owner 2026-11-16).
//!
//! | Position | Step | What it costs (one calendar month each) |
//! |---|---|---|
//! | 1 | [`Step::Warning`] | a quick warning; the seller is compensated |
//! | 2 | [`Step::SellingBan`] | no selling: illegal products are taken down, the own sales frozen, legal products stay in the shop but cannot be sold |
//! | 3 and on | [`Step::FullBan`] | also no buying, no Capita movements (sending, receiving, paying in person, the euro door), no chat, video chat or social network |
//!
//! Each new ban includes the earlier ones and starts when the running one
//! ends ("all punishments add up"). Through every ban a member still sees
//! everything, receives the Capita of their age (frozen with the rest of
//! the account during a full ban), votes in glassroots, objects, verifies
//! again – nobody is shut out of the realm, and the yearly verification
//! never lapses because of a ban.
//!
//! A leaked copy enters the ladder at the next position; the seller of a
//! stolen work skips the warning and enters at position 2 at least. Two
//! years without a violation ([`Ladder::reset_after`]) and the ladder
//! starts again. Sellers see only the [`Trust`] of a member, never the
//! record itself.

use crate::{calendar::add_months, GoodsError};
use alloc::vec::Vec;
use capita_core::types::{Duration, Timestamp};

/// What a member did, proven by the decider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub enum Offence {
    /// A bought personal copy was shared (one leaked file = one violation).
    LeakedCopy,
    /// A work of somebody else was sold on purpose (rule 28).
    StolenWork,
    /// Goods not as described, or junk, confirmed by the decider (rule 36).
    NotAsDescribed,
}

/// How long a ban of a ladder lasts and when the ladder starts again. The
/// steps are the same for all; copyright (rules 27, 28) and bad sellers
/// (rule 36) keep a record each, with their own numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ladder {
    /// Length of one ban, in calendar months.
    pub ban_months: u8,
    /// Time without a violation after which it starts again.
    pub reset_after: Duration,
}

/// The step of the ladder a violation lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub enum Step {
    /// A quick warning, nothing banned.
    Warning,
    /// One month without selling.
    SellingBan,
    /// One month without selling, buying, Capita movements and social
    /// interaction.
    FullBan,
}

impl Step {
    /// The step of a position on the ladder (1 = first violation).
    #[must_use]
    pub const fn at(position: u8) -> Self {
        match position {
            0 | 1 => Self::Warning,
            2 => Self::SellingBan,
            _ => Self::FullBan,
        }
    }
}

/// Everything a member can do in the app, sorted by what a ban touches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub enum Action {
    /// Look at anything: shop, articles, statistics, profiles, the own
    /// account. Never banned.
    View,
    /// Object to a decision. Never banned.
    Object,
    /// Verify again (the yearly verification). Never banned.
    Reverify,
    /// Receive the Capita of the own age (creation). Never banned.
    ClaimIssuance,
    /// Vote in glassroots. Never banned (owner 2026-11-16).
    Vote,
    /// Sell in the webshop. Banned from step 2.
    Sell,
    /// Buy in the webshop (watching stays). Banned from step 3.
    Buy,
    /// Send Capita. Banned from step 3.
    Send,
    /// Receive Capita from others. Banned from step 3.
    Receive,
    /// Pay in person with the Capita receiver. Banned from step 3.
    PayInPerson,
    /// Buy Capita with euro at the euro door. Banned from step 3.
    EuroDoor,
    /// Write in the verified chat. Banned from step 3.
    Chat,
    /// Video chat. Banned from step 3.
    VideoChat,
    /// Post in the social network. Banned from step 3.
    Social,
}

impl Action {
    /// The first step that bans it; `None` = never banned.
    #[must_use]
    pub const fn banned_from(self) -> Option<Step> {
        match self {
            Self::View | Self::Object | Self::Reverify | Self::ClaimIssuance | Self::Vote => None,
            Self::Sell => Some(Step::SellingBan),
            Self::Buy
            | Self::Send
            | Self::Receive
            | Self::PayInPerson
            | Self::EuroDoor
            | Self::Chat
            | Self::VideoChat
            | Self::Social => Some(Step::FullBan),
        }
    }
}

/// What sellers see of a member (rule 27: no public pillory).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub enum Trust {
    /// No violation within the reset time.
    Ok,
    /// At least one violation within the reset time.
    Reduced,
}

/// The outcome of one proven violation, for the notice to the member
/// ("why banned", with the button to object).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub struct Sanction {
    /// Position on the ladder after this violation.
    pub position: u8,
    /// The step it landed on.
    pub step: Step,
    /// Selling banned until then (`None` = not banned).
    pub selling_until: Option<Timestamp>,
    /// Everything of a full ban banned until then (`None` = not banned).
    pub full_until: Option<Timestamp>,
}

/// The record of one member (one person: the record follows the person,
/// not a key).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub struct Record {
    /// Position on the ladder; 0 = clean.
    pub position: u8,
    /// Time of the last proven violation.
    pub last: Option<Timestamp>,
    /// Selling banned until then.
    pub selling_until: Option<Timestamp>,
    /// Everything of a full ban banned until then.
    pub full_until: Option<Timestamp>,
}

/// The later of a running ban's end and now.
fn later(until: Option<Timestamp>, now: Timestamp) -> Timestamp {
    until.map_or(now, |u| u.max(now))
}

impl Record {
    /// A member without any violation.
    pub const CLEAN: Self = Self {
        position: 0,
        last: None,
        selling_until: None,
        full_until: None,
    };

    /// The position that counts at `now`: 0 once the reset time has passed
    /// since the last violation.
    pub fn position_at(&self, ladder: Ladder, now: Timestamp) -> Result<u8, GoodsError> {
        let Some(last) = self.last else {
            return Ok(0);
        };
        let since = now.duration_since(last).map_err(|_| GoodsError::Clock)?;
        Ok(if since >= ladder.reset_after {
            0
        } else {
            self.position
        })
    }

    /// Records one proven violation at `now` and returns the sanction.
    ///
    /// The ban starts when the running ban of the same kind ends, so bans
    /// add up; a full ban also covers selling until it ends.
    pub fn apply(
        &mut self,
        ladder: Ladder,
        offence: Offence,
        now: Timestamp,
    ) -> Result<Sanction, GoodsError> {
        let current = self.position_at(ladder, now)?;
        let next = current.saturating_add(1);
        let position = match offence {
            Offence::LeakedCopy | Offence::NotAsDescribed => next,
            Offence::StolenWork => next.max(2),
        };
        let step = Step::at(position);
        let mut selling_until = self.selling_until;
        let mut full_until = self.full_until;
        match step {
            Step::Warning => {}
            Step::SellingBan => {
                let start = later(selling_until, now);
                selling_until = Some(add_months(start, ladder.ban_months)?);
            }
            Step::FullBan => {
                let start = later(full_until, now);
                let end = add_months(start, ladder.ban_months)?;
                full_until = Some(end);
                selling_until = Some(later(selling_until, end));
            }
        }
        self.position = position;
        self.last = Some(now);
        self.selling_until = selling_until;
        self.full_until = full_until;
        Ok(Sanction {
            position,
            step,
            selling_until,
            full_until,
        })
    }

    /// Whether the member may do `action` at `now`.
    #[must_use]
    pub fn allows(&self, action: Action, now: Timestamp) -> bool {
        let running = |until: Option<Timestamp>| until.is_some_and(|u| now < u);
        match action.banned_from() {
            None => true,
            Some(Step::Warning) => true,
            Some(Step::SellingBan) => !running(self.selling_until) && !running(self.full_until),
            Some(Step::FullBan) => !running(self.full_until),
        }
    }

    /// The record once the decider takes back the last violation (an
    /// objection was right): one position down, no ban running. Bans of
    /// earlier violations that were still running end with it.
    #[must_use]
    pub fn forgiven(&self) -> Self {
        let position = self.position.saturating_sub(1);
        Self {
            position,
            last: self.last.filter(|_| position > 0),
            selling_until: None,
            full_until: None,
        }
    }

    /// One record of two for the same person: all violations count that have
    /// not run out by `now`, and the longer ban of each kind stays.
    #[must_use]
    pub fn with(&self, other: &Self, ladder: Ladder, now: Timestamp) -> Self {
        // A clock that cannot be read forgives nothing.
        let counts = |r: &Self| r.position_at(ladder, now).unwrap_or(r.position);
        let position = counts(self).saturating_add(counts(other));
        Self {
            position,
            last: self.last.max(other.last).filter(|_| position > 0),
            selling_until: self.selling_until.max(other.selling_until),
            full_until: self.full_until.max(other.full_until),
        }
    }

    /// The record of somebody who shows only now who they are. A ban is meant
    /// for a person, and until `now` nobody was known who could have served
    /// it: so what was running at the last violation runs from now on, and so
    /// do the clean years. The violations stay counted as they are, unless
    /// the clean years are over already.
    pub fn known_from(&self, ladder: Ladder, now: Timestamp) -> Result<Self, GoodsError> {
        let Some(last) = self.last else {
            return Ok(*self);
        };
        if self.position_at(ladder, now)? == 0 {
            return Ok(*self);
        }
        let late = now.duration_since(last).map_err(|_| GoodsError::Clock)?;
        let from_now = |until: Option<Timestamp>| {
            until
                .filter(|u| *u > last)
                .map(|u| u.checked_add(late))
                .transpose()
                .map_err(|_| GoodsError::Calendar)
        };
        Ok(Self {
            position: self.position,
            last: Some(now),
            selling_until: from_now(self.selling_until)?,
            full_until: from_now(self.full_until)?,
        })
    }

    /// What sellers see.
    pub fn trust(&self, ladder: Ladder, now: Timestamp) -> Result<Trust, GoodsError> {
        Ok(if self.position_at(ladder, now)? == 0 {
            Trust::Ok
        } else {
            Trust::Reduced
        })
    }
}

/// One violation as it went on a record, kept so that exactly this one can be
/// taken back later (ADR 0192).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(
        codec::Encode,
        codec::Decode,
        codec::DecodeWithMemTracking,
        codec::MaxEncodedLen,
        scale_info::TypeInfo
    )
)]
pub struct Violation {
    /// The case it was found in, if there was one.
    pub case: Option<u64>,
    /// What it was.
    pub offence: Offence,
    /// When.
    pub at: Timestamp,
    /// The record as it was before.
    pub before: Record,
}

impl Record {
    /// The same, `by` later.
    fn later(&self, by: Duration) -> Result<Self, GoodsError> {
        let shift = |at: Option<Timestamp>| {
            at.map(|at| at.checked_add(by))
                .transpose()
                .map_err(|_| GoodsError::Calendar)
        };
        Ok(Self {
            position: self.position,
            last: shift(self.last)?,
            selling_until: shift(self.selling_until)?,
            full_until: shift(self.full_until)?,
        })
    }
}

/// Takes the violation at `at` out of `list` (the oldest first) and returns
/// the record as it would be without it: those that came after are put on it
/// anew. `None` if the list has no such place.
pub fn take_out(
    list: &mut Vec<Violation>,
    at: usize,
    ladder: Ladder,
) -> Result<Option<Record>, GoodsError> {
    if at >= list.len() {
        return Ok(None);
    }
    let mut record = list.remove(at).before;
    for violation in list.iter_mut().skip(at) {
        violation.before = record;
        record.apply(ladder, violation.offence, violation.at)?;
    }
    Ok(Some(record))
}

/// The list of somebody whose record begins anew `by` later
/// ([`Record::known_from`]).
pub fn known_later<'a>(
    list: impl IntoIterator<Item = &'a mut Violation>,
    by: Duration,
) -> Result<(), GoodsError> {
    for violation in list {
        violation.at = violation
            .at
            .checked_add(by)
            .map_err(|_| GoodsError::Calendar)?;
        violation.before = violation.before.later(by)?;
    }
    Ok(())
}
