// SPDX-License-Identifier: AGPL-3.0-only
//! Ratings of messages („helpful", „bullying"), as this phone keeps them
//! (task 2.73, ADR 0173).
//!
//! Which message was rated how stands here, in the phone's encrypted store,
//! and nowhere else: the writer is not told, no other phone and no server
//! hears of it. What leaves the phone is one [`Report`] a month, numbers
//! without names.
//!
//! 1. **A message comes** ([`Ratings::came`]) and may be rated for some days
//!    ([`Rules::open_secs`]), once, and changed as often as one likes.
//! 2. **Then it counts** ([`Ratings::settle`]), rated or not: the share of
//!    messages that were rated says something, their number alone does not.
//!    It counts in one row and never in two: from two rows with the same
//!    message in them one could work out what neither says alone.
//! 3. **A row is full** at [`Rules::per_row`] messages, of which one writer
//!    has at most [`Rules::per_writer`]. So every report has the same number
//!    of messages, whoever sends it, and rests on several writers.
//! 4. **A month ends** ([`Ratings::turn`]): one full row goes into the
//!    report. If there are several, one is drawn and the others wait: a
//!    report never says two things about the same phone.
//!
//! **Before and after.** Half of the writers, drawn by the phone, are only
//! compared with themselves: their messages wait until they verify, and then
//! as many count since as before. The other half counts in the rows of
//! unverified and verified people.

use std::collections::BTreeMap;

use capita_chat::codec::Reader;
use capita_chat::ChatError;
use capita_keys::types::AccountBytes;
use capita_ratings::{Group, Report, Row, MOST_KINDS};

use crate::book::Entries;

/// Messages that may still be rated. Beyond it new ones cannot be rated and do
/// not count: nobody can push out what is there by writing more.
const MOST_OPEN: usize = 2_000;
/// Of these, of all who are not verified: many accounts of one person must not
/// take the place of everybody else.
const MOST_OPEN_UNVERIFIED: usize = 1_000;
/// And of one writer.
const MOST_OPEN_OF_ONE: usize = 50;
/// Writers remembered; beyond it the one silent for longest is forgotten.
const MOST_WRITERS: usize = 1_000;
/// So long somebody silent is remembered.
const SILENT_SECS: u64 = 366 * 86_400;
const DAY: u64 = 86_400;

const OPEN: &[u8] = b"b/k/m/";
const WRITER: &[u8] = b"b/k/w/";
const STATE: &[u8] = b"b/k/s";
const VERSION: u8 = 1;
/// What one report may be about.
const ROWS: [&[usize]; 3] = [
    &[Group::Unverified.row()],
    &[Group::Verified.row()],
    &[Group::Before.row(), Group::After.row()],
];
/// No rating, in a byte.
const NONE: u8 = u8::MAX;

/// What the rules file says of ratings on a phone (`ratings.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// How many kinds there are (`ratings.kinds`).
    pub kinds: u8,
    /// Length of a "month" (`ratings.period`).
    pub period_secs: u64,
    /// How long a message may be rated (`ratings.open_for`).
    pub open_secs: u64,
    /// Messages one person may rate a day (`ratings.per_day`).
    pub per_day: u32,
    /// Messages of one writer in a row (`ratings.per_writer`).
    pub per_writer: u16,
    /// Messages in a row, no more and no fewer (`ratings.per_row`): a
    /// multiple of [`Rules::per_writer`].
    pub per_row: u16,
}

/// Why a message was not rated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRating {
    /// Ratings are off, there is no such kind, or no such message (any more).
    Unknown,
    /// Enough for today.
    Enough,
}

/// A report that waits to be handed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    /// The month it is about.
    pub month: u32,
    /// When it should go (seconds since 1970-01-01): some moment of the month
    /// after, drawn by the phone, so that the moment says nothing either.
    pub at: u64,
    /// The numbers.
    pub report: Report,
}

/// A message that may be rated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    writer: AccountBytes,
    verified: bool,
    at: u64,
    kind: Option<u8>,
}

/// What this phone knows of a writer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Known {
    /// When something of them counted last.
    seen: u64,
    /// For [`Group::Unverified`] and [`Group::Verified`]: how many of their
    /// messages count in the row that is being filled, and which row (its
    /// round) that was.
    counted: [(u32, u16); 2],
    /// Only of those who are compared with themselves: what they wrote while
    /// they were not verified, the last [`Rules::per_writer`] messages by their
    /// kind ([`NONE`] too) …
    before: Vec<u8>,
    /// … and the first since. So close to each other the time they know each
    /// other plays the smallest part.
    after: Row,
    /// Not (or no longer) compared with themselves: they count like others.
    done: bool,
}

/// A row that is being filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Filling {
    round: u32,
    row: Row,
}

/// Everything a phone keeps about ratings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ratings {
    rules: Option<Rules>,
    open: BTreeMap<[u8; 32], Open>,
    writers: BTreeMap<AccountBytes, Known>,
    /// One for each [`Group`]; before and after have the same writers.
    rows: [Filling; 4],
    /// The day, and how many messages were rated on it.
    today: (u64, u32),
    month: u32,
    due: Option<Due>,
    /// Draws who is compared with themselves ([`Ratings::compared`]).
    salt: [u8; 32],
    /// [`Rules::per_writer`] and [`Rules::per_row`] the rows were made for.
    shape: (u16, u16),
}

fn add(row: &mut Row, kind: Option<u8>) {
    row.read = row.read.saturating_add(1);
    if let Some(n) = kind.and_then(|k| row.rated.get_mut(usize::from(k))) {
        *n = n.saturating_add(1);
    }
}

impl Known {
    /// From now on this writer counts in the rows of all.
    fn like_others(&mut self) {
        (self.before, self.after) = (Vec::new(), Row::default());
        self.done = true;
    }
}

fn join(row: &mut Row, other: &Row) {
    row.read = row.read.saturating_add(other.read);
    for (n, more) in row.rated.iter_mut().zip(other.rated) {
        *n = n.saturating_add(more);
    }
}

impl Ratings {
    /// Ratings by these rules from now on. `None`: off, and what was kept is
    /// forgotten. `salt` is random and used once, on a new phone.
    pub fn by(&mut self, rules: Option<Rules>, salt: [u8; 32]) {
        if rules.is_none() {
            *self = Self::default();
        } else if self.salt == [0; 32] {
            self.salt = salt;
        }
        self.rules = rules;
        // Rows of another size would never be full.
        let shape = rules.map_or((0, 0), |r| (r.per_writer, r.per_row));
        if self.shape != shape {
            self.shape = shape;
            self.rows = Default::default();
            self.writers = BTreeMap::new();
            self.due = None;
        }
    }

    /// Whether a writer is compared with themselves: a coin that falls the
    /// same way each time, and that nobody but this phone can foresee.
    fn compared(&self, writer: &AccountBytes) -> bool {
        let ones: u32 = (writer.iter().zip(&self.salt))
            .map(|(a, b)| (a & b).count_ones())
            .sum();
        ones % 2 == 1
    }

    /// A message of somebody else came.
    pub fn came(&mut self, id: [u8; 32], writer: AccountBytes, verified: bool, at: u64) {
        let of_one = || self.open.values().filter(|o| o.writer == writer).count();
        let unverified = || self.open.values().filter(|o| !o.verified).count();
        if self.rules.is_none()
            || self.open.len() >= MOST_OPEN
            || of_one() >= MOST_OPEN_OF_ONE
            || (!verified && unverified() >= MOST_OPEN_UNVERIFIED)
        {
            return;
        }
        self.open.entry(id).or_insert(Open {
            writer,
            verified,
            at,
            kind: None,
        });
    }

    /// The owner of the phone forgot this person: so do the ratings.
    pub fn forget(&mut self, writer: &AccountBytes) {
        // Also what they wrote in the last days and what does not count yet.
        let newest = (self.open.values())
            .filter(|o| o.writer == *writer)
            .map(|o| o.at)
            .max();
        if newest.is_none() && !self.writers.contains_key(writer) {
            return;
        }
        let who = self.writers.entry(*writer).or_default();
        who.seen = who.seen.max(newest.unwrap_or(0));
        who.like_others();
    }

    /// Rates a message, changes its rating, or takes it back (`None`).
    ///
    /// # Errors
    /// Why not.
    pub fn rate(&mut self, id: &[u8; 32], kind: Option<u8>, now: u64) -> Result<(), NoRating> {
        let rules = self.rules.ok_or(NoRating::Unknown)?;
        if kind.is_some_and(|k| k >= rules.kinds) {
            return Err(NoRating::Unknown);
        }
        let open = self
            .open
            .get_mut(id)
            .filter(|o| now < o.at.saturating_add(rules.open_secs))
            .ok_or(NoRating::Unknown)?;
        // Only what makes one more counts, and taking back gives nothing
        // back: the limit holds however often one changes one's mind.
        if open.kind.is_none() && kind.is_some() {
            let day = now.div_euclid(DAY);
            let used = if self.today.0 == day { self.today.1 } else { 0 };
            if used >= rules.per_day {
                return Err(NoRating::Enough);
            }
            self.today = (day, used.saturating_add(1));
        }
        open.kind = kind;
        Ok(())
    }

    /// The messages that may be rated now, and how they are.
    #[must_use]
    pub fn open(&self, now: u64) -> Vec<([u8; 32], Option<u8>)> {
        let open_secs = self.rules.map_or(0, |r| r.open_secs);
        self.open
            .iter()
            .filter(|(_, o)| now < o.at.saturating_add(open_secs))
            .map(|(id, o)| (*id, o.kind))
            .collect()
    }

    /// Counts the messages whose time to be rated is over.
    pub fn settle(&mut self, now: u64) {
        let Some(rules) = self.rules else {
            return;
        };
        // The clock ran ahead when these came.
        let latest = now.saturating_add(DAY);
        for at in (self.open.values_mut().map(|o| &mut o.at))
            .chain(self.writers.values_mut().map(|w| &mut w.seen))
            .filter(|at| **at > latest)
        {
            *at = now;
        }
        let mut over: Vec<_> = self
            .open
            .iter()
            .filter(|(_, o)| now >= o.at.saturating_add(rules.open_secs))
            .map(|(id, o)| (o.at, *id))
            .collect();
        over.sort_unstable();
        for (_, id) in over {
            if let Some(message) = self.open.remove(&id) {
                self.count(&rules, &message);
            }
        }
        self.writers
            .retain(|_, w| now < w.seen.saturating_add(SILENT_SECS));
        self.compare(&rules);
    }

    /// The first messages of a writer count, not chosen ones: which of them
    /// were rated plays no part in whether they count.
    fn count(&mut self, rules: &Rules, message: &Open) {
        let compared = self.compared(&message.writer);
        let who = self.writers.entry(message.writer).or_default();
        who.seen = who.seen.max(message.at);
        if !compared || (message.verified && who.before.len() < usize::from(rules.per_writer)) {
            // Verified too soon, or from the start: nothing to compare.
            who.like_others();
        }
        if !who.done {
            if message.verified {
                if who.after.read < rules.per_writer {
                    add(&mut who.after, message.kind);
                }
            } else if who.after.read == 0 {
                who.before.push(message.kind.unwrap_or(NONE));
                if who.before.len() > usize::from(rules.per_writer) {
                    who.before.remove(0);
                }
            }
        } else {
            let group = if message.verified {
                Group::Verified
            } else {
                Group::Unverified
            };
            if let (Some(filling), Some((round, count))) = (
                self.rows.get_mut(group.row()),
                who.counted.get_mut(group.row()),
            ) {
                if *round != filling.round {
                    (*round, *count) = (filling.round, 0);
                }
                if *count < rules.per_writer && filling.row.read < rules.per_row {
                    *count = count.saturating_add(1);
                    add(&mut filling.row, message.kind);
                }
            }
        }
        while self.writers.len() > MOST_WRITERS {
            let silent = self.writers.iter().min_by_key(|(_, w)| w.seen);
            let Some(account) = silent.map(|(account, _)| *account) else {
                return;
            };
            self.writers.remove(&account);
        }
    }

    /// Whoever wrote enough before and since goes into the two rows, as long
    /// as there is room. Then nothing about them is left here.
    fn compare(&mut self, rules: &Rules) {
        let [_, _, before, after] = &mut self.rows;
        for who in self.writers.values_mut() {
            if !who.done
                && who.before.len() == usize::from(rules.per_writer)
                && who.after.read == rules.per_writer
                && before.row.read.saturating_add(rules.per_writer) <= rules.per_row
            {
                for kind in &who.before {
                    add(&mut before.row, Some(*kind).filter(|k| *k != NONE));
                }
                join(&mut after.row, &who.after);
                who.like_others();
            }
        }
    }

    /// When a month is over: puts its report together. `dice` draws the row it
    /// is about and the moment it goes. A report of the month before that was not handed in
    /// is too late now and is dropped.
    pub fn turn(&mut self, now: u64, dice: u64) {
        let Some(rules) = self.rules else {
            return;
        };
        self.settle(now);
        let month = u32::try_from(now.checked_div(rules.period_secs).unwrap_or(0));
        let month = month.unwrap_or(u32::MAX);
        // One month back may be a clock put right at midnight. More was a
        // clock that ran far ahead: without this no report until then.
        if month <= self.month && month.saturating_add(1) >= self.month {
            return;
        }
        let (before, first) = (self.month, self.month == 0);
        self.month = month;
        self.due = None;
        if first || month < before {
            return;
        }
        let full = |rows: &&[usize]| {
            rows.iter()
                .all(|r| (self.rows.get(*r)).is_some_and(|f| f.row.read == rules.per_row))
        };
        let full: Vec<_> = ROWS.iter().copied().filter(full).collect();
        let several = u64::try_from(full.len()).unwrap_or(u64::MAX);
        let drawn = dice
            .checked_rem(several)
            .and_then(|n| usize::try_from(n).ok());
        let Some(rows) = drawn.and_then(|n| full.get(n)) else {
            return;
        };
        let dice = dice.checked_div(several).unwrap_or(0);
        let mut report = Report::default();
        for row in *rows {
            if let (Some(to), Some(filling)) = (report.rows.get_mut(*row), self.rows.get_mut(*row))
            {
                *to = filling.row;
                *filling = Filling {
                    round: filling.round.wrapping_add(1),
                    ..Filling::default()
                };
            }
        }
        self.compare(&rules);
        // Not in the last quarter: the phone may be off at the moment drawn.
        let span = (rules.period_secs / 4).saturating_mul(3).max(1);
        self.due = Some(Due {
            month: month.saturating_sub(1),
            at: u64::from(month)
                .saturating_mul(rules.period_secs)
                .saturating_add(dice.checked_rem(span).unwrap_or(0)),
            report,
        });
    }

    /// The report that waits to be handed in, whatever the time.
    #[must_use]
    pub fn due(&self) -> Option<Due> {
        self.due
    }

    /// The report about `month` was handed in, or can never be.
    pub fn handed_in(&mut self, month: u32) {
        if self.due.is_some_and(|due| due.month == month) {
            self.due = None;
        }
    }

    // ------------------------------------------------------------ the store

    pub(crate) fn put(&self, all: &mut Entries) {
        if self.rules.is_none() {
            return;
        }
        for (id, o) in &self.open {
            let mut out = vec![VERSION];
            out.extend_from_slice(&o.writer);
            out.push(u8::from(o.verified));
            out.extend_from_slice(&o.at.to_le_bytes());
            out.push(o.kind.unwrap_or(NONE));
            all.insert([OPEN, id].concat(), out);
        }
        for (account, w) in &self.writers {
            let mut out = vec![VERSION];
            out.extend_from_slice(&w.seen.to_le_bytes());
            for (round, count) in &w.counted {
                out.extend_from_slice(&round.to_le_bytes());
                out.extend_from_slice(&count.to_le_bytes());
            }
            put_row(&mut out, &w.after);
            out.push(u8::from(w.done));
            out.extend_from_slice(&w.before);
            all.insert([WRITER, account].concat(), out);
        }
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&self.shape.0.to_le_bytes());
        out.extend_from_slice(&self.shape.1.to_le_bytes());
        for f in &self.rows {
            out.extend_from_slice(&f.round.to_le_bytes());
            put_row(&mut out, &f.row);
        }
        out.extend_from_slice(&self.today.0.to_le_bytes());
        out.extend_from_slice(&self.today.1.to_le_bytes());
        out.extend_from_slice(&self.month.to_le_bytes());
        if let Some(due) = &self.due {
            out.extend_from_slice(&due.month.to_le_bytes());
            out.extend_from_slice(&due.at.to_le_bytes());
            due.report.rows.iter().for_each(|r| put_row(&mut out, r));
        }
        all.insert(STATE.to_vec(), out);
    }

    /// Reads what [`Ratings::put`] wrote. Damaged entries end the ratings,
    /// not the chat: they are only numbers.
    pub(crate) fn read(all: &Entries) -> Self {
        Self::try_read(all).unwrap_or_else(|e| {
            tracing::warn!("the ratings kept are damaged, they begin anew: {e}");
            Self::default()
        })
    }

    fn try_read(all: &Entries) -> Result<Self, ChatError> {
        let id = |b: &[u8]| <[u8; 32]>::try_from(b).map_err(|_| ChatError::Malformed("key"));
        let begin = |bytes| {
            let mut r = Reader::new(bytes);
            match r.u8("version")? {
                VERSION => Ok(r),
                _ => Err(ChatError::Malformed("kept by another version")),
            }
        };
        let mut it = Self::default();
        for (key, value) in all {
            if let Some(message) = key.strip_prefix(OPEN) {
                let mut r = begin(value)?;
                let open = Open {
                    writer: r.array("writer")?,
                    verified: r.u8("verified")? == 1,
                    at: long(&mut r)?,
                    kind: Some(r.u8("kind")?).filter(|k| *k != NONE),
                };
                r.end("message")?;
                it.open.insert(id(message)?, open);
            } else if let Some(account) = key.strip_prefix(WRITER) {
                let mut r = begin(value)?;
                let seen = long(&mut r)?;
                let mut counted = [(0, 0); 2];
                for c in &mut counted {
                    *c = (r.u32("round")?, r.u16("count")?);
                }
                let (after, done) = (take_row(&mut r)?, r.u8("done")? == 1);
                let mut before = Vec::new();
                while r.remaining() > 0 {
                    before.push(r.u8("before")?);
                }
                let known = Known {
                    seen,
                    counted,
                    before,
                    after,
                    done,
                };
                r.end("writer")?;
                it.writers.insert(id(account)?, known);
            } else if key == STATE {
                let mut r = begin(value)?;
                it.salt = r.array("salt")?;
                it.shape = (r.u16("shape")?, r.u16("shape")?);
                for f in &mut it.rows {
                    *f = Filling {
                        round: r.u32("round")?,
                        row: take_row(&mut r)?,
                    };
                }
                it.today = (long(&mut r)?, r.u32("rated")?);
                it.month = r.u32("month")?;
                if r.remaining() > 0 {
                    let (month, at) = (r.u32("month")?, long(&mut r)?);
                    let mut report = Report::default();
                    for row in &mut report.rows {
                        *row = take_row(&mut r)?;
                    }
                    it.due = Some(Due { month, at, report });
                }
                r.end("ratings")?;
            }
        }
        Ok(it)
    }
}

fn long(r: &mut Reader<'_>) -> Result<u64, ChatError> {
    Ok(u64::from_le_bytes(r.array("number")?))
}

fn put_row(out: &mut Vec<u8>, row: &Row) {
    out.extend_from_slice(&row.read.to_le_bytes());
    for n in &row.rated {
        out.extend_from_slice(&n.to_le_bytes());
    }
}

fn take_row(r: &mut Reader<'_>) -> Result<Row, ChatError> {
    let read = r.u16("read")?;
    let mut rated = [0; MOST_KINDS];
    for n in &mut rated {
        *n = r.u16("rated")?;
    }
    Ok(Row { read, rated })
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]
mod tests {
    use super::*;
    use capita_ratings::Limits;

    const MONTH: u64 = 30 * DAY;
    const START: u64 = 700 * MONTH;
    const RULES: Rules = Rules {
        kinds: 3,
        period_secs: MONTH,
        open_secs: 7 * DAY,
        per_day: 4,
        per_writer: 2,
        per_row: 6,
    };
    /// Writers with an odd number are compared with themselves.
    const SALT: [u8; 32] = {
        let mut salt = [0; 32];
        salt[0] = 1;
        salt
    };

    struct Phone {
        r: Ratings,
        next: u64,
    }

    impl Phone {
        fn new() -> Self {
            let mut r = Ratings::default();
            r.by(Some(RULES), SALT);
            r.turn(START, 0);
            Self { r, next: 0 }
        }

        /// A message of `who`, rated.
        fn gets(&mut self, who: u8, verified: bool, at: u64, kind: Option<u8>) -> [u8; 32] {
            self.next += 1;
            let mut id = [0; 32];
            id[..8].copy_from_slice(&self.next.to_be_bytes());
            self.r.came(id, [who; 32], verified, at);
            if kind.is_some() {
                self.r.today = (0, 0);
                self.r.rate(&id, kind, at).unwrap();
            }
            id
        }

        /// The report made at the beginning of `month`.
        fn report(&mut self, month: u64, dice: u64) -> Option<Report> {
            self.r.turn(month * MONTH, dice);
            let due = self.r.due()?;
            assert_eq!(u64::from(due.month) + 1, month);
            let limits = Limits {
                kinds: RULES.kinds,
                per_row: RULES.per_row,
            };
            assert_eq!(due.report.check(&limits), Ok(()));
            Some(due.report)
        }
    }

    fn row(read: u16, rated: [u16; 3]) -> Row {
        let mut row = Row {
            read,
            ..Row::default()
        };
        row.rated[..3].copy_from_slice(&rated);
        row
    }

    #[test]
    fn one_rating_a_message_changed_as_one_likes_within_its_time() {
        let mut p = Phone::new();
        let id = p.gets(1, true, START, None);
        assert_eq!(p.r.rate(&id, Some(0), START), Ok(()));
        assert_eq!(p.r.rate(&id, Some(2), START), Ok(()));
        assert_eq!(p.r.open(START), [(id, Some(2))]);
        // no such kind, no such message
        assert_eq!(p.r.rate(&id, Some(3), START), Err(NoRating::Unknown));
        assert_eq!(p.r.rate(&[9; 32], Some(0), START), Err(NoRating::Unknown));
        // the same message again changes nothing
        p.r.came(id, [2; 32], false, START + 5);
        let late = START + 7 * DAY;
        assert_eq!(p.r.rate(&id, None, late - 1), Ok(()));
        assert_eq!(p.r.rate(&id, Some(0), late), Err(NoRating::Unknown));
        assert!(p.r.open(late).is_empty());
        p.r.settle(late);
        assert_eq!(p.r.rows[1].row, row(1, [0, 0, 0]));
    }

    #[test]
    fn so_many_a_day() {
        let mut p = Phone::new();
        let ids: Vec<_> = (0..6).map(|_| p.gets(1, true, START, None)).collect();
        for id in &ids[..4] {
            p.r.rate(id, Some(0), START).unwrap();
        }
        assert_eq!(p.r.rate(&ids[4], Some(0), START), Err(NoRating::Enough));
        // a change is not one more; taking back gives none back
        p.r.rate(&ids[0], Some(1), START).unwrap();
        p.r.rate(&ids[0], None, START).unwrap();
        assert_eq!(p.r.rate(&ids[4], Some(0), START), Err(NoRating::Enough));
        assert_eq!(p.r.rate(&ids[4], Some(0), START + DAY), Ok(()));
    }

    #[test]
    fn a_report_rests_on_several_people_and_always_says_the_same_number() {
        let mut p = Phone::new();
        // one writes a lot, and is found a bully each time
        for _ in 0..20 {
            p.gets(1, true, START, Some(2));
        }
        p.gets(2, true, START, Some(0));
        p.gets(2, true, START, Some(0));
        assert_eq!(p.report(701, 0), None);
        // what waited goes with the third writer, however much comes then
        for who in 3..9 {
            for _ in 0..5 {
                p.gets(who, true, START + MONTH, None);
            }
        }
        let report = p.report(702, 0).unwrap();
        assert_eq!(report.rows[1], row(6, [2, 0, 2]));
        assert_eq!(report.rows[0], Row::default());
        // and only once
        assert_eq!(p.report(703, 0), None);
        // afterwards the same people count anew
        for who in [1, 1, 2, 2, 3, 3] {
            p.gets(who, true, START + 3 * MONTH, Some(1));
        }
        assert_eq!(p.report(704, 0).unwrap().rows[1], row(6, [0, 6, 0]));
    }

    #[test]
    fn a_report_is_about_one_group_and_the_others_wait() {
        let mut p = Phone::new();
        for who in [2, 4, 6, 8, 10, 12] {
            for _ in 0..2 {
                p.gets(who, who > 6, START, Some(0));
            }
        }
        let mut q = Phone {
            r: p.r.clone(),
            next: p.next,
        };
        assert_eq!(p.report(701, 0).unwrap().rows[0].read, 6);
        assert_eq!(q.report(701, 1).unwrap().rows[1].read, 6);
        for (p, waits) in [(&mut p, 1), (&mut q, 0)] {
            let next = p.report(702, 1).unwrap();
            assert_eq!(next.rows[waits], row(6, [6, 0, 0]));
            assert_eq!(p.report(703, 0), None);
        }
    }

    /// A thousand messages in any order: what all reports say together is
    /// never more than what came, and nobody is in two rows.
    #[test]
    fn no_message_counts_twice() {
        let mut p = Phone::new();
        let (mut came, mut said, mut dice) = (0, 0, 7u64);
        for month in 0..40 {
            for _ in 0..25 {
                dice = dice
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(11);
                let who = (dice >> 33) as u8 % 12;
                let verified = u64::from(who) + month > 14;
                p.gets(who, verified, START + month * MONTH, Some(0));
                came += 1;
            }
            if let Some(report) = p.report(701 + month, dice >> 20) {
                said += report.rows.iter().map(|r| u32::from(r.read)).sum::<u32>();
            }
        }
        assert!(said > 100 && said <= came, "{said} of {came}");
    }

    #[test]
    fn the_same_people_before_and_after() {
        let mut p = Phone::new();
        for who in [1, 3, 5, 7] {
            for kind in [Some(2), None, Some(2)] {
                p.gets(who, false, START, kind);
            }
        }
        // They are in no other row, and wait.
        assert_eq!(p.report(701, 0), None);
        assert_eq!(p.r.rows[0], Filling::default());
        // They verify. Two write as much as before, one less, one goes back.
        for (who, count) in [(1, 9), (3, 2), (5, 1)] {
            for _ in 0..count {
                p.gets(who, true, START + MONTH, Some(0));
            }
        }
        p.gets(7, false, START + MONTH, Some(1));
        assert_eq!(p.report(702, 0), None);
        p.gets(5, true, START + 2 * MONTH, None);
        let report = p.report(703, 0).unwrap();
        // the last two of each before, [none, bullying]
        assert_eq!(report.rows[2], row(6, [0, 0, 3]));
        assert_eq!(report.rows[3], row(6, [5, 0, 0]));
        assert_eq!((report.rows[0], report.rows[1]), Default::default());
        // Nothing about them is left; from now on they count like others.
        let known = &p.r.writers[&[1; 32]];
        assert!(known.done && known.before.is_empty());
        assert_eq!(known.after, Row::default());
        for who in [1, 1, 3, 3, 5, 5] {
            p.gets(who, true, START + 3 * MONTH, None);
        }
        assert_eq!(p.report(704, 0).unwrap().rows[1], row(6, [0; 3]));
    }

    #[test]
    fn who_was_verified_first_or_verifies_at_once_is_not_compared() {
        let mut p = Phone::new();
        p.gets(1, true, START, None);
        p.gets(3, false, START, None);
        p.gets(3, true, START, None);
        p.r.settle(START + 8 * DAY);
        assert_eq!(p.r.rows[1].row.read, 2);
        // The verification of the first runs out.
        for _ in 0..3 {
            p.gets(1, false, START + 9 * DAY, None);
        }
        p.r.settle(START + 20 * DAY);
        assert_eq!(p.r.rows[0].row.read, 2);
        assert!(p.r.writers[&[1; 32]].before.is_empty());
    }

    #[test]
    fn whoever_is_forgotten_leaves_no_ratings_behind() {
        let mut p = Phone::new();
        for _ in 0..2 {
            p.gets(1, false, START, Some(2));
        }
        p.r.settle(START + 8 * DAY);
        assert_eq!(p.r.writers[&[1; 32]].before, [2, 2]);
        p.r.forget(&[1; 32]);
        p.r.forget(&[2; 32]);
        assert!(p.r.writers[&[1; 32]].before.is_empty());
        assert_eq!(p.r.writers.len(), 1);
        // Forgotten before the first message counts, too.
        for _ in 0..2 {
            p.gets(3, false, START + 9 * DAY, Some(2));
        }
        p.r.forget(&[3; 32]);
        for days in [10, 20] {
            p.r.settle(START + days * DAY);
            assert!(p.r.writers[&[3; 32]].before.is_empty());
        }
    }

    #[test]
    fn other_rule_values_begin_the_rows_anew() {
        let mut p = Phone::new();
        for who in [1, 1, 2, 2] {
            p.gets(who, true, START, None);
        }
        p.r.settle(START + 8 * DAY);
        assert_eq!(p.r.rows[1].row.read, 4);
        p.r.by(Some(RULES), SALT);
        assert_eq!(p.r.rows[1].row.read, 4);
        let smaller = Rules {
            per_row: 3,
            per_writer: 1,
            ..RULES
        };
        p.r.by(Some(smaller), SALT);
        assert_eq!(p.r.rows[1], Filling::default());
        for who in 1..=3 {
            p.gets(who, true, START + 9 * DAY, None);
        }
        p.r.turn(START + MONTH, 0);
        assert_eq!(p.r.due().unwrap().report.rows[1].read, 3);
    }

    #[test]
    fn nobody_pushes_out_what_can_be_rated_by_writing_more() {
        let mut p = Phone::new();
        let abuse = p.gets(1, true, START, None);
        for _ in 0..500 {
            p.gets(1, true, START + 1, None);
        }
        assert_eq!(p.r.open.len(), MOST_OPEN_OF_ONE);
        assert_eq!(p.r.rate(&abuse, Some(2), START + 2), Ok(()));
        // others still get through
        p.gets(2, true, START + 1, Some(0));
        // Many accounts of one person leave room for the verified.
        for n in 0..3_000u32 {
            let mut who = [9; 32];
            who[..4].copy_from_slice(&n.to_be_bytes());
            p.r.came(who, who, false, START + 1);
        }
        p.gets(4, true, START + 2, Some(0));
    }

    fn full() -> Phone {
        let mut p = Phone::new();
        for who in [1, 1, 2, 2, 3, 3] {
            p.gets(who, true, START, None);
        }
        p
    }

    #[test]
    fn a_report_goes_at_a_moment_drawn_in_the_month_after_and_not_later() {
        for dice in [0, 1, MONTH, u64::MAX] {
            let mut p = full();
            p.r.turn(START + MONTH, dice);
            let due = p.r.due().unwrap();
            assert!((START + MONTH..START + 2 * MONTH - MONTH / 4).contains(&due.at));
            // a second look draws nothing anew
            p.r.turn(START + MONTH + 5, dice / 2);
            assert_eq!(p.r.due(), Some(due));
            p.r.handed_in(due.month + 1);
            assert_eq!(p.r.due(), Some(due));
            let mut other = p.r.clone();
            other.handed_in(due.month);
            assert_eq!(other.due(), None);
            p.r.turn(START + 2 * MONTH, dice);
            assert_eq!(p.r.due(), None);
        }
    }

    #[test]
    fn a_clock_put_back_a_little_changes_nothing() {
        let mut p = full();
        let report = p.report(701, 0);
        assert!(report.is_some());
        assert_eq!(p.r.month, 701);
        p.r.turn(START + MONTH - 1, 5);
        p.r.turn(START + MONTH, 5);
        assert_eq!(p.r.due().map(|due| due.report), report);
    }

    #[test]
    fn a_clock_that_once_ran_years_ahead_silences_nobody() {
        let mut p = full();
        p.r.turn(START + 100 * MONTH, 0);
        assert!(p.r.due().is_some());
        // What came meanwhile is not from the future.
        let id = p.gets(5, true, START + 100 * MONTH, None);
        p.r.turn(START, 0);
        assert_eq!(p.r.due(), None);
        assert_eq!(
            p.r.rate(&id, Some(0), START + 8 * DAY),
            Err(NoRating::Unknown)
        );
        for who in [1, 1, 2, 2, 3, 3] {
            p.gets(who, true, START, None);
        }
        assert!(p.report(701, 0).is_some());
    }

    #[test]
    fn it_is_all_there_after_a_restart_and_gone_when_off() {
        let mut p = full();
        for who in 0..4 {
            p.gets(who, false, START, Some(1));
        }
        p.r.turn(START + MONTH, 77);
        p.gets(1, true, START + MONTH, Some(0));
        p.gets(9, true, START + MONTH, None);
        assert!(p.r.due().is_some());
        let mut all = Entries::new();
        p.r.put(&mut all);
        let mut again = Ratings::read(&all);
        // the coins fall as before, whatever is drawn now
        again.by(Some(RULES), [9; 32]);
        assert_eq!(again, p.r);
        // damaged: they begin anew
        all.insert(STATE.to_vec(), vec![VERSION, 1]);
        assert_eq!(Ratings::read(&all), Ratings::default());
        again.by(None, [9; 32]);
        assert_eq!(again, Ratings::default());
        let mut none = Entries::new();
        again.put(&mut none);
        assert!(none.is_empty());
        again.came([1; 32], [1; 32], true, 5);
        assert!(again.open(5).is_empty());
    }

    #[test]
    fn it_never_grows_without_end() {
        let mut p = Phone::new();
        for n in 0..(MOST_OPEN as u64 + 1_500) {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_be_bytes());
            p.r.came(id, id, n % 3 > 0, START + n);
        }
        assert_eq!(p.r.open.len(), MOST_OPEN);
        p.r.settle(START + 8 * DAY);
        assert_eq!(p.r.writers.len(), MOST_WRITERS);
        p.r.settle(START + 2 * SILENT_SECS);
        assert!(p.r.open.is_empty() && p.r.writers.is_empty());
    }
}
