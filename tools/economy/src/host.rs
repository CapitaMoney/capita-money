// Capita Money – rule check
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

//! The ledger a simulated economy runs on: the calls a member can make and
//! the figures it answers with ([`Host`]), and one such ledger in memory
//! ([`Memory`]).
//!
//! [`Memory`] is what `pallet-capita` and `pallet-capita-market` are on the
//! chain: it stores, counts and closes the days; what a claim, a payment or
//! a purchase does, `capita-core` says – the same functions the chain calls.
//! That the two hosts count alike is tested in the runtime
//! (`runtime/src/economy.rs`): the same economy runs on both.

use std::collections::BTreeMap;
use std::rc::Rc;

use capita_core::account::{AccountState, AccountStatus};
use capita_core::attributes::{Attestation, VerificationLevel};
use capita_core::errors::CoreError;
use capita_core::escrow::{Delivery, EscrowRules, Purchase, Stage, Step};
use capita_core::issuance::dose::{self, DoseStep, Signal, UseCounts, UseRecord};
use capita_core::issuance::schedule::{live_numbers, DayCounts, LiveNumbers};
use capita_core::issuance::{level_at, plan_claim};
use capita_core::lifecycle::{plan_attest, plan_open, plan_set_status};
use capita_core::loans::plan_payment;
use capita_core::params::{in_force_at, Params};
use capita_core::plan::Plan;
use capita_core::ports::{LedgerOp, PayoutDays};
use capita_core::totals::Totals;
use capita_core::types::{AccountId, Amount, Balance, Date, PersonId, Timestamp, WeightedYears};

/// A member of the simulation: the number of the account.
pub type Who = u32;

/// Seconds of a day.
pub const DAY: u64 = 86_400;

/// What the chain counts, read back: must be the same on every host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Figures {
    /// The numbers of the last closed day.
    pub numbers: LiveNumbers,
    /// The public totals: sums over all events.
    pub totals: Totals,
    /// Capita in existence, in cents.
    pub supply: u128,
    /// Verified members now.
    pub members: u64,
    /// Accounts expected to become members.
    pub expected: u64,
    /// What the members of the window do with their payouts.
    pub used: UseCounts,
}

/// What the age ladder decided on a step date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// The day, days since 1970-01-01.
    pub day: u32,
    /// What the signals were read from.
    pub used: UseCounts,
    /// What they say.
    pub signal: Signal,
    /// The step from that day on.
    pub step: Amount,
}

/// The ledger as the simulated members use it. Every call either happens as
/// a whole or not at all.
pub trait Host {
    /// Why a call was refused.
    type Error: core::fmt::Debug;

    /// The clock reaches `now`: days close, and what is due in the market is
    /// settled.
    fn at(&mut self, now: Timestamp) -> Result<(), Self::Error>;
    /// A new account.
    fn open(&mut self, who: Who) -> Result<(), Self::Error>;
    /// An identity service states that `who` is a verified person born on
    /// `born`, until `until`.
    fn verify(&mut self, who: Who, born: Date, until: Timestamp) -> Result<(), Self::Error>;
    /// `who` fetches what is due.
    fn claim(&mut self, who: Who) -> Result<(), Self::Error>;
    /// `from` pays `to`.
    fn pay(&mut self, from: Who, to: Who, cents: u64) -> Result<(), Self::Error>;
    /// `buyer` buys from `seller`: the price is held. Answers the number of
    /// the sale.
    fn buy(
        &mut self,
        buyer: Who,
        seller: Who,
        order: u64,
        cents: u64,
        delivery: Delivery,
    ) -> Result<u64, Self::Error>;
    /// A step of a sale: by its buyer, its seller or – for a verdict – the
    /// decider.
    fn step(&mut self, sale: u64, step: Step) -> Result<(), Self::Error>;
    /// The account ends for good (a death).
    fn close(&mut self, who: Who) -> Result<(), Self::Error>;
    /// The balance of `who` in cents, and what of it is held for purchases.
    fn balance(&self, who: Who) -> (i64, u64);
    /// What one year of age is paid on `day`.
    fn paid_on(&self, day: Date) -> Option<Amount>;
    /// What the ledger counts.
    fn figures(&self) -> Figures;
    /// Every invariant of the ledger, recounted from scratch.
    fn audit(&self) -> Result<(), String>;
}

/// The account number of a member.
#[must_use]
pub fn account(who: Who) -> AccountId {
    let mut id = [0x51; 32];
    id[..4].copy_from_slice(&who.to_le_bytes());
    AccountId(id)
}

/// The member with an account number of [`account`].
#[must_use]
pub fn who(id: &AccountId) -> Who {
    Who::from_le_bytes([id.0[0], id.0[1], id.0[2], id.0[3]])
}

/// What an identity service states about `who`, who showed a document: an age
/// without one counts only up to a lid (`issuance.unproven_age`).
#[must_use]
pub fn attestation(who: Who, born: Date, now: Timestamp, until: Timestamp) -> Attestation {
    Attestation {
        person: PersonId(account(who).0),
        replaces: None,
        level: VerificationLevel(2),
        residence: None,
        born: Some(born),
        attributes: Vec::new(),
        issued_at: now,
        expires_at: Some(until),
    }
}

/// The record of closed days.
#[derive(Default)]
struct Days {
    first: u32,
    paid: Vec<Amount>,
}

impl PayoutDays for Days {
    fn paid_on(&self, day: Date) -> Option<Amount> {
        let at = day.day_number()?.checked_sub(self.first)?;
        self.paid.get(at as usize).copied()
    }
}

/// Everything about one account.
struct Entry {
    state: AccountState,
    balance: Balance,
    held: u64,
    used: Option<UseRecord>,
    /// Counted now, with this date of birth.
    member: Option<Date>,
    /// Ever counted: no longer an expected new member.
    known: bool,
}

/// The ledger in memory.
pub struct Memory {
    rules: Rc<Vec<Params>>,
    escrow: EscrowRules,
    now: Timestamp,
    closed: Option<u32>,
    days: Days,
    accounts: Vec<Entry>,
    supply: u128,
    totals: Totals,
    /// Members by birthday (month, day) and year of birth.
    cohorts: BTreeMap<(u8, u8), BTreeMap<u16, u32>>,
    by_age: BTreeMap<u16, u32>,
    members: u64,
    /// The accounts whose verification ends by the beginning of a day.
    ends: BTreeMap<u32, Vec<Who>>,
    expected: u64,
    opened_on: BTreeMap<u32, u32>,
    baselines: Vec<Amount>,
    numbers: LiveNumbers,
    step: Option<DoseStep>,
    use_on: BTreeMap<u32, UseCounts>,
    decisions: Vec<Decision>,
    sales: BTreeMap<u64, Purchase>,
    /// Sales that could not be paid, and how often it was tried.
    unpaid: BTreeMap<u64, u8>,
    due: BTreeMap<u32, Vec<u64>>,
    next_sale: u64,
}

fn day_of(t: Timestamp) -> Result<u32, CoreError> {
    Date::of(t)?
        .day_number()
        .ok_or(CoreError::OutOfRange("time before 1970"))
}

impl Memory {
    /// An empty ledger under `rules`, with the times of a sale `escrow`.
    #[must_use]
    pub fn new(rules: Params, escrow: EscrowRules) -> Self {
        Self {
            rules: Rc::new(vec![rules]),
            escrow,
            now: Timestamp::from_secs(0),
            closed: None,
            days: Days::default(),
            accounts: Vec::new(),
            supply: 0,
            totals: Totals::default(),
            cohorts: BTreeMap::new(),
            by_age: BTreeMap::new(),
            members: 0,
            ends: BTreeMap::new(),
            expected: 0,
            opened_on: BTreeMap::new(),
            baselines: Vec::new(),
            numbers: LiveNumbers::default(),
            step: None,
            use_on: BTreeMap::new(),
            decisions: Vec::new(),
            sales: BTreeMap::new(),
            unpaid: BTreeMap::new(),
            due: BTreeMap::new(),
            next_sale: 0,
        }
    }

    /// What the ladder decided so far.
    #[must_use]
    pub fn decisions(&self) -> &[Decision] {
        &self.decisions
    }

    /// The step of the ladder now.
    #[must_use]
    pub fn dose_step(&self) -> Option<Amount> {
        self.step.map(|s| s.amount)
    }

    /// The sum over all balances, in cents: must be the supply.
    #[must_use]
    pub fn sum(&self) -> i128 {
        self.accounts
            .iter()
            .map(|e| i128::from(e.balance.cents()))
            .sum()
    }

    /// Everything ever minted less everything burnt, in cents.
    #[must_use]
    pub const fn supply(&self) -> u128 {
        self.supply
    }

    fn entry(&self, who: Who) -> Result<&Entry, CoreError> {
        self.accounts
            .get(who as usize)
            .ok_or(CoreError::InvalidState("no account"))
    }

    /// One day closes, as `pallet_capita::days` closes it. The market
    /// revenue is not counted (`market.count_sales` is off).
    fn close_day(&mut self, day: u32) -> Result<(), CoreError> {
        let date = Date::from_day_number(day)?;
        let start = date.start().ok_or(CoreError::OutOfRange("day"))?;
        let rules = in_force_at(&self.rules, start)?.issuance.clone();
        self.lapse_until(day)?;
        if let Some(old) = day.checked_sub(366) {
            let out = self.opened_on.remove(&old).unwrap_or(0);
            self.expected = self.expected.saturating_sub(u64::from(out));
        }
        self.age(date);
        let mut weight = WeightedYears::ZERO;
        for (age, count) in &self.by_age {
            weight = weight.checked_add(rules.weight_of_age(*age)?.times(u64::from(*count))?)?;
        }
        let dose_step = if rules.follows_ladder() {
            let mut step = self
                .step
                .unwrap_or_else(|| DoseStep::first(&rules.dose, day));
            if step.is_due(&rules.dose, date, day) {
                let used = self.window(day)?;
                let signal = dose::signal(&rules.dose, &used);
                step = step.after(&rules.dose, signal, day)?;
                self.decisions.push(Decision {
                    day,
                    used,
                    signal,
                    step: step.amount,
                });
            }
            self.step = Some(step);
            Some(step.amount)
        } else {
            None
        };
        let counts = DayCounts {
            verified_members: self.members,
            expected_new_members: self.expected,
            weight_of_verified_members: weight,
            market_revenue_last_365_days: Amount::ZERO,
            capita_in_circulation: Amount::from_cents(
                u64::try_from(self.supply).map_err(|_| CoreError::OutOfRange("supply"))?,
            ),
            dose_step,
        };
        let before = self.closed.map(|_| self.numbers.payout_ceiling);
        self.numbers = live_numbers(&rules, &counts, &self.baselines, before)?;
        if self.baselines.len() >= 1_000 {
            self.baselines.remove(0);
        }
        self.baselines.push(self.numbers.distribution_baseline);
        if self.closed.is_none() {
            self.days.first = day;
        }
        self.days.paid.push(self.numbers.paid_per_weighted_year());
        self.closed = Some(day);
        Ok(())
    }

    /// What the members whose last payout lies in the window before `day`
    /// do with it.
    fn window(&self, day: u32) -> Result<UseCounts, CoreError> {
        let window = u32::from(
            in_force_at(&self.rules, self.now)?
                .issuance
                .dose
                .window_days,
        );
        self.use_on
            .range(day.saturating_sub(window)..day)
            .try_fold(UseCounts::default(), |sum, (_, c)| sum.plus(*c))
    }

    /// Members whose birthday is `date` become a year older.
    fn age(&mut self, date: Date) {
        let mut keys = vec![(date.month(), date.day())];
        if (date.month(), date.day()) == (3, 1) && !date.in_leap_year() {
            keys.push((2, 29));
        }
        for key in keys {
            let Some(years) = self.cohorts.get(&key) else {
                continue;
            };
            for (year, count) in years {
                let age = date.year().saturating_sub(*year);
                if age == 0 {
                    continue;
                }
                *self.by_age.entry(age - 1).or_default() -= count;
                *self.by_age.entry(age).or_default() += count;
            }
        }
        self.by_age.retain(|_, n| *n > 0);
    }

    /// Counted while the verification holds, as `pallet_capita::days` does.
    fn count_member(&mut self, who: Who, born: Date) -> Result<(), CoreError> {
        let day = self.closed.ok_or(CoreError::DayNotClosed)?;
        let entry = &mut self.accounts[who as usize];
        let opened = (!entry.known).then_some(entry.state.opened_at);
        entry.known = true;
        let holds = level_at(&entry.state, self.now).0 > 0;
        if let (true, Some(end)) = (holds, entry.state.level_until) {
            self.ends.entry(first_day_after(end)).or_default().push(who);
        }
        if holds && entry.member.is_none() {
            entry.member = Some(born);
            let age = born.age_on(Date::from_day_number(day)?);
            *self
                .cohorts
                .entry((born.month(), born.day()))
                .or_default()
                .entry(born.year())
                .or_default() += 1;
            *self.by_age.entry(age).or_default() += 1;
            self.members += 1;
        }
        if let Some(opened) = opened {
            self.forget_opened(day_of(opened)?);
        }
        Ok(())
    }

    /// Whoever is not verified any more when `day` begins is not counted.
    fn lapse_until(&mut self, day: u32) -> Result<(), CoreError> {
        while let Some(entry) = self.ends.first_entry() {
            if *entry.key() > day {
                break;
            }
            for who in entry.remove() {
                let end = self.entry(who)?.state.level_until;
                // Verified again meanwhile: a later day notes the end.
                if end.is_some_and(|end| first_day_after(end) <= day) {
                    self.uncount_member(who)?;
                }
            }
        }
        Ok(())
    }

    fn uncount_member(&mut self, who: Who) -> Result<(), CoreError> {
        let Some(born) = self.accounts[who as usize].member.take() else {
            return Ok(());
        };
        let day = self.closed.ok_or(CoreError::DayNotClosed)?;
        let age = born.age_on(Date::from_day_number(day)?);
        if let Some(years) = self.cohorts.get_mut(&(born.month(), born.day())) {
            if let Some(n) = years.get_mut(&born.year()) {
                *n -= 1;
            }
            years.retain(|_, n| *n > 0);
        }
        if let Some(n) = self.by_age.get_mut(&age) {
            *n -= 1;
        }
        self.by_age.retain(|_, n| *n > 0);
        self.members -= 1;
        Ok(())
    }

    fn forget_opened(&mut self, day: u32) {
        if let Some(n) = self.opened_on.get_mut(&day) {
            *n -= 1;
            self.expected -= 1;
            if *n == 0 {
                self.opened_on.remove(&day);
            }
        }
    }

    fn recount(&mut self, who: Who, new: Option<UseRecord>) -> Result<(), CoreError> {
        let old = core::mem::replace(&mut self.accounts[who as usize].used, new);
        if let Some(old) = old {
            let sum = self.use_on.entry(old.day).or_default();
            *sum = sum.minus(old.counted)?;
        }
        if let Some(new) = new {
            let sum = self.use_on.entry(new.day).or_default();
            *sum = sum.plus(new.counted)?;
        }
        Ok(())
    }

    /// Carries out what a rule decided.
    fn apply(&mut self, plan: Plan) -> Result<(), CoreError> {
        let id = who(&plan.state.id);
        for op in &plan.ops {
            match *op {
                LedgerOp::Mint { to, amount, .. } => {
                    self.credit(who(&to), amount)?;
                    self.supply += u128::from(amount.cents());
                }
                LedgerOp::Burn { from, amount, .. } => {
                    self.debit(who(&from), amount)?;
                    self.supply -= u128::from(amount.cents());
                }
                LedgerOp::Transfer {
                    from, to, amount, ..
                } => {
                    self.debit(who(&from), amount)?;
                    self.credit(who(&to), amount)?;
                }
                LedgerOp::SetCreditLine { .. } => {}
            }
        }
        for event in &plan.events {
            self.totals.record(event)?;
        }
        self.accounts[id as usize].state = plan.state;
        Ok(())
    }

    fn credit(&mut self, who: Who, amount: Amount) -> Result<(), CoreError> {
        let balance = &mut self.accounts[who as usize].balance;
        *balance = balance.checked_credit(amount)?;
        Ok(())
    }

    fn debit(&mut self, who: Who, amount: Amount) -> Result<(), CoreError> {
        let balance = &mut self.accounts[who as usize].balance;
        balance.check_debit(amount, Amount::ZERO)?;
        *balance = balance.checked_debit(amount)?;
        Ok(())
    }

    /// What the key of `who` may spend.
    fn free(&self, who: Who) -> Result<Balance, CoreError> {
        let entry = self.entry(who)?;
        Ok(entry
            .balance
            .checked_debit(Amount::from_cents(entry.held))?
            .checked_debit(entry.state.locked_years())?)
    }

    fn transfer(&mut self, from: Who, to: Who, amount: Amount) -> Result<(), CoreError> {
        let rules = Rc::clone(&self.rules);
        let params = in_force_at(&rules, self.now)?;
        let plan = plan_payment(
            &self.entry(from)?.state,
            self.free(from)?,
            &self.entry(to)?.state,
            amount,
            params,
            self.now,
        )?;
        self.apply(plan)?;
        for (who, spent) in [(from, true), (to, false)] {
            if let Some(used) = self.accounts[who as usize].used {
                let balance = self.accounts[who as usize].balance;
                let used = used.moved(&params.issuance.dose, balance, spent)?;
                self.recount(who, Some(used))?;
            }
        }
        Ok(())
    }

    fn sale(&self, sale: u64) -> Result<Purchase, CoreError> {
        self.sales
            .get(&sale)
            .copied()
            .ok_or(CoreError::InvalidState("no such sale"))
    }

    fn advance(&mut self, number: u64, step: Step) -> Result<(), CoreError> {
        let sale = self.sale(number)?;
        let refused = |_| CoreError::InvalidState("a step the sale refuses");
        let mut next = sale
            .after(step, &self.escrow, None, self.now)
            .map_err(refused)?;
        let (buyer, seller) = (who(&sale.buyer), who(&sale.seller));
        if next.stage == Stage::Paid {
            // Like the market: the account may be closed meanwhile.
            let held = &mut self.accounts[buyer as usize].held;
            let before = *held;
            *held = held.saturating_sub(sale.amount.cents());
            if self.transfer(buyer, seller, sale.amount).is_err() {
                self.accounts[buyer as usize].held = before;
                let tries = self.unpaid.entry(number).or_default();
                next = sale
                    .unpaid(Purchase::patience(*tries), self.now)
                    .map_err(refused)?;
                *tries = tries.saturating_add(1);
            }
        } else if next.stage == Stage::Refunded {
            let held = &mut self.accounts[buyer as usize].held;
            *held = held.saturating_sub(sale.amount.cents());
        }
        self.sales.insert(number, next);
        self.due.entry(due_day(&next)).or_default().push(number);
        Ok(())
    }

    /// The time of a sale is over.
    fn time_up(&mut self, number: u64) -> Result<(), CoreError> {
        let Ok(sale) = self.sale(number) else {
            return Ok(());
        };
        if sale.due > self.now {
            return Ok(()); // sorted under a later day meanwhile
        }
        let gone = |id: &AccountId| {
            self.entry(who(id))
                .map_or(true, |e| e.state.status == AccountStatus::Closed)
        };
        if !sale.stage.open() || gone(&sale.buyer) {
            self.sales.remove(&number);
            self.unpaid.remove(&number);
            return Ok(());
        }
        let step = if gone(&sale.seller) {
            Step::GiveBack
        } else {
            Step::TimeUp
        };
        self.advance(number, step)
    }
}

fn due_day(sale: &Purchase) -> u32 {
    first_day_after(sale.due)
}

/// The first day that begins at `t` or later.
fn first_day_after(t: Timestamp) -> u32 {
    u32::try_from(t.secs().div_ceil(DAY)).unwrap_or(u32::MAX)
}

impl Host for Memory {
    type Error = CoreError;

    fn at(&mut self, now: Timestamp) -> Result<(), CoreError> {
        self.now = now;
        let today = day_of(now)?;
        let first = self.closed.map_or(today, |last| last + 1);
        for day in first..=today {
            self.close_day(day)?;
        }
        // In the course of today, for tomorrow counts without them.
        self.lapse_until(today + 1)?;
        while let Some(entry) = self.due.first_entry() {
            if *entry.key() > today {
                break;
            }
            for number in entry.remove() {
                self.time_up(number)?;
            }
        }
        Ok(())
    }

    fn open(&mut self, who: Who) -> Result<(), CoreError> {
        if who as usize != self.accounts.len() {
            return Err(CoreError::InvalidState("accounts open in order"));
        }
        let plan = plan_open(account(who), in_force_at(&self.rules, self.now)?, self.now)?;
        self.accounts.push(Entry {
            state: plan.state.clone(),
            balance: Balance::ZERO,
            held: 0,
            used: None,
            member: None,
            known: false,
        });
        *self.opened_on.entry(day_of(self.now)?).or_default() += 1;
        self.expected += 1;
        self.apply(plan)
    }

    fn verify(&mut self, who: Who, born: Date, until: Timestamp) -> Result<(), CoreError> {
        let state = &self.entry(who)?.state;
        let said = attestation(who, born, self.now, until);
        let first = !state.welcome_gift_made;
        let held = state.person.map(|_| state.id);
        let plan = plan_attest(state, &self.rules, &self.days, Some(&said), held, self.now)?;
        let waits = plan.state.held_until.is_some();
        self.apply(plan)?;
        if !waits {
            self.count_member(who, born)?;
        }
        if first && !waits {
            return self.claim(who);
        }
        Ok(())
    }

    fn claim(&mut self, who: Who) -> Result<(), CoreError> {
        let state = &self.entry(who)?.state;
        let released = state.held_until.is_some();
        let plan = plan_claim(state, &self.rules, &self.days, self.now)?;
        let born = plan.state.born;
        let paid = plan
            .ops
            .iter()
            .find_map(|op| match op {
                LedgerOp::Mint { amount, .. } => Some(*amount),
                _ => None,
            })
            .unwrap_or(Amount::ZERO);
        self.apply(plan)?;
        if let (true, Some(born)) = (released, born) {
            self.count_member(who, born)?;
        }
        if !paid.is_zero() {
            let rules = in_force_at(&self.rules, self.now)?.issuance.dose;
            let day = day_of(self.now)?;
            let entry = &self.accounts[who as usize];
            let used = match entry.used {
                None => UseRecord::first(day),
                Some(used) => used.paid(&rules, day, paid, entry.balance)?,
            };
            self.recount(who, Some(used))?;
        }
        Ok(())
    }

    fn pay(&mut self, from: Who, to: Who, cents: u64) -> Result<(), CoreError> {
        self.transfer(from, to, Amount::from_cents(cents))
    }

    fn buy(
        &mut self,
        buyer: Who,
        seller: Who,
        order: u64,
        cents: u64,
        delivery: Delivery,
    ) -> Result<u64, CoreError> {
        let state = &self.entry(buyer)?.state;
        let may = state.status == AccountStatus::Active
            && state.held_until.is_none()
            && (state.person.is_none() || level_at(state, self.now).0 > 0);
        if !may || cents == 0 || self.free(buyer)?.positive_part().cents() < cents {
            return Err(CoreError::InsufficientFunds);
        }
        let sells = &self.entry(seller)?.state;
        if sells.person.is_none()
            || sells.held_until.is_some()
            || sells.status == AccountStatus::Closed
            || buyer == seller
        {
            return Err(CoreError::AccountNotActive(sells.status));
        }
        let sale = Purchase::new(
            account(buyer),
            account(seller),
            order_bytes(order),
            order_bytes(order),
            Amount::from_cents(cents),
            delivery,
            &self.escrow,
            self.now,
        )
        .map_err(|_| CoreError::OutOfRange("a time of a sale"))?;
        let number = self.next_sale;
        self.next_sale += 1;
        self.accounts[buyer as usize].held += cents;
        self.due.entry(due_day(&sale)).or_default().push(number);
        self.sales.insert(number, sale);
        Ok(number)
    }

    fn step(&mut self, sale: u64, step: Step) -> Result<(), CoreError> {
        let of = self.sale(sale)?;
        let by = match step {
            Step::Confirm | Step::Complain | Step::Cancel => Some(of.buyer),
            Step::Send | Step::GiveBack => Some(of.seller),
            Step::Decide(_) | Step::TimeUp => None,
        };
        let acts = !matches!(step, Step::Complain | Step::Cancel);
        if let (Some(by), true) = (by, acts) {
            let status = self.entry(who(&by))?.state.status;
            if status != AccountStatus::Active {
                return Err(CoreError::AccountNotActive(status));
            }
        }
        self.advance(sale, step)
    }

    fn close(&mut self, who: Who) -> Result<(), CoreError> {
        let entry = self.entry(who)?;
        let plan = plan_set_status(
            &entry.state,
            entry.balance,
            &self.rules,
            &self.days,
            AccountStatus::Closed,
            self.now,
        )?;
        if entry.state.status != AccountStatus::Closed {
            if !self.entry(who)?.known {
                let opened = day_of(self.entry(who)?.state.opened_at)?;
                self.forget_opened(opened);
            }
            self.uncount_member(who)?;
            self.recount(who, None)?;
            self.accounts[who as usize].held = 0;
        }
        self.apply(plan)
    }

    fn balance(&self, who: Who) -> (i64, u64) {
        self.accounts
            .get(who as usize)
            .map_or((0, 0), |e| (e.balance.cents(), e.held))
    }

    fn paid_on(&self, day: Date) -> Option<Amount> {
        self.days.paid_on(day)
    }

    fn figures(&self) -> Figures {
        let day = self.closed.map_or(0, |d| d + 1);
        Figures {
            numbers: self.numbers,
            totals: self.totals,
            supply: self.supply,
            members: self.members,
            expected: self.expected,
            used: self.window(day).unwrap_or_default(),
        }
    }

    fn audit(&self) -> Result<(), String> {
        let same = |what: &str, a: i128, b: i128| {
            if a == b {
                Ok(())
            } else {
                Err(format!("{what}: {a} is not {b}"))
            }
        };
        let supply = i128::try_from(self.supply).map_err(|e| e.to_string())?;
        same("sum of all wallets and the supply", self.sum(), supply)?;
        let totals = self.totals.supply().map_err(|e| format!("{e:?}"))?;
        same(
            "public totals and the supply",
            i128::try_from(totals).map_err(|e| e.to_string())?,
            supply,
        )?;
        let mut held = BTreeMap::<Who, u64>::new();
        for sale in self.sales.values() {
            let buyer = who(&sale.buyer);
            let gone = self.accounts[buyer as usize].state.status == AccountStatus::Closed;
            if sale.stage.open() && !gone {
                *held.entry(buyer).or_default() += sale.amount.cents();
            }
        }
        let mut used = BTreeMap::<u32, UseCounts>::new();
        let mut by_age = BTreeMap::<u16, u32>::new();
        let today =
            Date::from_day_number(self.closed.unwrap_or(0)).map_err(|e| format!("{e:?}"))?;
        let mut members = 0;
        for (i, e) in self.accounts.iter().enumerate() {
            let i = Who::try_from(i).map_err(|e| e.to_string())?;
            if e.balance.cents() < 0 || e.balance.positive_part().cents() < e.held {
                return Err(format!("wallet {i} holds less than it promised"));
            }
            if held.get(&i).copied().unwrap_or(0) != e.held {
                return Err(format!("wallet {i}: held differs from its open purchases"));
            }
            if let Some(born) = e.member {
                members += 1;
                *by_age.entry(born.age_on(today)).or_default() += 1;
            }
            if let Some(u) = e.used {
                let sum = used.entry(u.day).or_default();
                *sum = sum.plus(u.counted).map_err(|e| format!("{e:?}"))?;
            }
        }
        same("members", members, i128::from(self.members))?;
        if by_age != self.by_age {
            return Err("members by age differ from the members".into());
        }
        used.retain(|_, c| *c != UseCounts::default());
        let mut kept = self.use_on.clone();
        kept.retain(|_, c| *c != UseCounts::default());
        if used != kept {
            return Err("use of the payouts differs from the wallets".into());
        }
        Ok(())
    }
}

/// The 32 bytes of an order.
#[must_use]
pub fn order_bytes(order: u64) -> [u8; 32] {
    let mut bytes = [0x0E; 32];
    bytes[..8].copy_from_slice(&order.to_le_bytes());
    bytes
}
