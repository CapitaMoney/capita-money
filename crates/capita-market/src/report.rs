// SPDX-License-Identifier: AGPL-3.0-only
//! Somebody reports an offer (rule 13), a person, a room or a message, and
//! the way of the report to the board
//! (`docs/adr/0161-safety-of-files.md`, `0184-tour-statistics-report.md`,
//! `0196-way-to-the-deciders.md`).
//!
//! A report accuses somebody, so it is no news for everybody: what it says
//! ([`Content`]) goes sealed to each member of the board ([`Sent`]). Outside
//! stands a [`Slip`] with who reports and when, signed by a key of their
//! account over the hash of what is inside: a host can tell a person from a
//! crowd of made-up senders, learns nothing about whom it accuses, and hands
//! on only the sealed part.
//!
//! A report by itself changes nothing, however many come: else ten friends
//! could close any shop. The board puts an offer to the vote on the ledger
//! (`pallet-capita-deciders`).

use std::collections::{BTreeMap, BTreeSet};

use capita_chat::seal::{Letter, LetterKind};
use capita_keys::encoding::blake2_256;
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{DecodeAll as _, Encode as _};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};

use crate::banned::Reason;
use crate::bytes::{put_long, put_short, put_text, text_of, u64_of, Reader};
use crate::hearing::{steers, DeskKeys};
use crate::{Account, Fault, Hash};

/// Domain tag of what somebody who reports signs.
pub const REPORT_TAG: &[u8] = b"capita/market-report/v3";
const CONTENT_TAG: &[u8] = b"capita/market-report-content/v3";
const SENT_TAG: &[u8] = b"capita/market-report-sent/v3";
const VERSION: u8 = 3;
/// The kind of the sealed letter ([`LetterKind`]).
const REPORT_LETTER: u8 = 68;
/// The largest content as bytes.
const MAX_CONTENT: usize = 15 * 1024;
/// The largest report on its way, as bytes.
pub const MAX_SENT: usize = MAX_CONTENT + 8 * 1024;
/// The most of a room's name that goes with its report, in characters.
pub const TITLE_CHARS: usize = 100;
/// The most of a message that goes with its report, in characters.
pub const QUOTE_CHARS: usize = 1_000;
/// How far ahead of the clock a report may be dated.
const AHEAD: u64 = 3_600;
const DAY: u64 = 86_400;

/// Why somebody reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// It harms a child or shows such harm.
    Child,
    /// It shows or names a person who did not agree.
    Privacy,
    /// The age mark is too low.
    Age,
    /// It harms somebody (also: it insults or bullies).
    Harm,
    /// Something else; the words say what.
    Other,
    /// Banned (rule 13).
    Banned(Reason),
}

impl Cause {
    /// All there are, for the app to show.
    pub fn all() -> impl Iterator<Item = Self> {
        [
            Self::Child,
            Self::Privacy,
            Self::Age,
            Self::Harm,
            Self::Other,
        ]
        .into_iter()
        .chain(Reason::ALL.into_iter().map(Self::Banned))
    }

    /// The name; the app has the words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::Privacy => "privacy",
            Self::Age => "age",
            Self::Harm => "harm",
            Self::Other => "other",
            Self::Banned(reason) => reason.name(),
        }
    }

    /// The cause of a name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::all().find(|c| c.name() == name)
    }

    /// Goes to the front of the line: people may be harmed meanwhile.
    #[must_use]
    pub const fn is_urgent(self) -> bool {
        matches!(self, Self::Child | Self::Banned(Reason::Malware))
    }

    fn byte(self) -> u8 {
        match self {
            Self::Child => 200,
            Self::Privacy => 201,
            Self::Age => 202,
            Self::Harm => 203,
            Self::Other => 204,
            Self::Banned(reason) => reason.byte(),
        }
    }

    fn of(byte: u8) -> Option<Self> {
        Self::all().find(|c| c.byte() == byte)
    }
}

/// `safety.report_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReportRules {
    /// `safety.report_chars`: the longest explanation.
    pub chars: usize,
    /// `safety.reports_per_day`: how many one person may send a day.
    pub per_day: usize,
    /// `safety.reports_waiting`: how many reports a host keeps at a time.
    pub waiting: usize,
    /// `safety.report_days`: how long a report may be read.
    pub days: u64,
}

impl ReportRules {
    /// The values of a rules file.
    #[cfg(feature = "rulefile")]
    #[must_use]
    pub fn read(set: &capita_rulefile::RuleSet) -> Self {
        let size = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
        let s = &set.safety;
        Self {
            chars: size(s.report_chars.value),
            per_day: size(s.reports_per_day.value),
            waiting: size(s.reports_waiting.value),
            days: u64::from(s.report_days.value),
        }
    }
}

/// What somebody says something about, with what those who decide need.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// An offer in the market, or work that was bought.
    Offer {
        /// Who sells it.
        seller: Account,
        /// [`crate::offer::Offer::id`].
        id: [u8; 32],
        /// The offer as it was seen ([`crate::offer::Offer::hash`]): a seller
        /// may change it after the report. Zeros: nothing but a purchase of it
        /// was there to see.
        seen: Hash,
    },
    /// A person met in the chat.
    Person {
        /// Their account; zeros if the chat does not know it.
        account: Account,
        /// The key of their phone's chat.
        phone: [u8; 32],
    },
    /// A room.
    Room {
        /// Its id.
        id: [u8; 32],
        /// What it is called.
        title: String,
    },
    /// One message.
    Message {
        /// The phone that wrote it.
        phone: [u8; 32],
        /// The writer's account; zeros if the chat does not know it.
        account: Account,
        /// Its id.
        id: [u8; 32],
        /// What it said, as far as [`QUOTE_CHARS`]: only the words of the one
        /// reporting say that this was written.
        text: String,
    },
}

/// What a case is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Name {
    /// An offer, by its seller and [`crate::offer::Offer::id`].
    Offer(Account, [u8; 32]),
    /// A person, by their account, or else their phone.
    Person([u8; 32]),
    /// A room.
    Room([u8; 32]),
    /// A message.
    Message([u8; 32]),
}

impl Subject {
    /// What its case is called.
    #[must_use]
    pub fn name(&self) -> Name {
        match self {
            Self::Offer { seller, id, .. } => Name::Offer(*seller, *id),
            Self::Person { account, phone } => Name::Person(if *account == [0; 32] {
                *phone
            } else {
                *account
            }),
            Self::Room { id, .. } => Name::Room(*id),
            Self::Message { id, .. } => Name::Message(*id),
        }
    }

    /// Whose it is, as far as the report says.
    #[must_use]
    pub fn whose(&self) -> Option<Account> {
        match self {
            Self::Offer { seller, .. } => Some(*seller),
            Self::Person { account, .. } | Self::Message { account, .. } => Some(*account),
            Self::Room { .. } => None,
        }
    }

    fn put(&self, out: &mut Vec<u8>) -> Result<(), Fault> {
        match self {
            Self::Offer { seller, id, seen } => {
                out.push(1);
                out.extend_from_slice(seller);
                out.extend_from_slice(id);
                out.extend_from_slice(seen);
            }
            Self::Person { account, phone } => {
                out.push(2);
                out.extend_from_slice(account);
                out.extend_from_slice(phone);
            }
            Self::Room { id, title } => {
                out.push(3);
                out.extend_from_slice(id);
                put_text(out, title, "title")?;
            }
            Self::Message {
                phone,
                account,
                id,
                text,
            } => {
                out.push(4);
                out.extend_from_slice(phone);
                out.extend_from_slice(account);
                out.extend_from_slice(id);
                put_text(out, text, "text")?;
            }
        }
        Ok(())
    }

    fn take(r: &mut Reader<'_>) -> Result<Self, Fault> {
        Ok(match r.u8("subject")? {
            1 => Self::Offer {
                seller: r.array("account")?,
                id: r.array("offer")?,
                seen: r.array("offer hash")?,
            },
            2 => Self::Person {
                account: r.array("account")?,
                phone: r.array("phone")?,
            },
            3 => Self::Room {
                id: r.array("room")?,
                title: text_of(r, "title")?,
            },
            4 => Self::Message {
                phone: r.array("phone")?,
                account: r.array("account")?,
                id: r.array("message")?,
                text: text_of(r, "text")?,
            },
            _ => return Err(Fault::Malformed("subject")),
        })
    }
}

/// What a report says. Only the board reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    /// So that nobody finds out what it says by trying.
    pub salt: [u8; 32],
    /// About what.
    pub about: Subject,
    /// Why.
    pub cause: Cause,
    /// In their own words; may be empty.
    pub words: String,
}

/// A text without what steers it or hides in it, and not too long.
fn fits(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(steers)
}

impl Content {
    /// A text as it may go: no signs that turn the writing round, no control
    /// characters but the new line, at most so many characters.
    #[must_use]
    pub fn clean(text: &str, most: usize) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text: String = text
            .chars()
            .map(|c| if steers(c) { ' ' } else { c })
            .collect();
        text.trim().chars().take(most).collect()
    }

    /// Whether somebody may say this.
    ///
    /// # Errors
    /// [`Fault::Field`]: too long, or with signs that steer a text.
    pub fn check(&self, rules: &ReportRules) -> Result<(), Fault> {
        if !fits(&self.words, rules.chars) {
            return Err(Fault::Field("words"));
        }
        match &self.about {
            Subject::Room { title, .. } if !fits(title, TITLE_CHARS) => Err(Fault::Field("title")),
            Subject::Message { text, .. } if !fits(text, QUOTE_CHARS) => Err(Fault::Field("text")),
            _ => Ok(()),
        }
    }

    /// The content as bytes.
    ///
    /// # Errors
    /// Longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.salt);
        self.about.put(&mut out)?;
        out.push(self.cause.byte());
        put_text(&mut out, &self.words, "words")?;
        if out.len() > MAX_CONTENT {
            return Err(Fault::TooMuch);
        }
        Ok(out)
    }

    /// Reads what [`Content::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_CONTENT {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("report version")? != VERSION {
            return Err(Fault::Malformed("report version"));
        }
        let out = Self {
            salt: r.array("salt")?,
            about: Subject::take(&mut r)?,
            cause: Cause::of(r.u8("cause")?).ok_or(Fault::Malformed("cause"))?,
            words: text_of(&mut r, "words")?,
        };
        r.end("report")?;
        Ok(out)
    }
}

/// The hash of the bytes of a [`Content`], as its slip names it.
#[must_use]
pub fn digest(content: &[u8], audience: &Audience) -> Hash {
    blake2_256(&[CONTENT_TAG, &audience.0, content].concat())
}

/// The outside of a report: who reports, when, and the hash of the inside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slip {
    /// When (seconds since 1970-01-01).
    pub at: u64,
    /// Whoever reports.
    pub by: Account,
    /// The key of their account that signs.
    pub signer: DeviceKey,
    /// The key made for this report alone that signs each letter of it: so
    /// the phone can send it to a new member of the board without asking its
    /// owner for the money key again, and nobody else can send one.
    pub hand: [u8; 32],
    /// [`digest`] of the content.
    pub digest: Hash,
    /// The signature over [`Slip::challenge`].
    pub proof: Option<Proof>,
}

impl Slip {
    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.at.to_le_bytes());
        for part in [&self.by, &self.hand, &self.digest] {
            out.extend_from_slice(part);
        }
        put_short(&mut out, &self.signer.encode(), "signer")?;
        Ok(out)
    }

    /// The 32 bytes the key signs.
    ///
    /// # Errors
    /// The signer is longer than the format counts.
    pub fn challenge(&self, audience: &Audience) -> Result<[u8; 32], Fault> {
        Ok(blake2_256(
            &[REPORT_TAG, &audience.0, &self.body()?].concat(),
        ))
    }

    /// The signed slip as bytes.
    ///
    /// # Errors
    /// It is not signed, or longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        let proof = self.proof.as_ref().ok_or(Fault::BadSignature)?;
        put_short(&mut out, &proof.encode(), "proof")?;
        Ok(out)
    }

    fn take(r: &mut Reader<'_>) -> Result<Self, Fault> {
        if r.u8("slip version")? != VERSION {
            return Err(Fault::Malformed("slip version"));
        }
        let at = u64_of(r, "at")?;
        let (by, hand) = (r.array("reporter")?, r.array("hand")?);
        let digest = r.array("digest")?;
        let signer = DeviceKey::decode_all(&mut r.short("signer")?);
        let proof = Proof::decode_all(&mut r.short("proof")?);
        Ok(Self {
            at,
            by,
            signer: signer.map_err(|_| Fault::Malformed("signer"))?,
            hand,
            digest,
            proof: Some(proof.map_err(|_| Fault::Malformed("proof"))?),
        })
    }

    /// Reads what [`Slip::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        let out = Self::take(&mut r)?;
        r.end("slip")?;
        Ok(out)
    }

    /// Whether it may still be read at this hour.
    ///
    /// # Errors
    /// [`Fault::Expired`].
    pub fn in_time(&self, rules: &ReportRules, now: u64) -> Result<(), Fault> {
        let end = self.at.saturating_add(rules.days.saturating_mul(DAY));
        if self.at > now.saturating_add(AHEAD) || end < now {
            return Err(Fault::Expired);
        }
        Ok(())
    }

    /// The day it counts for (`safety.reports_per_day`).
    #[must_use]
    pub fn day(&self) -> u64 {
        self.at.checked_div(DAY).unwrap_or(0)
    }

    /// What a host calls it: the same content twice is two reports.
    #[must_use]
    pub fn name(&self) -> Hash {
        let body = self.body().unwrap_or_default();
        blake2_256(&body)
    }
}

/// A report on its way to one member of the board, as hosts keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    /// The outside.
    pub slip: Slip,
    /// For whom (the first key of their account).
    pub to: Account,
    /// The desk of `to` it is sealed to ([`crate::hearing::Desk::box_key`]).
    pub box_key: [u8; 32],
    /// The sealed slip and [`Content`]. Hosts give out nothing but this: who
    /// reports is nobody's business but the board's.
    pub sealed: Vec<u8>,
    /// The signature of [`Slip::hand`] over everything.
    pub signature: [u8; 64],
}

impl Sent {
    /// Seals the bytes of a content for `to`, whose desk has `box_key`.
    /// `hand`: the secret of [`Slip::hand`].
    ///
    /// # Errors
    /// A desk that is none; a slip without a signature.
    pub fn write(
        slip: &Slip,
        content: &[u8],
        hand: &[u8; 32],
        (to, box_key): (Account, [u8; 32]),
        audience: &Audience,
    ) -> Result<Self, Fault> {
        let mut inside = Vec::new();
        put_short(&mut inside, &slip.to_bytes()?, "slip")?;
        inside.extend_from_slice(content);
        let letter = Letter::new(LetterKind::Other(REPORT_LETTER), inside);
        let mut out = Self {
            slip: slip.clone(),
            to,
            box_key,
            sealed: letter.seal(&box_key)?,
            signature: [0; 64],
        };
        let hand = SigningKey::from_bytes(hand);
        out.signature = hand.sign(&out.signed(audience)?).to_bytes();
        Ok(out)
    }

    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.slip.to_bytes()?;
        out.extend_from_slice(&self.to);
        out.extend_from_slice(&self.box_key);
        put_long(&mut out, &self.sealed, "sealed report")?;
        Ok(out)
    }

    fn signed(&self, audience: &Audience) -> Result<Vec<u8>, Fault> {
        Ok([SENT_TAG, &audience.0, &self.body()?].concat())
    }

    /// The letter as bytes.
    ///
    /// # Errors
    /// Longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads what [`Sent::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_SENT {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        let out = Self {
            slip: Slip::take(&mut r)?,
            to: r.array("to")?,
            box_key: r.array("box key")?,
            sealed: r.long("sealed report")?.to_vec(),
            signature: r.array("signature")?,
        };
        r.end("letter")?;
        Ok(out)
    }

    /// Whether whoever wrote the slip sent this letter.
    ///
    /// # Errors
    /// [`Fault::BadSignature`].
    pub fn is_sent(&self, audience: &Audience) -> Result<(), Fault> {
        let key = VerifyingKey::from_bytes(&self.slip.hand).map_err(|_| Fault::BadSignature)?;
        let signature = Signature::from_bytes(&self.signature);
        key.verify_strict(&self.signed(audience)?, &signature)
            .map_err(|_| Fault::BadSignature)
    }
}

/// Opens the sealed part of a [`Sent`], for the one it is for: who reports
/// (whether they really do, tells the ledger: [`crate::chain::Ledger::reporter`]),
/// and what.
///
/// # Errors
/// It is not for this desk, or the inside is not what the slip names.
pub fn open(
    sealed: &[u8],
    desk: &DeskKeys,
    rules: &ReportRules,
    audience: &Audience,
) -> Result<(Slip, Content), Fault> {
    let letter = desk.open(sealed)?;
    if letter.kind != LetterKind::Other(REPORT_LETTER) {
        return Err(Fault::Malformed("report"));
    }
    let mut r = Reader::new(&letter.body);
    let slip = Slip::from_bytes(r.short("slip")?)?;
    let content = r.take(r.remaining(), "report")?;
    if digest(content, audience) != slip.digest {
        return Err(Fault::Malformed("report"));
    }
    let content = Content::from_bytes(content)?;
    content.check(rules)?;
    Ok((slip, content))
}

/// A report a member of the board has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Who, and when.
    pub slip: Slip,
    /// What.
    pub content: Content,
    /// A verified person stands behind the account.
    pub verified: bool,
}

/// What several people may have reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Case {
    /// One report of each person, the last one.
    pub reports: BTreeMap<Account, Report>,
}

impl Case {
    /// When it began to wait, as the first of them says.
    #[must_use]
    pub fn since(&self) -> u64 {
        let all = self.reports.values();
        all.map(|r| r.slip.at).min().unwrap_or(0)
    }

    /// Its place in the line, the smallest first: urgent ones (only the
    /// word of verified people makes them so), then those many verified
    /// people reported, then the oldest.
    fn place(&self) -> (bool, usize, u64) {
        let verified = || self.reports.values().filter(|r| r.verified);
        (
            !verified().any(|r| r.content.cause.is_urgent()),
            usize::MAX.saturating_sub(verified().count()),
            self.since(),
        )
    }
}

/// The reports as the board reads them: those about one thing together, the
/// most pressing first. Nobody's report about what is their own counts.
#[must_use]
pub fn in_line(reports: impl IntoIterator<Item = Report>) -> Vec<(Name, Case)> {
    let mut cases: BTreeMap<Name, Case> = BTreeMap::new();
    let mut known = BTreeSet::new();
    for report in reports {
        let (by, about) = (report.slip.by, &report.content.about);
        if about.whose() == Some(by) || !known.insert(report.slip.digest) {
            continue;
        }
        let case = cases.entry(about.name()).or_default();
        if case
            .reports
            .get(&by)
            .is_none_or(|old| old.slip.at <= report.slip.at)
        {
            case.reports.insert(by, report);
        }
    }
    let mut out: Vec<_> = cases.into_iter().collect();
    out.sort_by_key(|(_, case)| case.place());
    out
}
