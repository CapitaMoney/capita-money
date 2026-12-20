// Capita Money – capita-core
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! An account that slept across many versions of the rules catches up
//! window by window, and gets and pays exactly what one call would have
//! accounted at once (ADR 0043).

#![allow(
    missing_docs,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use capita_core::account::{AccountState, AccountStatus};
use capita_core::demurrage::plan_demurrage;
use capita_core::errors::CoreError;
use capita_core::history::{plan_catch_up, reaches_back_to, MAX_VERSIONS_PER_CALL};
use capita_core::issuance::plan_claim;
use capita_core::params::{in_force_at, Params};
use capita_core::plan::Plan;
use capita_core::ports::{FlatPayout, LedgerOp};
use capita_core::types::{Amount, Balance, Date, Duration, Rate, Share, Timestamp};
use common::{cents, open_verified, params, secs, successor, ts, DAY, MINUTE};

/// Every day one weighted year of age is paid 2.00.
const PAID: FlatPayout = FlatPayout(Amount::from_cents(200));

/// Versions of the rules, one every ten days from `T0`: the rate of the
/// verified step and the demurrage change with each; no claim window.
fn history(n: u32, ripening: u64) -> Vec<Params> {
    let mut first = params();
    first.valid_from = ts(0);
    first.claim_window = Duration::ZERO;
    first.ripening = secs(ripening);
    first.issuance.age_group.kids.group_weight = capita_core::types::Factor::ONE;
    first.issuance.age_group.working.group_weight = capita_core::types::Factor::ONE;
    first.issuance.age_group.pension.group_weight = capita_core::types::Factor::ONE;
    first.issuance.gni.default = cents(100_000_000);
    let mut list = vec![first];
    for k in 1..n {
        let mut next = successor(list.last().unwrap(), ts(u64::from(k) * 10 * DAY));
        let k = u64::from(k);
        next.ladder[1].rate = Rate::new(cents(1 + k % 3), secs(MINUTE)).unwrap();
        next.demurrage.rate = Share::from_ppm(u32::try_from((k % 4) * 5_000).unwrap()).unwrap();
        list.push(next);
    }
    list
}

/// An account verified at `T0`, born on 3 March 1990, holding 1,000.00.
fn sleeper(list: &[Params]) -> (AccountState, Balance) {
    let mut state = open_verified(1, 1, &list[0], ts(0));
    state.born = Some(Date::new(1990, 3, 3).unwrap());
    (state, Balance::from_cents(100_000))
}

fn burnt(plan: &Plan) -> u64 {
    plan.ops
        .iter()
        .map(|op| match op {
            LedgerOp::Burn { amount, .. } => amount.cents(),
            _ => 0,
        })
        .sum()
}

fn minted(plan: &Plan) -> u64 {
    plan.ops
        .iter()
        .map(|op| match op {
            LedgerOp::Mint { amount, .. } => amount.cents(),
            _ => 0,
        })
        .sum()
}

fn less(balance: Balance, cents: u64) -> Balance {
    balance.checked_debit(Amount::from_cents(cents)).unwrap()
}

/// Settle and claim at `now`, with the versions from `from` on.
fn settle_and_claim(
    state: &AccountState,
    balance: Balance,
    list: &[Params],
    now: Timestamp,
) -> (u64, u64, AccountState) {
    let settled = plan_demurrage(state, balance, list, now).unwrap();
    let charged = burnt(&settled);
    let claim = plan_claim(&settled.state, list, &PAID, now).unwrap();
    (charged, minted(&claim), claim.state)
}

/// The index of the version in force at `t`.
fn index_at(list: &[Params], t: Timestamp) -> usize {
    list.iter().rposition(|p| p.valid_from <= t).unwrap()
}

/// Catches up window by window, then settles and claims with the window
/// left; answers what was burnt, what was minted, how many catch-ups.
fn step_by_step(list: &[Params], now: Timestamp) -> (u64, u64, u32, AccountState) {
    let (mut state, mut balance) = sleeper(list);
    let current = in_force_at(list, now).unwrap().clone();
    let charging = !current.demurrage.rate.is_zero();
    let max = MAX_VERSIONS_PER_CALL as usize;
    let mut charged = 0;
    let mut steps = 0;
    loop {
        let from = index_at(list, reaches_back_to(&state, true, charging, now));
        if list.len() - from <= max {
            let (more, paid, state) = settle_and_claim(&state, balance, &list[from..], now);
            return (charged + more, paid, steps, state);
        }
        let window = &list[from..from + max];
        let upto = window.last().unwrap().valid_from.min(now);
        let plan = plan_catch_up(&state, balance, window, &current, &PAID, upto, now).unwrap();
        assert!(minted(&plan) == 0, "a catch-up mints nothing");
        charged += burnt(&plan);
        balance = less(balance, burnt(&plan));
        state = plan.state;
        steps += 1;
    }
}

#[test]
fn a_sleeper_gets_and_pays_what_one_call_would_account() {
    for ripening in [0, DAY, 25 * DAY] {
        let list = history(60, ripening);
        let now = ts(601 * DAY + 3_333);
        let (state, balance) = sleeper(&list);
        let (charged, paid, at_once) = settle_and_claim(&state, balance, &list, now);
        let (charged_b, paid_b, steps, stepwise) = step_by_step(&list, now);
        assert!(steps >= 3, "the sleeper needed several catch-ups");
        assert!(charged > 0 && paid > 0);
        assert_eq!((charged_b, paid_b), (charged, paid), "ripening {ripening}");
        assert_eq!(stepwise.issuance.paid_until, at_once.issuance.paid_until);
        assert_eq!(stepwise.demurrage_carry, at_once.demurrage_carry);
        assert_eq!(stepwise.issuance.carried, Amount::ZERO);
    }
}

#[test]
fn a_call_needs_the_rules_from_where_the_account_stands() {
    let list = history(3, 0);
    let (mut state, _) = sleeper(&list);
    state.issuance.paid_until = ts(5);
    state.demurrage_settled_at = ts(2);
    let now = ts(100);
    assert_eq!(reaches_back_to(&state, true, false, now), ts(5));
    assert_eq!(reaches_back_to(&state, true, true, now), ts(2));
    // A payment only settles: what the account is entitled to waits.
    assert_eq!(reaches_back_to(&state, false, false, now), now);
    assert_eq!(reaches_back_to(&state, false, true, now), ts(2));
    state.status = AccountStatus::Frozen;
    assert_eq!(reaches_back_to(&state, true, false, now), now);
    state.status = AccountStatus::Closed;
    assert_eq!(reaches_back_to(&state, true, true, now), now);
}

#[test]
fn a_catch_up_ends_where_a_version_begins() {
    let list = history(20, 0);
    let (state, balance) = sleeper(&list);
    let now = ts(300 * DAY);
    let current = in_force_at(&list, now).unwrap();
    let window = &list[..16];
    let between = ts(150 * DAY + 1);
    assert_eq!(
        plan_catch_up(&state, balance, window, current, &PAID, between, now).map(|_| ()),
        Err(CoreError::OutOfRange(
            "catch-up only up to the start of a version or now"
        ))
    );
    let mut closed = state.clone();
    closed.status = AccountStatus::Closed;
    let upto = window[15].valid_from;
    assert!(matches!(
        plan_catch_up(&closed, balance, window, current, &PAID, upto, now),
        Err(CoreError::AccountNotActive(_))
    ));
    let plan = plan_catch_up(&state, balance, window, current, &PAID, upto, now).unwrap();
    assert_eq!(plan.state.issuance.paid_until, upto);
    assert_eq!(plan.state.demurrage_settled_at, upto);
    assert_eq!(plan.state.revision, state.revision + 1);
}

#[test]
fn with_a_claim_window_the_catch_up_lets_lapse_what_any_claim_would() {
    let mut list = history(20, 0);
    for p in &mut list {
        p.claim_window = secs(14 * DAY);
    }
    let (state, balance) = sleeper(&list);
    let now = ts(300 * DAY);
    let current = in_force_at(&list, now).unwrap().clone();
    let upto = list[15].valid_from;
    let plan = plan_catch_up(&state, balance, &list[..16], &current, &PAID, upto, now).unwrap();
    assert_eq!(plan.state.issuance.paid_until, upto, "lapsed, not paid");
    assert_eq!(plan.state.issuance.carried, Amount::ZERO);
    // A claim now pays the last 14 days only, with or without the catch-up.
    let (_, paid, _) = settle_and_claim(&state, balance, &list, now);
    let settled =
        plan_demurrage(&plan.state, less(balance, burnt(&plan)), &list[15..], now).unwrap();
    let claim = plan_claim(&settled.state, &list[15..], &PAID, now).unwrap();
    assert_eq!(minted(&claim), paid);
}
