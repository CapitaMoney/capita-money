// SPDX-License-Identifier: AGPL-3.0-only
//! Somebody reports an offer (rule 13), a person, a room or a message, and
//! the line in which reports wait for those who decide
//! (`docs/adr/0161-safety-of-files.md`, `0184-tour-statistics-report.md`).
//!
//! A report is a signed note: who, about what, why. It accuses somebody,
//! so it is no news for everybody: it goes sealed to those who decide, and
//! only their [`Notice`] is public. A report by itself changes nothing, however
//! many come: else ten friends could close any shop.
//!
//! Who decides is not settled yet. The door for it is [`Deciders`], picked
//! by name (`safety.deciders`); „none" takes reports and lets them wait. A
//! [`Notice`] ends the cases about offers; who ends the others, and how, is
//! open with it.
//!
//! The app writes the same bytes (`app/features/report/note.js`); both are
//! checked against `app/tests/report-vectors.json`.

use std::collections::{BTreeMap, BTreeSet};

use capita_chat::chain::Trusted;
use capita_chat::check::Dalek;
use capita_keys::check::verify_proof;
use capita_keys::encoding::{blake2_256, sha256};
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{DecodeAll as _, Encode as _};

use crate::banned::Reason;
use crate::bytes::{put_short, put_text, text_of, u64_of, Reader};
use crate::notice::Notice;
use crate::rules::MarketRules;
use crate::{Account, Fault, Hash};

/// Domain tag of what somebody who reports signs.
pub const REPORT_TAG: &[u8] = b"capita/market-report/v2";
const VERSION: u8 = 2;
/// The largest report as bytes.
pub const MAX_REPORT: usize = 8 * 1024;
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
    /// `safety.reports_waiting`: how many offers may wait at a time.
    pub waiting: usize,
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

    /// The offer as it was seen.
    fn seen(&self) -> Option<Hash> {
        match self {
            Self::Offer { seen, .. } => Some(*seen),
            _ => None,
        }
    }

    /// Whose it is, as far as the report says.
    fn whose(&self) -> Option<Account> {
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

/// What somebody says about a thing or a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// About what.
    pub about: Subject,
    /// Why.
    pub cause: Cause,
    /// In their own words; may be empty.
    pub words: String,
    /// When (seconds since 1970-01-01).
    pub at: u64,
    /// Whoever reports.
    pub by: Account,
    /// The key of their account that signs.
    pub signer: DeviceKey,
    /// The signature over [`Report::challenge`].
    pub proof: Option<Proof>,
}

impl Report {
    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        self.about.put(&mut out)?;
        out.push(self.cause.byte());
        put_text(&mut out, &self.words, "words")?;
        out.extend_from_slice(&self.at.to_le_bytes());
        out.extend_from_slice(&self.by);
        put_short(&mut out, &self.signer.encode(), "signer")?;
        Ok(out)
    }

    /// The 32 bytes the key signs.
    ///
    /// # Errors
    /// Words longer than the format counts.
    pub fn challenge(&self, audience: &Audience) -> Result<[u8; 32], Fault> {
        Ok(blake2_256(
            &[REPORT_TAG, &audience.0, &self.body()?].concat(),
        ))
    }

    /// The signed report as bytes.
    ///
    /// # Errors
    /// It is not signed, or longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        let proof = self.proof.as_ref().ok_or(Fault::BadSignature)?;
        put_short(&mut out, &proof.encode(), "proof")?;
        Ok(out)
    }

    /// Reads what [`Report::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no report.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_REPORT {
            return Err(Fault::Malformed("report too long"));
        }
        let mut r = Reader::new(bytes);
        if r.u8("report version")? != VERSION {
            return Err(Fault::Malformed("report version"));
        }
        let about = Subject::take(&mut r)?;
        let cause = Cause::of(r.u8("cause")?).ok_or(Fault::Malformed("cause"))?;
        let words = text_of(&mut r, "words")?;
        let at = u64_of(&mut r, "at")?;
        let by = r.array("reporter")?;
        let signer = DeviceKey::decode_all(&mut r.short("signer")?);
        let out = Self {
            about,
            cause,
            words,
            at,
            by,
            signer: signer.map_err(|_| Fault::Malformed("signer"))?,
            proof: Some(
                Proof::decode_all(&mut r.short("proof")?).map_err(|_| Fault::Malformed("proof"))?,
            ),
        };
        r.end("report")?;
        Ok(out)
    }

    /// Whether the report holds: its words, its time, its signature (by a
    /// passkey: at one of the trusted places). Whether the key is one of the
    /// account's is asked of the ledger ([`Standing`]).
    ///
    /// # Errors
    /// The first thing wrong with it.
    pub fn verify(
        &self,
        rules: &ReportRules,
        audience: &Audience,
        trusted: &Trusted,
        now: u64,
    ) -> Result<(), Fault> {
        if self.at > now.saturating_add(AHEAD) || self.at.saturating_add(DAY) < now {
            return Err(Fault::Expired);
        }
        self.holds(rules, audience, trusted)
    }

    /// The same without its time, which counted when it came.
    fn holds(
        &self,
        rules: &ReportRules,
        audience: &Audience,
        trusted: &Trusted,
    ) -> Result<(), Fault> {
        let steers = |c: char| {
            (c.is_control() && c != '\n')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        };
        let fits =
            |text: &str, most: usize| text.chars().count() <= most && !text.chars().any(steers);
        if !fits(&self.words, rules.chars) {
            return Err(Fault::Field("words"));
        }
        match &self.about {
            Subject::Room { title, .. } if !fits(title, TITLE_CHARS) => {
                return Err(Fault::Field("title"))
            }
            Subject::Message { text, .. } if !fits(text, QUOTE_CHARS) => {
                return Err(Fault::Field("text"))
            }
            _ => {}
        }
        let proof = self.proof.as_ref().ok_or(Fault::BadSignature)?;
        let challenge = self.challenge(audience)?;
        verify_proof::<Dalek>(
            &self.signer,
            &challenge,
            proof,
            &trusted.relying_parties,
            |o| trusted.origins.iter().any(|t| t.as_slice() == o),
        )
        .map_err(|_| Fault::BadSignature)
    }
}

/// What the ledger says about whoever reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    /// The key is one of the account's.
    pub key_holds: bool,
    /// A verified person stands behind the account.
    pub verified: bool,
}

/// Those whose word ends a case.
pub trait Deciders {
    /// Whether this notice counts.
    ///
    /// # Errors
    /// Why it does not.
    fn counts(&self, notice: &Notice, audience: &Audience, now: u64) -> Result<(), Fault>;
}

/// Nobody yet (`safety.deciders = "none"`): reports are taken and wait.
#[derive(Clone, Copy, Debug)]
pub struct Nobody;

impl Deciders for Nobody {
    fn counts(&self, _: &Notice, _: &Audience, _: u64) -> Result<(), Fault> {
        Err(Fault::BadSignature)
    }
}

/// The team (`safety.deciders = "guards"`): the keys of
/// `market.offers.guards`, whose notes hosts and phones obey already.
#[derive(Clone, Debug)]
pub struct Guards(pub MarketRules);

impl Deciders for Guards {
    fn counts(&self, notice: &Notice, audience: &Audience, now: u64) -> Result<(), Fault> {
        notice.verify(&self.0, audience, now)
    }
}

/// The deciders of a name in the rules file.
#[must_use]
pub fn deciders(name: &str, rules: &MarketRules) -> Option<Box<dyn Deciders + Send + Sync>> {
    match name {
        "none" => Some(Box::new(Nobody)),
        "guards" => Some(Box::new(Guards(rules.clone()))),
        _ => None,
    }
}

/// One thing that waits for a decision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Case {
    /// What was said, by whom: one report of each person, the last one.
    pub reports: BTreeMap<Account, Report>,
    /// When each of them came, by the clock of the line: the time in a
    /// report is only its writer's word.
    pub came: BTreeMap<Account, u64>,
    /// Those of them who are verified.
    pub verified: BTreeSet<Account>,
}

impl Case {
    /// When it began to wait.
    #[must_use]
    pub fn since(&self) -> u64 {
        self.came.values().min().copied().unwrap_or(0)
    }

    /// Puts a report in, unless its person has a newer one here.
    fn put(&mut self, report: Report, verified: bool, came: u64) {
        let by = report.by;
        if verified {
            self.verified.insert(by);
        } else {
            self.verified.remove(&by);
        }
        let old = self.reports.get(&by);
        // the very same one again keeps its place
        if old.is_none_or(|old| old.at <= report.at && *old != report) {
            self.reports.insert(by, report);
            self.came.insert(by, came);
        }
    }

    /// Its place in the line, the smallest first: urgent ones (only the
    /// word of verified people makes them so), then those many verified
    /// people reported, then the oldest.
    fn place(&self) -> (bool, usize, u64) {
        let urgent = self
            .reports
            .values()
            .any(|r| r.cause.is_urgent() && self.verified.contains(&r.by));
        (
            !urgent,
            usize::MAX.saturating_sub(self.verified.len()),
            self.since(),
        )
    }
}

/// The reports that wait. A keeper that wants to remember them writes each
/// report down as it is taken, with its hour and what the ledger said, and
/// each decision; after a restart it plays them back in the same order
/// ([`Line::restore`], [`Line::decide`]).
#[derive(Clone, Debug, Default)]
pub struct Line {
    cases: BTreeMap<Name, Case>,
    /// Decided: when, and the hash of the offer that was looked at.
    done: BTreeMap<Name, (u64, BTreeSet<Hash>)>,
    /// Reports of each person today, by their content.
    today: BTreeMap<Account, (u64, BTreeSet<Hash>)>,
}

impl Line {
    /// Takes a report. `true` if it waits now, `false` if the very same
    /// offer was looked at already. `trusted`: where a passkey may have signed.
    ///
    /// # Errors
    /// A report that does not hold, too many from one person, a full line.
    pub fn take(
        &mut self,
        report: Report,
        standing: Standing,
        rules: &ReportRules,
        audience: &Audience,
        trusted: &Trusted,
        now: u64,
    ) -> Result<bool, Fault> {
        report.verify(rules, audience, trusted, now)?;
        if !standing.key_holds {
            return Err(Fault::KeyNotOnAccount);
        }
        if report.about.whose() == Some(report.by) {
            return Err(Fault::Field("own"));
        }
        let name = report.about.name();
        let day = now.checked_div(DAY).unwrap_or(0);
        self.today.retain(|_, (d, _)| *d == day);
        let content = sha256(&report.body()?);
        let sent = self.today.get(&report.by).map_or(0, |(_, s)| s.len());
        let again = self
            .today
            .get(&report.by)
            .is_some_and(|(_, s)| s.contains(&content));
        if !again && sent >= rules.per_day {
            return Err(Fault::TooMuch);
        }
        if !self.cases.contains_key(&name) && self.cases.len() >= rules.waiting {
            // whoever is verified takes the place of the last one nobody
            // verified stands behind
            if !(standing.verified && self.drop_last(report.cause.is_urgent())) {
                return Err(Fault::Full);
            }
        }
        self.today
            .entry(report.by)
            .or_insert_with(|| (day, BTreeSet::new()))
            .1
            .insert(content);
        Ok(self.put(report, standing.verified, now))
    }

    /// Takes a report again that was taken at the hour `came`. Its age, the
    /// limit of the day and the length of the line counted then.
    ///
    /// # Errors
    /// A report that was changed since.
    pub fn restore(
        &mut self,
        report: Report,
        verified: bool,
        came: u64,
        rules: &ReportRules,
        audience: &Audience,
        trusted: &Trusted,
    ) -> Result<bool, Fault> {
        report.holds(rules, audience, trusted)?;
        Ok(self.put(report, verified, came))
    }

    fn put(&mut self, report: Report, verified: bool, came: u64) -> bool {
        let name = report.about.name();
        let looked_at = report.about.seen().is_some_and(|hash| {
            self.done
                .get(&name)
                .is_some_and(|(_, seen)| seen.contains(&hash))
        });
        if !looked_at {
            let case = self.cases.entry(name).or_default();
            case.put(report, verified, came);
        }
        !looked_at
    }

    /// Drops the case at the end of the line if no verified person stands
    /// behind it; for an `urgent` one also if it is not urgent itself.
    fn drop_last(&mut self, urgent: bool) -> bool {
        let last = self
            .cases
            .iter()
            .max_by_key(|(_, c)| c.place())
            .filter(|(_, c)| c.verified.is_empty() || (urgent && c.place().0))
            .map(|(name, _)| *name);
        last.is_some_and(|name| self.cases.remove(&name).is_some())
    }

    /// What waits, the most pressing first.
    #[must_use]
    pub fn waiting(&self) -> Vec<(&Name, &Case)> {
        let mut out: Vec<_> = self.cases.iter().collect();
        out.sort_by_key(|(_, case)| case.place());
        out
    }

    /// Ends a case with the notice of those who decide: taken down, or
    /// looked at and left. The case, for whoever wants to answer the people
    /// who reported.
    ///
    /// `looked_at` is the offer as those who decide saw it
    /// ([`crate::offer::Offer::hash`]), not what a report says: whoever
    /// reports could name a version that comes only later, and nobody could
    /// report that one any more.
    ///
    /// # Errors
    /// A notice that does not count, or nothing waits about this offer.
    pub fn decide(
        &mut self,
        notice: &Notice,
        looked_at: Hash,
        deciders: &dyn Deciders,
        audience: &Audience,
        now: u64,
    ) -> Result<Case, Fault> {
        deciders.counts(notice, audience, now)?;
        let name = Name::Offer(notice.account, notice.offer);
        // a notice older than a report did not look at what it says
        let known = self.cases.get(&name).ok_or(Fault::Gone)?;
        if known.since() > notice.at {
            return Err(Fault::Outdated);
        }
        let case = self.cases.remove(&name).ok_or(Fault::Gone)?;
        let (mut ended, mut waits) = (Case::default(), Case::default());
        for (by, report) in case.reports {
            let came = case.came.get(&by).copied().unwrap_or(0);
            let to = if came <= notice.at {
                &mut ended
            } else {
                &mut waits
            };
            to.put(report, case.verified.contains(&by), came);
        }
        let done = self.done.entry(name).or_default();
        done.0 = notice.at;
        done.1.insert(looked_at);
        if !waits.reports.is_empty() {
            self.cases.insert(name, waits);
        }
        Ok(ended)
    }

    /// Forgets decided cases older than `before`: who reported whom is
    /// nobody's business for ever. So are cases about people, rooms and
    /// messages that nothing came to since then: no notice ends them yet, and
    /// they would hold their places in the line for ever.
    pub fn forget(&mut self, before: u64) {
        self.done.retain(|_, (at, _)| *at >= before);
        self.cases.retain(|name, case| {
            matches!(name, Name::Offer(..)) || case.came.values().any(|at| *at >= before)
        });
    }
}
