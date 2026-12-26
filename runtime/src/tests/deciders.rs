// Capita Money – capita-runtime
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

//! Who decides, on the whole ledger (ADR 0191): a jury drawn with the
//! secrets the writers' nodes really sent, and the board.

use capita_core::escrow::{Delivery, Stage};
use capita_core::types::{Amount, Date};
use frame_support::BoundedVec;
use pallet_capita_deciders::{Call, Cases, Rules, Sits, Subject};
use pallet_capita_market::Call as Trade;

use super::market::{act, raw, spendable};
use super::*;
use crate::configs::{DecidersRules, MarketOpen, PersonPerDay};
use crate::deciders::rules;
use crate::Deciders;

const SELLER: u8 = 21;
const BUYER: u8 = 22;
/// Members with a date of birth: each has a place in the lot.
const PEOPLE: core::ops::RangeInclusive<u8> = 21..=32;

/// A verified member with a date of birth.
fn joins(n: u8) {
    let open = device_opens(n, pallet_capita::Call::open {}.into());
    assert_ok!(Executive::apply_extrinsic(open).unwrap());
    let now = Credential::now();
    let claim = Claim {
        issuer: IssuerId(0),
        serial: Serial([n; 16]),
        subject: CoreId(raw(n)),
        subject_ref: SubjectRef([n; 32]),
        replaces: None,
        level: VerificationLevel(1),
        residence: None,
        born: Some(Date::new(1980, 5, 17).unwrap()),
        attributes: vec![],
        issued_at: now,
        expires_at: Some(Timestamp::from_secs(now.secs() + 300 * DAY)),
    };
    assert_ok!(act(n, present(claim, None)));
    assert_ok!(act(n, pallet_capita::Call::set_tier { tier: TierId(1) }));
}

/// Four nodes register, the members join; the values are those of the alpha
/// for a small ledger.
fn a_small_ledger() -> BlockNumber {
    MarketOpen::set(&true);
    PersonPerDay::set(&1_000);
    DecidersRules::set(&Rules {
        on: true,
        jury_from: 12,
        min_secrets: 4,
        ..rules()
    });
    four_are_verified();
    start_block(6, 36);
    for who in FOUR {
        assert_ok!(run(who, 2, join_call(who)));
    }
    end_block();
    let mut block = 6;
    for n in PEOPLE {
        block += 1;
        start_block(block, u64::from(block) * 6);
        joins(n);
        end_block();
    }
    block
}

/// The four nodes send their heartbeats in the block now.
fn nodes_beat() {
    for (index, who) in (2u32..).zip(FOUR) {
        assert_ok!(Executive::apply_extrinsic(heartbeat_of(who, index)).unwrap());
    }
}

/// Shift `n` begins; the nodes beat in the next block (the first one is
/// full with the change of writers).
fn shift(n: u32) {
    block(n * HOURS);
    let number = n * HOURS + 1;
    start_block(number, u64::from(number) * 6);
    nodes_beat();
    end_block();
    #[cfg(feature = "try-runtime")]
    Deciders::do_try_state().unwrap();
}

fn who_sits(subject: &Subject<AccountId>) -> Vec<u8> {
    let case = Cases::<Runtime>::get(subject).expect("the case is open");
    let of = |who: &AccountId| PEOPLE.into_iter().find(|n| device(*n).2 == *who);
    case.votes.iter().filter_map(|(who, _)| of(who)).collect()
}

#[test]
fn a_jury_drawn_from_the_members_decides_a_complaint() {
    dev().execute_with(|| {
        let last = a_small_ledger();
        assert_eq!(pallet_capita::Places::<Runtime>::get(), 12);
        let mine = spendable(BUYER);
        start_block(last + 1, u64::from(last + 1) * 6);
        nodes_beat();
        assert_ok!(act(
            BUYER,
            Trade::buy {
                seller: raw(SELLER).into(),
                item: [5; 32],
                order: [6; 32],
                amount: Amount::from_cents(100),
                delivery: Delivery::Shipping,
            }
        ));
        assert_ok!(act(SELLER, Trade::sent { number: 0 }));
        let sale = Subject::Sale(0);
        let open = || Call::open {
            subject: sale.clone(),
            file: [3; 32],
            others: BoundedVec::new(),
        };
        // nobody complained: nothing to decide
        assert!(act(BUYER, open()).is_err());
        assert_ok!(act(
            BUYER,
            Trade::complain {
                number: 0,
                reason: [3; 32]
            }
        ));
        // without a board nobody stands behind the jury
        assert!(act(BUYER, open()).is_err());
        let board = vec![Alice.to_account_id()].try_into().unwrap();
        assert_ok!(Deciders::set_board(RuntimeOrigin::root(), board));
        // a stranger opens nothing
        assert!(act(23, open()).is_err());
        assert_ok!(act(BUYER, open()));
        end_block();
        assert_eq!(spendable(BUYER), mine - 100);

        // shift 1: the chance of shift 0 was known in part. Shift 2: lots.
        shift(1);
        assert!(who_sits(&sale).is_empty());
        shift(2);
        let five = who_sits(&sale);
        assert_eq!(five.len(), 5);
        assert!(!five.contains(&BUYER) && !five.contains(&SELLER));
        for n in &five {
            assert_eq!(Sits::<Runtime>::get(device(*n).2), Some(sale.clone()));
        }

        let number = 2 * HOURS + 2;
        start_block(number, u64::from(number) * 6);
        let say = |answer| Call::answer {
            subject: sale.clone(),
            answer: Some(answer),
        };
        assert!(act(BUYER, say(1)).is_err());
        assert_ok!(act(five[0], say(2)));
        assert_ok!(act(five[1], say(0)));
        assert_ok!(act(five[2], say(1)));
        assert_eq!(spendable(BUYER), mine - 100);
        assert_ok!(act(five[3], say(1)));
        // the buyer has it back, and nothing stands on the seller's record
        assert_eq!(spendable(BUYER), mine);
        let sale = pallet_capita_market::Purchases::<Runtime>::get(0).unwrap();
        assert_eq!(sale.stage, Stage::Refunded);
        assert_eq!(pallet_capita_market::Sellers::<Runtime>::iter().count(), 0);
        assert_eq!(Cases::<Runtime>::iter().count(), 0);
        end_block();
    });
}

#[test]
fn the_board_decides_a_stopped_key_move_whatever_the_number_of_members() {
    dev().execute_with(|| {
        DecidersRules::set(&Rules {
            on: true,
            jury_from: 0,
            ..rules()
        });
        charlie_is_verified();
        start_block(2, 3_606);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let mut again = claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 2, 365);
        again.subject_ref = SubjectRef(Charlie.public().0);
        assert_ok!(run(Dave, 1, request_move(again)));
        let subject = Subject::Move(Charlie.to_account_id());
        let board: Vec<AccountId> = [Alice, Bob, Eve].map(|w| w.to_account_id()).to_vec();
        assert_ok!(Deciders::set_board(
            RuntimeOrigin::root(),
            board.try_into().unwrap()
        ));
        let open = |who: Sr25519Keyring| {
            Deciders::open(
                RuntimeOrigin::signed(who.to_account_id()),
                subject.clone(),
                [1; 32],
                BoundedVec::new(),
            )
        };
        // it waits, but nobody stopped it
        assert!(open(Bob).is_err());
        assert_ok!(run(
            Charlie,
            2,
            pallet_capita_credential::Call::stop_move {}
        ));
        assert_ok!(open(Bob));
        let say = |who: Sr25519Keyring, answer| {
            Deciders::answer(
                RuntimeOrigin::signed(who.to_account_id()),
                subject.clone(),
                Some(answer),
            )
        };
        assert!(say(Dave, 1).is_err());
        assert_ok!(say(Alice, 1));
        assert_ok!(say(Bob, 0));
        assert_eq!(level(Dave), 0);
        assert_ok!(say(Eve, 1));
        assert_eq!(level(Dave), capita_rules::alpha::DOCUMENT_LEVEL);
        assert_eq!(Cases::<Runtime>::iter().count(), 0);
        end_block();
    });
}

#[test]
fn the_rules_of_the_alpha_open_no_case() {
    dev().execute_with(|| {
        let alpha = rules();
        assert!(!alpha.on);
        assert_eq!((alpha.jury_from, alpha.seats), (1_000, 5));
        assert_eq!((alpha.answer_within, alpha.wait_for_lot), (168, 48));
        start_block(1, 6);
        assert_noop!(
            Deciders::open(
                RuntimeOrigin::signed(Bob.to_account_id()),
                Subject::Sale(0),
                [0; 32],
                BoundedVec::new()
            ),
            pallet_capita_deciders::Error::<Runtime>::Off
        );
    });
}
