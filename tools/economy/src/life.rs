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

//! The life of a simulated world: day after day people join, are verified,
//! fetch their payouts, buy, sell, give, have children and die – on any
//! ledger ([`Host`]).
//!
//! The simulation keeps books of its own beside the ledger: what every
//! payout must be, by the words of rule 4 (step × years of age, at most the
//! yearly cap; the welcome gift once), and what each death burns. A ledger
//! that creates or loses one cent more or less stops the run
//! ([`Economy::day`]).

use capita_core::escrow::{Delivery, Step, Verdict};
use capita_core::issuance::dose::UseCounts;
use capita_core::types::{Amount, Date, Timestamp};

use crate::host::{Host, Who, DAY};
use crate::people::{age_of_new, born, dying, Dice, Kind, Plot, World};

/// The first day of every simulation: 1 January 2027.
pub const START: u32 = 20_819;

/// What the simulation knows of one member.
#[derive(Clone, Copy, Debug)]
struct Person {
    kind: Kind,
    born: Date,
    /// What this person would like to spend in a year, in cents.
    wants: u64,
    /// Verified until this day (days since 1970).
    until: u32,
    /// Birthdays up to and including this day are paid or lost.
    paid_to: u32,
    /// The welcome gift waits; it is worth this many cents.
    gift: u64,
    /// Fetched before this day: nothing (the new-member hold).
    from: u32,
    /// Who leads the account of a child.
    parent: Option<Who>,
    /// Gone.
    dead: bool,
    /// Capita parked by a plotter.
    parked: u64,
    /// The last yearly payout, and whether this member paid anybody since.
    last: u64,
    spent: bool,
    /// The welcome gift was fetched.
    fetched: bool,
    /// Years of life before the first check, how many of them were paid, and
    /// the day from which the wait for the next one counts.
    lived: u16,
    past: u16,
    past_from: u32,
}

/// What happens to a member on a day.
#[derive(Clone, Copy, Debug)]
enum Plan {
    /// The first payout after the new-member hold.
    First(Who),
    /// The yearly check, and the payout with it.
    Birthday(Who),
    /// The past still flows in: a payout between two birthdays.
    Past(Who),
    /// A shopping trip.
    Shop(Who),
    /// A purchase goes on: sent, then received.
    Deliver(u64),
    Receive(u64),
    /// The word of the decider.
    Decide(u64),
    /// Death. The relatives report it, or nobody does.
    Death(Who),
    /// A plotter's Capita come back.
    Return(Who, Who),
}

/// Why a run stopped: a finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken(pub String);

/// Sums of a year, in cents and counts: the simulation's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Year {
    /// Created by payouts and welcome gifts.
    pub issued: u128,
    /// Burnt with the accounts of the dead.
    pub burnt: u128,
    /// Spent on goods and gifts.
    pub spent: u128,
    /// What people wanted to buy and could not pay.
    pub missed: u128,
    /// Payouts fetched.
    pub payouts: u64,
    /// Payments and purchases.
    pub trips: u64,
    /// Another way to look at the use, for comparison: each member once, in
    /// the moment the next payout arrives – what is left of the last one
    /// after a whole year.
    pub after_a_year: UseCounts,
}

/// What rule 4 says in words, for the books the ledger is compared with. A
/// second reading on purpose, not taken from the code of the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Books {
    /// The yearly cap of a person whose residence is unknown, in cents.
    pub cap: u64,
    /// The welcome gift, in cents.
    pub seed: u64,
    /// Whether 18 to 64 counts as 18 years (`issuance.dose.working_age_lid`).
    pub lid: bool,
    /// From 65 on a payout is worth this much, in percent
    /// (`issuance.dose.elderly_factor`).
    pub elderly: u64,
    /// Every year of life pays once (ADR 0120): no welcome gift, one past
    /// year comes every so many days (0: none does). `None`: switched off.
    pub years: Option<u32>,
}

impl Books {
    /// What a birthday at `age` pays while a year of age is paid `step`.
    fn birthday(&self, age: u16, step: u64) -> u64 {
        let years = match age {
            18..=64 if self.lid => 1_800,
            65.. => u64::from(age) * self.elderly,
            _ => u64::from(age) * 100,
        };
        (step * years / 100).min(self.cap)
    }
}

/// A running world.
pub struct Economy<H: Host> {
    /// The ledger.
    pub host: H,
    world: World,
    dice: Dice,
    people: Vec<Person>,
    makers: Vec<Who>,
    boss: Option<Who>,
    bank: Option<Who>,
    today: u32,
    agenda: Vec<Vec<Plan>>,
    /// The sums since the last [`Economy::take_year`].
    year: Year,
    /// Own books: all Capita that must exist, in cents.
    must_exist: u128,
    orders: u64,
    books: Books,
}

/// Days a plan can lie ahead.
const AGENDA: usize = 800;
/// Shopping trips a year.
const TRIPS: u32 = 10;

impl<H: Host> Economy<H> {
    /// An empty world on `host`; `books`: what the ledger is compared with.
    pub fn new(host: H, world: World, books: Books) -> Self {
        Self {
            host,
            world,
            dice: Dice::new(world.seed),
            people: Vec::new(),
            makers: Vec::new(),
            boss: None,
            bank: None,
            today: START,
            agenda: vec![Vec::new(); AGENDA],
            year: Year::default(),
            must_exist: 0,
            orders: 0,
            books,
        }
    }

    /// The day that comes next, days since 1970-01-01.
    #[must_use]
    pub const fn today(&self) -> u32 {
        self.today
    }

    /// How many people ever joined or were born.
    #[must_use]
    pub fn people(&self) -> usize {
        self.people.len()
    }

    /// The sums since the last call.
    pub fn take_year(&mut self) -> Year {
        core::mem::take(&mut self.year)
    }

    /// All Capita that must exist by the simulation's own books, in cents.
    #[must_use]
    pub const fn must_exist(&self) -> u128 {
        self.must_exist
    }

    fn now(&self) -> Timestamp {
        Timestamp::from_secs(u64::from(self.today) * DAY + 3_600)
    }

    fn plan(&mut self, in_days: u32, what: Plan) {
        let day = (self.today + in_days.clamp(1, 790)) as usize % AGENDA;
        self.agenda[day].push(what);
    }

    /// Lives one day and compares the books.
    pub fn day(&mut self) -> Result<(), Broken> {
        let now = self.now();
        let date = Date::from_day_number(self.today).map_err(|e| Broken(format!("{e:?}")))?;
        self.host.at(now).map_err(|e| self.broken("the day", &e))?;
        for _ in 0..self.world.joining(self.today - START) {
            let age = age_of_new(&mut self.dice);
            let kind = self.world.kind(&mut self.dice);
            let birth = born(&mut self.dice, date, age);
            let parent = (age < 14).then(|| self.somebody()).flatten();
            self.join(kind, birth, parent)?;
        }
        // 17 births a year on 1 000 members.
        let count = u32::try_from(self.people.len()).unwrap_or(u32::MAX);
        let chances = count.saturating_mul(17);
        let births = chances / 365_000 + u32::from(self.dice.below(365_000) < chances % 365_000);
        for _ in 0..births {
            let parent = self.somebody();
            self.join(Kind::Buyer, date, parent)?;
        }
        for plan in core::mem::take(&mut self.agenda[self.today as usize % AGENDA]) {
            self.live(plan, date)?;
        }
        if (date.month(), date.day()) == (12, 31) {
            self.plot()?;
        }
        let supply = self.host.figures().supply;
        if supply != self.must_exist {
            return Err(Broken(format!(
                "day {}: {supply} cents exist, by the rules it must be {}",
                self.today, self.must_exist
            )));
        }
        if (self.today - START) % 30 == 29 {
            self.recount()?;
        }
        self.today += 1;
        Ok(())
    }

    /// Adds up every wallet: together they hold what must exist.
    fn recount(&self) -> Result<(), Broken> {
        let mut sum = 0i128;
        for i in 0..self.people.len() {
            let who = Who::try_from(i).map_err(|e| self.broken("too many", &e))?;
            sum += i128::from(self.host.balance(who).0);
        }
        if i128::try_from(self.must_exist) == Ok(sum) {
            return Ok(());
        }
        Err(Broken(format!(
            "day {}: the wallets hold {sum} cents, by the rules it must be {}",
            self.today, self.must_exist
        )))
    }

    fn broken(&self, what: &str, why: &dyn core::fmt::Debug) -> Broken {
        Broken(format!("day {}: {what}: {why:?}", self.today))
    }

    /// A living grown-up, found by at most eight throws.
    fn somebody(&mut self) -> Option<Who> {
        let count = u32::try_from(self.people.len()).ok()?;
        (0..8).map(|_| self.dice.below(count)).find(|w| {
            self.people
                .get(*w as usize)
                .is_some_and(|p| !p.dead && p.parent.is_none())
        })
    }

    fn join(&mut self, kind: Kind, birth: Date, parent: Option<Who>) -> Result<(), Broken> {
        let who = Who::try_from(self.people.len()).map_err(|e| self.broken("too many", &e))?;
        let wants = self.dice.around(self.world.wants);
        let wants = match kind {
            Kind::Maker => wants * 3,
            Kind::Saver => 100,
            _ if parent.is_some() => wants / 2,
            _ => wants,
        };
        let (until, day) = self.valid_until(birth);
        self.host.open(who).map_err(|e| self.broken("open", &e))?;
        self.host
            .verify(who, birth, until)
            .map_err(|e| self.broken("first check", &e))?;
        let paid = self.paid_today();
        let date = Date::from_day_number(self.today).unwrap_or(birth);
        self.people.push(Person {
            kind,
            born: birth,
            wants,
            until: day,
            paid_to: self.today,
            gift: match self.books.years {
                Some(_) => 0,
                None => self.books.seed.max(paid),
            },
            from: self.today + 7,
            parent,
            dead: false,
            parked: 0,
            last: 0,
            spent: false,
            fetched: false,
            lived: birth.age_on(date),
            past: 0,
            past_from: self.today,
        });
        match kind {
            Kind::Maker => self.makers.push(who),
            Kind::Funnel if self.boss.is_none() => self.boss = Some(who),
            Kind::Plotter if self.bank.is_none() => self.bank = Some(who),
            _ => {}
        }
        let wait = 7 + self.dice.below(14);
        self.plan(wait, Plan::First(who));
        if self.past_flows(who).is_some() {
            self.plan(30, Plan::Past(who));
        }
        self.next_birthday(who);
        Ok(())
    }

    /// What one year of age is paid today, in cents.
    fn paid_today(&self) -> u64 {
        Date::from_day_number(self.today)
            .ok()
            .and_then(|d| self.host.paid_on(d))
            .map_or(0, |a| a.cents())
    }

    /// A check holds until the day after the next birthday that is at least
    /// 90 days away (`identity.claim_min`).
    fn valid_until(&self, birth: Date) -> (Timestamp, u32) {
        let mut day = self.today + 90;
        for _ in 0..367 {
            let date = Date::from_day_number(day).unwrap_or(birth);
            if birth.birthday(date.year().saturating_sub(birth.year())) == Some(date) {
                break;
            }
            day += 1;
        }
        let until = Timestamp::from_secs(u64::from(day + 1) * DAY);
        (until, day + 1)
    }

    /// Plans the next yearly check: on the birthday or a few days later,
    /// sleepers months later. And whether the person lives to see it.
    fn next_birthday(&mut self, who: Who) {
        let p = self.people[who as usize];
        let days = self.dice.below(10);
        let late = match p.kind {
            Kind::Sleeper => 90 + self.dice.below(300),
            Kind::Funnel => 0,
            _ if days < 6 => 0,
            _ => self.dice.below(25),
        };
        // `until` is the day after a birthday.
        let in_days = (p.until - 1).saturating_sub(self.today) + late;
        self.plan(in_days, Plan::Birthday(who));
        let date = Date::from_day_number(self.today).unwrap_or(p.born);
        if self.dice.below(100_000) < dying(p.born.age_on(date)) {
            let day = 1 + self.dice.below(365);
            self.plan(day, Plan::Death(who));
        }
    }

    fn live(&mut self, plan: Plan, date: Date) -> Result<(), Broken> {
        match plan {
            Plan::First(who) => {
                if self.alive(who) {
                    self.fetch(who)?;
                    if self.people[who as usize].kind != Kind::Funnel {
                        let wait = 1 + self.dice.below(36);
                        self.plan(wait, Plan::Shop(who));
                    }
                }
            }
            Plan::Past(who) => {
                if self.alive(who) {
                    self.fetch(who)?;
                    if self.past_flows(who).is_some() {
                        self.plan(30, Plan::Past(who));
                    }
                }
            }
            Plan::Birthday(who) => {
                if self.alive(who) {
                    self.birthday(who)?;
                }
            }
            Plan::Shop(who) => {
                if self.alive(who) {
                    self.shop(who, date)?;
                }
            }
            Plan::Deliver(sale) => {
                if self.host.step(sale, Step::Send).is_ok() {
                    let days = 1 + self.dice.below(12);
                    self.plan(days, Plan::Receive(sale));
                }
            }
            Plan::Receive(sale) => {
                // Two of three confirm, one in fifty complains, the others
                // let the time run out.
                let at = self.dice.below(100);
                if at < 65 {
                    let _ = self.host.step(sale, Step::Confirm);
                } else if at < 67 && self.host.step(sale, Step::Complain).is_ok() {
                    let days = 5 + self.dice.below(80);
                    self.plan(days, Plan::Decide(sale));
                }
            }
            Plan::Decide(sale) => {
                let verdict = if self.dice.below(2) == 0 {
                    Verdict::Refund
                } else {
                    Verdict::Release
                };
                let _ = self.host.step(sale, Step::Decide(verdict));
            }
            Plan::Death(who) => {
                if self.alive(who) {
                    self.people[who as usize].dead = true;
                    // Half of the deaths are reported: the account is closed
                    // and its Capita burnt. The other wallets just stay.
                    if self.dice.below(2) == 0 {
                        let left = self.host.balance(who).0;
                        self.host.close(who).map_err(|e| self.broken("close", &e))?;
                        let left = u128::try_from(left).unwrap_or(0);
                        self.must_exist -= left;
                        self.year.burnt += left;
                    }
                }
            }
            Plan::Return(bank, who) => {
                let back = core::mem::take(&mut self.people[who as usize].parked);
                if back > 0 && self.alive(who) && self.alive(bank) {
                    let _ = self.host.pay(bank, who, back);
                }
            }
        }
        Ok(())
    }

    fn alive(&self, who: Who) -> bool {
        self.people.get(who as usize).is_some_and(|p| !p.dead)
    }

    /// The yearly check, then the payout.
    fn birthday(&mut self, who: Who) -> Result<(), Broken> {
        self.settle_books(who);
        let birth = self.people[who as usize].born;
        let (until, day) = self.valid_until(birth);
        self.host
            .verify(who, birth, until)
            .map_err(|e| self.broken("yearly check", &e))?;
        let p = &mut self.people[who as usize];
        if self.today >= p.until {
            // Without a check nothing came: the wait begins anew.
            p.past_from = self.today;
        }
        p.until = day;
        self.fetch(who)?;
        self.next_birthday(who);
        Ok(())
    }

    /// The simulation's own books: adds what the birthdays since the last
    /// time pay, by the words of rule 4, to the gift that waits.
    fn settle_books(&mut self, who: Who) {
        let p = self.people[who as usize];
        let Ok(from) = Date::from_day_number(p.paid_to) else {
            return;
        };
        for age in p.born.age_on(from) + 1.. {
            let Some((date, day)) = p
                .born
                .birthday(age)
                .and_then(|date| Some((date, date.day_number()?)))
                .filter(|(_, day)| *day <= self.today)
            else {
                break;
            };
            // Verified at the beginning of the birthday, or it is lost.
            if day > p.paid_to && day < p.until {
                let step = self.host.paid_on(date).map_or(0, |a| a.cents());
                self.people[who as usize].gift += self.books.birthday(age, step);
            }
        }
        self.people[who as usize].paid_to = self.today;
        // The years before the first check, one by one, while a check holds.
        while let Some(wait) = self.past_flows(who) {
            let p = self.people[who as usize];
            let day = p.past_from + wait;
            if day > self.today || day >= p.until {
                break;
            }
            let step = Date::from_day_number(day)
                .ok()
                .and_then(|date| self.host.paid_on(date))
                .map_or(0, |a| a.cents());
            let p = &mut self.people[who as usize];
            p.past += 1;
            p.past_from = day;
            p.gift += self.books.birthday(p.past, step);
        }
    }

    /// The days between two past years of `who`, if any is still to come.
    fn past_flows(&self, who: Who) -> Option<u32> {
        let p = self.people.get(who as usize)?;
        self.books
            .years
            .filter(|wait| *wait > 0 && p.past < p.lived)
    }

    /// Fetches what is due and compares it with the books.
    fn fetch(&mut self, who: Who) -> Result<(), Broken> {
        let p = self.people[who as usize];
        if self.today < p.from {
            return Ok(());
        }
        self.settle_books(who);
        let due = core::mem::take(&mut self.people[who as usize].gift);
        let before = self.host.balance(who).0;
        self.host.claim(who).map_err(|e| self.broken("claim", &e))?;
        let got = self.host.balance(who).0 - before;
        if i128::from(got) != i128::from(due) {
            return Err(Broken(format!(
                "day {}: member {who}, born {:?}, got {got} cents, by rule 4 it must be {due}",
                self.today, p.born
            )));
        }
        self.must_exist += u128::from(due);
        self.year.issued += u128::from(due);
        self.year.payouts += 1;
        self.look_back(who, p.last, before);
        self.people[who as usize].last = if p.fetched { due } else { 0 };
        self.people[who as usize].spent = false;
        self.people[who as usize].fetched = true;
        if let (Kind::Funnel, Some(boss)) = (p.kind, self.boss) {
            if boss != who && due > 0 && self.alive(boss) {
                let _ = self.host.pay(who, boss, due);
            }
        }
        Ok(())
    }

    /// Counts what is left of the last payout, `last` cents, when the next
    /// one arrives.
    fn look_back(&mut self, who: Who, last: u64, balance: i64) {
        if last == 0 {
            return;
        }
        let p = self.people[who as usize];
        let mut left = u64::try_from(balance).unwrap_or(0);
        let mut buyer = p.spent;
        // Measured this way, a plotter hands the Capita over on the evening
        // before the own birthday.
        if p.kind == Kind::Plotter && self.world.plot == Plot::Empty {
            (left, buyer) = (0, true);
        }
        let one = UseCounts {
            members: 1,
            paid: Amount::from_cents(last),
            unspent: Amount::from_cents(left.min(last)),
            buyers: u32::from(buyer),
            empty: u32::from(buyer && left * 10 < last),
        };
        if let Ok(sum) = self.year.after_a_year.plus(one) {
            self.year.after_a_year = sum;
        }
    }

    /// A shopping trip: a tenth of the yearly wants, as far as the wallet
    /// goes. Savers give one Capita a year.
    fn shop(&mut self, who: Who, date: Date) -> Result<(), Broken> {
        let p = self.people[who as usize];
        // A child grows up: at 14 it leads its own account.
        if p.parent.is_some() && p.born.age_on(date) >= 14 {
            self.people[who as usize].parent = None;
            self.people[who as usize].wants = p.wants * 2;
        }
        let (trips, price) = match p.kind {
            Kind::Saver => (1, p.wants),
            _ => (TRIPS, self.dice.around(p.wants / u64::from(TRIPS))),
        };
        let season = if date.month() == 12 {
            self.world.december.max(1)
        } else {
            100
        };
        // Twice as busy = trips twice as close to each other.
        let gap = 365 * 100 / trips / season;
        let wait = 1 + self.dice.below(gap * 2);
        // A trip planned beyond the first of December comes earlier in a
        // busy December.
        self.plan(wait, Plan::Shop(who));
        if p.kind == Kind::Plotter && self.world.plot == Plot::Full {
            return Ok(());
        }
        let (balance, held) = self.host.balance(who);
        let free = u64::try_from(balance).unwrap_or(0).saturating_sub(held);
        let price = price.max(1);
        let pays = price.min(free);
        self.year.missed += u128::from(price - pays);
        // Nobody bothers for less than a tenth of the price.
        if pays * 10 < price {
            self.year.missed += u128::from(pays);
            return Ok(());
        }
        let Some(to) = self.seller(who) else {
            return Ok(());
        };
        let done = if self.dice.one_in_thousand(self.world.escrow) {
            self.orders += 1;
            let delivery = match self.dice.below(3) {
                0 => Delivery::Digital,
                1 => Delivery::PickUp,
                _ => Delivery::Shipping,
            };
            match self.host.buy(who, to, self.orders, pays, delivery) {
                Ok(sale) => {
                    let days = 1 + self.dice.below(6);
                    match delivery {
                        Delivery::PickUp => self.plan(days, Plan::Receive(sale)),
                        _ if self.dice.below(20) == 0 => {} // never sent
                        _ => self.plan(days, Plan::Deliver(sale)),
                    }
                    true
                }
                Err(_) => false,
            }
        } else {
            self.host.pay(who, to, pays).is_ok()
        };
        if done {
            self.people[who as usize].spent = true;
            self.year.spent += u128::from(pays);
            self.year.trips += 1;
        }
        Ok(())
    }

    /// Where somebody shops: mostly at makers, a few of them big; one trip
    /// in ten is a gift or a purchase among neighbours.
    fn seller(&mut self, who: Who) -> Option<Who> {
        let to = if self.makers.is_empty() || self.dice.below(10) == 0 {
            self.somebody()?
        } else {
            let count = u32::try_from(self.makers.len()).ok()?;
            // The smaller of two throws: the first makers sell more.
            let at = self.dice.below(count).min(self.dice.below(count));
            self.makers.get(at as usize).copied()?
        };
        (to != who && self.alive(to)).then_some(to)
    }

    /// The evening before the step date: the plotters empty their wallets.
    fn plot(&mut self) -> Result<(), Broken> {
        let (Plot::Empty, Some(bank)) = (self.world.plot, self.bank) else {
            return Ok(());
        };
        for i in 0..self.people.len() {
            let p = self.people[i];
            if p.kind != Kind::Plotter || p.dead {
                continue;
            }
            let who = Who::try_from(i).map_err(|e| self.broken("too many", &e))?;
            let (balance, held) = self.host.balance(who);
            let free = u64::try_from(balance).unwrap_or(0).saturating_sub(held);
            if who != bank && free > 0 && self.host.pay(who, bank, free).is_ok() {
                self.people[i].parked = free;
                self.plan(2, Plan::Return(bank, who));
            }
        }
        Ok(())
    }

    /// Lives `days` days.
    pub fn live_days(&mut self, days: u32) -> Result<(), Broken> {
        (0..days).try_for_each(|_| self.day())
    }

    /// What the living buyers would like to spend in a year, divided by what
    /// step 1 pays them, in percent.
    #[must_use]
    pub fn need_percent(&self) -> u64 {
        let Ok(today) = Date::from_day_number(self.today) else {
            return 0;
        };
        let (mut wants, mut pays) = (0u64, 0u64);
        for p in self.people.iter().filter(|p| !p.dead) {
            if matches!(p.kind, Kind::Buyer | Kind::Plotter) {
                wants += p.wants;
                pays += self.books.birthday(p.born.age_on(today), 100);
            }
        }
        wants * 100 / pays.max(1)
    }

    /// Members who are alive and whose yearly check holds today.
    #[must_use]
    pub fn verified_and_alive(&self) -> usize {
        self.people
            .iter()
            .filter(|p| !p.dead && p.until > self.today && p.from <= self.today)
            .count()
    }
}
