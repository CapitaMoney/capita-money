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

//! The funnel pattern (owner H3, ADR 0046): what passes a payout on, and
//! when a receiver's count goes up and down.

#![allow(
    missing_docs,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use capita_core::funnel::{gone, paid, paid_out, FunnelRules, Pass};
use capita_core::types::{AccountId, Amount, Duration, Share, Timestamp};

const DAY: u64 = 86_400;
const HARVESTER: AccountId = AccountId([7; 32]);
const BAKER: AccountId = AccountId([8; 32]);

fn rules() -> FunnelRules {
    FunnelRules {
        pass_share: Share::from_ppm(900_000).unwrap(),
        pass_within: Duration::from_secs(30 * DAY),
    }
}
fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}
fn at(day: u64) -> Timestamp {
    Timestamp::from_secs(1_800_000_000 + day * DAY)
}
fn payout(n: u64) -> Pass {
    paid_out(None, cents(n), at(0)).unwrap().pass.unwrap()
}
/// Runs payments over a record; the receivers added.
fn pay(mut pass: Pass, payments: &[(AccountId, u64, u64)]) -> (Pass, Vec<AccountId>) {
    let mut added = Vec::new();
    for &(to, amount, day) in payments {
        if let Some(step) = paid(Some(&pass), to, cents(amount), at(day), &rules()).unwrap() {
            assert_eq!(step.remove, None);
            added.extend(step.add);
            pass = step.pass.unwrap();
        }
    }
    (pass, added)
}

#[test]
fn almost_all_of_a_payout_to_one_address_passes_it_on() {
    let (pass, added) = pay(payout(1_800), &[(HARVESTER, 1_620, 2)]);
    assert!(pass.passed);
    assert_eq!(added, [HARVESTER]);
}

#[test]
fn less_than_the_share_does_not() {
    let (pass, added) = pay(payout(1_800), &[(HARVESTER, 1_619, 2)]);
    assert!(!pass.passed);
    assert!(added.is_empty());
    assert_eq!(pass.to, Some(HARVESTER));
}

#[test]
fn payments_in_pieces_add_up_and_count_once() {
    let (pass, added) = pay(
        payout(1_000),
        &[
            (HARVESTER, 500, 1),
            (HARVESTER, 400, 2),
            (HARVESTER, 100, 3),
        ],
    );
    assert!(pass.passed);
    assert_eq!(pass.sent, cents(900));
    assert_eq!(added, [HARVESTER]);
}

#[test]
fn a_larger_payment_elsewhere_becomes_the_candidate() {
    // Bread first, then the harvester: still seen.
    let (pass, added) = pay(payout(1_000), &[(BAKER, 50, 1), (HARVESTER, 920, 2)]);
    assert_eq!(added, [HARVESTER]);
    assert_eq!(pass.to, Some(HARVESTER));
    // A smaller payment elsewhere changes nothing.
    let (pass, added) = pay(payout(1_000), &[(HARVESTER, 600, 1), (BAKER, 50, 2)]);
    assert_eq!((pass.to, pass.sent), (Some(HARVESTER), cents(600)));
    assert!(added.is_empty());
}

#[test]
fn spending_the_payout_in_many_places_is_no_funnel() {
    let (pass, added) = pay(
        payout(1_000),
        &[(BAKER, 300, 1), (HARVESTER, 300, 2), (BAKER, 300, 3)],
    );
    assert!(!pass.passed);
    assert!(added.is_empty());
}

#[test]
fn only_payments_within_the_time_count() {
    let (pass, added) = pay(payout(1_000), &[(HARVESTER, 950, 31)]);
    assert!(!pass.passed && pass.to.is_none());
    assert!(added.is_empty());
    let (pass, _) = pay(payout(1_000), &[(HARVESTER, 950, 30)]);
    assert!(pass.passed);
}

#[test]
fn without_a_payout_nothing_is_kept() {
    assert_eq!(paid(None, HARVESTER, cents(5), at(0), &rules()), Ok(None));
    assert_eq!(paid_out(None, cents(0), at(0)), None);
    assert_eq!(gone(None), None);
}

#[test]
fn a_tiny_payout_needs_at_least_a_cent() {
    let (pass, _) = pay(payout(1), &[(HARVESTER, 1, 1)]);
    assert!(pass.passed);
}

#[test]
fn the_next_payout_or_the_end_of_the_account_takes_the_count_back() {
    let (passed, _) = pay(payout(1_000), &[(HARVESTER, 1_000, 1)]);
    let next = paid_out(Some(&passed), cents(1_000), at(365)).unwrap();
    assert_eq!(next.remove, Some(HARVESTER));
    assert_eq!(next.pass.unwrap().to, None);
    let end = gone(Some(&passed)).unwrap();
    assert_eq!((end.pass, end.remove), (None, Some(HARVESTER)));
    // A record that did not count takes nothing back.
    let open = payout(1_000);
    assert_eq!(paid_out(Some(&open), cents(5), at(1)).unwrap().remove, None);
    assert_eq!(gone(Some(&open)).unwrap().remove, None);
}
