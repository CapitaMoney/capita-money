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

use capita_ballot::jury::{make, JuryContext};
use capita_ballot::trustee::side::partials;
use capita_ballot::Point;
use capita_core::escrow::{Delivery, Stage};
use capita_core::types::{Amount, Date};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;
use frame_support::BoundedVec;
use pallet_capita_deciders::{Ballots, Call, Cases, Rules, Sits, Subject};
use pallet_capita_market::Call as Trade;

use super::market::{act, cents_of, raw, spendable};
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
        level: VerificationLevel(2),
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
    Deciders::do_try_state().unwrap();
}

/// Trustees of the secret ballot, as if they had just made their key: three
/// of five open a sum. How they make it: `tests.rs`, the secret ballot.
const TRUSTEES: core::ops::RangeInclusive<u8> = 101..=105;

fn share(number: u16) -> Scalar {
    let x = Scalar::from(u64::from(number));
    Scalar::from(5_u64) + Scalar::from(7_u64) * x + Scalar::from(11_u64) * x * x
}

pub(crate) fn a_council_stands() {
    let public = |secret: Scalar| Point::of(&(secret * G));
    let all: Vec<AccountId> = TRUSTEES.map(|n| AccountId::from([n; 32])).collect();
    let flags = BoundedVec::truncate_from(vec![true; 5]);
    pallet_capita_ballot::Councils::<Runtime>::insert(
        0,
        pallet_capita_ballot::Council {
            trustees: BoundedVec::truncate_from(all),
            threshold: 3,
            box_keys: BoundedVec::truncate_from(vec![None; 5]),
            dealt: flags.clone(),
            checked: flags,
            out: BoundedVec::truncate_from(vec![None; 5]),
            state: pallet_capita_ballot::CouncilState::Ready,
            step_ends: 0,
            key: Some(public(Scalar::from(5_u64))),
        },
    );
    pallet_capita_ballot::NextCouncil::<Runtime>::put(1);
    for number in 1..=5 {
        pallet_capita_ballot::ShareKeys::<Runtime>::insert(0, number, public(share(number)));
    }
}

/// Fixed, so that a test that fails fails again.
fn dice() -> rand_chacha::ChaCha20Rng {
    rand_chacha::rand_core::SeedableRng::seed_from_u64(97)
}

/// What the phone of somebody drawn sends.
fn sealed(n: u8, subject: &Subject<AccountId>, said: u8) -> Call<Runtime> {
    sealed_by(raw(n), subject, said)
}

/// The same for whoever was drawn by the name `juror`.
pub(crate) fn sealed_by(juror: [u8; 32], subject: &Subject<AccountId>, said: u8) -> Call<Runtime> {
    let case = Cases::<Runtime>::get(subject).unwrap();
    let context = JuryContext {
        scope: Deciders::scope(subject, &case),
        key: Ballots::<Runtime>::get(subject).unwrap().key,
        answers: case.answers,
        juror: &juror,
    };
    Call::answer_sealed {
        subject: subject.clone(),
        answer: make::answer(&context, said, &mut dice()).unwrap(),
    }
}

/// A trustee opens their part of the sum.
pub(crate) fn counts(number: u16, subject: &Subject<AccountId>) -> sp_runtime::DispatchResult {
    let case = Cases::<Runtime>::get(subject).unwrap();
    let parts = partials(
        &Deciders::scope(subject, &case),
        number,
        &share(number),
        &Ballots::<Runtime>::get(subject).unwrap().sum,
        &mut dice(),
    )
    .unwrap();
    let who = AccountId::from([100 + u8::try_from(number).unwrap(); 32]);
    Deciders::count(
        RuntimeOrigin::signed(who),
        subject.clone(),
        BoundedVec::truncate_from(parts),
    )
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
        a_council_stands();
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
        assert!(act(BUYER, sealed(BUYER, &sale, 1)).is_err());
        let open = Call::answer {
            subject: sale.clone(),
            answer: Some(1),
        };
        assert!(act(five[0], open).is_err());
        for (n, said) in five.iter().zip([2, 0, 1, 1, 1]) {
            assert_ok!(act(*n, sealed(*n, &sale, said)));
        }
        // Everybody has answered, and nobody knows what.
        let case = Cases::<Runtime>::get(&sale).unwrap();
        assert!(case
            .votes
            .iter()
            .all(|(_, said)| *said == Some(pallet_capita_deciders::ANSWERED)));
        assert_ok!(counts(1, &sale));
        assert_ok!(counts(4, &sale));
        assert_eq!(spendable(BUYER), mine - 100);
        assert_ok!(counts(5, &sale));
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
        let board = members_of_the_board();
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
        // A new key has no quota of its own, and no quarrel yet either.
        let words = |n: u8| Call::say {
            subject: subject.clone(),
            words: [n; 32],
        };
        let desk = |n: u8| pallet_capita_deciders::Desk {
            box_key: [n; 32],
            sign_key: [n; 32],
        };
        assert_eq!(
            Executive::apply_extrinsic(signed(Dave, 2, words(4).into())),
            Err(not_let_in(pallet_capita_quota::NOT_FOR_NEW_KEYS))
        );
        assert_ok!(open(Bob));
        // Both keys are heard (ADR 0196), though one is locked and behind the
        // other stands nobody.
        assert_ok!(run(Dave, 2, words(4)));
        assert_ok!(run(Dave, 3, Call::set_desk { desk: desk(4) }));
        assert_ok!(run(Charlie, 3, words(3)));
        assert_ok!(run(Charlie, 4, Call::set_desk { desk: desk(3) }));
        let desks = || pallet_capita_deciders::Desks::<Runtime>::iter().count();
        assert_eq!(
            pallet_capita_deciders::Said::<Runtime>::get(&subject).len(),
            3
        );
        assert_eq!(desks(), 2);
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
        // Whoever has the old phone reads nothing with it any more.
        assert_eq!(desks(), 0);
        // And with an account that is gone its desk is.
        assert_ok!(Deciders::set_desk(
            RuntimeOrigin::signed(Dave.to_account_id()),
            desk(5)
        ));
        assert_eq!(desks(), 1);
        <crate::identity::WaitingMoves as pallet_capita::Moves>::closed(&CoreId(
            Dave.to_account_id().into(),
        ));
        assert_eq!(desks(), 0);
        end_block();
    });
}

/// Three with an account: nobody else speaks.
pub(super) fn members_of_the_board() -> Vec<AccountId> {
    let all = [Alice, Bob, Eve].map(|w| w.to_account_id()).to_vec();
    for who in &all {
        if pallet_capita::Accounts::<Runtime>::get(CoreId(who.clone().into())).is_none() {
            assert_ok!(Capita::open(RuntimeOrigin::signed(who.clone())));
        }
    }
    all
}

/// Rules 27 and 28 (ADR 0192): the board says a reported song is stolen, and
/// its finder is paid out of the thief's other sale. Of a second song nobody
/// asked the seller; they say so later, and the board takes that back.
#[test]
fn a_finder_is_paid_and_a_late_objection_is_heard() {
    const FINDER: u8 = 23;
    dev().execute_with(|| {
        MarketOpen::set(&true);
        PersonPerDay::set(&1_000);
        DecidersRules::set(&Rules {
            on: true,
            ..rules()
        });
        start_block(1, 0);
        for n in [SELLER, BUYER, FINDER] {
            joins(n);
        }
        end_block();
        start_block(2, 3 * DAY);
        assert_ok!(act(BUYER, pallet_capita::Call::claim {}));
        let first = Capita::id(device(SELLER).2);
        let song = |n: u8| capita_goods::fingerprint::ContentHash([n; 32]);
        for n in [7, 8, 9] {
            pallet_capita_works::Works::<Runtime>::insert(
                song(n),
                pallet_capita_works::Work {
                    seller: first,
                    registered: Capita::now(),
                    prints: [0; 32],
                    stolen: false,
                },
            );
        }
        let board = members_of_the_board();
        assert_ok!(Deciders::set_board(
            RuntimeOrigin::root(),
            board.try_into().unwrap()
        ));
        let start = [SELLER, BUYER, FINDER].map(cents_of);
        for (number, n, cents) in [(0, 7, 60), (1, 8, 80)] {
            assert_ok!(act(
                BUYER,
                Trade::buy {
                    seller: raw(SELLER).into(),
                    item: [n; 32],
                    order: [n; 32],
                    amount: Amount::from_cents(cents),
                    delivery: Delivery::Digital,
                }
            ));
            assert_ok!(act(SELLER, Trade::sent { number }));
            assert_ok!(act(BUYER, Trade::confirm { number }));
        }
        let says = |who: Sr25519Keyring, call: Call<Runtime>| {
            RuntimeCall::from(call).dispatch(RuntimeOrigin::signed(who.to_account_id()))
        };
        let open = |subject: &Subject<AccountId>| {
            says(
                Alice,
                Call::open {
                    subject: subject.clone(),
                    file: [1; 32],
                    others: BoundedVec::new(),
                },
            )
        };
        let decided = |subject: &Subject<AccountId>, answer| {
            assert_ok!(open(subject));
            for who in [Alice, Bob] {
                let subject = subject.clone();
                let answer = Some(answer);
                assert_ok!(says(who, Call::answer { subject, answer }));
            }
        };
        let report = |n: u8| pallet_capita_works::Call::report {
            item: song(n),
            within: None,
            reason: [4; 32],
        };

        // Off, as in the alpha.
        let off = pallet_capita_works::Error::<Runtime>::ReportsOff;
        assert_eq!(act(FINDER, report(7)), Err(off.into()));
        crate::configs::GoodsRules::set(&capita_goods::GoodsParams {
            reports: true,
            ..crate::configs::GoodsRules::get()
        });
        assert_ok!(act(FINDER, report(7)));
        // The seller has the first word; until then there is nothing to vote on.
        let stolen = Subject::Work(0);
        assert!(open(&stolen).is_err());
        assert_ok!(act(
            SELLER,
            pallet_capita_works::Call::object {
                number: 0,
                reason: [5; 32]
            }
        ));
        let parties = |subject: &Subject<AccountId>| {
            <crate::deciders::Quarrels as pallet_capita_deciders::Subjects<_>>::look(subject)
                .unwrap()
                .parties
        };
        assert_eq!(parties(&stolen), vec![device(SELLER).2, device(FINDER).2]);
        decided(&stolen, 2);
        // Stolen on purpose starts at the second step.
        let position =
            |of: CoreId| pallet_capita_works::Records::<Runtime>::get(of).map_or(0, |r| r.position);
        assert_eq!(position(first), 2);
        let owed = pallet_capita_market::Rewards::<Runtime>::get(first);
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[0].left, Amount::from_cents(60));

        // The second violation, without a word to the seller before.
        assert_ok!(act(FINDER, report(9)));
        assert_ok!(crate::Works::take_down(
            RuntimeOrigin::root(),
            song(9),
            true,
            [0; 32]
        ));
        assert_eq!(position(first), 3);
        let late = Subject::Late(1);
        assert!(open(&late).is_err());
        assert_ok!(act(
            SELLER,
            pallet_capita_works::Call::object {
                number: 1,
                reason: [6; 32]
            }
        ));
        // It is not the question about a held work, and whoever reported it
        // judges neither.
        assert!(open(&Subject::Work(1)).is_err());
        assert_eq!(parties(&late), vec![device(SELLER).2, device(FINDER).2]);
        decided(&late, 0);
        assert_eq!(position(first), 2);
        assert!(open(&late).is_err());
        assert!(
            !pallet_capita_works::Works::<Runtime>::get(song(9))
                .unwrap()
                .stolen
        );

        // The money: the buyer has the stolen song's price back, the other
        // sale pays the finder first. While the seller may not be paid, the
        // finder waits with them: both or none.
        let sale = |n| pallet_capita_market::Purchases::<Runtime>::get(n).unwrap();
        let record = pallet_capita_works::Records::<Runtime>::get(first).unwrap();
        let banned = Timestamp::from_secs(sale(1).due.secs() + DAY);
        pallet_capita_works::Records::<Runtime>::insert(
            first,
            capita_goods::sanction::Record {
                full_until: Some(banned),
                ..record
            },
        );
        let due = sale(1).due;
        end_block();
        start_block(3, due.secs() - T0 + 6);
        for number in [0, 1] {
            // The block hook may have been here first.
            let _ = act(BUYER, Trade::settle { number });
        }
        assert_eq!(sale(0).stage, Stage::Refunded);
        assert_eq!(sale(1).stage, Stage::Accepted);
        assert_eq!([SELLER, BUYER, FINDER].map(cents_of), start);
        let owed = pallet_capita_market::Rewards::<Runtime>::get(first);
        assert_eq!(owed[0].left, Amount::from_cents(60));
        let due = sale(1).due.max(banned);
        end_block();
        start_block(4, due.secs() - T0 + 6);
        let _ = act(BUYER, Trade::settle { number: 1 });
        assert_eq!(sale(1).stage, Stage::Paid);
        assert_eq!(
            [SELLER, BUYER, FINDER].map(cents_of),
            [start[0] + 20, start[1] - 80, start[2] + 60]
        );
        assert_eq!(pallet_capita_market::Rewards::<Runtime>::iter().count(), 0);
        crate::Market::do_try_state().unwrap();
        crate::Works::do_try_state().unwrap();
        Deciders::do_try_state().unwrap();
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
        assert_eq!(alpha.count_within, 72);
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

/// Hosts and phones read cases, words and desks as `capita-market` has them
/// (ADR 0196).
#[test]
fn hosts_read_a_case_as_the_ledger_writes_it() {
    use capita_market::{chain, hearing};
    use pallet_capita_deciders::{Board, Desk, Desks, Said};

    dev().execute_with(|| {
        let who = |n: u8| device(n).2;
        let subjects = [
            (Subject::Sale(7), hearing::Subject::Sale(7)),
            (Subject::Work(8), hearing::Subject::Work(8)),
            (Subject::Move(who(3)), hearing::Subject::Move(raw(3))),
            (Subject::Offer([4; 32]), hearing::Subject::Offer([4; 32])),
            (Subject::Late(9), hearing::Subject::Late(9)),
        ];
        for (ours, theirs) in subjects {
            assert_eq!(ours.encode(), theirs.encode());
        }
        let case = pallet_capita_deciders::Case {
            opened: 1,
            places: 2,
            file: [3; 32],
            parties: vec![who(1), who(2)].try_into().unwrap(),
            answers: 3,
            seats: 5,
            round: 1,
            votes: vec![(who(4), None), (who(5), Some(2))].try_into().unwrap(),
            free_since: 6,
            due: 7,
            last: 8,
            by: Some(who(1)),
        };
        let sale = Subject::Sale(7);
        Cases::<Runtime>::insert(&sale, case);
        Said::<Runtime>::insert(
            &sale,
            frame_support::BoundedVec::truncate_from(vec![(who(1), [3; 32])]),
        );
        let desk = Desk {
            box_key: [1; 32],
            sign_key: [2; 32],
        };
        Desks::<Runtime>::insert(who(4), desk);
        Board::<Runtime>::put(frame_support::BoundedVec::truncate_from(vec![who(1)]));
        let kept = |key: Vec<u8>| sp_io::storage::get(&key).unwrap().to_vec();
        let read: chain::Case =
            codec::DecodeAll::decode_all(&mut &kept(Cases::<Runtime>::hashed_key_for(&sale))[..])
                .unwrap();
        assert_eq!(read.parties, [raw(1), raw(2)]);
        assert_eq!(read.votes, [(raw(4), None), (raw(5), Some(2))]);
        assert_eq!((read.seats, read.by), (5, Some(raw(1))));
        let ledger = capita_chat_net::live::entry("Deciders", "Cases", &sale.encode());
        assert_eq!(ledger, Cases::<Runtime>::hashed_key_for(&sale));
        let read: hearing::Desk =
            codec::DecodeAll::decode_all(&mut &kept(Desks::<Runtime>::hashed_key_for(who(4)))[..])
                .unwrap();
        assert_eq!((read.box_key, read.sign_key), ([1; 32], [2; 32]));
        let read: Vec<([u8; 32], [u8; 32])> =
            codec::DecodeAll::decode_all(&mut &kept(Said::<Runtime>::hashed_key_for(&sale))[..])
                .unwrap();
        assert_eq!(read, [(raw(1), [3; 32])]);
        let read: Vec<[u8; 32]> =
            codec::DecodeAll::decode_all(&mut &kept(Board::<Runtime>::hashed_key().to_vec())[..])
                .unwrap();
        assert_eq!(read, [raw(1)]);
    });
}

/// The app's side of the cases (`app/chain/deciders.js`): the calls it makes,
/// where it reads, and what stands there.
#[test]
fn the_app_reads_cases_as_the_ledger_writes_them() {
    use pallet_capita_deciders::{Board, Case, Desk, Offers, PartyTo, Said};
    use serde_json::json;

    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let who = |n: u8| AccountId::from([n; 32]);
    let subjects = [
        ("sale", Subject::Sale(300)),
        ("work", Subject::Work(300)),
        ("move", Subject::Move(who(4))),
        ("offer", Subject::Offer([5; 32])),
        ("late", Subject::Late(300)),
    ];
    let call = |c: Call<Runtime>| hex(&RuntimeCall::from(c).encode());
    let sale = Subject::Sale(300);
    let case: pallet_capita_deciders::pallet::CaseOf<Runtime> = Case {
        opened: 300,
        places: 2,
        file: [3; 32],
        parties: vec![who(1), who(2)].try_into().unwrap(),
        answers: 3,
        seats: 5,
        round: 1,
        votes: vec![
            (who(6), None),
            (who(7), Some(pallet_capita_deciders::ANSWERED)),
        ]
        .try_into()
        .unwrap(),
        free_since: 6,
        due: 400,
        last: 500,
        by: Some(who(1)),
    };
    let boards: pallet_capita_deciders::pallet::CaseOf<Runtime> = Case {
        seats: 0,
        votes: BoundedVec::new(),
        by: None,
        ..case.clone()
    };
    let ballot = pallet_capita_deciders::Sealed {
        council: 300,
        key: Point::of(&G),
        sum: BoundedVec::truncate_from(capita_ballot::jury::empty(3)),
    };
    let juror = raw(1);
    let context = JuryContext {
        scope: [0; 32],
        key: ballot.key,
        answers: 3,
        juror: &juror,
    };
    let answer = make::answer(&context, 1, &mut dice()).unwrap();
    let sealed_call = Call::<Runtime>::answer_sealed {
        subject: sale.clone(),
        answer: answer.clone(),
    };
    // The call is its number, the subject and the answer, nothing between.
    assert_eq!(
        RuntimeCall::from(sealed_call.clone()).encode(),
        [vec![43, 6], sale.encode(), answer.encode()].concat()
    );
    let parts = partials(&[0; 32], 1, &share(1), &ballot.sum, &mut dice()).unwrap();
    let count_call = Call::<Runtime>::count {
        subject: sale.clone(),
        partials: BoundedVec::truncate_from(parts.clone()),
    };
    assert_eq!(
        RuntimeCall::from(count_call.clone()).encode(),
        [vec![43, 7], sale.encode(), parts.encode()].concat()
    );
    let list = |n: &[u8]| n.iter().map(|n| who(*n)).collect::<Vec<_>>();
    let made = json!({
        "note": "Written by runtime/src/tests/deciders.rs. Do not edit.",
        "subjects": subjects.iter().map(|(kind, s)| json!({
            "kind": kind,
            "bytes": hex(&s.encode()),
            "at": hex(&Cases::<Runtime>::hashed_key_for(s)),
            "partyTo": hex(&PartyTo::<Runtime>::hashed_key_for(who(1), s)),
        })).collect::<Vec<_>>(),
        "calls": {
            "open": call(Call::open { subject: sale.clone(), file: [3; 32], others: BoundedVec::new() }),
            "answer": call(Call::answer { subject: sale.clone(), answer: Some(2) }),
            "decline": call(Call::answer { subject: sale.clone(), answer: None }),
            "say": call(Call::say { subject: sale.clone(), words: [3; 32] }),
            "setDesk": call(Call::set_desk { desk: Desk { box_key: [8; 32], sign_key: [9; 32] } }),
        },
        // The voting module writes these two (crates/capita-ballot-wasm).
        "sealed": hex(&[RuntimeCall::from(sealed_call).encode()[..2].to_vec(), sale.encode()].concat()),
        "count": hex(&[RuntimeCall::from(count_call).encode()[..2].to_vec(), sale.encode()].concat()),
        "case": hex(&case.encode()),
        "boards": hex(&boards.encode()),
        "ballot": hex(&ballot.encode()),
        "said": hex(&vec![(who(1), [3_u8; 32])].encode()),
        "board": hex(&list(&[1, 2]).encode()),
        "at": {
            "board": hex(&Board::<Runtime>::hashed_key()),
            "sits": hex(&Sits::<Runtime>::hashed_key_for(who(1))),
            "said": hex(&Said::<Runtime>::hashed_key_for(&sale)),
            "ballots": hex(&frame_support::storage::storage_prefix(b"Deciders", b"Ballots")),
            "ballot": hex(&Ballots::<Runtime>::hashed_key_for(&sale)),
            "opened": hex(&pallet_capita_deciders::Opened::<Runtime>::hashed_key_for(&sale, 300)),
            "offer": hex(&Offers::<Runtime>::hashed_key_for([5; 32])),
            "shift": hex(&pallet_capita_writers::CurrentShift::<Runtime>::hashed_key()),
        },
    });
    let made = serde_json::to_string_pretty(&made).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/tests/cases-vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    assert!(
        std::fs::read_to_string(path).unwrap_or_default() == made,
        "app/tests/cases-vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_cases"
    );
}
