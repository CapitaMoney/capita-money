// Capita Money – capita-ratings
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! # capita-ratings
//!
//! „Helpful", „bullying": what people say about a message they got (rule
//! diary AB, task 2.73, ADR 0173). The question behind it: do verified
//! people treat each other better than unverified ones?
//!
//! Who rated whom stays on the phone that rated. Once a month it hands in
//! one [`Report`]: how many messages it read from people of each [`Group`],
//! and how many of them it rated how. No name, no message, no chat. The
//! reports are added up ([`Sums`]), and a row of the sum is shown only when
//! enough people are behind it ([`Sums::shown`]). Nobody has a score.
//!
//! One layout for the phone, the ledger and the mailboxes: little-endian
//! numbers one after the other, the same bytes SCALE writes.

#![no_std]

#[cfg(feature = "scale")]
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
#[cfg(feature = "scale")]
use scale_info::TypeInfo;

/// Most kinds of ratings there is room for.
pub const MOST_KINDS: usize = 8;
/// Number of [`Group`]s.
pub const GROUPS: usize = 4;
/// Bytes of a [`Report`].
pub const REPORT_BYTES: usize = GROUPS * (1 + MOST_KINDS) * 2;
/// Bytes of a [`Sum`].
const SUM_BYTES: usize = 4 + 8 + MOST_KINDS * 8;
/// Bytes of [`Sums`].
pub const SUMS_BYTES: usize = GROUPS * SUM_BYTES;

/// Who wrote what was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// People who were not verified when they wrote it.
    Unverified,
    /// Verified people.
    Verified,
    /// People who are verified now: what they wrote before.
    Before,
    /// The same people: what they write since.
    After,
}

impl Group {
    /// All of them, in the order of the rows.
    pub const ALL: [Self; GROUPS] = [Self::Unverified, Self::Verified, Self::Before, Self::After];

    /// Its row.
    #[must_use]
    pub const fn row(self) -> usize {
        match self {
            Self::Unverified => 0,
            Self::Verified => 1,
            Self::Before => 2,
            Self::After => 3,
        }
    }
}

/// What one phone says about one group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)
)]
pub struct Row {
    /// Messages of theirs that came.
    pub read: u16,
    /// How many of these were rated, by kind (`ratings.kinds`).
    pub rated: [u16; MOST_KINDS],
}

/// What one phone says about a month: about unverified writers, or about
/// verified ones, or about the same people before and after. One of the
/// three, so that nothing can be learned by laying them side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)
)]
pub struct Report {
    /// One row for each [`Group`].
    pub rows: [Row; GROUPS],
}

/// What a report may say at most (`ratings.*` in `rules/alpha.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)
)]
pub struct Limits {
    /// How many kinds of ratings there are.
    pub kinds: u8,
    /// Messages of a row, no more and no fewer: everybody weighs the same in
    /// the sum, and no number stands out by which a report could be known.
    pub per_row: u16,
}

/// Why a report does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Not the bytes of a report.
    Bytes,
    /// Nothing was read.
    Empty,
    /// Not about one group, not as many messages as the rules say, more
    /// ratings than messages, or a kind there is not.
    Numbers,
}

impl Report {
    /// As bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; REPORT_BYTES] {
        let mut out = [0; REPORT_BYTES];
        let numbers = self
            .rows
            .iter()
            .flat_map(|row| core::iter::once(&row.read).chain(&row.rated));
        for (to, n) in out.chunks_exact_mut(2).zip(numbers) {
            to.copy_from_slice(&n.to_le_bytes());
        }
        out
    }

    /// Reads what [`Report::to_bytes`] wrote.
    ///
    /// # Errors
    /// [`Bad::Bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Bad> {
        if bytes.len() != REPORT_BYTES {
            return Err(Bad::Bytes);
        }
        let mut numbers = bytes
            .chunks_exact(2)
            .map(|b| <[u8; 2]>::try_from(b).map_or(0, u16::from_le_bytes));
        let mut report = Self::default();
        for row in &mut report.rows {
            row.read = numbers.next().ok_or(Bad::Bytes)?;
            for n in &mut row.rated {
                *n = numbers.next().ok_or(Bad::Bytes)?;
            }
        }
        Ok(report)
    }

    /// Whether the report keeps to the rules.
    ///
    /// # Errors
    /// Why not.
    pub fn check(&self, limits: &Limits) -> Result<(), Bad> {
        for row in &self.rows {
            let all: u32 = row.rated.iter().map(|n| u32::from(*n)).sum();
            let unknown = row.rated.iter().skip(usize::from(limits.kinds));
            if (row.read != 0 && row.read != limits.per_row)
                || all > u32::from(row.read)
                || unknown.into_iter().any(|n| *n != 0)
            {
                return Err(Bad::Numbers);
            }
        }
        match self.rows.map(|row| row.read > 0) {
            [false, false, false, false] => Err(Bad::Empty),
            [true, false, false, false]
            | [false, true, false, false]
            | [false, false, true, true] => Ok(()),
            _ => Err(Bad::Numbers),
        }
    }
}

/// What all reports say together about one group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)
)]
pub struct Sum {
    /// How many people read something of this group.
    pub raters: u32,
    /// Messages read.
    pub read: u64,
    /// Of these rated, by kind.
    pub rated: [u64; MOST_KINDS],
}

/// The reports of a month, added up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "scale",
    derive(Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen)
)]
pub struct Sums {
    /// One row for each [`Group`].
    pub rows: [Sum; GROUPS],
}

impl Sums {
    /// Adds a report.
    pub fn add(&mut self, report: &Report) {
        for (sum, row) in self.rows.iter_mut().zip(&report.rows) {
            if row.read == 0 {
                continue;
            }
            sum.raters = sum.raters.saturating_add(1);
            sum.read = sum.read.saturating_add(row.read.into());
            for (all, n) in sum.rated.iter_mut().zip(row.rated) {
                *all = all.saturating_add(n.into());
            }
        }
    }

    /// The rows that may be shown: those with `fewest` raters behind them.
    /// Before and after verifying are shown together or not at all: one of
    /// them alone would compare nothing.
    #[must_use]
    pub fn shown(&self, fewest: u32) -> [Option<Sum>; GROUPS] {
        let mut out = self
            .rows
            .map(|row| (row.raters >= fewest.max(1)).then_some(row));
        let [_, _, before, after] = &mut out;
        if before.is_none() || after.is_none() {
            (*before, *after) = (None, None);
        }
        out
    }

    /// As bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; SUMS_BYTES] {
        let mut out = [0; SUMS_BYTES];
        for (to, row) in out.chunks_exact_mut(SUM_BYTES).zip(&self.rows) {
            let numbers = (row.raters.to_le_bytes().into_iter())
                .chain(row.read.to_le_bytes())
                .chain(row.rated.iter().flat_map(|n| n.to_le_bytes()));
            to.iter_mut().zip(numbers).for_each(|(to, b)| *to = b);
        }
        out
    }

    /// Reads what [`Sums::to_bytes`] wrote.
    ///
    /// # Errors
    /// [`Bad::Bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Bad> {
        if bytes.len() != SUMS_BYTES {
            return Err(Bad::Bytes);
        }
        let mut sums = Self::default();
        for (row, from) in sums.rows.iter_mut().zip(bytes.chunks_exact(SUM_BYTES)) {
            let (raters, rest) = from.split_first_chunk().ok_or(Bad::Bytes)?;
            row.raters = u32::from_le_bytes(*raters);
            let mut numbers = rest
                .chunks_exact(8)
                .map(|b| <[u8; 8]>::try_from(b).map_or(0, u64::from_le_bytes));
            row.read = numbers.next().ok_or(Bad::Bytes)?;
            for n in &mut row.rated {
                *n = numbers.next().ok_or(Bad::Bytes)?;
            }
        }
        Ok(sums)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        kinds: 3,
        per_row: 100,
    };

    fn row(read: u16, rated: &[u16]) -> Row {
        let mut row = Row {
            read,
            ..Row::default()
        };
        row.rated.iter_mut().zip(rated).for_each(|(to, n)| *to = *n);
        row
    }

    fn report(rows: &[Row]) -> Report {
        let mut report = Report::default();
        report
            .rows
            .iter_mut()
            .zip(rows)
            .for_each(|(to, r)| *to = *r);
        report
    }

    #[test]
    fn bytes_come_back() {
        let one = report(&[row(9, &[1, 2, 3]), row(300, &[0, 0, 7])]);
        assert_eq!(Report::from_bytes(&one.to_bytes()), Ok(one));
        assert_eq!(Report::from_bytes(&[0; REPORT_BYTES - 1]), Err(Bad::Bytes));
        let mut sums = Sums::default();
        sums.add(&one);
        sums.rows[3].rated[7] = u64::MAX - 1;
        assert_eq!(Sums::from_bytes(&sums.to_bytes()), Ok(sums));
        assert_eq!(Sums::from_bytes(&[]), Err(Bad::Bytes));
    }

    #[cfg(feature = "scale")]
    #[test]
    fn the_ledger_writes_the_same_bytes() {
        let one = report(&[row(9, &[1, 2, 3]), row(300, &[0, 0, 7])]);
        assert_eq!(one.encode(), one.to_bytes());
        let mut sums = Sums::default();
        sums.add(&one);
        assert_eq!(sums.encode(), sums.to_bytes());
    }

    #[test]
    fn a_report_keeps_to_the_rules() {
        let (none, full) = (row(0, &[]), row(100, &[50, 0, 50]));
        for (rows, good) in [
            ([full, none, none, none], true),
            ([none, full, none, none], true),
            ([none, none, full, full], true),
            // two things about one phone, or half a comparison
            ([full, full, none, none], false),
            ([none, full, full, full], false),
            ([none, none, full, none], false),
            ([none, none, none, full], false),
        ] {
            let is = report(&rows).check(&LIMITS);
            assert_eq!(
                is,
                if good { Ok(()) } else { Err(Bad::Numbers) },
                "{rows:?}"
            );
        }
        for (bad, why) in [
            (row(101, &[]), Bad::Numbers),
            // a number by which one could know the report again
            (row(99, &[]), Bad::Numbers),
            // more ratings than messages: one message rated twice
            (row(100, &[51, 50]), Bad::Numbers),
            (row(100, &[0, 0, 0, 1]), Bad::Numbers),
            (row(0, &[1]), Bad::Numbers),
            (row(0, &[]), Bad::Empty),
        ] {
            assert_eq!(report(&[bad]).check(&LIMITS), Err(why), "{bad:?}");
            assert_eq!(report(&[row(0, &[]), bad]).check(&LIMITS), Err(why));
        }
    }

    #[test]
    fn small_groups_are_not_shown() {
        let mut sums = Sums::default();
        for n in 0..30 {
            let crossed = if n < 29 { 1 } else { 0 };
            sums.add(&report(&[
                row(10, &[1]),
                row(0, &[]),
                row(10, &[1]),
                row(crossed, &[]),
            ]));
        }
        let shown = sums.shown(30);
        assert_eq!(shown[0].unwrap().read, 300);
        assert_eq!(shown[0].unwrap().rated[0], 30);
        assert_eq!(shown[1], None);
        // 30 read the ones before, 29 the ones after: neither is shown
        assert_eq!((shown[2], shown[3]), (None, None));
        assert!(sums.shown(29)[2].is_some());
        // nobody is never shown, whatever the rules say
        assert_eq!(Sums::default().shown(0), [None; GROUPS]);
    }
}
