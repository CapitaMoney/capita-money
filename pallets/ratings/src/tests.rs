// SPDX-License-Identifier: AGPL-3.0-only
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use capita_ballot::ratings;
use capita_ratings::{Report, Row, Sums};
use frame_support::{assert_noop, assert_ok};
use sp_runtime::traits::{Dispatchable, ValidateUnsigned};
use sp_runtime::transaction_validity::{
    InvalidTransaction, TransactionSource, TransactionValidityError,
};

use crate::mock::*;
use crate::{refusal, Current, Error, Handed, InBlock, Leaving, Months};

/// 10 messages of unverified people read, `rated` of them helpful.
fn read(rated: u16) -> Report {
    let mut report = Report::default();
    report.rows[0] = Row {
        read: 10,
        ..Row::default()
    };
    report.rows[0].rated[0] = rated;
    report
}

fn hand_in(call: crate::Call<Test>) -> Result<(), sp_runtime::DispatchError> {
    RuntimeCall::Ratings(call)
        .dispatch(RuntimeOrigin::none())
        .map(drop)
        .map_err(|e| e.error)
}

fn pool(call: &crate::Call<Test>) -> Result<(), TransactionValidityError> {
    Ratings::validate_unsigned(TransactionSource::External, call).map(drop)
}

fn custom(code: u8) -> Result<(), TransactionValidityError> {
    Err(InvalidTransaction::Custom(code).into())
}

#[test]
fn reports_about_the_month_before_are_added_up() {
    with(20, || {
        let round = Current::<Test>::get().unwrap();
        assert_eq!((round.month, round.voters), (699, 20));
        assert_eq!(round.until, START + MONTH);
        KEPT.with(|k| assert_eq!(*k.borrow(), [(1, START + MONTH)]));
        for who in 0..3 {
            let call = made(who, 699, read(who as u16));
            assert_ok!(pool(&call));
            assert_ok!(hand_in(call));
        }
        let sums = Months::<Test>::get(699);
        assert_eq!((sums.rows[0].raters, sums.rows[0].read), (3, 30));
        assert_eq!(sums.rows[0].rated[0], 3);
        assert_eq!(sums.rows[1].raters, 0);
    });
}

#[test]
fn one_report_a_person_and_month() {
    with(20, || {
        assert_ok!(hand_in(made(1, 699, read(1))));
        // the same again, and other numbers
        for again in [read(1), read(9)] {
            let call = made(1, 699, again);
            assert_eq!(pool(&call), custom(refusal::TWICE));
            assert_noop!(hand_in(call), Error::<Test>::Twice);
        }
        block(MONTH);
        assert_ok!(hand_in(made(1, 700, read(1))));
    });
}

#[test]
fn only_people_of_the_census_and_only_the_numbers_they_said() {
    with(20, || {
        let stranger = made(99, 699, read(1));
        assert_eq!(pool(&stranger), custom(refusal::PROOF));
        assert_noop!(hand_in(stranger), Error::<Test>::Proof);
        // somebody on the way changes a number
        let crate::Call::report {
            month,
            nullifier,
            proof,
            ..
        } = made(1, 699, read(1));
        let changed = crate::Call::report {
            month,
            report: read(2),
            nullifier,
            proof,
        };
        assert_eq!(pool(&changed), custom(refusal::PROOF));
        // who came after the census was frozen waits for the next month
        join(50, 1);
        assert_noop!(hand_in(made(50, 699, read(1))), Error::<Test>::Proof);
        block(MONTH);
        assert_ok!(hand_in(made(50, 700, read(1))));
    });
}

#[test]
fn numbers_beyond_the_rules_do_not_count() {
    with(20, || {
        for bad in [read(11), Report::default()] {
            let call = made(1, 699, bad);
            assert_eq!(pool(&call), custom(refusal::NUMBERS));
            assert_noop!(hand_in(call), Error::<Test>::Numbers);
        }
        assert_eq!(Months::<Test>::get(699), Sums::default());
    });
}

#[test]
fn other_months_are_shut() {
    with(20, || {
        for month in [698, 700] {
            let call = made(1, month, read(1));
            assert_eq!(pool(&call), custom(refusal::NOT_OPEN));
            assert_noop!(hand_in(call), Error::<Test>::NotOpen);
        }
        // the month is over, the block that turns it has not come yet
        NOW.with(|n| *n.borrow_mut() = START + MONTH);
        assert_noop!(hand_in(made(1, 699, read(1))), Error::<Test>::NotOpen);
    });
}

#[test]
fn among_few_people_no_report_is_taken() {
    with(19, || {
        assert_eq!(Current::<Test>::get(), None);
        assert_noop!(hand_in(made(1, 699, read(1))), Error::<Test>::NotOpen);
        join(19, 1);
        block(6);
        assert_ok!(hand_in(made(1, 699, read(1))));
    });
}

#[test]
fn off_takes_nothing_and_on_again_never_counts_anybody_twice() {
    with(20, || {
        assert_ok!(hand_in(made(1, 699, read(1))));
        RULES.with(|r| r.borrow_mut().on = false);
        assert_noop!(hand_in(made(2, 699, read(1))), Error::<Test>::NotOpen);
        block(6);
        assert_eq!(Current::<Test>::get(), None);
        block(6);
        assert_eq!(Handed::<Test>::iter().count(), 0);
        RULES.with(|r| r.borrow_mut().on = true);
        block(6);
        // the tags are gone: this month stays shut, the next one opens
        assert_noop!(hand_in(made(1, 699, read(1))), Error::<Test>::NotOpen);
        assert_eq!(Months::<Test>::get(699).rows[0].raters, 1);
        block(MONTH);
        assert_ok!(hand_in(made(1, 700, read(1))));
    });
}

#[test]
fn tags_go_when_the_month_is_over_and_the_sums_stay() {
    with(200, || {
        for who in 0..120 {
            if who % 5 == 0 {
                block(6);
            }
            assert_ok!(hand_in(made(who, 699, read(1))));
        }
        let before = Months::<Test>::get(699);
        block(MONTH);
        assert_eq!(Current::<Test>::get().unwrap().month, 700);
        for _ in 0..3 {
            block(6);
        }
        assert_eq!(Handed::<Test>::iter().count(), 0);
        assert!(Leaving::<Test>::get().is_empty());
        assert_eq!(Months::<Test>::get(699), before);
        assert_eq!(before.rows[0].raters, 120);
    });
}

#[test]
fn months_that_leave_wait_for_each_other() {
    with(200, || {
        for month in 699..=700 {
            for who in 0..120 {
                if who % 5 == 0 {
                    block(6);
                }
                assert_ok!(hand_in(made(who, month, read(1))));
            }
            if month == 699 {
                block(MONTH - 24 * 6);
            }
        }
        // Off before the first month is forgotten: both go, one by one.
        RULES.with(|r| r.borrow_mut().on = false);
        Leaving::<Test>::put(frame_support::BoundedVec::truncate_from(vec![699]));
        for who in 0..60 {
            Handed::<Test>::insert(699, tag(who, &ratings::scope(&CHAIN, 699)), ());
        }
        block(6);
        assert_eq!(Leaving::<Test>::get().to_vec(), [700]);
        assert_eq!(Handed::<Test>::iter_key_prefix(699).count(), 0);
        assert_eq!(Handed::<Test>::iter_key_prefix(700).count(), 120);
        for _ in 0..3 {
            block(6);
        }
        assert!(Leaving::<Test>::get().is_empty());
        assert_eq!(Handed::<Test>::iter().count(), 0);
    });
}

#[test]
fn a_block_takes_only_so_many() {
    with(20, || {
        for who in 0..5 {
            assert_ok!(hand_in(made(who, 699, read(1))));
        }
        let call = made(6, 699, read(1));
        assert_noop!(hand_in(call.clone()), Error::<Test>::BlockFull);
        // it waits in the pool, it is not thrown out
        assert_ok!(pool(&call));
        assert_eq!(
            Ratings::pre_dispatch(&call),
            Err(InvalidTransaction::ExhaustsResources.into())
        );
        block(6);
        assert_ok!(hand_in(call));
        assert_eq!(InBlock::<Test>::get().1, 1);
    });
}

#[test]
fn without_room_in_the_ballot_the_round_waits() {
    with(20, || {
        ROOM.with(|r| *r.borrow_mut() = 1);
        block(MONTH);
        assert_eq!(Current::<Test>::get(), None);
        ROOM.with(|r| *r.borrow_mut() = 2);
        block(6);
        assert_eq!(Current::<Test>::get().unwrap().month, 700);
    });
}

#[test]
fn nothing_falls_due_while_an_update_converts_the_records() {
    with(20, || {
        PAUSED.with(|p| *p.borrow_mut() = true);
        block(MONTH);
        assert_eq!(Current::<Test>::get().unwrap().month, 699);
        PAUSED.with(|p| *p.borrow_mut() = false);
        block(6);
        assert_eq!(Current::<Test>::get().unwrap().month, 700);
    });
}
