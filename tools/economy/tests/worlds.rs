// Capita Money – economy simulator, tests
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

//! Worlds small enough for every build: no cent too many or too few, the
//! same dice give the same world, and a ledger that loses a cent is caught.

#![allow(clippy::arithmetic_side_effects, clippy::unwrap_used, clippy::panic)]

use capita_core::escrow::{Delivery, EscrowRules, Step};
use capita_core::params::Params;
use capita_core::types::{Amount, Date, Timestamp};
use capita_economy::host::{Figures, Host, Memory, Who};
use capita_economy::life::Economy;
use capita_economy::people::{Growth, Plot, World};
use capita_economy::report::{books, frozen, ladder_rules, live, percent, years_rules};
use capita_rulefile::RuleSet;

fn rules() -> (Params, EscrowRules) {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    ladder_rules(&RuleSet::read(&file).unwrap()).unwrap()
}

fn small() -> World {
    World {
        people: 400,
        years: 6,
        ..World::middle()
    }
}

#[test]
fn no_cent_too_many_or_too_few_in_any_kind_of_world() {
    let (params, escrow) = rules();
    let worlds = [
        small(),
        World {
            growth: Growth::Wave,
            ..small()
        },
        // Half of them fake, everything held by the market.
        World {
            funnels: 500,
            escrow: 1_000,
            ..small()
        },
        World {
            plotters: 400,
            plot: Plot::Empty,
            ..small()
        },
        World {
            wants: 18_000,
            savers: 0,
            ..small()
        },
    ];
    for world in worlds {
        let run = live(&params, escrow, world).unwrap_or_else(|b| panic!("{world:?}: {}", b.0));
        assert!(run.supply > 0, "{world:?}");
        assert!(run.years.iter().any(|y| y.burnt > 0), "nobody died");
    }
}

#[test]
fn the_other_formulas_and_switches_keep_the_books_too() {
    let (mut params, escrow) = rules();
    params.issuance.dose.working_age_lid = true;
    live(&params, escrow, small()).unwrap();
    live(&frozen(&params, 4), escrow, small()).unwrap();
}

/// The books of the simulation read rule 5 v0.97 a second time: the past
/// flows in while a check holds, birthdays come on top, no welcome gift.
#[test]
fn every_year_of_life_pays_once_in_the_books_too() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let set = RuleSet::read(&file).unwrap();
    let created = |days| {
        let (params, escrow) = years_rules(&set, days).unwrap();
        let run = live(&params, escrow, small()).unwrap_or_else(|b| panic!("{days:?}: {}", b.0));
        run.years.iter().map(|y| y.issued).sum::<u128>()
    };
    let (none, month, week) = (created(Some(0)), created(Some(30)), created(Some(7)));
    assert!(none < month && month < week, "{none} {month} {week}");
}

#[test]
fn the_same_seed_gives_the_same_world() {
    let (params, escrow) = rules();
    let run = |seed| {
        let run = live(&params, escrow, World { seed, ..small() }).unwrap();
        (run.supply, run.people, run.decisions)
    };
    assert_eq!(run(1), run(1));
    assert_ne!(run(1), run(2));
}

#[test]
fn wallets_that_run_empty_lift_the_step_and_full_ones_do_not() {
    let (mut params, escrow) = rules();
    let dose = &mut params.issuance.dose;
    dose.min_active_members = 50;
    dose.unspent_hold_above = percent(80);
    dose.empty_rise_above = percent(30);
    let last = |wants| {
        let run = live(&params, escrow, World { wants, ..small() }).unwrap();
        run.decisions.last().unwrap().step
    };
    assert_eq!(last(500), Amount::from_cents(100));
    assert!(last(18_000) > Amount::from_cents(100));
}

/// A ledger that forgets one cent of one payment.
struct Leaky {
    inner: Memory,
    lost: Option<Who>,
}

impl Host for Leaky {
    type Error = <Memory as Host>::Error;
    fn at(&mut self, now: Timestamp) -> Result<(), Self::Error> {
        self.inner.at(now)
    }
    fn open(&mut self, who: Who) -> Result<(), Self::Error> {
        self.inner.open(who)
    }
    fn verify(&mut self, who: Who, born: Date, until: Timestamp) -> Result<(), Self::Error> {
        self.inner.verify(who, born, until)
    }
    fn claim(&mut self, who: Who) -> Result<(), Self::Error> {
        self.inner.claim(who)
    }
    fn pay(&mut self, from: Who, to: Who, cents: u64) -> Result<(), Self::Error> {
        self.inner.pay(from, to, cents)?;
        self.lost = self.lost.or(Some(to));
        Ok(())
    }
    fn buy(
        &mut self,
        buyer: Who,
        seller: Who,
        order: u64,
        cents: u64,
        delivery: Delivery,
    ) -> Result<u64, Self::Error> {
        self.inner.buy(buyer, seller, order, cents, delivery)
    }
    fn step(&mut self, sale: u64, step: Step) -> Result<(), Self::Error> {
        self.inner.step(sale, step)
    }
    fn close(&mut self, who: Who) -> Result<(), Self::Error> {
        self.inner.close(who)
    }
    fn balance(&self, who: Who) -> (i64, u64) {
        let (free, held) = self.inner.balance(who);
        (free - i64::from(self.lost == Some(who)), held)
    }
    fn paid_on(&self, day: Date) -> Option<Amount> {
        self.inner.paid_on(day)
    }
    fn figures(&self) -> Figures {
        self.inner.figures()
    }
    fn audit(&self) -> Result<(), String> {
        self.inner.audit()
    }
}

#[test]
fn a_ledger_that_loses_a_cent_is_caught() {
    let (params, escrow) = rules();
    let host = Leaky {
        inner: Memory::new(params.clone(), escrow),
        lost: None,
    };
    let mut economy = Economy::new(host, small(), books(&params));
    assert!(economy.live_days(3 * 365).is_err());
}
