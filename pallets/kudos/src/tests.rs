// SPDX-License-Identifier: AGPL-3.0-only
//! Reserving, claiming, ending, moving and closing (ADR 0048).

use capita_core::kudos::claim_message;
use capita_core::types::{AccountId as CoreId, Amount};
use frame_support::{assert_noop, assert_ok};
use sp_core::{ed25519, Pair};
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{Error, Event, Givers, Open};

const GIVER: u8 = 1;
const SITE: u8 = 2;
const STRANGER: u8 = 3;

fn origin(n: u8) -> RuntimeOrigin {
    RuntimeOrigin::signed(AccountId32::new([n; 32]))
}
fn cid(n: u8) -> CoreId {
    CoreId([n; 32])
}
fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}
fn one_time(seed: u8) -> ed25519::Pair {
    ed25519::Pair::from_seed(&[seed; 32])
}
fn key(pair: &ed25519::Pair) -> [u8; 32] {
    pair.public().0
}
fn sign(pair: &ed25519::Pair, receiver: u8) -> [u8; 64] {
    pair.sign(&claim_message(&key(pair), &cid(receiver))).0
}
fn balance(n: u8) -> u64 {
    with(|l| l.balances.get(&cid(n)).copied().unwrap_or(0))
}
fn setup() {
    with(|l| {
        l.balances.insert(cid(GIVER), 1_000);
        l.members.extend([cid(GIVER), cid(SITE), cid(STRANGER)]);
    });
}

#[test]
fn reserved_kudos_stay_with_the_giver_locked_until_claimed() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(600)));
        System::assert_last_event(
            Event::Reserved {
                giver: cid(GIVER),
                key: key(&pair),
                amount: cents(600),
                until: capita_core::types::Timestamp::from_secs(T0 + 90 * DAY),
            }
            .into(),
        );
        // Still in the giver's account, but only 400 are free.
        assert_eq!(balance(GIVER), 1_000);
        assert_eq!(
            Kudos::held(&cid(GIVER), crate::mock::Book::now_ts()),
            cents(600)
        );
        assert_noop!(
            Kudos::reserve(origin(GIVER), key(&one_time(8)), cents(401)),
            Error::<Test>::NotEnough
        );
        // The receiver joins and claims with the secret from the mail.
        assert_ok!(Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)));
        assert_eq!((balance(GIVER), balance(SITE)), (400, 600));
        assert!(Open::<Test>::get(cid(GIVER)).is_empty());
        assert!(Givers::<Test>::get(key(&pair)).is_none());
        assert_noop!(
            Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)),
            Error::<Test>::NotReserved
        );
        assert_ok!(Kudos::do_try_state());
    });
}

#[test]
fn a_claim_seen_on_its_way_cannot_be_turned_to_another_account() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(600)));
        // The stranger copies the site's signature: it names the site.
        assert_noop!(
            Kudos::claim(origin(STRANGER), key(&pair), sign(&pair, SITE)),
            Error::<Test>::BadSignature
        );
        assert_noop!(
            Kudos::claim(origin(STRANGER), key(&pair), sign(&one_time(8), STRANGER)),
            Error::<Test>::BadSignature
        );
    });
}

#[test]
fn only_a_member_other_than_the_giver_can_claim() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(600)));
        assert_noop!(
            Kudos::claim(origin(7), key(&pair), sign(&pair, 7)),
            Error::<Test>::NotAMember
        );
        assert_noop!(
            Kudos::claim(origin(GIVER), key(&pair), sign(&pair, GIVER)),
            Error::<Test>::OwnKudos
        );
        assert_noop!(
            Kudos::reserve(origin(GIVER), key(&pair), cents(1)),
            Error::<Test>::KeyInUse
        );
        assert_noop!(
            Kudos::reserve(origin(GIVER), key(&one_time(8)), Amount::ZERO),
            Error::<Test>::NothingToReserve
        );
    });
}

#[test]
fn unclaimed_after_ninety_days_the_capita_are_free_again() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(1_000)));
        with(|l| l.now = T0 + 90 * DAY);
        assert_eq!(
            Kudos::held(&cid(GIVER), crate::mock::Book::now_ts()),
            Amount::ZERO
        );
        assert_noop!(
            Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)),
            Error::<Test>::Expired
        );
        // The next reservation drops the ended one and its key.
        assert_ok!(Kudos::reserve(
            origin(GIVER),
            key(&one_time(8)),
            cents(1_000)
        ));
        assert!(Givers::<Test>::get(key(&pair)).is_none());
        assert_eq!(Open::<Test>::get(cid(GIVER)).len(), 1);
        assert_ok!(Kudos::do_try_state());
    });
}

#[test]
fn a_giver_has_at_most_max_open_reservations() {
    new_test_ext().execute_with(|| {
        setup();
        for s in 1..=3 {
            assert_ok!(Kudos::reserve(origin(GIVER), key(&one_time(s)), cents(10)));
        }
        assert_noop!(
            Kudos::reserve(origin(GIVER), key(&one_time(4)), cents(10)),
            Error::<Test>::TooMany
        );
    });
}

#[test]
fn reservations_follow_the_giver_to_a_new_key_and_end_with_the_account() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(600)));
        // The giver lost the key and moved to account 5.
        with(|l| {
            let b = l.balances.remove(&cid(GIVER)).unwrap();
            l.balances.insert(cid(5), b);
            l.moved.insert(cid(GIVER), cid(5));
        });
        Kudos::moved(&cid(GIVER), &cid(5), crate::mock::Book::now_ts());
        assert_eq!(
            Kudos::held(&cid(5), crate::mock::Book::now_ts()),
            cents(600)
        );
        assert_ok!(Kudos::do_try_state());
        assert_ok!(Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)));
        assert_eq!((balance(5), balance(SITE)), (400, 600));
        // Closed: its reservations end with it.
        let other = one_time(8);
        assert_ok!(Kudos::reserve(origin(5), key(&other), cents(100)));
        Kudos::closed(&cid(5));
        assert!(Givers::<Test>::get(key(&other)).is_none());
        assert_ok!(Kudos::do_try_state());
    });
}

#[test]
fn a_frozen_giver_pays_nothing_now_and_the_reservation_waits() {
    new_test_ext().execute_with(|| {
        setup();
        let pair = one_time(9);
        assert_ok!(Kudos::reserve(origin(GIVER), key(&pair), cents(600)));
        with(|l| l.frozen.push(cid(GIVER)));
        assert_noop!(
            Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)),
            Error::<Test>::GiverCannotPay
        );
        with(|l| l.frozen.clear());
        assert_ok!(Kudos::claim(origin(SITE), key(&pair), sign(&pair, SITE)));
        assert_eq!(balance(SITE), 600);
    });
}
