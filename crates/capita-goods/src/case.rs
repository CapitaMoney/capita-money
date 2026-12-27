// SPDX-License-Identifier: AGPL-3.0-only
//! A work on its way into the registry (rules 27 and 28, ADR 0058).
//!
//! The seller offers it; a machine compares it; what is clear is settled
//! without a person, everything else waits for the decider. Pure: no clock,
//! no ledger, no file.
//!
//! | Stage | What it waits for | If nothing happens |
//! |---|---|---|
//! | [`Stage::Checking`] | the checking service has the file and compares it | the offer lapses |
//! | [`Stage::SameFile`] | the seller objects to „somebody registered this very file" | a violation, the ladder follows |
//! | [`Stage::Alike`] | the seller objects to „it is much like that one" | not registered, nothing more: a machine cannot be sure |
//! | [`Stage::Objected`] | the decider | goes on waiting |
//!
//! A work that is registered and found to be somebody else's takes the
//! second half of the way (ADR 0192). It stays on sale until a person has
//! decided: a report alone moves nothing.
//!
//! | Stage | What it waits for | If nothing happens |
//! |---|---|---|
//! | [`Stage::Reported`] | the seller answers the finder | the decider's |
//! | [`Stage::Disputed`] | the decider | goes on waiting |
//!
//! And whoever was judged without having been heard may object once later:
//!
//! | Stage | What it waits for | If nothing happens |
//! |---|---|---|
//! | [`Stage::Missed`] | the seller objects after all | it stands, and the case is forgotten |
//! | [`Stage::Late`] | the decider | goes on waiting |

use crate::fingerprint::ContentHash;
use crate::{GoodsError, GoodsParams};
use alloc::vec::Vec;
use capita_core::types::{AccountId, Amount, Timestamp};

/// Who found a registered work to be somebody else's.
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
pub struct Report {
    /// The finder, by the first key of the account.
    pub finder: AccountId,
    /// What the work was sold for when it was reported; zero if never.
    pub price: Amount,
}

/// Where an offered work stands.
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
pub enum Stage {
    /// Not compared yet.
    Checking,
    /// Held: another seller registered this very file.
    SameFile,
    /// Held: much like a work of another seller, or this very file was taken
    /// off the registry.
    Alike(ContentHash),
    /// The seller objected.
    Objected,
    /// A registered work: somebody says that it is not the seller's.
    Reported(Report),
    /// The same with the decider. `heard`: the seller has answered.
    Disputed {
        /// Whose report it is; `None` if the decider acts on its own.
        report: Option<Report>,
        /// Whether the seller has answered.
        heard: bool,
    },
    /// It went against the seller, who never said a word: they may object
    /// once later.
    Missed {
        /// Whether it put them on the ladder.
        punished: bool,
        /// Who had reported it: no judge of what follows either.
        finder: Option<AccountId>,
    },
    /// They did.
    Late {
        /// Whether it put them on the ladder.
        punished: bool,
        /// See [`Stage::Missed`].
        finder: Option<AccountId>,
    },
}

impl Stage {
    /// The case is about a work in the registry, not about one on its way
    /// into it.
    #[must_use]
    pub const fn about_registered(&self) -> bool {
        matches!(self, Self::Reported(_) | Self::Disputed { .. })
    }

    /// Who reported the work.
    #[must_use]
    pub const fn finder(&self) -> Option<AccountId> {
        match self {
            Self::Reported(report)
            | Self::Disputed {
                report: Some(report),
                ..
            } => Some(report.finder),
            Self::Missed { finder, .. } | Self::Late { finder, .. } => *finder,
            _ => None,
        }
    }
}

/// One offered work.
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
pub struct Case {
    /// Who offers it.
    pub seller: AccountId,
    /// SHA-256 of the file.
    pub item: ContentHash,
    /// When it was offered.
    pub offered: Timestamp,
    /// Where it stands.
    pub stage: Stage,
    /// When this stage ends by itself.
    pub due: Option<Timestamp>,
}

/// What a checking service found.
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
pub enum Finding {
    /// Like nothing in the registry.
    New,
    /// Much like this earlier work of another seller.
    Alike(ContentHash),
}

/// What the decider says.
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
pub enum Verdict {
    /// The seller may sell it.
    Sellers,
    /// Not the seller's, but an honest mistake.
    Mistake,
    /// Somebody else's work, sold on purpose.
    Stolen,
}

/// What somebody does to a case, or time does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The service's finding.
    Found(Finding),
    /// The seller objects.
    Object,
    /// The decider's word.
    Decide(Verdict),
    /// The stage has run out.
    TimeUp,
}

/// What becomes of a case. `later`: the seller was not heard, and the case
/// goes on as this one, in which they may still object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// It goes on.
    Goes(Case),
    /// The work is registered to the seller.
    Registered,
    /// Closed without the work and without a sanction.
    Dropped,
    /// Closed with a violation of the seller (rule 28).
    Violation {
        /// See [`After`].
        later: Option<Case>,
    },
    /// The report was wrong: the work stays the seller's.
    Stays,
    /// The registered work is somebody else's and leaves the registry.
    TakenDown {
        /// It was sold on purpose: a violation (rule 28).
        on_purpose: bool,
        /// See [`After`].
        later: Option<Case>,
    },
    /// The late objection was right: the violation is taken back.
    Righted {
        /// The work is the seller's; else it was an honest mistake.
        theirs: bool,
    },
    /// The late objection was not right: everything stands.
    Upheld,
}

impl Case {
    /// A work just offered. `known`: the registry has this very file, of
    /// another seller; `stolen`: and took it off as stolen – then who is
    /// right is not clear to a machine.
    pub fn new(
        seller: AccountId,
        item: ContentHash,
        known: bool,
        stolen: bool,
        rules: &GoodsParams,
        now: Timestamp,
    ) -> Result<Self, GoodsError> {
        let (stage, time) = match (known, stolen) {
            (false, _) => (Stage::Checking, rules.check_within),
            (true, false) => (Stage::SameFile, rules.answer_time),
            (true, true) => (Stage::Alike(item), rules.answer_time),
        };
        Ok(Self {
            seller,
            item,
            offered: now,
            stage,
            due: Some(now.checked_add(time)?),
        })
    }

    /// The case of a registered work that `report` says is somebody else's.
    /// `registered`: when `seller` offered it.
    pub fn reported(
        seller: AccountId,
        item: ContentHash,
        registered: Timestamp,
        report: Report,
        rules: &GoodsParams,
        now: Timestamp,
    ) -> Result<Self, GoodsError> {
        Ok(Self {
            seller,
            item,
            offered: registered,
            stage: Stage::Reported(report),
            due: Some(now.checked_add(rules.answer_time)?),
        })
    }

    /// The same in the stage that waits for the seller's late objection.
    fn missed(
        &self,
        punished: bool,
        rules: &GoodsParams,
        now: Timestamp,
    ) -> Result<Self, GoodsError> {
        Ok(Self {
            stage: Stage::Missed {
                punished,
                finder: self.stage.finder(),
            },
            due: Some(now.checked_add(rules.late_objection)?),
            ..*self
        })
    }

    /// The case after `step`.
    ///
    /// # Errors
    /// [`GoodsError::WrongStage`] or [`GoodsError::TooLate`] when the step
    /// does not fit the stage or the time.
    pub fn after(
        &self,
        step: Step,
        rules: &GoodsParams,
        now: Timestamp,
    ) -> Result<After, GoodsError> {
        let over = self.due.is_some_and(|due| due <= now);
        Ok(match (step, self.stage) {
            (Step::Found(Finding::New), Stage::Checking) => After::Registered,
            (Step::Found(Finding::Alike(earlier)), Stage::Checking) => After::Goes(Self {
                stage: Stage::Alike(earlier),
                due: Some(now.checked_add(rules.answer_time)?),
                ..*self
            }),
            (Step::Object, Stage::SameFile | Stage::Alike(_)) if over => {
                return Err(GoodsError::TooLate)
            }
            (Step::Object, Stage::SameFile | Stage::Alike(_)) => After::Goes(Self {
                stage: Stage::Objected,
                due: None,
                ..*self
            }),
            (Step::Object, Stage::Reported(report)) => After::Goes(Self {
                stage: Stage::Disputed {
                    report: Some(report),
                    heard: true,
                },
                due: None,
                ..*self
            }),
            // Later than asked, but nobody has decided yet: the deciders get
            // the words. Some of them may have answered without, so this
            // still counts as not heard.
            (Step::Object, Stage::Disputed { heard: false, .. }) => After::Goes(*self),
            (Step::Object, Stage::Missed { .. }) if over => return Err(GoodsError::TooLate),
            (Step::Object, Stage::Missed { punished, finder }) => After::Goes(Self {
                stage: Stage::Late { punished, finder },
                due: None,
                ..*self
            }),
            (Step::Decide(verdict), Stage::SameFile | Stage::Alike(_) | Stage::Objected) => {
                match verdict {
                    Verdict::Sellers => After::Registered,
                    Verdict::Mistake => After::Dropped,
                    Verdict::Stolen if self.stage == Stage::Objected => {
                        After::Violation { later: None }
                    }
                    Verdict::Stolen => After::Violation {
                        later: Some(self.missed(true, rules, now)?),
                    },
                }
            }
            (Step::Decide(verdict), Stage::Reported(_) | Stage::Disputed { .. }) => {
                let on_purpose = match verdict {
                    Verdict::Sellers => return Ok(After::Stays),
                    Verdict::Mistake => false,
                    Verdict::Stolen => true,
                };
                let heard = matches!(self.stage, Stage::Disputed { heard: true, .. });
                After::TakenDown {
                    on_purpose,
                    later: (!heard)
                        .then(|| self.missed(on_purpose, rules, now))
                        .transpose()?,
                }
            }
            (Step::Decide(verdict), Stage::Late { .. }) => match verdict {
                Verdict::Sellers => After::Righted { theirs: true },
                Verdict::Mistake => After::Righted { theirs: false },
                Verdict::Stolen => After::Upheld,
            },
            (Step::TimeUp, Stage::SameFile) if over => After::Violation {
                later: Some(self.missed(true, rules, now)?),
            },
            (Step::TimeUp, Stage::Checking | Stage::Alike(_)) if over => After::Dropped,
            (Step::TimeUp, Stage::Reported(report)) if over => After::Goes(Self {
                stage: Stage::Disputed {
                    report: Some(report),
                    heard: false,
                },
                due: None,
                ..*self
            }),
            (Step::TimeUp, Stage::Missed { .. }) if over => After::Upheld,
            _ => return Err(GoodsError::WrongStage),
        })
    }
}

/// Tag of the bytes a checking service signs.
pub const CHECK_TAG: &[u8] = b"capita-check-v1";

/// The finding of a checking service about one case. It names the case, so
/// it counts once, for one seller and one file.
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
pub struct Check {
    /// Number of the service on the ledger's list.
    pub service: u32,
    /// Number of the case.
    pub case: u64,
    /// SHA-256 of the file it compared.
    pub item: ContentHash,
    /// SHA-256 of all its prints: whoever has the prints can show later
    /// that they are of this day.
    pub prints: [u8; 32],
    /// What it found.
    pub finding: Finding,
}

impl Check {
    /// The bytes signed (Ed25519), for the ledger `audience` (the hash of
    /// its first block). Integers big-endian:
    ///
    /// ```text
    /// "capita-check-v1"  audience 32  service 4  case 8  item 32  prints 32
    /// 0  |  1 earlier 32
    /// ```
    #[must_use]
    pub fn bytes(&self, audience: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(160);
        out.extend_from_slice(CHECK_TAG);
        out.extend_from_slice(audience);
        out.extend_from_slice(&self.service.to_be_bytes());
        out.extend_from_slice(&self.case.to_be_bytes());
        out.extend_from_slice(&self.item.0);
        out.extend_from_slice(&self.prints);
        match self.finding {
            Finding::New => out.push(0),
            Finding::Alike(earlier) => {
                out.push(1);
                out.extend_from_slice(&earlier.0);
            }
        }
        out
    }
}
