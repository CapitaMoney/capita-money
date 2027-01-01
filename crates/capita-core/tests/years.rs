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

//! One verification per year of life (ADR 0120): the two ladders the rules
//! can name, and how somebody could try to be paid more than once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

mod common;

use capita_core::account::{AccountState, AccountStatus};
use capita_core::attributes::{Attestation, Attribute, VerificationLevel};
use capita_core::attributes::{AttrKey, AttrValue};
use capita_core::demurrage::plan_demurrage;
use capita_core::errors::CoreError;
use capita_core::issuance::plan_claim;
use capita_core::issuance::policy::PayoutPolicy;
use capita_core::issuance::years::{plan_prove, StepKind, StepRule, YearsOfLife, YearsParams};
use capita_core::lifecycle::{plan_attest, plan_set_status};
use capita_core::params::{ClosedBalance, DemurrageParams, IssuanceParams, Params, UnprovenAge};
use capita_core::plan::Plan;
use capita_core::ports::{BurnReason, FlatPayout, LedgerOp};
use capita_core::recovery::plan_move;
use capita_core::types::{Amount, Balance, Date, Duration, Share, Timestamp};
use common::{attestation, cents, open, params, secs, successor, DAY};
use proptest::prelude::*;

const YEAR: u64 = 365 * DAY;
const WEEK: u64 = 7 * DAY;
/// The ladder on its first step: 1.00 per year of age, every day.
const ONE: FlatPayout = FlatPayout(Amount::from_cents(100));

fn date(year: u16, month: u8, day: u8) -> Date {
    Date::new(year, month, day).unwrap()
}

fn at(year: u16, month: u8, day: u8) -> Timestamp {
    date(year, month, day).start().unwrap()
}

fn plus(t: Timestamp, s: u64) -> Timestamp {
    t.checked_add(secs(s)).unwrap()
}

/// 1 + 2 + … + n Givens, in cents.
fn sum(n: u64) -> u64 {
    n * (n + 1) / 2 * 100
}

fn step(kind: StepKind, years: u8) -> StepRule {
    StepRule {
        kind,
        years,
        open: true,
    }
}

fn base(years: YearsParams) -> Params {
    let mut p = params();
    for step in &mut p.ladder {
        step.rate = capita_core::types::Rate::new(Amount::ZERO, Duration::MONTH).unwrap();
    }
    p.claim_window = Duration::ZERO;
    p.issuance = IssuanceParams::off();
    p.issuance.policy.payout = PayoutPolicy::AgeLadder;
    p.issuance.gni.default = cents(1_000_000);
    p.issuance.new_member_hold_days = 7;
    p.issuance.years = years;
    assert_eq!(p.validate(), Ok(()));
    p
}

/// Owner O150: e-mail, then the document; the past flows in, a year a week.
fn past_flows() -> Params {
    base(YearsParams {
        on: true,
        steps: vec![step(StepKind::Email, 0), step(StepKind::Document, 0)],
        full_from: StepKind::Document,
        back_pay_days: 7,
        next_year_days: 365,
    })
}

/// Owner O149: every step claims a year, the easiest first.
fn step_by_step() -> Params {
    base(YearsParams {
        on: true,
        steps: vec![
            step(StepKind::Email, 0),
            step(StepKind::Selfie, 1),
            step(StepKind::Document, 1),
            step(StepKind::BankCent, 1),
            step(StepKind::AddressLetter, 1),
            step(StepKind::FaceCheck, 1),
        ],
        full_from: StepKind::Document,
        back_pay_days: 0,
        next_year_days: 365,
    })
}

fn document(person: u8, born: Date, when: Timestamp, holds: u64) -> Attestation {
    Attestation {
        born: Some(born),
        ..attestation(person, 2, None, when, Some(plus(when, holds)))
    }
}

/// One account and what was created for it.
struct Life {
    list: Vec<Params>,
    state: AccountState,
    balance: Balance,
    created: u64,
}

impl Life {
    fn begin(p: &Params, when: Timestamp) -> Self {
        Self {
            list: vec![p.clone()],
            state: open(1, p, when),
            balance: Balance::ZERO,
            created: 0,
        }
    }

    fn apply(&mut self, plan: Plan) -> u64 {
        let mut minted = 0;
        for op in &plan.ops {
            match op {
                LedgerOp::Mint { amount, .. } => {
                    minted += amount.cents();
                    self.balance = self.balance.checked_credit(*amount).unwrap();
                }
                other => panic!("{other:?}"),
            }
        }
        self.state = plan.state;
        self.created += minted;
        minted
    }

    fn verify(&mut self, born: Date, when: Timestamp, holds: u64) -> Result<(), CoreError> {
        let att = document(1, born, when, holds);
        let plan = plan_attest(&self.state, &self.list, &ONE, Some(&att), None, when)?;
        self.apply(plan);
        Ok(())
    }

    fn prove(&mut self, kind: StepKind, when: Timestamp) -> Result<(), CoreError> {
        let plan = plan_prove(&self.state, &self.list, &ONE, kind, when)?;
        self.apply(plan);
        Ok(())
    }

    fn claim(&mut self, when: Timestamp) -> Result<u64, CoreError> {
        let plan = plan_claim(&self.state, &self.list, &ONE, when)?;
        Ok(self.apply(plan))
    }
}

// ----------------------------------------------- e-mail, then ID (O150)

#[test]
fn the_past_flows_in_a_year_a_week_and_birthdays_come_on_top() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&past_flows(), start);
    // 18 since the last May.
    let born = date(2008, 5, 20);
    l.prove(StepKind::Email, start).unwrap();
    assert_eq!(l.state.issuance.carried, Amount::ZERO, "an e-mail: 0");
    assert_eq!(
        l.state.held_until, None,
        "nothing waits: no hold begins yet"
    );
    l.verify(born, start, 2 * YEAR).unwrap();
    assert_eq!(l.state.years.until, Some(18));
    assert_eq!(l.claim(start), Err(CoreError::OnHold));
    // The hold ends with the first week: year 1, 1 Given.
    assert_eq!(l.claim(plus(start, WEEK)), Ok(100));
    assert_eq!(l.claim(plus(start, 2 * WEEK - 1)), Ok(0));
    assert_eq!(l.claim(plus(start, 2 * WEEK)), Ok(200));
    // Slept through some weeks: all of them at once.
    assert_eq!(l.claim(plus(start, 10 * WEEK)), Ok(sum(10) - sum(2)));
    assert_eq!(l.claim(plus(start, 18 * WEEK)), Ok(sum(18) - sum(10)));
    // Childhood is paid: 171, the owner's number. Then only birthdays.
    assert_eq!(l.created, 17_100);
    assert_eq!(l.claim(at(2027, 5, 19)), Ok(0));
    assert_eq!(l.claim(at(2027, 5, 20)), Ok(1_900));
    assert_eq!(l.claim(at(2028, 5, 20)), Ok(2_000));
}

#[test]
fn a_birthday_while_the_past_still_flows_pays_its_own_year() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&past_flows(), start);
    l.verify(date(1967, 2, 1), start, 3 * YEAR).unwrap();
    // 59 at the check, 60 four weeks later.
    l.claim(at(2027, 2, 1)).unwrap();
    assert_eq!(l.created, sum(4) + 6_000);
    // 59 weeks for the past; the second birthday falls into them.
    l.claim(plus(start, 59 * WEEK)).unwrap();
    assert_eq!(l.created, sum(59) + 6_000 + 6_100);
    assert_eq!(l.state.years.left(), 0);
}

#[test]
fn time_without_a_verification_moves_the_past_back_and_costs_nothing() {
    let start = at(2027, 1, 4);
    let born = date(1987, 12, 1);
    let mut l = Life::begin(&past_flows(), start);
    l.verify(born, start, 10 * WEEK + 1).unwrap();
    l.claim(plus(start, 40 * WEEK)).unwrap();
    assert_eq!(l.created, sum(10), "nothing after the check ran out");
    let again = plus(start, 41 * WEEK);
    l.verify(born, again, YEAR).unwrap();
    assert_eq!(l.claim(plus(again, WEEK - 1)), Ok(0));
    assert_eq!(l.claim(plus(again, WEEK)), Ok(1_100));
}

#[test]
fn a_freeze_brings_no_burst_when_it_ends() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&past_flows(), start);
    l.verify(date(1987, 12, 1), start, YEAR).unwrap();
    l.claim(plus(start, 2 * WEEK)).unwrap();
    for (status, weeks) in [(AccountStatus::Frozen, 3), (AccountStatus::Active, 20)] {
        let when = plus(start, weeks * WEEK);
        let plan = plan_set_status(&l.state, l.balance, &l.list, &ONE, status, when).unwrap();
        l.apply(plan);
    }
    // Year 3 fell due as the freeze began.
    assert_eq!(l.claim(plus(start, 20 * WEEK)), Ok(300));
    assert_eq!(l.claim(plus(start, 21 * WEEK)), Ok(400));
}

#[test]
fn more_years_than_one_call_may_count_come_with_the_next() {
    let start = at(2027, 1, 4);
    let mut p = past_flows();
    p.issuance.years.back_pay_days = 1;
    let mut l = Life::begin(&p, start);
    l.verify(date(1930, 1, 4), start, YEAR).unwrap();
    let late = plus(start, 200 * DAY);
    assert_eq!(l.claim(late), Ok(sum(70)));
    // The one left over and the one of the day.
    assert_eq!(l.claim(plus(late, DAY)), Ok(sum(72) - sum(70)));
    assert_eq!(l.claim(plus(late, 30 * DAY)), Ok(sum(97) - sum(72)));
}

// ------------------------------------------------ step by step (O149)

#[test]
fn every_step_claims_the_next_year_at_once() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&step_by_step(), start);
    l.prove(StepKind::Email, start).unwrap();
    l.prove(StepKind::Selfie, start).unwrap();
    assert_eq!(l.state.held_until, Some(plus(start, WEEK)));
    // The document the same day, then a cent and a letter in a row.
    l.verify(date(1987, 12, 1), start, 2 * YEAR).unwrap();
    l.prove(StepKind::BankCent, plus(start, DAY)).unwrap();
    l.prove(StepKind::AddressLetter, plus(start, 5 * DAY))
        .unwrap();
    assert_eq!(l.claim(plus(start, WEEK)), Ok(sum(4)));
    // From the document on the birthday pays by the real age.
    assert_eq!(l.claim(at(2027, 12, 1)), Ok(4_000));
}

#[test]
fn who_leaves_before_the_document_leaves_nothing_behind() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.closed_balance = ClosedBalance::Burn;
    let mut l = Life::begin(&p, start);
    l.prove(StepKind::Selfie, start).unwrap();
    assert_eq!(l.claim(plus(start, WEEK)), Ok(100));
    let now = plus(start, 2 * WEEK);
    let plan = plan_set_status(
        &l.state,
        l.balance,
        &l.list,
        &ONE,
        AccountStatus::Closed,
        now,
    )
    .unwrap();
    assert!(
        matches!(plan.ops[..], [LedgerOp::Burn { amount, .. }] if amount == cents(100)),
        "{:?}",
        plan.ops
    );
    assert_eq!(plan.state.locked_years(), Amount::ZERO);
}

#[test]
fn a_step_counts_once() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&step_by_step(), start);
    l.prove(StepKind::Selfie, start).unwrap();
    assert_eq!(
        l.prove(StepKind::Selfie, plus(start, DAY)),
        Err(CoreError::StepProven)
    );
    l.verify(date(1987, 12, 1), start, YEAR).unwrap();
    // A second document check – the yearly one – claims no year.
    l.verify(date(1987, 12, 1), plus(start, DAY), YEAR).unwrap();
    assert_eq!(l.state.years.next(), 3);
    // The document is no step a step claim can state.
    assert_eq!(
        l.prove(StepKind::Document, plus(start, DAY)),
        Err(CoreError::StepNotOpen)
    );
}

#[test]
fn who_stops_gets_the_next_year_only_when_it_is_over_and_with_a_check() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&step_by_step(), start);
    assert_eq!(
        l.prove(StepKind::FaceCheck, start),
        Err(CoreError::StepNotOpen)
    );
    l.prove(StepKind::Selfie, start).unwrap();
    // Time alone brings nothing.
    assert_eq!(l.claim(plus(start, 3 * YEAR)), Ok(100));
    let mut l2 = Life::begin(&step_by_step(), start);
    l2.prove(StepKind::Selfie, start).unwrap();
    assert_eq!(
        l2.prove(StepKind::FaceCheck, plus(start, YEAR - 1)),
        Err(CoreError::YearNotOver)
    );
    l2.prove(StepKind::FaceCheck, plus(start, YEAR)).unwrap();
    assert_eq!(l2.claim(plus(start, YEAR)), Ok(100 + 200));
    assert_eq!(
        l2.prove(StepKind::FaceCheck, plus(start, YEAR + DAY)),
        Err(CoreError::YearNotOver)
    );
    // All of it stays in the account until the document.
    assert_eq!(l2.state.locked_years(), cents(300));
    l2.verify(date(1987, 12, 1), plus(start, YEAR + DAY), YEAR)
        .unwrap();
    assert_eq!(l2.state.locked_years(), Amount::ZERO);
    assert_eq!(l2.state.years.next(), 4);
}

#[test]
fn a_step_after_the_document_brings_the_past_sooner_not_twice() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.issuance.years.back_pay_days = 7;
    let mut l = Life::begin(&p, start);
    l.verify(date(2017, 1, 1), start, YEAR).unwrap();
    l.prove(StepKind::BankCent, plus(start, DAY)).unwrap();
    // 10 years old: 55 in all, by whatever way.
    l.claim(plus(start, 40 * WEEK)).unwrap();
    assert_eq!(l.created, sum(10));
    l.prove(StepKind::AddressLetter, plus(start, 41 * WEEK))
        .unwrap();
    l.claim(plus(start, 41 * WEEK)).unwrap();
    assert_eq!(l.created, sum(10), "no year is left to claim");
}

// ----------------------------------------------------------- the attacks

#[test]
fn a_thousand_selfies_bring_nothing_that_can_be_spent() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&step_by_step(), start);
    l.prove(StepKind::Email, start).unwrap();
    l.prove(StepKind::Selfie, start).unwrap();
    // Waiting in the hold, nothing is created; so nothing of what came in
    // otherwise is kept back for it.
    assert_eq!(l.state.locked_years(), Amount::ZERO);
    for t in [WEEK, YEAR, 5 * YEAR] {
        l.claim(plus(start, t)).unwrap();
    }
    assert_eq!(l.created, 100);
    assert_eq!(l.state.locked_years(), cents(100));
    // And nobody became a member.
    assert_eq!(l.state.person, None);
    assert!(!l.state.welcome_gift_made);
}

#[test]
fn steps_under_a_second_key_are_given_back_when_the_account_moves() {
    let start = at(2027, 1, 4);
    let p = step_by_step();
    let list = [p.clone()];
    let mut old = Life::begin(&p, start);
    old.prove(StepKind::Selfie, start).unwrap();
    old.verify(date(1987, 12, 1), start, YEAR).unwrap();
    old.claim(plus(start, WEEK)).unwrap();
    assert_eq!(old.created, sum(2));
    // The same person on a new phone: a selfie, a year claimed again.
    let mut new = Life::begin(&p, plus(start, 10 * DAY));
    new.state = open(2, &p, plus(start, 10 * DAY));
    new.prove(StepKind::Selfie, plus(start, 10 * DAY)).unwrap();
    for (claimed, when) in [(false, 12 * DAY), (true, 30 * DAY)] {
        let now = plus(start, when);
        let mut to = new.state.clone();
        if claimed {
            to = plan_claim(&to, &list, &ONE, now).unwrap().state;
            assert_eq!(to.locked_years(), cents(100));
        }
        let att = document(1, date(1987, 12, 1), now, YEAR);
        let plan = plan_move(&old.state, old.balance, &to, &list, &ONE, &att, now).unwrap();
        let burnt: Vec<_> = plan
            .ops
            .iter()
            .filter_map(|op| match op {
                LedgerOp::Burn {
                    amount,
                    reason: BurnReason::PaidTwice,
                    ..
                } => Some(amount.cents()),
                _ => None,
            })
            .collect();
        assert_eq!(burnt, if claimed { vec![100] } else { vec![] });
        assert_eq!(plan.to.issuance.carried, Amount::ZERO);
        assert_eq!(plan.to.held_until, None);
        assert_eq!(plan.to.years, old.state.years, "the years of the person");
        // The bank step was free and still is; the selfie is not.
        let again = plan_prove(&plan.to, &list, &ONE, StepKind::Selfie, now);
        assert_eq!(again.map(|_| ()), Err(CoreError::StepProven));
    }
}

#[test]
fn a_baby_brings_nothing_and_a_child_its_few_years() {
    let start = at(2027, 1, 4);
    for p in [past_flows(), step_by_step()] {
        // A parent opens it: level 1, with a date of birth.
        let mut l = Life::begin(&p, start);
        let att = Attestation {
            level: VerificationLevel(1),
            ..document(1, date(2026, 11, 2), start, 3 * YEAR)
        };
        let plan = plan_attest(&l.state, &l.list, &ONE, Some(&att), None, start).unwrap();
        l.apply(plan);
        l.claim(plus(start, 40 * WEEK)).unwrap();
        assert_eq!(l.created, 0, "not one year lived");
        // Its first birthday: 1; the second: 2.
        l.claim(at(2027, 11, 2)).unwrap();
        assert_eq!(l.created, 100);
        l.claim(at(2028, 11, 2)).unwrap();
        assert_eq!(l.created, 300);
        // No step claims a year ahead of its birthday.
        let _ = l.prove(StepKind::Selfie, at(2028, 11, 3));
        l.claim(at(2028, 11, 3)).unwrap();
        assert_eq!(l.created, 300);
    }
}

#[test]
fn a_date_of_birth_corrected_later_pays_no_year_twice() {
    let start = at(2027, 1, 4);
    // Read as 60, really 20 – and the other way round.
    let (old, young) = (date(1966, 6, 1), date(2006, 6, 1));
    let mut l = Life::begin(&past_flows(), start);
    l.verify(old, start, YEAR).unwrap();
    l.claim(plus(start, 25 * WEEK)).unwrap(); // the birthday of 61 is in it
    assert_eq!(l.created, sum(25) + 6_100);
    l.verify(young, plus(start, 25 * WEEK), YEAR).unwrap();
    assert_eq!(l.state.years.left(), 0, "25 years paid, 21 lived");
    // Birthdays 22 to 25 pay nothing: those years were paid.
    for year in [2028, 2029, 2030, 2031] {
        l.verify(young, at(year, 5, 1), YEAR).unwrap();
        assert_eq!(l.claim(at(year, 6, 1)), Ok(0), "{year}");
    }

    let mut l = Life::begin(&past_flows(), start);
    l.verify(young, start, YEAR).unwrap();
    l.claim(plus(start, 3 * WEEK)).unwrap();
    l.verify(old, plus(start, 3 * WEEK), YEAR).unwrap();
    assert_eq!(l.state.years.until, Some(60), "no birthday paid yet");
    l.claim(plus(start, 4 * WEEK)).unwrap();
    assert_eq!(l.created, sum(4));
}

#[test]
fn the_same_birthday_does_not_come_twice_with_a_corrected_date() {
    let start = at(2027, 1, 4);
    // Without the years in force, too.
    let mut p = past_flows();
    p.issuance.years.on = false;
    let mut l = Life::begin(&p, start);
    l.verify(date(1987, 3, 1), start, 3 * YEAR).unwrap();
    l.claim(at(2027, 3, 2)).unwrap();
    assert_eq!(l.created, 100 + 4_000);
    l.verify(date(1987, 9, 1), at(2027, 4, 1), 3 * YEAR)
        .unwrap();
    assert_eq!(l.claim(at(2027, 9, 2)), Ok(0));
    assert_eq!(l.claim(at(2028, 9, 2)), Ok(4_100));
}

#[test]
fn a_step_says_nothing_about_who_somebody_is() {
    let start = at(2027, 1, 4);
    let p = step_by_step();
    let list = [p.clone()];
    let state = open(1, &p, start);
    let mut att = attestation(1, 1, None, start, None);
    att.attributes = vec![Attribute {
        key: StepKind::Selfie.attribute(),
        value: AttrValue(1),
    }];
    let refused =
        |att: &Attestation| plan_attest(&state, &list, &ONE, Some(att), None, start).map(|_| ());
    assert_eq!(refused(&att), Err(CoreError::AttestationNotValid));
    // Nor hidden among others.
    att.attributes.push(Attribute {
        key: AttrKey(1),
        value: AttrValue(1),
    });
    assert_eq!(refused(&att), Err(CoreError::AttestationNotValid));
}

// --------------------------------------------- members of a running chain

#[test]
fn members_of_a_running_chain_get_what_everybody_gets() {
    let start = at(2027, 1, 4);
    let mut off = past_flows();
    off.issuance.years = YearsParams::off();
    off.issuance.welcome.seed = cents(100);
    let mut l = Life::begin(&off, start);
    let born = date(1987, 3, 1);
    l.verify(born, start, 2 * YEAR).unwrap();
    // The gift, then the 40th birthday.
    l.claim(at(2027, 6, 1)).unwrap();
    assert_eq!(l.created, 100 + 4_000);
    // New rules on 1 July: the years 2 to 39 flow in; the gift was year 1.
    let mut on = successor(&past_flows(), at(2027, 7, 1));
    on.version = capita_core::types::ParamsVersion(2);
    l.list.push(on);
    assert_eq!(l.claim(at(2027, 7, 1)), Ok(200));
    l.claim(plus(at(2027, 7, 1), 60 * WEEK)).unwrap();
    assert_eq!(l.created, sum(40) + 4_100);

    // The same state, rebuilt for an account of an older runtime.
    let years = YearsOfLife::of_member(born, start, at(2027, 6, 1), at(2027, 6, 1)).unwrap();
    assert_eq!(
        (years.paid, years.until),
        (1 << 1 | 1 << 40, Some(39)),
        "the gift and one birthday"
    );
    let baby = YearsOfLife::of_member(date(2026, 12, 1), start, start, start).unwrap();
    assert_eq!((baby.paid, baby.until), (1, Some(0)), "a gift, no year");
}

#[test]
fn rules_that_contradict_themselves_are_refused() {
    let bad = |change: &dyn Fn(&mut Params)| {
        let mut p = step_by_step();
        change(&mut p);
        assert!(matches!(p.validate(), Err(CoreError::InvalidParams(_))));
    };
    bad(&|p| p.issuance.policy.payout = PayoutPolicy::AgeWeight);
    bad(&|p| p.issuance.years.steps.push(step(StepKind::Email, 0)));
    bad(&|p| p.issuance.years.steps[2].open = false);
    bad(&|p| p.issuance.years.full_from = StepKind::FaceCheck);
    bad(&|p| p.issuance.years.next_year_days = 0);
    bad(&|p| p.issuance.years.back_pay_days = 366);
    bad(&|p| {
        p.issuance.years.full_from = StepKind::BankCent;
        p.issuance.years.steps[3].open = false;
    });
}

#[test]
fn the_full_payout_may_begin_with_a_later_step() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.issuance.years.full_from = StepKind::BankCent;
    assert_eq!(p.validate(), Ok(()));
    let mut l = Life::begin(&p, start);
    l.verify(date(1987, 3, 1), start, 2 * YEAR).unwrap();
    assert_eq!(l.claim(at(2027, 3, 1)), Ok(100), "no birthday yet");
    assert_eq!(l.state.locked_years(), cents(100));
    l.prove(StepKind::BankCent, at(2027, 4, 1)).unwrap();
    assert_eq!(l.state.locked_years(), Amount::ZERO);
    assert_eq!(l.claim(at(2028, 3, 1)), Ok(200 + 4_100));
}

proptest! {
    /// Whatever somebody does in whatever order: nobody is paid more than
    /// every year lived once (by the older of two stated dates), and an account claimed often gets the same as
    /// one claimed at the end.
    #[test]
    fn no_year_of_life_pays_twice(
        flows in any::<bool>(),
        born in 1960_u16..2027,
        other in 1960_u16..2027,
        days in proptest::collection::vec((0_u8..10, 1_u64..60), 1..60),
    ) {
        let start = at(2027, 1, 4);
        let mut p = step_by_step();
        p.issuance.years.back_pay_days = if flows { 7 } else { 0 };
        let born = date(born, 2, 10).min(date(2027, 1, 1));
        // Now and then a check states another date of birth.
        let other = date(other, 9, 5).min(date(2027, 1, 1));
        let (mut often, mut late) = (Life::begin(&p, start), Life::begin(&p, start));
        let mut now = start;
        for (what, wait) in days {
            now = plus(now, wait * DAY);
            for l in [&mut often, &mut late] {
                let _ = match what {
                    0 => l.prove(StepKind::Selfie, now),
                    1 => l.prove(StepKind::BankCent, now),
                    2 => l.prove(StepKind::AddressLetter, now),
                    3 => l.prove(StepKind::FaceCheck, now),
                    4 => l.verify(born, now, 100 * DAY),
                    5 => l.verify(born, now, YEAR),
                    6 => l.verify(other, now, 200 * DAY),
                    _ => Ok(()),
                };
            }
            let _ = often.claim(now);
            prop_assert!(often.balance.positive_part() >= often.state.locked_years());
        }
        now = plus(now, WEEK);
        let _ = often.claim(now);
        // Nobody here has more than 70 years: all flow in with one call.
        let _ = late.claim(now);
        prop_assert_eq!(often.created, late.created);
        if often.state.born.is_some() {
            let lived = u64::from(born.min(other).age_on(Date::of(now).unwrap()));
            prop_assert!(often.created <= sum(lived), "{} > {}", often.created, sum(lived));
        }
    }
}

// ------------------------------------------------ the rules change underway

impl Life {
    /// New rules from the beginning of the day of `when` on.
    fn change(&mut self, when: Timestamp, how: impl FnOnce(&mut IssuanceParams)) {
        let mut next = successor(self.list.last().unwrap(), when);
        how(&mut next.issuance);
        assert_eq!(
            next.validate_successor(self.list.last().unwrap(), when),
            Ok(())
        );
        self.list.push(next);
    }
}

#[test]
fn a_birthday_paid_while_the_years_were_off_does_not_flow_in_again() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.issuance.years.full_from = StepKind::BankCent;
    p.issuance.years.back_pay_days = 7;
    let mut l = Life::begin(&p, start);
    // The document claims year 1; the age is 25, the full payout not there.
    l.verify(date(2001, 3, 1), start, 2 * YEAR).unwrap();
    l.change(at(2027, 2, 1), |i| i.years.on = false);
    assert_eq!(l.claim(at(2027, 3, 2)), Ok(100 + 2_600));
    assert_eq!(l.state.years.until, Some(25));
    assert_eq!(l.state.locked_years(), Amount::ZERO);
    l.change(at(2027, 4, 1), |i| i.years.on = true);
    l.prove(StepKind::BankCent, at(2027, 4, 2)).unwrap();
    l.claim(at(2028, 2, 1)).unwrap();
    assert_eq!(l.created, sum(26), "every year once");
}

#[test]
fn a_full_payout_that_begins_with_new_rules_counts_no_birthday_twice() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.issuance.years.full_from = StepKind::BankCent;
    p.issuance.years.back_pay_days = 7;
    let mut l = Life::begin(&p, start);
    l.verify(date(2001, 3, 1), start, YEAR).unwrap();
    l.change(at(2027, 2, 1), |i| i.years.full_from = StepKind::Document);
    // Nobody claims; the check is renewed at the same level.
    l.verify(date(2001, 3, 1), at(2027, 6, 1), YEAR).unwrap();
    l.claim(at(2028, 2, 1)).unwrap();
    assert_eq!(l.created, sum(26));
}

#[test]
fn a_misread_date_costs_no_birthday_that_was_never_paid() {
    // Read as 39 by mistake, the gift, "birthday 40"; then corrected to 30.
    for on in [false, true] {
        let start = at(2027, 1, 4);
        let mut p = past_flows();
        p.issuance.years.on = on;
        p.issuance.years.back_pay_days = 0;
        let mut l = Life::begin(&p, start);
        l.verify(date(1987, 3, 1), start, 20 * YEAR).unwrap();
        l.claim(at(2027, 3, 1)).unwrap();
        l.verify(date(1997, 3, 1), at(2027, 4, 1), 20 * YEAR)
            .unwrap();
        let before = l.created;
        for age in 31..=41 {
            let paid = l.claim(at(2027 + age - 30, 3, 1)).unwrap();
            // Only the fortieth was paid.
            let due = if age == 40 { 0 } else { u64::from(age) * 100 };
            assert_eq!(paid, due, "{on}, {age}");
        }
        let years = (31..=41).sum::<u64>() - 40;
        assert_eq!(l.created, before + years * 100);
    }
}

#[test]
fn a_date_corrected_after_a_birthday_loses_no_year() {
    // Born, corrected to, and the years paid once everything has flowed in.
    for (born, corrected, age) in [
        (date(1987, 3, 1), date(1987, 9, 1), 40),
        (date(1997, 3, 1), date(1986, 3, 1), 41),
        (date(1987, 3, 1), date(1997, 3, 1), 30),
    ] {
        let start = at(2027, 1, 4);
        let mut l = Life::begin(&past_flows(), start);
        l.verify(born, start, 20 * YEAR).unwrap();
        // A birthday under the wrong date.
        l.claim(at(2027, 3, 2)).unwrap();
        l.verify(corrected, at(2027, 4, 1), 20 * YEAR).unwrap();
        l.claim(at(2028, 2, 1)).unwrap();
        for year in 1..=age {
            assert!(l.state.years.is_paid(year), "{born:?}, year {year}");
        }
    }
}

#[test]
fn who_claimed_the_first_year_gets_no_welcome_gift_for_it() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&step_by_step(), start);
    l.prove(StepKind::Selfie, start).unwrap();
    assert_eq!(l.claim(plus(start, WEEK)), Ok(100));
    l.change(at(2027, 2, 1), |i| i.years.on = false);
    l.verify(date(1990, 3, 1), at(2027, 2, 2), YEAR).unwrap();
    assert_eq!(l.claim(at(2027, 2, 20)), Ok(0));
    assert_eq!(l.state.locked_years(), Amount::ZERO);
}

#[test]
fn a_date_corrected_by_a_weak_check_is_not_forgotten() {
    let start = at(2027, 1, 4);
    let mut p = past_flows();
    p.issuance.min_level = capita_core::attributes::VerificationLevel(2);
    let mut l = Life::begin(&p, start);
    l.verify(date(1986, 6, 1), start, 5 * YEAR).unwrap();
    let mut weak = document(1, date(1996, 6, 1), at(2027, 1, 5), 5 * YEAR);
    weak.level = capita_core::attributes::VerificationLevel(1);
    let plan = plan_attest(&l.state, &l.list, &ONE, Some(&weak), None, at(2027, 1, 5)).unwrap();
    l.apply(plan);
    assert_eq!(l.state.years.until, Some(30));
    l.verify(date(1996, 6, 1), at(2027, 1, 6), 5 * YEAR)
        .unwrap();
    assert_eq!(l.state.years.until, Some(30));
}

#[test]
fn neither_a_lender_nor_the_holding_fee_reaches_what_is_locked() {
    let start = at(2027, 1, 4);
    let mut p = step_by_step();
    p.demurrage = DemurrageParams {
        rate: Share::from_ppm(20_000).unwrap(),
        period: Duration::MONTH,
        free_allowance: Amount::ZERO,
    };
    let mut l = Life::begin(&p, start);
    l.prove(StepKind::Selfie, start).unwrap();
    l.state.loan.outstanding = cents(50);
    l.state.loan.lender = Some(capita_core::types::AccountId([9; 32]));
    // `apply` refuses anything but the creation of money.
    let week = plus(start, WEEK);
    l.state.demurrage_settled_at = week;
    assert_eq!(l.claim(week), Ok(100));
    let later = plus(week, 60 * DAY);
    let plan = plan_demurrage(&l.state, l.balance, &l.list, later).unwrap();
    let burnt = match plan.ops[..] {
        [LedgerOp::Burn { amount, .. }] => amount,
        _ => panic!("{:?}", plan.ops),
    };
    assert!(!burnt.is_zero());
    let left = cents(100).checked_sub(burnt).unwrap();
    assert_eq!(plan.state.locked_years(), left);
}

#[test]
fn the_years_begin_with_a_day_and_not_besides_a_rate() {
    let p = past_flows();
    let mut off = p.clone();
    off.issuance.years.on = false;
    let mut next = successor(&off, plus(at(2027, 2, 1), 1));
    next.issuance.years.on = true;
    let now = at(2027, 1, 4);
    assert!(next.validate_successor(&off, now).is_err());
    next.valid_from = at(2027, 2, 1);
    assert_eq!(next.validate_successor(&off, now), Ok(()));
    next.ladder[0].rate = capita_core::types::Rate::new(cents(1), Duration::MONTH).unwrap();
    assert!(next.validate().is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_000))]

    /// The same while the rules change again and again: on, off, another
    /// step with the full payout, another pace. The last years are long
    /// enough for the whole past to flow in, so a year paid twice shows.
    #[test]
    fn no_change_of_the_rules_pays_a_year_twice(
        born in 1967_u16..2027,
        other in 1967_u16..2027,
        days in proptest::collection::vec((0_u8..14, 1_u64..120), 1..40),
    ) {
        let start = at(2027, 1, 4);
        let mut p = step_by_step();
        p.issuance.years.back_pay_days = 7;
        let born = date(born, 2, 10);
        let other = date(other, 9, 5).min(date(2027, 1, 1));
        let mut l = Life::begin(&p, start);
        let mut now = start;
        for (what, wait) in days {
            now = plus(now, wait * DAY);
            let _ = match what {
                0 => l.prove(StepKind::Selfie, now),
                1 => l.prove(StepKind::BankCent, now),
                2 => l.prove(StepKind::FaceCheck, now),
                3 | 4 => l.verify(born, now, YEAR),
                5 => l.verify(other, now, 200 * DAY),
                6 | 7 => l.claim(now).map(|_| ()),
                8 | 9 => {
                    l.change(now, |i| i.years.on = !i.years.on);
                    Ok(())
                }
                10 => {
                    l.change(now, |i| i.years.full_from = StepKind::BankCent);
                    Ok(())
                }
                11 => {
                    l.change(now, |i| i.years.full_from = StepKind::Document);
                    Ok(())
                }
                12 => {
                    l.change(now, |i| i.years.back_pay_days = 7 - i.years.back_pay_days);
                    Ok(())
                }
                _ => Ok(()),
            };
            prop_assert!(l.balance.positive_part() >= l.state.locked_years());
        }
        now = plus(now, DAY);
        l.change(now, |i| {
            i.years.on = true;
            i.years.back_pay_days = 1;
            i.years.full_from = StepKind::Document;
        });
        l.verify(born, now, YEAR).unwrap();
        let _ = l.claim(plus(now, 8 * DAY));
        l.claim(plus(now, 200 * DAY)).unwrap();
        let end = Date::of(plus(now, 200 * DAY)).unwrap();
        let lived = u64::from(born.min(other).age_on(end));
        prop_assert_eq!(l.state.years.left(), 0);
        // Created is what the years marked as paid bring, to the cent.
        let paid = |year: u16| l.state.years.paid >> year & 1 == 1;
        let years: u64 = (1..=127).filter(|y| paid(*y)).map(u64::from).sum();
        let gift = u64::from(paid(0));
        prop_assert_eq!(l.created, (years + gift) * 100);
        prop_assert!(years * 100 <= sum(lived), "{} > {}", years, sum(lived));
    }

    /// Who stays verified loses no year, however often the date of birth is
    /// corrected and the years are switched off and on.
    #[test]
    fn who_stays_verified_gets_every_year(
        dates in proptest::collection::vec((1967_u16..2024, 1_u8..13), 4),
        days in proptest::collection::vec((0_usize..8, 1_u64..200), 1..30),
    ) {
        let mut now = at(2027, 1, 4);
        let dates: Vec<Date> = dates.into_iter().map(|(y, m)| date(y, m, 10)).collect();
        let mut l = Life::begin(&past_flows(), now);
        l.verify(dates[0], now, 40 * YEAR).unwrap();
        for (what, wait) in days {
            now = plus(now, wait * DAY);
            match what {
                0..=3 => l.verify(dates[what], now, 40 * YEAR).unwrap(),
                4 => l.change(now, |i| i.years.on = !i.years.on),
                _ => { let _ = l.claim(now); }
            }
        }
        now = plus(now, DAY);
        l.change(now, |i| {
            i.years.on = true;
            i.years.back_pay_days = 1;
        });
        l.verify(dates[0], now, 40 * YEAR).unwrap();
        now = plus(now, 100 * DAY);
        let _ = l.claim(plus(now, 0));
        l.claim(plus(now, 100 * DAY)).unwrap();
        let age = dates[0].age_on(Date::of(plus(now, 100 * DAY)).unwrap());
        for year in 1..=age {
            prop_assert!(l.state.years.is_paid(year), "year {} of {}", year, age);
        }
    }
}

// ------------------------- an age no document proves (rule 41, ADR 0195)

/// [`past_flows`], where an age counts at most 18 until a document proves it.
fn lid_of_18() -> Params {
    let mut p = past_flows();
    p.issuance.unproven_age = UnprovenAge {
        lid: Some(18),
        proven_from: VerificationLevel(2),
    };
    p
}

impl Life {
    /// Others vouched for the person: the age is what they say it is.
    fn vouched(&mut self, born: Date, when: Timestamp, holds: u64) {
        let att = Attestation {
            level: VerificationLevel(1),
            ..document(1, born, when, holds)
        };
        let plan = plan_attest(&self.state, &self.list, &ONE, Some(&att), None, when).unwrap();
        self.apply(plan);
    }
}

#[test]
fn an_unproven_age_counts_18_and_the_rest_comes_with_the_document() {
    let start = at(2027, 1, 4);
    let born = date(1957, 2, 1);
    let mut l = Life::begin(&lid_of_18(), start);
    l.vouched(born, start, 3 * YEAR);
    // 69 at the check. The past flows in up to year 18, then it waits.
    l.claim(at(2027, 1, 31)).unwrap();
    l.claim(plus(start, 52 * WEEK)).unwrap();
    assert_eq!(l.created, sum(18) + 1_800, "the 70th birthday pays 18");
    assert_eq!(l.state.years.held, cents(5_200));
    l.claim(at(2028, 2, 1)).unwrap();
    assert_eq!(l.created, sum(18) + 2 * 1_800);
    assert_eq!(l.state.years.held, cents(5_200 + 5_300));
    // Renewed without a document: nothing changes.
    l.vouched(born, at(2028, 2, 2), 3 * YEAR);
    assert_eq!(l.claim(at(2028, 2, 3)), Ok(0));
    // The document says the same: all of it, and the past flows on.
    let proof = at(2028, 3, 1);
    l.verify(born, proof, 3 * YEAR).unwrap();
    assert_eq!(l.state.years.held, Amount::ZERO);
    assert_eq!(l.claim(proof), Ok(5_200 + 5_300));
    l.claim(plus(proof, 55 * WEEK)).unwrap();
    let all = sum(69) + 7_000 + 7_100 + 7_200;
    assert_eq!(l.created, all, "as with a document from the start");
    assert_eq!(l.state.years.left(), 0);
}

#[test]
fn younger_than_said_gets_in_proportion_and_nobody_gets_more() {
    let start = at(2027, 1, 4);
    let proof = at(2027, 3, 1);
    let held_then = |said: Date, truly: Date| {
        let mut l = Life::begin(&lid_of_18(), start);
        l.vouched(said, start, 3 * YEAR);
        l.claim(at(2027, 2, 1)).unwrap();
        let before = l.created;
        let flowed = l.state.years.next();
        l.verify(truly, proof, 3 * YEAR).unwrap();
        let paid = l.state.issuance.carried.cents();
        // What of it is the past, which flowed in since the claim.
        let past = sum(u64::from(l.state.years.next()) - 1) - sum(u64::from(flowed) - 1);
        assert_eq!(before, sum(4) + 1_800);
        paid - past
    };
    let seventy = date(1957, 2, 1);
    assert_eq!(held_then(seventy, seventy), 5_200);
    // 66 instead of 70: 48 of the 52 years above 18.
    assert_eq!(held_then(seventy, date(1961, 2, 1)), 4_800);
    assert_eq!(held_then(seventy, date(2009, 2, 1)), 0, "18");
    assert_eq!(held_then(seventy, date(2017, 2, 1)), 0, "a child");
    assert_eq!(held_then(seventy, date(1940, 2, 1)), 5_200, "older");
}

#[test]
fn saying_another_age_first_brings_nothing() {
    let start = at(2027, 1, 4);
    let mut l = Life::begin(&lid_of_18(), start);
    l.vouched(date(1937, 2, 1), start, 3 * YEAR);
    l.claim(at(2027, 2, 1)).unwrap();
    assert_eq!(l.state.years.held, cents(7_200));
    // 90, then 70, then a document that says 60 – or says 90 again.
    l.vouched(date(1957, 2, 1), at(2027, 2, 2), 3 * YEAR);
    assert_eq!(l.state.years.held, cents(5_200));
    let mut again = Life {
        list: l.list.clone(),
        state: l.state.clone(),
        ..l
    };
    l.vouched(date(1937, 2, 1), at(2027, 2, 3), 3 * YEAR);
    assert_eq!(l.state.years.held, cents(5_200), "never more");
    again
        .verify(date(1967, 2, 1), at(2027, 2, 3), 3 * YEAR)
        .unwrap();
    assert_eq!(again.state.issuance.carried, cents(4_200));
}

#[test]
fn what_waits_for_the_document_follows_to_a_new_key() {
    let start = at(2027, 1, 4);
    let born = date(1957, 2, 1);
    let p = lid_of_18();
    let mut l = Life::begin(&p, start);
    l.vouched(born, start, 3 * YEAR);
    l.claim(at(2027, 2, 1)).unwrap();
    let now = at(2027, 2, 2);
    let to = open(2, &p, now);
    let att = Attestation {
        level: VerificationLevel(1),
        ..document(1, born, now, 3 * YEAR)
    };
    let plan = plan_move(&l.state, l.balance, &to, &l.list, &ONE, &att, now).unwrap();
    assert_eq!(plan.to.years.held, cents(5_200));
    assert_eq!(plan.from.years.held, Amount::ZERO);
    // Moved with a document: it comes there.
    let att = document(1, born, now, 3 * YEAR);
    let plan = plan_move(&l.state, l.balance, &to, &l.list, &ONE, &att, now).unwrap();
    assert_eq!(plan.to.years.held, Amount::ZERO);
    assert_eq!(plan.to.issuance.carried, cents(5_200));
}

#[test]
fn what_waits_for_the_document_ends_with_the_account() {
    let start = at(2027, 1, 4);
    let mut p = lid_of_18();
    p.closed_balance = ClosedBalance::Burn;
    let mut l = Life::begin(&p, start);
    l.vouched(date(1957, 2, 1), start, 3 * YEAR);
    l.claim(at(2027, 2, 1)).unwrap();
    assert!(!l.state.years.held.is_zero());
    let plan = plan_set_status(
        &l.state,
        l.balance,
        &l.list,
        &ONE,
        AccountStatus::Closed,
        at(2027, 2, 1),
    )
    .unwrap();
    assert_eq!(plan.state.years.held, Amount::ZERO);
}
