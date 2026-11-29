// Capita Money – capita-core
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! Primitive value types: money, time, identifiers.
//!
//! All of them are plain integers or byte arrays so that the same data model
//! works in a database row, in JSON and in chain storage (ADR 0004).

use core::cmp::Ordering;

use crate::errors::{ArithmeticError, CoreError};

/// `floor(a × b / d)` with a 128-bit intermediate; an error if `d` is zero
/// or the result does not fit 64 bits.
pub(crate) fn mul_div(a: u64, b: u64, d: u64) -> Result<u64, ArithmeticError> {
    let product = u128::from(a)
        .checked_mul(u128::from(b))
        .ok_or(ArithmeticError::Overflow)?;
    let quotient = product
        .checked_div(u128::from(d))
        .ok_or(ArithmeticError::DivisionByZero)?;
    u64::try_from(quotient).map_err(|_| ArithmeticError::Overflow)
}

/// A non-negative amount of money in cents (1 Capita = 100 cents).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Amount(u64);

impl Amount {
    /// Nothing.
    pub const ZERO: Self = Self(0);
    /// Cents in one Capita.
    pub const CENTS_PER_CAPITA: u64 = 100;

    /// Amount from a number of cents.
    #[must_use]
    pub const fn from_cents(cents: u64) -> Self {
        Self(cents)
    }

    /// Amount from whole Capita.
    pub fn from_capita(capita: u64) -> Result<Self, ArithmeticError> {
        capita
            .checked_mul(Self::CENTS_PER_CAPITA)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Number of cents.
    #[must_use]
    pub const fn cents(self) -> u64 {
        self.0
    }

    /// `true` for an amount of zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Sum, or an error on overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Difference, or an error if `rhs` is larger.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(ArithmeticError::Underflow)
    }
}

/// A signed account balance in cents. Negative = drawn credit line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Balance(i64);

impl Balance {
    /// An empty account.
    pub const ZERO: Self = Self(0);

    /// Balance from signed cents.
    #[must_use]
    pub const fn from_cents(cents: i64) -> Self {
        Self(cents)
    }

    /// Signed number of cents.
    #[must_use]
    pub const fn cents(self) -> i64 {
        self.0
    }

    /// The part above zero (what demurrage may be charged on).
    #[must_use]
    pub fn positive_part(self) -> Amount {
        Amount(u64::try_from(self.0).unwrap_or(0))
    }

    /// `Ok` if `amount` can be paid without the balance falling below minus
    /// `credit_line`.
    pub fn check_debit(self, amount: Amount, credit_line: Amount) -> Result<(), CoreError> {
        let after = i128::from(self.0)
            .checked_sub(i128::from(amount.cents()))
            .ok_or(ArithmeticError::Underflow)?;
        let lowest = i128::from(credit_line.cents())
            .checked_neg()
            .ok_or(ArithmeticError::Underflow)?;
        if after < lowest {
            return Err(CoreError::InsufficientFunds);
        }
        Ok(())
    }

    /// Balance after receiving `amount`.
    pub fn checked_credit(self, amount: Amount) -> Result<Self, ArithmeticError> {
        let cents = i64::try_from(amount.cents()).map_err(|_| ArithmeticError::Overflow)?;
        self.0
            .checked_add(cents)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Balance after paying `amount`. Does not check the credit line.
    pub fn checked_debit(self, amount: Amount) -> Result<Self, ArithmeticError> {
        let cents = i64::try_from(amount.cents()).map_err(|_| ArithmeticError::Overflow)?;
        self.0
            .checked_sub(cents)
            .map(Self)
            .ok_or(ArithmeticError::Underflow)
    }
}

/// A span of time in whole seconds.
///
/// The core has no calendar and no time zones: "month" and "year" are fixed
/// numbers of seconds (ADR 0003).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Duration(u64);

impl Duration {
    /// No time.
    pub const ZERO: Self = Self(0);
    /// 60 seconds.
    pub const MINUTE: Self = Self(60);
    /// 60 minutes.
    pub const HOUR: Self = Self(3_600);
    /// 24 hours.
    pub const DAY: Self = Self(86_400);
    /// 7 days.
    pub const WEEK: Self = Self(604_800);
    /// One twelfth of [`Duration::YEAR`] (30 days 10 h 30 min).
    pub const MONTH: Self = Self(2_629_800);
    /// 365.25 days.
    pub const YEAR: Self = Self(31_557_600);

    /// Duration from seconds.
    #[must_use]
    pub const fn from_secs(secs: u64) -> Self {
        Self(secs)
    }

    /// Number of seconds.
    #[must_use]
    pub const fn secs(self) -> u64 {
        self.0
    }

    /// `true` for a duration of zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }
}

/// A point in time: whole seconds since the Unix epoch, UTC.
///
/// Always supplied by the host (server clock or block time), never by a
/// device and never read by the core itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Timestamp(u64);

impl Timestamp {
    /// Timestamp from seconds since the Unix epoch.
    #[must_use]
    pub const fn from_secs(secs: u64) -> Self {
        Self(secs)
    }

    /// Seconds since the Unix epoch.
    #[must_use]
    pub const fn secs(self) -> u64 {
        self.0
    }

    /// Time elapsed since `earlier`; an error if `earlier` lies in the future.
    pub fn duration_since(self, earlier: Self) -> Result<Duration, CoreError> {
        self.0
            .checked_sub(earlier.0)
            .map(Duration)
            .ok_or(CoreError::ClockWentBackwards {
                last: earlier,
                now: self,
            })
    }

    /// This time plus `d`.
    pub fn checked_add(self, d: Duration) -> Result<Self, ArithmeticError> {
        self.0
            .checked_add(d.0)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// This time minus `d`; an error before the epoch.
    pub fn checked_sub(self, d: Duration) -> Result<Self, ArithmeticError> {
        self.0
            .checked_sub(d.0)
            .map(Self)
            .ok_or(ArithmeticError::Underflow)
    }
}

/// Days from 0001-01-01 to 1970-01-01.
const DAYS_TO_EPOCH: u64 = 719_162;
/// Days in 400 years of the Gregorian calendar.
const DAYS_PER_400_YEARS: u64 = 146_097;
/// Seconds of a day.
const SECS_PER_DAY: u64 = 86_400;

/// A day of the calendar (Gregorian, UTC), in the years 1 to 9999.
///
/// The one place where the core knows a calendar: a birthday is a day, not
/// a number of seconds (ADR 0026). A day begins at 00:00 UTC everywhere;
/// the core knows no time zones.
///
/// Only days the calendar has can exist: the constructor and both decoders
/// refuse the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "DateParts", into = "DateParts")
)]
#[cfg_attr(
    feature = "scale",
    derive(codec::Encode, codec::MaxEncodedLen, scale_info::TypeInfo)
)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

/// [`Date`] as it is written in JSON, before it is checked.
#[cfg(feature = "serde")]
#[derive(serde::Serialize, serde::Deserialize)]
struct DateParts {
    year: u16,
    month: u8,
    day: u8,
}

#[cfg(feature = "serde")]
impl TryFrom<DateParts> for Date {
    type Error = CoreError;

    fn try_from(parts: DateParts) -> Result<Self, CoreError> {
        Self::new(parts.year, parts.month, parts.day)
    }
}

#[cfg(feature = "serde")]
impl From<Date> for DateParts {
    fn from(date: Date) -> Self {
        Self {
            year: date.year,
            month: date.month,
            day: date.day,
        }
    }
}

#[cfg(feature = "scale")]
impl codec::Decode for Date {
    fn decode<I: codec::Input>(input: &mut I) -> Result<Self, codec::Error> {
        let (year, month, day) = <(u16, u8, u8)>::decode(input)?;
        Self::new(year, month, day).map_err(|_| codec::Error::from("not a day of the calendar"))
    }
}

#[cfg(feature = "scale")]
impl codec::DecodeWithMemTracking for Date {}

/// `true` for a leap year of the Gregorian calendar.
const fn is_leap(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// Days of `month` in `year`; zero for a month the calendar does not have.
const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

impl Date {
    /// A day, if the calendar has it (years 1 to 9999).
    pub const fn new(year: u16, month: u8, day: u8) -> Result<Self, CoreError> {
        if year == 0 || year > 9999 || day == 0 || day > days_in_month(year, month) {
            return Err(CoreError::OutOfRange("not a day of the calendar"));
        }
        Ok(Self { year, month, day })
    }

    /// The year.
    #[must_use]
    pub const fn year(self) -> u16 {
        self.year
    }

    /// The month, 1 to 12.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// The day of the month, 1 to 31.
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Days from 0001-01-01 to this day. Nothing here can overflow: the
    /// largest value, for 9999-12-31, is 3 652 058.
    fn days_since_year_one(self) -> u64 {
        let y = u64::from(self.year).saturating_sub(1);
        let before_year = y
            .saturating_mul(365)
            .saturating_add(y / 4)
            .saturating_sub(y / 100)
            .saturating_add(y / 400);
        let before_month: u64 = (1..self.month)
            .map(|m| u64::from(days_in_month(self.year, m)))
            .sum();
        before_year
            .saturating_add(before_month)
            .saturating_add(u64::from(self.day).saturating_sub(1))
    }

    /// The day the moment `t` falls on (UTC); an error after the year 9999.
    pub fn of(t: Timestamp) -> Result<Self, CoreError> {
        const LATE: CoreError = CoreError::OutOfRange("time after the year 9999");
        // Days since 0000-03-01: a year that starts in March has its leap
        // day at the end, which makes the rest plain division.
        let z = (t.secs() / SECS_PER_DAY)
            .checked_add(DAYS_TO_EPOCH)
            .and_then(|days| days.checked_add(306))
            .ok_or(LATE)?;
        let era = z / DAYS_PER_400_YEARS;
        let day_of_era = z % DAYS_PER_400_YEARS;
        let year_of_era = day_of_era
            .saturating_sub(day_of_era / 1_460)
            .saturating_add(day_of_era / 36_524)
            .saturating_sub(day_of_era / 146_096)
            / 365;
        let day_of_year = day_of_era.saturating_sub(
            year_of_era
                .saturating_mul(365)
                .saturating_add(year_of_era / 4)
                .saturating_sub(year_of_era / 100),
        );
        let march_month = day_of_year.saturating_mul(5).saturating_add(2) / 153;
        let day = day_of_year
            .saturating_sub(march_month.saturating_mul(153).saturating_add(2) / 5)
            .saturating_add(1);
        let (month, carry) = if march_month < 10 {
            (march_month.saturating_add(3), 0)
        } else {
            (march_month.saturating_sub(9), 1)
        };
        let year = era
            .checked_mul(400)
            .and_then(|years| years.checked_add(year_of_era))
            .and_then(|years| years.checked_add(carry))
            .ok_or(LATE)?;
        Self::new(
            u16::try_from(year).map_err(|_| LATE)?,
            u8::try_from(month).map_err(|_| LATE)?,
            u8::try_from(day).map_err(|_| LATE)?,
        )
        .map_err(|_| LATE)
    }

    /// The moment this day begins (00:00 UTC); `None` for a day before
    /// 1970, which no [`Timestamp`] can name.
    #[must_use]
    pub fn start(self) -> Option<Timestamp> {
        self.days_since_year_one()
            .checked_sub(DAYS_TO_EPOCH)?
            .checked_mul(SECS_PER_DAY)
            .map(Timestamp)
    }

    /// Days since 1970-01-01: the number a host keys its daily records
    /// with (ADR 0036). `None` before 1970.
    #[must_use]
    pub fn day_number(self) -> Option<u32> {
        self.days_since_year_one()
            .checked_sub(DAYS_TO_EPOCH)
            .and_then(|days| u32::try_from(days).ok())
    }

    /// The day with this number (days since 1970-01-01).
    pub fn from_day_number(number: u32) -> Result<Self, CoreError> {
        Self::of(Timestamp(u64::from(number).saturating_mul(SECS_PER_DAY)))
    }

    /// The day after this one; `None` after 9999-12-31.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        Self::new(self.year, self.month, self.day.saturating_add(1))
            .or_else(|_| Self::new(self.year, self.month.saturating_add(1), 1))
            .or_else(|_| Self::new(self.year.saturating_add(1), 1, 1))
            .ok()
    }

    /// `true` in a year with a 29 February.
    #[must_use]
    pub const fn in_leap_year(self) -> bool {
        is_leap(self.year)
    }

    /// The age, in completed years, that a person born on this day has on
    /// the day `today`. Zero if `today` is earlier.
    #[must_use]
    pub fn age_on(self, today: Self) -> u16 {
        let years = today.year.saturating_sub(self.year);
        if (today.month, today.day) < (self.month, self.day) {
            years.saturating_sub(1)
        } else {
            years
        }
    }

    /// The day a person born on this day completes `age` years: the same
    /// day of the same month, `age` years later. Born on 29 February, the
    /// birthday of a year without that day is 1 March. `None` after the
    /// year 9999.
    #[must_use]
    pub fn birthday(self, age: u16) -> Option<Self> {
        let year = self.year.checked_add(age)?;
        Self::new(year, self.month, self.day)
            .or_else(|_| Self::new(year, 3, 1))
            .ok()
    }
}

/// An issuance rate: `amount` per `per`, for example 1 cent per minute.
///
/// A rational number, so no rate needs a float (ADR 0003).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
pub struct Rate {
    amount: Amount,
    per: Duration,
}

impl Rate {
    /// A rate of `amount` every `per`. `per` must not be zero.
    pub fn new(amount: Amount, per: Duration) -> Result<Self, ArithmeticError> {
        if per.is_zero() {
            return Err(ArithmeticError::DivisionByZero);
        }
        Ok(Self { amount, per })
    }

    /// Amount issued per period.
    #[must_use]
    pub const fn amount(self) -> Amount {
        self.amount
    }

    /// Length of the period (never zero).
    #[must_use]
    pub const fn per(self) -> Duration {
        self.per
    }

    /// A rate of nothing.
    pub const ZERO: Self = Self {
        amount: Amount::ZERO,
        per: Duration(1),
    };

    /// `true` if the rate issues nothing.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.amount.is_zero()
    }

    /// Amount accrued over `d`, rounded down: `floor(amount × d / per)`.
    pub fn accrued(self, d: Duration) -> Result<Amount, ArithmeticError> {
        mul_div(self.amount.cents(), d.secs(), self.per.secs()).map(Amount)
    }

    /// Compares two rates by value (1 cent per minute = 60 cents per hour).
    /// Exact: cross-multiplication in 128 bits cannot overflow.
    #[must_use]
    pub fn cmp_value(self, other: Self) -> Ordering {
        let left = u128::from(self.amount.cents()).checked_mul(u128::from(other.per.secs()));
        let right = u128::from(other.amount.cents()).checked_mul(u128::from(self.per.secs()));
        left.cmp(&right)
    }

    /// `true` if both rates issue the same amount per time.
    #[must_use]
    pub fn same_value(self, other: Self) -> bool {
        self.cmp_value(other) == Ordering::Equal
    }

    /// The lower of two rates.
    #[must_use]
    pub fn min_value(self, other: Self) -> Self {
        if self.cmp_value(other) == Ordering::Greater {
            other
        } else {
            self
        }
    }
}

/// A fraction in parts per million (0 ..= 1 000 000 = 0 % ..= 100 %).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Share(u32);

impl Share {
    /// 0 %.
    pub const ZERO: Self = Self(0);
    /// 100 %.
    pub const ONE: Self = Self(Self::SCALE);
    /// Parts in the whole.
    pub const SCALE: u32 = 1_000_000;

    /// Share from parts per million; an error above 100 %.
    pub fn from_ppm(ppm: u32) -> Result<Self, CoreError> {
        if ppm > Self::SCALE {
            return Err(CoreError::OutOfRange("share above 100 %"));
        }
        Ok(Self(ppm))
    }

    /// Parts per million.
    #[must_use]
    pub const fn ppm(self) -> u32 {
        self.0
    }

    /// `true` for 0 %.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// This share of `amount`, rounded down.
    pub fn of(self, amount: Amount) -> Result<Amount, ArithmeticError> {
        mul_div(amount.cents(), u64::from(self.0), u64::from(Self::SCALE)).map(Amount)
    }
}

/// A multiplier in parts per million (1 000 000 = × 1), without an upper
/// limit below that of its integer: a group weight (× 1, × 2 …) or the
/// backing target (100 % = × 1) of the payout schedule (ADR 0036).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct Factor(u32);

impl Factor {
    /// × 0.
    pub const ZERO: Self = Self(0);
    /// × 1.
    pub const ONE: Self = Self(Self::SCALE);
    /// Parts in one.
    pub const SCALE: u32 = 1_000_000;

    /// Factor from parts per million.
    #[must_use]
    pub const fn from_ppm(ppm: u32) -> Self {
        Self(ppm)
    }

    /// Parts per million.
    #[must_use]
    pub const fn ppm(self) -> u32 {
        self.0
    }

    /// `true` for × 0.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }
}

/// Years of age after the group weight of the payout schedule, in
/// millionths of a year (ADR 0036): a person of working age with weight 1
/// counts 18 000 000, the sum over all members is the total age weight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct WeightedYears(u64);

impl WeightedYears {
    /// Nothing.
    pub const ZERO: Self = Self(0);
    /// Millionths in one weighted year.
    pub const SCALE: u64 = 1_000_000;

    /// From millionths of a weighted year.
    #[must_use]
    pub const fn from_millionths(millionths: u64) -> Self {
        Self(millionths)
    }

    /// From whole weighted years.
    pub fn from_years(years: u64) -> Result<Self, ArithmeticError> {
        years
            .checked_mul(Self::SCALE)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Millionths of a weighted year.
    #[must_use]
    pub const fn millionths(self) -> u64 {
        self.0
    }

    /// `true` for nothing.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Sum, or an error on overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }

    /// Difference, or an error if `rhs` is larger.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ArithmeticError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(ArithmeticError::Underflow)
    }

    /// `count` times this weight.
    pub fn times(self, count: u64) -> Result<Self, ArithmeticError> {
        self.0
            .checked_mul(count)
            .map(Self)
            .ok_or(ArithmeticError::Overflow)
    }
}

/// Opaque account identifier (32 bytes).
///
/// Fits a chain public key; a Taler adapter maps it to a bank user name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct AccountId(pub [u8; 32]);

/// Opaque identifier of one unique human being (32 bytes).
///
/// Produced by the identity adapter (for example a salted hash); the core
/// never sees names, documents or birth dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct PersonId(pub [u8; 32]);

/// Identifier of one ledger operation: account plus a per-account sequence
/// number. Ledgers must apply an operation at most once per `OpId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct OpId {
    /// Account whose state change produced the operation.
    pub account: AccountId,
    /// Sequence number, taken from `AccountState::next_op_seq`.
    pub seq: u64,
}

/// Stable identifier of one step of the incentive ladder. Stable so that
/// steps can be inserted later without renumbering accounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct TierId(pub u16);

/// Version number of a parameter set; strictly increasing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct ParamsVersion(pub u32);

/// ISO 3166-1 alpha-2 country code in upper-case ASCII, for example `*b"BI"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
pub struct CountryCode(pub [u8; 2]);
