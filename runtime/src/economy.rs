// Capita Money – runtime of the test chain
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

//! The economy simulator (`tools/economy`, ADR 0080) on the chain itself:
//! the same people live the same years on this runtime and on the
//! simulator's ledger in memory, and every wallet and every count agree. So
//! what the simulator says about a million members, it says about the chain.

use capita_core::account::AccountStatus;
use capita_core::escrow::{Delivery, EscrowRules, Step};
use capita_core::issuance::dose::UseCounts;
use capita_core::params::Params;
use capita_core::ports::PayoutDays as _;
use capita_core::types::{Amount, Date, Timestamp};
use capita_economy::host::{
    account, attestation, order_bytes, Decision, Figures, Host, Memory, Who, DAY,
};
use capita_economy::life::Economy;
use capita_economy::people::{Growth, Plot, World};
use capita_economy::report::{books, ladder_rules};
use frame_support::traits::Hooks as _;
use pallet_capita::days::ChainDays;
use sp_runtime::DispatchError;

use crate::{AccountId, Capita, Market, Runtime, RuntimeOrigin, System};

/// This runtime, as the simulated members use it.
struct Chain;

fn key(who: Who) -> AccountId {
    AccountId::from(account(who).0)
}

fn signed(id: capita_core::types::AccountId) -> RuntimeOrigin {
    RuntimeOrigin::signed(AccountId::from(id.0))
}

impl Host for Chain {
    type Error = DispatchError;

    fn at(&mut self, now: Timestamp) -> Result<(), DispatchError> {
        System::reset_events();
        pallet_timestamp::Now::<Runtime>::put(now.secs() * 1_000);
        Capita::catch_up_days();
        // The blocks of the day: each settles a few sales.
        let today = u32::try_from(now.secs() / DAY).unwrap();
        while pallet_capita_market::DueOn::<Runtime>::iter_keys().any(|(day, _)| day <= today) {
            Market::on_initialize(1);
        }
        Ok(())
    }

    fn open(&mut self, who: Who) -> Result<(), DispatchError> {
        Capita::open(RuntimeOrigin::signed(key(who)))
    }

    fn verify(&mut self, who: Who, born: Date, until: Timestamp) -> Result<(), DispatchError> {
        let said = attestation(who, born, Capita::now(), until);
        Capita::do_attest(account(who), Some(said))
    }

    fn claim(&mut self, who: Who) -> Result<(), DispatchError> {
        Capita::claim(RuntimeOrigin::signed(key(who)))
    }

    fn pay(&mut self, from: Who, to: Who, cents: u64) -> Result<(), DispatchError> {
        Capita::transfer(
            RuntimeOrigin::signed(key(from)),
            key(to),
            Amount::from_cents(cents),
        )
    }

    fn buy(
        &mut self,
        buyer: Who,
        seller: Who,
        order: u64,
        cents: u64,
        delivery: Delivery,
    ) -> Result<u64, DispatchError> {
        let number = pallet_capita_market::NextNumber::<Runtime>::get();
        Market::buy(
            RuntimeOrigin::signed(key(buyer)),
            key(seller),
            order_bytes(order),
            order_bytes(order),
            Amount::from_cents(cents),
            delivery,
        )?;
        Ok(number)
    }

    fn step(&mut self, sale: u64, step: Step) -> Result<(), DispatchError> {
        let of = pallet_capita_market::Purchases::<Runtime>::get(sale)
            .ok_or(DispatchError::CannotLookup)?;
        match step {
            Step::Send => Market::sent(signed(of.seller), sale),
            Step::GiveBack => Market::give_back(signed(of.seller), sale),
            Step::Confirm => Market::confirm(signed(of.buyer), sale),
            Step::Complain => Market::complain(signed(of.buyer), sale, [0; 32]),
            Step::Cancel => Market::cancel(signed(of.buyer), sale),
            Step::Decide(verdict) => Market::decide(RuntimeOrigin::root(), sale, verdict, false),
            Step::TimeUp => Market::settle(signed(of.buyer), sale),
        }
    }

    fn close(&mut self, who: Who) -> Result<(), DispatchError> {
        Capita::do_set_status(account(who), AccountStatus::Closed)
    }

    fn balance(&self, who: Who) -> (i64, u64) {
        (
            pallet_capita::Balances::<Runtime>::get(account(who)).cents(),
            Market::held(&account(who)).cents(),
        )
    }

    fn paid_on(&self, day: Date) -> Option<Amount> {
        ChainDays::<Runtime>::default().paid_on(day)
    }

    fn figures(&self) -> Figures {
        let closed = pallet_capita::ClosedUntil::<Runtime>::get().unwrap();
        Figures {
            numbers: pallet_capita::DayRecords::<Runtime>::get(closed).unwrap(),
            totals: pallet_capita::PublicTotals::<Runtime>::get(),
            supply: pallet_capita::TotalSupply::<Runtime>::get(),
            members: pallet_capita::VerifiedMembers::<Runtime>::get(),
            expected: pallet_capita::ExpectedNewMembers::<Runtime>::get(),
            used: (closed.saturating_sub(364)..=closed)
                .try_fold(UseCounts::default(), |sum, day| {
                    sum.plus(pallet_capita::UseOn::<Runtime>::get(day))
                })
                .unwrap(),
        }
    }

    fn audit(&self) -> Result<(), String> {
        #[cfg(feature = "try-runtime")]
        {
            Capita::do_try_state()?;
            crate::Funnel::do_try_state()?;
        }
        Market::do_try_state()?;
        Ok(())
    }
}

/// The year-of-life formula on both ledgers (ADR 0120).
#[test]
fn a_world_in_which_every_year_of_life_pays_once_counts_alike_too() {
    let (rules, escrow) = capita_economy::report::years_rules(&rule_set(), Some(7)).unwrap();
    let world = World {
        people: 60,
        years: 3,
        ..World::middle()
    };
    side_by_side(&rules, escrow, world);
}

fn rule_set() -> capita_rulefile::RuleSet {
    capita_rulefile::RuleSet::read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rules/alpha.toml"),
    )
    .unwrap()
}

/// Lives `world` on both ledgers while the ladder climbs.
fn both(world: World) {
    let (mut rules, escrow) = ladder_rules(&rule_set()).unwrap();
    // A small world: twenty active members are enough for a decision, and
    // the ladder climbs.
    rules.issuance.dose.min_active_members = 20;
    rules.issuance.dose.unspent_hold_above = capita_economy::report::percent(90);
    rules.issuance.dose.empty_rise_above = capita_economy::report::percent(20);
    let start = |world| Economy::new(Memory::new(rules.clone(), escrow), world, books(&rules));
    // The first dice with which the world is not asleep: the ladder climbs
    // and an account is closed.
    let world = (world.seed..)
        .map(|seed| World { seed, ..world })
        .find(|world| {
            let mut memory = start(*world);
            memory.live_days(world.years * 360).unwrap();
            let climbs = |d: &Decision| d.step > rules.issuance.dose.start;
            memory.host.figures().totals.closed > 0 && memory.host.decisions().iter().any(climbs)
        })
        .unwrap();
    side_by_side(&rules, escrow, world);
}

/// Lives `world` on both ledgers, month by month side by side.
fn side_by_side(rules: &Params, escrow: EscrowRules, world: World) {
    let mut memory = Economy::new(Memory::new(rules.clone(), escrow), world, books(rules));
    crate::tests::new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        System::set_block_number(1);
        pallet_capita::ParamsVersions::<Runtime>::insert(0, rules);
        crate::configs::MarketOpen::set(&true);
        assert_eq!(crate::configs::MarketEscrow::get(), escrow);
        let mut chain = Economy::new(Chain, world, books(rules));
        for month in 0..world.years * 12 {
            memory.live_days(30).unwrap();
            chain.live_days(30).unwrap();
            assert_eq!(memory.host.figures(), chain.host.figures(), "month {month}");
            assert_eq!(memory.people(), chain.people());
            for who in 0..Who::try_from(chain.people()).unwrap() {
                assert_eq!(memory.host.balance(who), chain.host.balance(who), "{who}");
            }
            assert_eq!(memory.take_year(), chain.take_year());
            memory.host.audit().unwrap();
            chain.host.audit().unwrap();
        }
    });
}

#[test]
fn a_simulated_world_ends_with_the_same_wallets_on_the_chain_and_in_the_simulator() {
    both(World {
        people: 70,
        years: 3,
        wants: 9_000,
        growth: Growth::Steady,
        ..World::middle()
    });
}

#[test]
fn a_world_with_fake_accounts_and_a_plot_counts_alike_too() {
    both(World {
        people: 60,
        years: 3,
        wants: 12_000,
        growth: Growth::Flat,
        funnels: 100,
        plotters: 150,
        plot: Plot::Empty,
        escrow: 800,
        seed: 7,
        ..World::middle()
    });
}
