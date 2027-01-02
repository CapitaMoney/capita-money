// Capita Money – pallet-capita-deciders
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

use std::collections::BTreeMap;

use capita_ballot::jury::{make, JuryContext, SecretAnswer};
use capita_ballot::trustee::side::partials;
use frame_support::{assert_noop, assert_ok, BoundedVec};
use pallet_capita_writers::{Chance, OnChance};

use crate::mock::*;
use crate::{
    tally, Ballots, Board, Cases, Desk, Desks, Error, Event, Offers, Opened, OpenedBy, PartyTo,
    Said, Sits, Subject, Waiting,
};

const SALE: Subject<u64> = Subject::Sale(7);
const BUYER: u64 = 1;
const SELLER: u64 = 2;
const BOARD: [u64; 3] = [51, 52, 53];

fn run(test: impl FnOnce()) {
    SHIFT.with(|s| *s.borrow_mut() = 10);
    new_test_ext().execute_with(|| {
        assert_ok!(Deciders::set_board(
            RuntimeOrigin::root(),
            BOARD.to_vec().try_into().unwrap()
        ));
        quarrel(&SALE, &[BUYER, SELLER], 3, false);
        test();
        assert_eq!(Deciders::do_try_state(), Ok(()));
    });
}

fn open(who: u64, subject: &Subject<u64>) -> frame_support::dispatch::DispatchResult {
    Deciders::open(
        RuntimeOrigin::signed(who),
        subject.clone(),
        [9; 32],
        BoundedVec::new(),
    )
}

/// What the phone of somebody drawn makes of their answer.
fn sealed(who: u64, subject: &Subject<u64>, said: u8) -> SecretAnswer {
    let case = Cases::<Test>::get(subject).unwrap();
    let juror = codec::Encode::encode(&who);
    let context = JuryContext {
        scope: Deciders::scope(subject, &case),
        key: Ballots::<Test>::get(subject).unwrap().key,
        answers: case.answers,
        juror: &juror,
    };
    make::answer(&context, said, &mut rand::thread_rng()).unwrap()
}

fn say_about(
    who: u64,
    subject: &Subject<u64>,
    said: u8,
) -> frame_support::dispatch::DispatchResult {
    let answer = sealed(who, subject, said);
    Deciders::answer_sealed(RuntimeOrigin::signed(who), subject.clone(), answer)
}

fn say(who: u64, said: u8) -> frame_support::dispatch::DispatchResult {
    say_about(who, &SALE, said)
}

/// The trustee with this number opens their part of the sum.
fn count(number: u16, subject: &Subject<u64>) -> frame_support::dispatch::DispatchResult {
    let case = Cases::<Test>::get(subject).unwrap();
    let parts = partials(
        &Deciders::scope(subject, &case),
        number,
        &share(number),
        &Ballots::<Test>::get(subject).unwrap().sum,
        &mut rand::thread_rng(),
    )
    .unwrap();
    Deciders::count(
        RuntimeOrigin::signed(TRUSTEES[usize::from(number) - 1]),
        subject.clone(),
        parts.try_into().unwrap(),
    )
}

/// Everybody on the jury gives their answer, and two trustees count.
fn all_say(subject: &Subject<u64>, said: &[u8]) {
    let case = Cases::<Test>::get(subject).unwrap();
    for ((who, _), said) in case.votes.iter().zip(said) {
        assert_ok!(say_about(*who, subject, *said));
    }
    assert_ok!(count(1, subject));
    assert_ok!(count(3, subject));
}

fn answer(who: u64, said: Option<u8>) -> frame_support::dispatch::DispatchResult {
    Deciders::answer(RuntimeOrigin::signed(who), SALE, said)
}

/// The shift ends; `opened` nodes opened their secrets, which give `mix`.
fn shift_ends(opened: u32, mix: u8) {
    let ended = SHIFT.with(|s| *s.borrow());
    SHIFT.with(|s| *s.borrow_mut() = ended + 1);
    Deciders::on_chance(&Chance {
        shift: ended,
        opened,
        mix: [mix; 32],
    });
    assert_eq!(Deciders::do_try_state(), Ok(()));
}

fn shifts(n: u32) {
    for _ in 0..n {
        shift_ends(5, 1);
    }
}

fn jury() -> Vec<u64> {
    Cases::<Test>::get(SALE)
        .map(|case| case.votes.iter().map(|(who, _)| *who).collect())
        .unwrap_or_default()
}

fn done() -> Vec<(Subject<u64>, u8)> {
    DONE.with(|d| d.borrow().clone())
}

#[test]
fn the_middle_answer_counts_and_ends_the_case_as_soon_as_it_is_sure() {
    // two answers: the majority
    assert_eq!(tally(&[1, 1], 5, 2), None);
    assert_eq!(tally(&[1, 1, 1], 5, 2), Some(1));
    assert_eq!(tally(&[0, 0, 0], 5, 2), Some(0));
    assert_eq!(tally(&[0, 0, 1, 1], 5, 2), None);
    // three: the strictest that more than half go along with
    assert_eq!(tally(&[2, 2, 1, 0, 0], 5, 3), Some(1));
    assert_eq!(tally(&[2, 2, 0, 0, 0], 5, 3), Some(0));
    assert_eq!(tally(&[2, 2, 2], 5, 3), Some(2));
    // half against half: the milder one
    assert_eq!(tally(&[1, 1, 0, 0], 4, 2), Some(0));
    // and one of two is not more than half, also for the mildest
    assert_eq!(tally(&[0], 2, 2), None);
    assert_eq!(tally(&[0, 1], 2, 2), Some(0));
    assert_eq!(tally(&[], 0, 2), None);
    // whatever is said later never changes a decision
    for votes in (0..243_u32).map(|n| {
        (0..5)
            .map(|i| (n / 3_u32.pow(i) % 3) as u8)
            .collect::<Vec<_>>()
    }) {
        let whole = tally(&votes, 5, 3);
        assert!(whole.is_some());
        let mut sorted = votes.clone();
        sorted.sort_unstable();
        assert_eq!(whole, Some(sorted[2]), "the middle of {votes:?}");
        for first in 0..5 {
            let early = tally(&votes[..first], 5, 3);
            assert!(early.is_none() || early == whole, "{votes:?} {first}");
        }
    }
}

#[test]
fn the_board_decides_while_there_are_few_members() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 999);
        assert_ok!(open(BUYER, &SALE));
        assert_eq!(Waiting::<Test>::iter().count(), 0);
        assert_noop!(answer(BUYER, Some(1)), Error::<Test>::NotAsked);
        assert_noop!(answer(1000, Some(1)), Error::<Test>::NotAsked);
        assert_ok!(answer(51, Some(0)));
        // thought again
        assert_ok!(answer(51, Some(2)));
        assert!(done().is_empty());
        assert_ok!(answer(53, Some(1)));
        assert_eq!(done(), vec![]);
        assert_ok!(answer(52, Some(0)));
        assert_eq!(done(), vec![(SALE, 1)]);
        assert_eq!(Cases::<Test>::iter().count(), 0);
        System::assert_last_event(
            Event::Decided {
                subject: SALE,
                answer: 1,
                along: 2,
                seats: 3,
                jury: false,
            }
            .into(),
        );
    });
}

#[test]
fn a_member_of_the_board_does_not_decide_their_own_case() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 3);
        quarrel(&SALE, &[51, SELLER], 2, false);
        assert_ok!(open(51, &SALE));
        assert_noop!(answer(51, Some(1)), Error::<Test>::NotAsked);
        assert_ok!(answer(52, Some(1)));
        assert_ok!(answer(53, Some(1)));
        assert_eq!(done(), vec![(SALE, 1)]);
    });
}

#[test]
fn five_members_are_drawn_and_three_are_enough() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 1000);
        assert_ok!(open(SELLER, &SALE));
        // the shift was running when the case was opened: no lot with it
        shift_ends(5, 1);
        assert!(jury().is_empty());
        // too few secrets: no lot
        shift_ends(4, 1);
        assert!(jury().is_empty());
        shift_ends(5, 1);
        let five = jury();
        assert_eq!(five.len(), 5);
        for member in &five {
            assert_eq!(Sits::<Test>::get(member), Some(SALE));
        }
        // the board has no say now
        assert_noop!(answer(51, Some(1)), Error::<Test>::NotAsked);
        // an answer everybody could read is none
        assert_noop!(answer(five[0], Some(1)), Error::<Test>::OnlySealed);
        assert_noop!(say(51, 1), Error::<Test>::NotAsked);
        // somebody else's does not count for one
        let theirs = sealed(five[1], &SALE, 1);
        assert_noop!(
            Deciders::answer_sealed(RuntimeOrigin::signed(five[0]), SALE, theirs),
            Error::<Test>::BadSeal
        );
        assert_ok!(say(five[0], 1));
        assert_noop!(say(five[0], 0), Error::<Test>::AnsweredAlready);
        assert_noop!(answer(five[0], None), Error::<Test>::AnsweredAlready);
        for (who, said) in five[1..4].iter().zip([1, 2, 0]) {
            assert_ok!(say(*who, said));
        }
        // What was said so far is nobody's business, and the trustees open
        // nothing before the last one has answered.
        let case = Cases::<Test>::get(SALE).unwrap();
        let shown: Vec<_> = case.votes.iter().map(|(_, said)| *said).collect();
        assert_eq!(shown[..4], [Some(crate::ANSWERED); 4]);
        assert_noop!(count(1, &SALE), Error::<Test>::NotYet);
        assert_ok!(say(five[4], 2));
        System::assert_last_event(
            Event::ToCount {
                subject: SALE,
                council: 4,
            }
            .into(),
        );
        assert_noop!(
            Deciders::count(
                RuntimeOrigin::signed(51),
                SALE,
                BoundedVec::truncate_from(vec![])
            ),
            Error::<Test>::NotATrustee
        );
        assert_noop!(
            Deciders::count(
                RuntimeOrigin::signed(TRUSTEES[0]),
                SALE,
                BoundedVec::truncate_from(vec![])
            ),
            Error::<Test>::WrongCount
        );
        assert_ok!(count(3, &SALE));
        // the same one twice is not two
        assert_ok!(count(3, &SALE));
        assert_eq!(done(), vec![]);
        assert_ok!(count(2, &SALE));
        assert_eq!(done(), vec![(SALE, 1)]);
        System::assert_last_event(
            Event::Decided {
                subject: SALE,
                answer: 1,
                along: 4,
                seats: 5,
                jury: true,
            }
            .into(),
        );
        assert_eq!(Ballots::<Test>::iter().count(), 0);
        assert_eq!(Opened::<Test>::iter().count(), 0);
        assert_eq!(Sits::<Test>::iter().count(), 0);
    });
}

#[test]
fn the_lot_follows_the_chance_and_nobody_is_favoured() {
    let drawn = |mix: u8| {
        let mut five = Vec::new();
        run(|| {
            assert_ok!(open(BUYER, &SALE));
            shift_ends(5, 0);
            shift_ends(5, mix);
            five = jury();
        });
        five
    };
    assert_eq!(drawn(1), drawn(1));
    assert_ne!(drawn(1), drawn(2));
    // 10 members, 200 cases of 5: everybody about 100 times
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 10);
        RULES.with(|r| r.borrow_mut().jury_from = 10);
        let mut times = BTreeMap::<u64, u32>::new();
        for n in 100..300 {
            let subject = Subject::Sale(n);
            quarrel(&subject, &[BUYER, SELLER], 2, false);
            assert_ok!(open(BUYER, &subject));
            shift_ends(5, 0);
            shift_ends(5, (n % 251) as u8);
            let case = Cases::<Test>::get(&subject).unwrap();
            assert_eq!(case.votes.len(), 5);
            for (who, _) in &case.votes {
                *times.entry(*who).or_default() += 1;
            }
            settle(&subject);
            assert_ok!(Deciders::clear(RuntimeOrigin::signed(1), subject));
        }
        assert_eq!(times.len(), 10);
        assert!(times.values().all(|n| (70..130).contains(n)), "{times:?}");
    });
}

#[test]
fn a_party_never_sits_on_its_case_and_nobody_on_two() {
    run(|| {
        // seven members; two are the parties: everybody else is drawn
        MEMBERS.with(|m| *m.borrow_mut() = 7);
        RULES.with(|r| r.borrow_mut().jury_from = 7);
        quarrel(&SALE, &[1000, 1001], 2, false);
        let other = Subject::Sale(8);
        quarrel(&other, &[1000, 1001], 2, false);
        assert_ok!(open(1000, &SALE));
        shifts(2);
        let mut five = jury();
        five.sort_unstable();
        assert_eq!(five, (1002..1007).collect::<Vec<_>>());
        assert_ok!(open(1001, &other));
        shifts(5);
        assert_eq!(Cases::<Test>::get(&other).unwrap().votes.len(), 0);
        all_say(&SALE, &[0; 5]);
        shifts(1);
        assert_eq!(Cases::<Test>::get(&other).unwrap().votes.len(), 5);
    });
}

#[test]
fn who_is_silent_or_declines_makes_room_and_at_last_the_board_decides() {
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        shifts(2);
        let first = jury();
        assert_ok!(say(first[0], 1));
        // declines: replaced, but not with a chance that was half known
        assert_ok!(answer(first[1], None));
        shift_ends(5, 1);
        assert_eq!(jury().len(), 4);
        shift_ends(5, 2);
        assert_eq!(jury().len(), 5);
        assert!(!jury().contains(&first[1]));
        for round in 0..2 {
            let before = jury();
            shifts(168);
            assert_eq!(jury(), vec![first[0]], "round {round}");
            shift_ends(5, 3);
            shift_ends(5, 4 + round);
            assert_eq!(jury().len(), 5);
            assert!(jury().iter().any(|who| !before.contains(who)));
        }
        shifts(168);
        let case = Cases::<Test>::get(SALE).unwrap();
        assert_eq!((case.seats, case.votes.len()), (0, 0));
        assert_eq!(Sits::<Test>::iter().count(), 0);
        assert_ok!(answer(51, Some(0)));
        assert_ok!(answer(52, Some(0)));
        assert_eq!(done(), vec![(SALE, 0)]);
    });
}

#[test]
fn without_trustees_there_is_no_jury_and_when_they_open_nothing_the_board_decides() {
    run(|| {
        COUNCIL.with(|c| *c.borrow_mut() = false);
        assert_ok!(open(BUYER, &SALE));
        assert_eq!(Cases::<Test>::get(SALE).unwrap().seats, 0);
        assert_eq!(Ballots::<Test>::iter().count(), 0);
        COUNCIL.with(|c| *c.borrow_mut() = true);
        let other = Subject::Sale(8);
        quarrel(&other, &[BUYER, SELLER], 2, false);
        assert_ok!(open(SELLER, &other));
        shifts(2);
        let five = Cases::<Test>::get(&other).unwrap().votes;
        for (who, _) in &five {
            assert_ok!(say_about(*who, &other, 1));
        }
        assert_ok!(count(1, &other));
        shifts(72);
        let case = Cases::<Test>::get(&other).unwrap();
        assert_eq!((case.seats, case.votes.len()), (0, 0));
        assert_eq!(Ballots::<Test>::iter().count(), 0);
        assert_eq!(Opened::<Test>::iter().count(), 0);
        assert_eq!(Sits::<Test>::iter().count(), 0);
    });
}

#[test]
fn a_jury_of_before_the_secret_gives_way_to_the_board() {
    use frame_support::traits::UncheckedOnRuntimeUpgrade as _;
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        shifts(2);
        let drawn = jury();
        // as it stood before: one has answered, for everybody to read
        Cases::<Test>::mutate(SALE, |case| case.as_mut().unwrap().votes[0].1 = Some(2));
        Ballots::<Test>::remove(SALE);
        crate::migrations::NoOpenJury::<Test>::on_runtime_upgrade();
        let case = Cases::<Test>::get(SALE).unwrap();
        assert_eq!((case.seats, case.votes.len()), (0, 0));
        assert!(drawn.iter().all(|who| !Sits::<Test>::contains_key(who)));
        assert_ok!(answer(51, Some(0)));
        assert_ok!(answer(52, Some(0)));
        assert_eq!(done(), vec![(SALE, 0)]);
    });
}

#[test]
fn without_a_chance_the_board_takes_over() {
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        for _ in 0..48 {
            shift_ends(4, 1);
        }
        assert_eq!(Cases::<Test>::get(SALE).unwrap().seats, 0);
        System::assert_last_event(Event::ToBoard { subject: SALE }.into());
    });
}

#[test]
fn a_stopped_key_move_is_the_boards_and_only_the_board_brings_offers() {
    run(|| {
        let key = Subject::Move(5);
        quarrel(&key, &[5, 6], 2, true);
        assert_ok!(open(6, &key));
        assert_eq!(Cases::<Test>::get(&key).unwrap().seats, 0);
        let offer = Subject::Offer([3; 32]);
        quarrel(&offer, &[], 2, false);
        assert_noop!(open(SELLER, &offer), Error::<Test>::NotYours);
        assert_ok!(Deciders::open(
            RuntimeOrigin::signed(51),
            offer.clone(),
            [9; 32],
            vec![SELLER].try_into().unwrap()
        ));
        shifts(2);
        let case = Cases::<Test>::get(&offer).unwrap();
        assert!(case.parties.contains(&SELLER));
        all_say(&offer, &[1, 1, 0, 1, 0]);
        assert_eq!(Offers::<Test>::get([3; 32]), Some(1));
    });
}

#[test]
fn nothing_opens_while_it_is_off_or_there_is_nothing_to_decide() {
    run(|| {
        assert_noop!(open(3, &SALE), Error::<Test>::NotYours);
        assert_noop!(
            open(BUYER, &Subject::Sale(8)),
            Error::<Test>::NothingToDecide
        );
        // a party says nothing about who else is party
        assert_noop!(
            Deciders::open(
                RuntimeOrigin::signed(BUYER),
                SALE,
                [9; 32],
                vec![4].try_into().unwrap()
            ),
            Error::<Test>::NotYours
        );
        RULES.with(|r| r.borrow_mut().on = false);
        assert_noop!(open(BUYER, &SALE), Error::<Test>::Off);
        RULES.with(|r| r.borrow_mut().on = true);
        assert_ok!(open(BUYER, &SALE));
        assert_noop!(open(SELLER, &SALE), Error::<Test>::OpenAlready);
        // settled between the two: the case goes at the next answer
        shifts(2);
        let five = jury();
        let last = sealed(five[0], &SALE, 1);
        settle(&SALE);
        assert_ok!(Deciders::answer_sealed(
            RuntimeOrigin::signed(five[0]),
            SALE,
            last
        ));
        assert_eq!(done(), vec![]);
        System::assert_last_event(Event::Lapsed { subject: SALE }.into());
        // without a board nobody stands behind a jury
        Board::<Test>::kill();
        quarrel(&SALE, &[BUYER, SELLER], 3, false);
        assert_noop!(open(BUYER, &SALE), Error::<Test>::NoDeciders);
        assert_noop!(
            Deciders::set_board(RuntimeOrigin::root(), vec![1, 1].try_into().unwrap()),
            Error::<Test>::Twice
        );
    });
}

#[test]
fn a_settled_subject_and_a_failed_outcome_leave_nothing_behind() {
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        shifts(2);
        settle(&SALE);
        shifts(168);
        assert_eq!(Cases::<Test>::iter().count(), 0);
        quarrel(&SALE, &[BUYER, SELLER], 2, false);
        assert_ok!(open(BUYER, &SALE));
        shifts(2);
        FAILS.with(|f| *f.borrow_mut() = true);
        for (who, said) in jury().into_iter().zip([1, 1, 0, 0, 1]) {
            assert_ok!(say(who, said));
        }
        assert_ok!(count(1, &SALE));
        // refused for the moment: nothing is lost, the last trustee tries again
        frame_support::storage::with_storage_layer(|| count(2, &SALE)).unwrap_err();
        assert_eq!(jury().len(), 5);
        FAILS.with(|f| *f.borrow_mut() = false);
        assert_ok!(count(2, &SALE));
        assert_eq!(done(), vec![(SALE, 1)]);
    });
}

#[test]
fn a_new_key_is_the_same_person() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 7);
        RULES.with(|r| r.borrow_mut().jury_from = 7);
        // the sale knows the first key of member 1000, who has another now
        quarrel(&SALE, &[1000, 1001], 2, false);
        KEYS.with(|k| k.borrow_mut().insert(77, 1000));
        assert_ok!(open(77, &SALE));
        shifts(2);
        assert_eq!(jury().len(), 5);
        assert!(!jury().contains(&1000) && !jury().contains(&77));
        assert_noop!(answer(77, Some(0)), Error::<Test>::NotAsked);
        // who moves to a new key on a jury keeps the seat, and has one voice
        let one = jury()[0];
        assert_ok!(say(one, 1));
        KEYS.with(|k| k.borrow_mut().insert(78, one));
        assert_noop!(answer(78, Some(1)), Error::<Test>::AnsweredAlready);
        // on the board as well
        KEYS.with(|k| k.borrow_mut().insert(79, 51));
        assert_noop!(
            Deciders::set_board(RuntimeOrigin::root(), vec![51, 79].try_into().unwrap()),
            Error::<Test>::Twice
        );
    });
}

#[test]
fn answers_do_not_pass_to_another_quarrel_about_the_same_thing() {
    run(|| {
        let key = Subject::Move(5);
        quarrel(&key, &[5, 6], 2, true);
        assert_ok!(open(5, &key));
        let say = |who| Deciders::answer(RuntimeOrigin::signed(who), key.clone(), Some(1));
        assert_ok!(say(51));
        assert_noop!(
            Deciders::clear(RuntimeOrigin::signed(3), key.clone()),
            Error::<Test>::StillOpen
        );
        // withdrawn, asked for again with another new key, stopped again
        quarrel(&key, &[5, 7], 2, true);
        assert_ok!(say(52));
        assert_eq!(done(), vec![]);
        assert!(Cases::<Test>::get(&key).is_none());
        assert_ok!(open(5, &key));
        assert_ok!(say(52));
        assert_eq!(done(), vec![]);
        // opened anew at once, without anybody clearing up
        quarrel(&key, &[5, 8], 2, true);
        assert_ok!(open(5, &key));
        assert!(Cases::<Test>::get(&key).unwrap().votes.is_empty());
        quarrel(&key, &[5, 9], 2, true);
        assert_ok!(Deciders::clear(RuntimeOrigin::signed(3), key.clone()));
        assert_eq!(OpenedBy::<Test>::get(5), 0);
    });
}

#[test]
fn one_person_has_three_open_cases_and_the_oldest_comes_first() {
    run(|| {
        RULES.with(|r| r.borrow_mut().draws_per_shift = 1);
        for n in 10..14 {
            quarrel(&Subject::Sale(n), &[BUYER, SELLER], 2, false);
        }
        for n in 10..13 {
            assert_ok!(open(BUYER, &Subject::Sale(n)));
            shift_ends(0, 0);
        }
        assert_noop!(open(BUYER, &Subject::Sale(13)), Error::<Test>::TooManyOpen);
        let seated = |n| Cases::<Test>::get(Subject::Sale(n)).unwrap().votes.len();
        for n in 10..13 {
            assert_eq!(seated(n), 0);
            shift_ends(5, 1);
            assert_eq!(seated(n), 5);
        }
    });
}

#[test]
fn however_often_somebody_declines_the_board_has_it_in_the_end() {
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        let last = Cases::<Test>::get(SALE).unwrap().last;
        let mut declined = 0;
        while Cases::<Test>::get(SALE).unwrap().seats > 0 {
            shift_ends(5, 1);
            assert!(SHIFT.with(|s| *s.borrow()) <= last);
            if let Some(who) = jury().first().filter(|who| Sits::<Test>::contains_key(who)) {
                assert_ok!(answer(*who, None));
                declined += 1;
            }
        }
        assert!(declined > 100);
        assert_eq!(last - 10, 3 * (168 + 48));
    });
}

#[test]
fn nobody_is_drawn_for_what_is_settled_already() {
    run(|| {
        assert_ok!(open(BUYER, &SALE));
        settle(&SALE);
        shifts(2);
        assert_eq!(Sits::<Test>::iter().count(), 0);
        assert!(Cases::<Test>::get(SALE).is_none());
    });
}

#[test]
fn an_offer_has_an_owner() {
    run(|| {
        let offer = Subject::Offer([3; 32]);
        quarrel(&offer, &[], 2, false);
        assert_noop!(open(51, &offer), Error::<Test>::NobodysOffer);
    });
}

#[test]
fn each_side_says_its_word_once() {
    run(|| {
        let say = |who, words: u8| Deciders::say(RuntimeOrigin::signed(who), SALE, [words; 32]);
        assert_noop!(say(SELLER, 1), Error::<Test>::UnknownCase);
        assert_ok!(open(BUYER, &SALE));
        // the word of whoever opened it came with the case
        assert_eq!(Said::<Test>::get(SALE).to_vec(), vec![(BUYER, [9; 32])]);
        assert_noop!(say(BUYER, 2), Error::<Test>::SaidAlready);
        assert_noop!(say(1000, 2), Error::<Test>::NotYours);
        assert_noop!(say(51, 2), Error::<Test>::NotYours);
        // with a new key it is still the same seller
        KEYS.with(|k| k.borrow_mut().insert(22, SELLER));
        assert_ok!(say(22, 3));
        assert_noop!(say(SELLER, 4), Error::<Test>::SaidAlready);
        assert_eq!(
            Said::<Test>::get(SALE).to_vec(),
            vec![(BUYER, [9; 32]), (SELLER, [3; 32])]
        );
        // settled in another way: the words go with the case
        settle(&SALE);
        assert_ok!(Deciders::clear(RuntimeOrigin::signed(1000), SALE));
        assert_eq!(Said::<Test>::iter().count(), 0);
    });
}

#[test]
fn a_case_without_words_has_none() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 999);
        assert_ok!(Deciders::open(
            RuntimeOrigin::signed(51),
            SALE,
            [0; 32],
            BoundedVec::new()
        ));
        assert!(Said::<Test>::get(SALE).is_empty());
        assert_ok!(Deciders::say(RuntimeOrigin::signed(BUYER), SALE, [1; 32]));
        assert_ok!(answer(51, Some(0)));
        assert_ok!(answer(52, Some(0)));
        // decided: nothing of it stays
        assert_eq!(Said::<Test>::iter().count(), 0);
    });
}

#[test]
fn a_desk_belongs_to_the_person_and_is_forgotten_with_the_account() {
    run(|| {
        let desk = |n| Desk {
            box_key: [n; 32],
            sign_key: [n; 32],
        };
        assert_ok!(Deciders::set_desk(RuntimeOrigin::signed(SELLER), desk(1)));
        KEYS.with(|k| k.borrow_mut().insert(22, SELLER));
        assert_ok!(Deciders::set_desk(RuntimeOrigin::signed(22), desk(2)));
        assert_eq!(
            Desks::<Test>::iter().collect::<Vec<_>>(),
            vec![(SELLER, desk(2))]
        );
        Deciders::forget(&22);
        assert_eq!(Desks::<Test>::iter().count(), 0);
    });
}

#[test]
fn parties_find_their_case_and_the_board_keeps_none_that_is_settled() {
    run(|| {
        MEMBERS.with(|m| *m.borrow_mut() = 999);
        assert_ok!(open(BUYER, &SALE));
        let of = |who| PartyTo::<Test>::iter_key_prefix(who).collect::<Vec<_>>();
        assert_eq!(of(BUYER), vec![SALE]);
        assert_eq!(of(SELLER), vec![SALE]);
        assert!(of(51).is_empty());
        // the board has all the time it needs
        shifts(200);
        assert!(Cases::<Test>::contains_key(SALE));
        // settled in another way: nothing more is said, and it goes by itself
        settle(&SALE);
        assert_noop!(
            Deciders::say(RuntimeOrigin::signed(SELLER), SALE, [3; 32]),
            Error::<Test>::NothingToDecide
        );
        shifts(200);
        assert!(!Cases::<Test>::contains_key(SALE));
        assert_eq!(Said::<Test>::iter().count(), 0);
        assert_eq!(PartyTo::<Test>::iter().count(), 0);
    });
}

#[test]
fn the_key_of_a_locked_account_says_nothing_and_turns_no_words_another_way() {
    run(|| {
        let desk = Desk {
            box_key: [1; 32],
            sign_key: [1; 32],
        };
        let set = |who| Deciders::set_desk(RuntimeOrigin::signed(who), desk);
        let say = |who, of| Deciders::say(RuntimeOrigin::signed(who), of, [3; 32]);
        MEMBERS.with(|m| *m.borrow_mut() = 999);
        LOCKED.with(|l| l.borrow_mut().extend([SELLER, 51]));
        assert_noop!(open(SELLER, &SALE), Error::<Test>::Locked);
        assert_ok!(open(BUYER, &SALE));
        assert_noop!(say(SELLER, SALE), Error::<Test>::Locked);
        assert_noop!(answer(51, Some(0)), Error::<Test>::Locked);
        assert_noop!(set(SELLER), Error::<Test>::Locked);
        assert_noop!(set(51), Error::<Test>::Locked);
        // About the account itself both keys are heard, and can send words:
        // but not with the seat of somebody who decides.
        let of = Subject::Move(SELLER);
        quarrel(&of, &[SELLER, 51], 2, true);
        assert_ok!(open(SELLER, &of));
        assert_ok!(say(51, of.clone()));
        assert_ok!(set(SELLER));
        assert_noop!(set(51), Error::<Test>::Locked);
        // words that are none use up no turn
        assert_noop!(
            Deciders::say(RuntimeOrigin::signed(BUYER), SALE, [0; 32]),
            Error::<Test>::NoWords
        );
        RULES.with(|r| r.borrow_mut().on = false);
        assert_noop!(set(BUYER), Error::<Test>::Off);
    });
}
