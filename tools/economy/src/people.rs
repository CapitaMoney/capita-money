// Capita Money – economy simulator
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

//! The simulated people: who they are, what they would like to spend and
//! how a world of them grows. Nothing here is a rule; every number is a
//! named guess ([`World`]).

use capita_core::types::Date;

/// Random numbers that are the same on every computer for the same seed
/// (SplitMix64).
#[derive(Clone, Debug)]
pub struct Dice(u64);

impl Dice {
    /// From a seed.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub fn throw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `end`; 0 for 0.
    pub fn below(&mut self, end: u32) -> u32 {
        u32::try_from(((self.throw() >> 32) * u64::from(end)) >> 32).unwrap_or(0)
    }

    /// `true` in `per_mille` of 1 000 throws.
    pub fn one_in_thousand(&mut self, per_mille: u32) -> bool {
        self.below(1_000) < per_mille
    }

    /// Around `middle`, spread like incomes and appetites are: half of the
    /// throws between about 0.6 and 1.7 times the middle, few far above.
    pub fn around(&mut self, middle: u64) -> u64 {
        // The product of 6 factors 0.6 … 1.4 is close to log-normal.
        let mut value = middle * 1_000;
        for _ in 0..6 {
            value = value * u64::from(620 + self.below(841)) / 1_000;
        }
        value / 1_000
    }
}

/// How a member treats Capita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Spends what the own wants ask for, as long as the wallet lasts.
    Buyer,
    /// Fetches the payouts and hardly touches them: one small gift a year.
    Saver,
    /// Sells: receives what the others spend, spends part of it again.
    Maker,
    /// Verified, but fetches the payout months late, if at all.
    Sleeper,
    /// A fake or bought account: passes every payout on to one receiver at
    /// once.
    Funnel,
    /// Acts with a group that wants the step to rise ([`Plot::Empty`]) or
    /// to stay ([`Plot::Full`]); lives like a buyer otherwise.
    Plotter,
}

/// What a group of members does together to move the ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plot {
    /// Nothing.
    None,
    /// On the evening before the step date all hand their Capita to one of
    /// them, and get them back two days later: their wallets look empty.
    Empty,
    /// Nobody of the group spends anything, year after year: their wallets
    /// look unused.
    Full,
}

/// How a world grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    /// Everybody joins within the first year.
    Flat,
    /// A fifth in the first year, then the same number every year.
    Steady,
    /// A fifth in the first years; in year 5 the other four fifths come
    /// within three months.
    Wave,
}

/// One world to try the rules on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct World {
    /// Members who join by themselves (children born meanwhile come on
    /// top).
    pub people: u32,
    /// Years to run.
    pub years: u32,
    /// How they come.
    pub growth: Growth,
    /// What a grown-up would like to spend in a year, in cents: the middle
    /// of the spread. Children: half.
    pub wants: u64,
    /// Out of 1 000 members: savers.
    pub savers: u32,
    /// Makers.
    pub makers: u32,
    /// Sleepers.
    pub sleepers: u32,
    /// Fake or bought accounts.
    pub funnels: u32,
    /// Members of the group behind [`World::plot`].
    pub plotters: u32,
    /// What that group does.
    pub plot: Plot,
    /// How many times as much is spent in December as in another month, in
    /// percent (100 = no season).
    pub december: u32,
    /// Out of 1 000 purchases: those held by the market until the goods are
    /// there. The rest is paid from hand to hand.
    pub escrow: u32,
    /// The seed of the dice.
    pub seed: u64,
}

impl World {
    /// The middle world: 10 000 people over 15 years, steady growth, a
    /// quarter savers, one in twenty sells, December twice as busy.
    #[must_use]
    pub const fn middle() -> Self {
        Self {
            people: 10_000,
            years: 15,
            growth: Growth::Steady,
            wants: 6_000,
            savers: 250,
            makers: 50,
            sleepers: 50,
            funnels: 0,
            plotters: 0,
            plot: Plot::None,
            december: 200,
            escrow: 300,
            seed: 1,
        }
    }

    /// The kind of a new member.
    pub fn kind(&self, dice: &mut Dice) -> Kind {
        let mut at = dice.below(1_000);
        for (share, kind) in [
            (self.savers, Kind::Saver),
            (self.makers, Kind::Maker),
            (self.sleepers, Kind::Sleeper),
            (self.funnels, Kind::Funnel),
            (self.plotters, Kind::Plotter),
        ] {
            if at < share {
                return kind;
            }
            at -= share;
        }
        Kind::Buyer
    }

    /// How many people join on day `day` of the simulation.
    #[must_use]
    pub fn joining(&self, day: u32) -> u32 {
        let spread = |people: u32, from: u32, days: u32| {
            if day < from || day >= from + days {
                return 0;
            }
            let upto = |d: u32| {
                u32::try_from(u64::from(people) * u64::from(d) / u64::from(days)).unwrap_or(0)
            };
            upto(day - from + 1) - upto(day - from)
        };
        let first = self.people / 5;
        let rest = self.people - first;
        match self.growth {
            Growth::Flat => spread(self.people, 0, 330),
            Growth::Steady => {
                spread(first, 0, 330) + spread(rest, 330, (self.years * 365).max(660) - 330)
            }
            Growth::Wave => spread(first, 0, 330) + spread(rest, 4 * 365, 90),
        }
    }
}

/// The age of somebody who joins: 15 % children (their parents join them),
/// 73 % of working age, 12 % older; world population, a little older (UN WPP
/// 2024, rounded).
pub fn age_of_new(dice: &mut Dice) -> u16 {
    let at = dice.below(100);
    let age = if at < 15 {
        dice.below(18)
    } else if at < 88 {
        18 + dice.below(47)
    } else {
        // Fewer the older: the smaller of two throws.
        65 + dice.below(28).min(dice.below(28))
    };
    u16::try_from(age).unwrap_or(18)
}

/// Out of 100 000 people of `age`: how many die within a year. Doubles
/// every eight years from 100 at 32 (about the world's life tables).
#[must_use]
pub fn dying(age: u16) -> u32 {
    let doublings = u32::from(age.saturating_sub(32)) / 8;
    let rest = u32::from(age.saturating_sub(32)) % 8;
    let base = 100u32 << doublings.min(10);
    (base + base * rest / 8).min(60_000)
}

/// A date of birth of somebody aged `age` on `today`, on a random day of
/// the year.
pub fn born(dice: &mut Dice, today: Date, age: u16) -> Date {
    let day = today
        .day_number()
        .and_then(|d| Date::from_day_number(d.saturating_sub(dice.below(365))).ok())
        .unwrap_or(today);
    let year = day.year().saturating_sub(age);
    Date::new(year, day.month(), day.day())
        .or_else(|_| Date::new(year, 3, 1))
        .unwrap_or(day)
}
