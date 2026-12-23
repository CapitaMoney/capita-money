// SPDX-License-Identifier: AGPL-3.0-only
use codec::Encode as _;
use frame_support::{assert_noop, assert_ok};

use crate::mock::*;
use crate::{Appointed, Error, Event, MasterKey as _, Plans};

type E = Error<Test>;

fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}
fn by(who: u64) -> RuntimeOrigin {
    RuntimeOrigin::signed(who)
}
fn set(value: u8) -> Box<RuntimeCall> {
    Box::new(RuntimeCall::System(frame_system::Call::set_storage {
        items: vec![(b"x".to_vec(), vec![value])],
    }))
}
fn stored() -> Option<Vec<u8>> {
    frame_support::storage::unhashed::get_raw(b"x")
}
/// Five holders, three needed.
fn in_office() {
    assert_ok!(Holders::appoint(root(), vec![1, 2, 3, 4, 5], 3));
    for who in 1..=5 {
        assert_ok!(accept(who));
    }
}

/// Accepts the circle that is appointed on the chain.
fn accept(who: u64) -> frame_support::dispatch::DispatchResult {
    let circle = Appointed::<Test>::get().map(|(c, _)| c.encode());
    Holders::accept(
        by(who),
        sp_io::hashing::blake2_256(&circle.unwrap_or_default()),
    )
}

/// Agrees to a plan as it stands on the chain.
fn agree(who: u64, plan: u32) -> frame_support::dispatch::DispatchResult {
    let call = crate::Plans::<Test>::get(plan)
        .map(|p| p.call.to_vec())
        .unwrap_or_default();
    Holders::agree(by(who), plan, sp_io::hashing::blake2_256(&call))
}

#[test]
fn agreeing_names_the_call_one_has_read() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(1)));
        let another = sp_io::hashing::blake2_256(b"what a false node shows");
        assert_noop!(Holders::agree(by(2), 0, another), E::AnotherCall);
        assert_ok!(agree(2, 0));
    });
}

#[test]
fn off_until_everybody_has_accepted() {
    new_test_ext().execute_with(|| {
        assert_noop!(Holders::propose(by(1), set(1)), E::NotAHolder);
        assert_noop!(Holders::hand_over(root()), E::NoCircle);
        assert_ok!(Holders::appoint(root(), vec![1, 2, 3, 4, 5], 3));
        for who in 1..=4 {
            assert_ok!(accept(who));
        }
        assert_noop!(accept(4), E::Already);
        assert_noop!(accept(6), E::NotAppointed);
        assert_noop!(Holders::propose(by(1), set(1)), E::NotAHolder);
        assert_noop!(Holders::hand_over(root()), E::NoCircle);
        assert_ok!(accept(5));
        assert!(!Appointed::<Test>::exists());
        assert_ok!(Holders::propose(by(1), set(1)));
        assert_ok!(Holders::hand_over(root()));
        assert!(!Key::exists());
        assert_noop!(Holders::hand_over(root()), E::NoMasterKey);
    });
}

#[test]
fn only_a_circle_that_can_decide_and_can_lose_a_key() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            Holders::appoint(by(1), vec![1, 2, 3], 2),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_noop!(Holders::appoint(root(), vec![1, 2], 2), E::NotACircle);
        assert_noop!(Holders::appoint(root(), vec![1, 2, 2], 2), E::NotACircle);
        assert_noop!(
            Holders::appoint(root(), (1..=9).collect(), 5),
            E::NotACircle
        );
        // half is not more than half; all would hang on every single key
        assert_noop!(
            Holders::appoint(root(), vec![1, 2, 3, 4], 2),
            E::WrongNumberNeeded
        );
        assert_noop!(
            Holders::appoint(root(), vec![1, 2, 3], 3),
            E::WrongNumberNeeded
        );
        assert_noop!(
            Holders::appoint(root(), vec![1, 2, 3], 0),
            E::WrongNumberNeeded
        );
        assert_ok!(Holders::appoint(root(), vec![1, 2, 3], 2));
    });
}

#[test]
fn enough_agree_then_notice_then_it_runs_once() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(7)));
        assert_noop!(agree(1, 0), E::Already);
        assert_noop!(agree(6, 0), E::NotAHolder);
        assert_ok!(agree(2, 0));
        later(20 * DAY);
        assert_noop!(Holders::run(by(1), 0, set(7)), E::NotEnoughAgree);
        assert_ok!(agree(3, 0));
        assert_noop!(Holders::run(by(1), 0, set(7)), E::TooEarly);
        later(7 * DAY - 1);
        assert_noop!(Holders::run(by(1), 0, set(7)), E::TooEarly);
        later(1);
        assert_noop!(Holders::run(by(6), 0, set(7)), E::NotAHolder);
        assert_noop!(Holders::run(by(1), 0, set(8)), E::AnotherCall);
        assert_eq!(stored(), None);
        assert_ok!(Holders::run(by(4), 0, set(7)));
        assert_eq!(stored(), Some(vec![7]));
        System::assert_last_event(
            Event::Ran {
                plan: 0,
                result: Ok(()),
            }
            .into(),
        );
        assert_noop!(Holders::run(by(4), 0, set(7)), E::UnknownPlan);
    });
}

#[test]
fn all_together_need_no_notice() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(5), set(1)));
        for who in 1..=4 {
            assert_ok!(agree(who, 0));
        }
        assert_ok!(Holders::run(by(1), 0, set(1)));
        assert_eq!(stored(), Some(vec![1]));
    });
}

#[test]
fn taking_back_ends_the_notice() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(1)));
        assert_ok!(agree(2, 0));
        assert_ok!(agree(3, 0));
        later(6 * DAY);
        assert_ok!(Holders::take_back(by(2), 0));
        assert_noop!(Holders::take_back(by(2), 0), E::Already);
        later(2 * DAY);
        assert_noop!(Holders::run(by(1), 0, set(1)), E::NotEnoughAgree);
        // agreeing again starts the notice again
        assert_ok!(agree(4, 0));
        assert_noop!(Holders::run(by(1), 0, set(1)), E::TooEarly);
        for who in [1, 3, 4] {
            assert_ok!(Holders::take_back(by(who), 0));
        }
        assert_eq!(Plans::<Test>::count(), 0);
    });
}

#[test]
fn plans_lapse_and_nobody_fills_the_chain() {
    new_test_ext().execute_with(|| {
        in_office();
        for value in 0..3 {
            assert_ok!(Holders::propose(by(1), set(value)));
        }
        assert_noop!(Holders::propose(by(1), set(9)), E::TooManyPlans);
        assert_ok!(Holders::propose(by(2), set(9)));
        let long = Box::new(RuntimeCall::System(frame_system::Call::remark {
            remark: vec![0; 300],
        }));
        assert_noop!(Holders::propose(by(2), long), E::CallTooLong);
        later(30 * DAY);
        assert_noop!(agree(2, 0), E::Lapsed);
        assert_noop!(Holders::run(by(2), 0, set(0)), E::Lapsed);
        assert_ok!(Holders::propose(by(1), set(9)));
        assert_eq!(Plans::<Test>::count(), 1);
    });
}

#[test]
fn a_late_agreement_still_has_its_notice() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(1)));
        assert_ok!(agree(2, 0));
        later(30 * DAY - 1);
        assert_ok!(agree(3, 0));
        later(7 * DAY);
        assert_ok!(Holders::run(by(1), 0, set(1)));
    });
}

#[test]
fn a_new_circle_takes_over_when_it_has_accepted_and_old_plans_go() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(1)));
        // the circle replaces a lost key itself
        let change = || {
            Box::new(RuntimeCall::Holders(crate::Call::appoint {
                people: vec![1, 2, 3, 4, 6],
                needed: 3,
            }))
        };
        assert_ok!(Holders::propose(by(1), change()));
        assert_ok!(agree(2, 1));
        assert_ok!(agree(3, 1));
        later(7 * DAY);
        assert_ok!(Holders::run(by(1), 1, change()));
        // the old one is in office until the last has accepted
        assert_ok!(agree(5, 0));
        for who in [1, 2, 3, 4] {
            assert_ok!(accept(who));
        }
        assert_ok!(Holders::take_back(by(5), 0));
        assert!(Holders::is_known(&6) && Holders::is_known(&5));
        assert_ok!(accept(6));
        assert!(!Holders::is_known(&5));
        assert_eq!(Plans::<Test>::count(), 0);
        assert_noop!(Holders::propose(by(5), set(1)), E::NotAHolder);
    });
}

#[test]
fn a_call_that_fails_is_told_and_gone() {
    new_test_ext().execute_with(|| {
        in_office();
        let bad = || {
            Box::new(RuntimeCall::Holders(crate::Call::appoint {
                people: vec![],
                needed: 1,
            }))
        };
        assert_ok!(Holders::propose(by(1), bad()));
        for who in 2..=5 {
            assert_ok!(agree(who, 0));
        }
        assert_ok!(Holders::run(by(1), 0, bad()));
        System::assert_last_event(
            Event::Ran {
                plan: 0,
                result: Err(E::NotACircle.into()),
            }
            .into(),
        );
        assert_eq!(Plans::<Test>::count(), 0);
    });
}

#[test]
fn accepting_names_the_circle_one_has_read() {
    new_test_ext().execute_with(|| {
        assert_ok!(Holders::appoint(root(), vec![1, 2, 3], 2));
        let first = Appointed::<Test>::get().unwrap().0.encode();
        let read = sp_io::hashing::blake2_256(&first);
        // another one is appointed before the yes arrives
        assert_ok!(Holders::appoint(root(), vec![1, 7, 8], 2));
        assert_noop!(Holders::accept(by(1), read), E::AnotherCircle);
        assert_ok!(accept(1));
    });
}

#[test]
fn a_new_circle_inherits_no_program_that_was_let_in() {
    new_test_ext().execute_with(|| {
        let_in();
        assert_ok!(Holders::appoint(root(), vec![1, 2, 3], 2));
        assert_ok!(accept(1));
        assert_ok!(accept(2));
        assert!(waiting());
        assert_ok!(accept(3));
        assert!(!waiting());
    });
}

#[test]
fn some_calls_are_in_no_plan() {
    new_test_ext().execute_with(|| {
        in_office();
        let never = Box::new(RuntimeCall::System(frame_system::Call::kill_storage {
            keys: vec![],
        }));
        assert_noop!(Holders::propose(by(1), never), E::Never);
    });
}

#[test]
fn a_plan_does_not_outlive_the_program_it_was_written_for() {
    new_test_ext().execute_with(|| {
        in_office();
        assert_ok!(Holders::propose(by(1), set(1)));
        for who in 2..=5 {
            assert_ok!(agree(who, 0));
        }
        Plans::<Test>::mutate(0, |p| p.as_mut().unwrap().version += 1);
        assert_noop!(Holders::run(by(1), 0, set(1)), E::AnotherVersion);
    });
}
