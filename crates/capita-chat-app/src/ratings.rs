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
//!    Of one writer only so many count, so that no single one makes the sum.
//! 3. **A month ends** ([`Ratings::turn`]): what rests on enough different
//!    writers goes into the report. The rest waits: a report about one
//!    person would tell that person what was thought of them.
//!
//! **Before and after.** Somebody this phone knew unverified verifies. From
//! then on as many of their messages are counted as there were before. Only
//! then both go into the report, so the two rows compare the same people with
//! the same weight.

use std::collections::BTreeMap;

use capita_chat::codec::Reader;
use capita_chat::ChatError;
use capita_keys::types::AccountBytes;
use capita_ratings::{Group, Report, Row, MOST_KINDS};

use crate::book::Entries;

/// Messages that may still be rated; beyond it the oldest count at once.
const MOST_OPEN: usize = 2_000;
/// Writers remembered; beyond it the one silent for longest is forgotten.
const MOST_WRITERS: usize = 1_000;
/// So long somebody silent is remembered.
const SILENT_SECS: u64 = 366 * 86_400;
const DAY: u64 = 86_400;

const OPEN: &[u8] = b"b/k/m/";
const WRITER: &[u8] = b"b/k/w/";
const STATE: &[u8] = b"b/k/s";
const VERSION: u8 = 1;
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
    /// Messages of one writer that count in a report (`ratings.per_writer`).
    pub per_writer: u16,
    /// Messages of a row of a report (`ratings.per_row`).
    pub per_row: u16,
    /// Different writers a row rests on at least (`ratings.fewest_writers`).
    pub fewest_writers: u16,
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Known {
    /// When something of them counted last.
    seen: u64,
    /// For [`Group::Unverified`] and [`Group::Verified`]: how many of their
    /// messages count in the row that is being filled, and which row (its
    /// round) that was.
    counted: [(u32, u16); 2],
    /// What they wrote while they were not verified …
    before: Row,
    /// … and since.
    after: Row,
    /// Before and after went into a report.
    done: bool,
}

/// A row that is being filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Filling {
    round: u32,
    writers: u16,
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
}

fn add(row: &mut Row, kind: Option<u8>) {
    row.read = row.read.saturating_add(1);
    if let Some(n) = kind.and_then(|k| row.rated.get_mut(usize::from(k))) {
        *n = n.saturating_add(1);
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
    /// forgotten.
    pub fn by(&mut self, rules: Option<Rules>) {
        if rules.is_none() {
            *self = Self::default();
        }
        self.rules = rules;
    }

    /// A message of somebody else came.
    pub fn came(&mut self, id: [u8; 32], writer: AccountBytes, verified: bool, at: u64) {
        let Some(rules) = self.rules else {
            return;
        };
        self.open.entry(id).or_insert(Open {
            writer,
            verified,
            at,
            kind: None,
        });
        while self.open.len() > MOST_OPEN {
            let oldest = self
                .open
                .iter()
                .min_by_key(|(_, o)| o.at)
                .map(|(id, _)| *id);
            let Some(message) = oldest.and_then(|id| self.open.remove(&id)) else {
                return;
            };
            self.count(&rules, &message);
        }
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
    }

    /// The first messages of a writer count, not chosen ones: which of them
    /// were rated plays no part in whether they count.
    fn count(&mut self, rules: &Rules, message: &Open) {
        let who = self.writers.entry(message.writer).or_default();
        who.seen = who.seen.max(message.at);
        let group = if message.verified {
            Group::Verified
        } else {
            Group::Unverified
        };
        if let (Some(filling), Some((round, count))) = (
            self.rows.get_mut(group.row()),
            who.counted.get_mut(group.row()),
        ) {
            if *round != filling.round || *count == 0 {
                (*round, *count) = (filling.round, 0);
            }
            if *count < rules.per_writer && filling.row.read < rules.per_row {
                if *count == 0 {
                    filling.writers = filling.writers.saturating_add(1);
                }
                *count = count.saturating_add(1);
                add(&mut filling.row, message.kind);
            }
        }
        if !who.done {
            if message.verified {
                if who.after.read < who.before.read {
                    add(&mut who.after, message.kind);
                }
            } else if who.after.read == 0 && who.before.read < rules.per_writer {
                add(&mut who.before, message.kind);
            }
            let both = who.before.read > 0 && who.after.read == who.before.read;
            let [_, _, before, after] = &mut self.rows;
            if both && before.row.read.saturating_add(who.before.read) <= rules.per_row {
                join(&mut before.row, &who.before);
                join(&mut after.row, &who.after);
                before.writers = before.writers.saturating_add(1);
                after.writers = before.writers;
                who.done = true;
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

    /// When a month is over: puts its report together. `dice` draws the
    /// moment it goes. A report of the month before that was not handed in
    /// is too late now and is dropped.
    pub fn turn(&mut self, now: u64, dice: u64) {
        let Some(rules) = self.rules else {
            return;
        };
        self.settle(now);
        let month = u32::try_from(now.checked_div(rules.period_secs).unwrap_or(0));
        let month = month.unwrap_or(u32::MAX);
        if month <= self.month {
            return;
        }
        let first = self.month == 0;
        self.month = month;
        self.due = None;
        if first {
            return;
        }
        let mut report = Report::default();
        for (to, filling) in report.rows.iter_mut().zip(&mut self.rows) {
            if filling.row.read > 0 && filling.writers >= rules.fewest_writers {
                *to = filling.row;
                *filling = Filling {
                    round: filling.round.wrapping_add(1),
                    ..Filling::default()
                };
            }
        }
        if report == Report::default() {
            return;
        }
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
            put_row(&mut out, &w.before);
            put_row(&mut out, &w.after);
            out.push(u8::from(w.done));
            all.insert([WRITER, account].concat(), out);
        }
        let mut out = vec![VERSION];
        for f in &self.rows {
            out.extend_from_slice(&f.round.to_le_bytes());
            out.extend_from_slice(&f.writers.to_le_bytes());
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
                let known = Known {
                    seen,
                    counted,
                    before: take_row(&mut r)?,
                    after: take_row(&mut r)?,
                    done: r.u8("done")? == 1,
                };
                r.end("writer")?;
                it.writers.insert(id(account)?, known);
            } else if key == STATE {
                let mut r = begin(value)?;
                for f in &mut it.rows {
                    *f = Filling {
                        round: r.u32("round")?,
                        writers: r.u16("writers")?,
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
        per_writer: 5,
        per_row: 20,
        fewest_writers: 3,
    };

    struct Phone {
        r: Ratings,
        next: u64,
    }

    impl Phone {
        fn new() -> Self {
            let mut r = Ratings::default();
            r.by(Some(RULES));
            r.turn(START, 0);
            Self { r, next: 0 }
        }

        /// A message of `who`, rated.
        fn gets(&mut self, who: u8, verified: bool, at: u64, kind: Option<u8>) -> [u8; 32] {
            self.next += 1;
            let mut id = [0; 32];
            id[..8].copy_from_slice(&self.next.to_le_bytes());
            self.r.came(id, [who; 32], verified, at);
            if kind.is_some() {
                self.r.today = (0, 0);
                self.r.rate(&id, kind, at).unwrap();
            }
            id
        }

        fn report(&mut self, month: u64) -> Option<Report> {
            self.r.turn(month * MONTH, 0);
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
    fn a_report_rests_on_enough_people_and_nobody_makes_it_alone() {
        let mut p = Phone::new();
        // one writes a lot, and is found a bully each time
        for _ in 0..50 {
            p.gets(1, true, START, Some(2));
        }
        p.gets(2, true, START, Some(0));
        assert_eq!(p.report(701), None);
        // what waited goes with the third writer, a month later
        p.gets(3, true, START + MONTH, None);
        let report = p.report(702).unwrap();
        assert_eq!(report.rows[1], row(7, [1, 0, 5]));
        assert_eq!(report.rows[0], Row::default());
        // and only once
        assert_eq!(p.report(703), None);
        // afterwards the same people count anew
        for who in 1..=3 {
            p.gets(who, true, START + 3 * MONTH, None);
        }
        assert_eq!(p.report(704).unwrap().rows[1], row(3, [0; 3]));
    }

    #[test]
    fn a_row_has_an_end() {
        let mut p = Phone::new();
        for who in 0..10 {
            for _ in 0..5 {
                p.gets(who, false, START, Some(1));
            }
        }
        assert_eq!(p.report(701).unwrap().rows[0], row(20, [0, 20, 0]));
    }

    #[test]
    fn the_same_people_before_and_after() {
        let mut p = Phone::new();
        for who in 1..=3 {
            for kind in [Some(2), None, Some(2)] {
                p.gets(who, false, START, kind);
            }
        }
        let first = p.report(701).unwrap();
        assert_eq!(first.rows[0], row(9, [0, 0, 6]));
        assert_eq!((first.rows[2], first.rows[3]), Default::default());
        // They verify. Two write as much as before, one less.
        for (who, count) in [(1, 9), (2, 3), (3, 2)] {
            for _ in 0..count {
                p.gets(who, true, START + MONTH, Some(0));
            }
        }
        let second = p.report(702).unwrap();
        assert_eq!(second.rows[1], row(10, [10, 0, 0]));
        assert_eq!((second.rows[2], second.rows[3]), Default::default());
        p.gets(3, true, START + 2 * MONTH, None);
        let third = p.report(703).unwrap();
        assert_eq!(third.rows[2], row(9, [0, 0, 6]));
        assert_eq!(third.rows[3], row(9, [8, 0, 0]));
        // each of them once and never again
        for who in 1..=3 {
            for _ in 0..5 {
                p.gets(who, true, START + 3 * MONTH, None);
            }
        }
        assert_eq!(p.report(704).unwrap().rows[2], Row::default());
    }

    #[test]
    fn a_report_goes_at_a_moment_drawn_in_the_month_after_and_not_later() {
        for dice in [0, 1, MONTH, u64::MAX] {
            let mut p = Phone::new();
            for who in 0..3 {
                p.gets(who, true, START, None);
            }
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
    fn a_clock_that_goes_back_makes_no_second_report() {
        let mut p = Phone::new();
        for who in 0..3 {
            p.gets(who, true, START, None);
        }
        let report = p.report(701).unwrap();
        p.r.handed_in(700);
        p.r.turn(START - MONTH, 0);
        p.r.turn(START + MONTH, 0);
        assert_eq!(p.r.due(), None);
        assert_eq!(report.rows[1].read, 3);
    }

    #[test]
    fn it_is_all_there_after_a_restart_and_gone_when_off() {
        let mut p = Phone::new();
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
        again.by(Some(RULES));
        assert_eq!(again, p.r);
        // damaged: they begin anew
        all.insert(STATE.to_vec(), vec![VERSION, 1]);
        assert_eq!(Ratings::read(&all), Ratings::default());
        again.by(None);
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
            id[..8].copy_from_slice(&n.to_le_bytes());
            p.r.came(id, id, false, START + n);
        }
        assert_eq!(p.r.open.len(), MOST_OPEN);
        assert_eq!(p.r.writers.len(), MOST_WRITERS);
        p.r.settle(START + 2 * SILENT_SECS);
        assert!(p.r.open.is_empty() && p.r.writers.is_empty());
    }
}
