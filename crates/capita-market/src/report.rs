// SPDX-License-Identifier: AGPL-3.0-only
//! Somebody reports an offer (rule 13), and the line in which reports wait
//! for those who decide (`docs/adr/0161-safety-of-files.md`).
//!
//! A report is a signed note: who, which offer, why. It accuses somebody,
//! so it is no news for everybody: it goes sealed to those who decide, and
//! only their [`Notice`] is public. A report by itself changes nothing, however
//! many come: else ten friends could close any shop.
//!
//! Who decides is not settled yet. The door for it is [`Deciders`], picked
//! by name (`safety.deciders`); „none" takes reports and lets them wait.

use std::collections::{BTreeMap, BTreeSet};

use capita_keys::encoding::sha256;
use capita_keys::types::Audience;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};

use crate::banned::Reason;
use crate::bytes::{put_text, text_of, u64_of, Reader};
use crate::notice::Notice;
use crate::rules::MarketRules;
use crate::{Account, Fault, Hash};

/// Domain tag of what somebody who reports signs.
pub const REPORT_TAG: &[u8] = b"capita/market-report/v1";
const VERSION: u8 = 1;
/// The largest report as bytes.
pub const MAX_REPORT: usize = 8 * 1024;
/// How far ahead of the clock a report may be dated.
const AHEAD: u64 = 3_600;
const DAY: u64 = 86_400;

/// Why somebody reports an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// It harms a child or shows such harm.
    Child,
    /// It shows or names a person who did not agree.
    Privacy,
    /// The age mark is too low.
    Age,
    /// Banned (rule 13).
    Banned(Reason),
}

impl Cause {
    /// All there are, for the app to show.
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Child, Self::Privacy, Self::Age]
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

/// An offer, by its seller and [`crate::offer::Offer::id`].
pub type Name = (Account, [u8; 32]);

/// What somebody says about an offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The seller and the offer.
    pub about: Name,
    /// The offer as it was seen ([`crate::offer::Offer::hash`]): a seller
    /// may change it after the report.
    pub seen: Hash,
    /// Why.
    pub cause: Cause,
    /// In their own words; may be empty.
    pub words: String,
    /// When (seconds since 1970-01-01).
    pub at: u64,
    /// Whoever reports.
    pub by: Account,
    /// A key of their account.
    pub key: [u8; 32],
    /// Its Ed25519 signature.
    pub signature: [u8; 64],
}

impl Report {
    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.about.0);
        out.extend_from_slice(&self.about.1);
        out.extend_from_slice(&self.seen);
        out.push(self.cause.byte());
        put_text(&mut out, &self.words, "words")?;
        out.extend_from_slice(&self.at.to_le_bytes());
        out.extend_from_slice(&self.by);
        out.extend_from_slice(&self.key);
        Ok(out)
    }

    fn signed(&self, audience: &Audience) -> Result<Vec<u8>, Fault> {
        Ok([REPORT_TAG, &audience.0, &self.body()?].concat())
    }

    /// Signs; `key` and `signature` are filled in.
    ///
    /// # Errors
    /// Words longer than the format counts.
    pub fn sign(mut self, key: &SigningKey, audience: &Audience) -> Result<Self, Fault> {
        self.key = key.verifying_key().to_bytes();
        self.signature = key.sign(&self.signed(audience)?).to_bytes();
        Ok(self)
    }

    /// The report as bytes.
    ///
    /// # Errors
    /// Words longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        out.extend_from_slice(&self.signature);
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
        let out = Self {
            about: (r.array("account")?, r.array("offer")?),
            seen: r.array("offer hash")?,
            cause: Cause::of(r.u8("cause")?).ok_or(Fault::Malformed("cause"))?,
            words: text_of(&mut r, "words")?,
            at: u64_of(&mut r, "at")?,
            by: r.array("reporter")?,
            key: r.array("key")?,
            signature: r.array("signature")?,
        };
        r.end("report")?;
        Ok(out)
    }

    /// Whether the report holds: its words, its time, its signature. Whether
    /// the key is one of the account's is asked of the ledger
    /// ([`Standing`]).
    ///
    /// # Errors
    /// The first thing wrong with it.
    pub fn verify(&self, rules: &ReportRules, audience: &Audience, now: u64) -> Result<(), Fault> {
        if self.at > now.saturating_add(AHEAD) || self.at.saturating_add(DAY) < now {
            return Err(Fault::Expired);
        }
        self.holds(rules, audience)
    }

    /// The same without its time, which counted when it came.
    fn holds(&self, rules: &ReportRules, audience: &Audience) -> Result<(), Fault> {
        let steers = |c: char| {
            (c.is_control() && c != '\n')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        };
        if self.words.chars().count() > rules.chars || self.words.chars().any(steers) {
            return Err(Fault::Field("words"));
        }
        VerifyingKey::from_bytes(&self.key)
            .and_then(|k| {
                let signed = self.signed(audience).unwrap_or_default();
                k.verify_strict(&signed, &Signature::from_bytes(&self.signature))
            })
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

/// One offer that waits for a decision.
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
    /// offer was looked at already.
    ///
    /// # Errors
    /// A report that does not hold, too many from one person, a full line.
    pub fn take(
        &mut self,
        report: Report,
        standing: Standing,
        rules: &ReportRules,
        audience: &Audience,
        now: u64,
    ) -> Result<bool, Fault> {
        report.verify(rules, audience, now)?;
        if !standing.key_holds {
            return Err(Fault::KeyNotOnAccount);
        }
        if report.by == report.about.0 {
            return Err(Fault::Field("own offer"));
        }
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
        if !self.cases.contains_key(&report.about) && self.cases.len() >= rules.waiting {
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
    ) -> Result<bool, Fault> {
        report.holds(rules, audience)?;
        Ok(self.put(report, verified, came))
    }

    fn put(&mut self, report: Report, verified: bool, came: u64) -> bool {
        let looked_at = self
            .done
            .get(&report.about)
            .is_some_and(|(_, seen)| seen.contains(&report.seen));
        if !looked_at {
            let case = self.cases.entry(report.about).or_default();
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
        let name = (notice.account, notice.offer);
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
    /// nobody's business for ever.
    pub fn forget(&mut self, before: u64) {
        self.done.retain(|_, (at, _)| *at >= before);
    }
}
