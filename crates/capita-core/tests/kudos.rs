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

//! Kudos reserved for somebody without an account (rule 38, ADR 0048):
//! what is held back, when a reservation ends, claims and moves.

#![allow(
    missing_docs,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use capita_core::kudos::{
    claim, claim_message, held, merge, reserve, KudosError, KudosRules, Reservation,
    CLAIM_MESSAGE_LEN,
};
use capita_core::types::{AccountId, Amount, Duration, Timestamp};

const DAY: u64 = 86_400;
const RULES: KudosRules = KudosRules {
    reserve_for: Duration::from_secs(90 * DAY),
    max_open: 3,
};
const fn at(day: u64) -> Timestamp {
    Timestamp::from_secs(1_800_000_000 + day * DAY)
}
const fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}

#[test]
fn a_reservation_holds_back_its_amount_for_ninety_days() {
    let change = reserve(&[], [1; 32], cents(500), cents(800), at(0), RULES).unwrap();
    assert!(change.gone.is_empty());
    assert_eq!(
        change.open,
        vec![Reservation {
            key: [1; 32],
            amount: cents(500),
            until: at(90),
        }]
    );
    assert_eq!(held(&change.open, at(0)).unwrap(), cents(500));
    assert_eq!(
        held(&change.open, Timestamp::from_secs(at(90).secs() - 1)).unwrap(),
        cents(500)
    );
    // Unclaimed after 90 days: nothing held, the Capita are the giver's again.
    assert_eq!(held(&change.open, at(90)).unwrap(), Amount::ZERO);
}

#[test]
fn only_free_capita_can_be_reserved() {
    assert_eq!(
        reserve(&[], [1; 32], cents(801), cents(800), at(0), RULES),
        Err(KudosError::NotEnough)
    );
    assert_eq!(
        reserve(&[], [1; 32], Amount::ZERO, cents(800), at(0), RULES),
        Err(KudosError::NothingToReserve)
    );
}

#[test]
fn a_giver_has_at_most_max_open_and_ended_ones_make_room() {
    let mut open = Vec::new();
    for k in 1..=3u8 {
        open = reserve(
            &open,
            [k; 32],
            cents(1),
            cents(100),
            at(u64::from(k)),
            RULES,
        )
        .unwrap()
        .open;
    }
    assert_eq!(
        reserve(&open, [9; 32], cents(1), cents(100), at(10), RULES),
        Err(KudosError::TooMany)
    );
    // Day 91: the first (reserved on day 1) has ended and leaves the list.
    let change = reserve(&open, [9; 32], cents(1), cents(100), at(91), RULES).unwrap();
    assert_eq!(change.gone, vec![[1; 32]]);
    assert_eq!(change.open.len(), 3);
    assert_eq!(held(&change.open, at(91)).unwrap(), cents(3));
}

#[test]
fn a_claim_takes_out_its_reservation_and_nothing_else() {
    let open = reserve(&[], [1; 32], cents(500), cents(900), at(0), RULES)
        .unwrap()
        .open;
    let open = reserve(&open, [2; 32], cents(300), cents(400), at(1), RULES)
        .unwrap()
        .open;
    let (amount, change) = claim(&open, &[1; 32], at(5)).unwrap();
    assert_eq!(amount, cents(500));
    assert_eq!(change.gone, vec![[1; 32]]);
    assert_eq!(change.open.len(), 1);
    assert_eq!(change.open[0].key, [2; 32]);
    assert_eq!(
        claim(&change.open, &[1; 32], at(5)),
        Err(KudosError::NotReserved)
    );
}

#[test]
fn an_ended_reservation_cannot_be_claimed() {
    let open = reserve(&[], [1; 32], cents(500), cents(900), at(0), RULES)
        .unwrap()
        .open;
    assert_eq!(claim(&open, &[1; 32], at(90)), Err(KudosError::Expired));
    assert!(claim(&open, &[1; 32], at(89)).is_ok());
}

#[test]
fn reservations_follow_a_move_as_far_as_they_fit() {
    let mut old = Vec::new();
    for k in 1..=3u8 {
        old = reserve(
            &old,
            [k; 32],
            cents(10),
            cents(100),
            at(u64::from(k)),
            RULES,
        )
        .unwrap()
        .open;
    }
    let new = reserve(&[], [7; 32], cents(1), cents(100), at(2), RULES)
        .unwrap()
        .open;
    // Day 91: the old key's first has ended; two of its live ones fit.
    let change = merge(&new, &old, at(91), RULES.max_open);
    assert_eq!(
        change.open.iter().map(|r| r.key[0]).collect::<Vec<_>>(),
        vec![7, 2, 3]
    );
    assert_eq!(change.gone, vec![[1; 32]]);
    let crowded = merge(&change.open, &old, at(91), RULES.max_open);
    assert_eq!(crowded.open.len(), 3);
    assert_eq!(crowded.gone, vec![[1; 32], [2; 32], [3; 32]]);
}

#[test]
fn the_claim_message_names_key_and_receiver() {
    let m = claim_message(&[1; 32], &AccountId([2; 32]));
    assert_eq!(m.len(), CLAIM_MESSAGE_LEN);
    assert_eq!(&m[..18], b"capita kudos claim");
    assert_eq!(&m[18..50], &[1; 32]);
    assert_eq!(&m[50..], &[2; 32]);
}
