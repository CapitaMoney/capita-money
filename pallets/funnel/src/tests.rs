// SPDX-License-Identifier: AGPL-3.0-only
//! The counting of `capita_core::funnel`, kept in storage.

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};

use crate::mock::{new_test_ext, Funnel, Test, DAY};
use crate::{Passes, Senders};

const HARVESTER: CoreId = CoreId([7; 32]);
const BAKER: CoreId = CoreId([8; 32]);
const T0: u64 = 1_800_000_000;

fn person(n: u8) -> CoreId {
    CoreId([n; 32])
}
fn at(day: u64) -> Timestamp {
    Timestamp::from_secs(T0 + day * DAY)
}
fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}
fn senders(receiver: CoreId) -> u32 {
    Senders::<Test>::get(receiver)
}
fn consistent() {
    Funnel::do_try_state().unwrap();
}

#[test]
fn every_account_passing_its_payout_to_one_address_counts_there_once() {
    new_test_ext().execute_with(|| {
        for n in 1..=12 {
            Funnel::paid_out(&person(n), cents(1_800), at(0));
            Funnel::paid(&person(n), &HARVESTER, cents(1_000), at(1));
            Funnel::paid(&person(n), &HARVESTER, cents(800), at(2));
            // Later payments of the same payout count no more.
            Funnel::paid(&person(n), &HARVESTER, cents(5), at(3));
        }
        assert_eq!(senders(HARVESTER), 12);
        assert!(Passes::<Test>::get(person(1)).unwrap().passed);
        consistent();
    });
}

#[test]
fn spending_in_many_places_counts_nowhere() {
    new_test_ext().execute_with(|| {
        Funnel::paid_out(&person(1), cents(1_000), at(0));
        Funnel::paid(&person(1), &BAKER, cents(400), at(1));
        Funnel::paid(&person(1), &HARVESTER, cents(400), at(2));
        assert_eq!(senders(BAKER), 0);
        assert_eq!(senders(HARVESTER), 0);
        assert!(!Senders::<Test>::contains_key(BAKER));
        consistent();
    });
}

#[test]
fn a_payment_without_a_payout_keeps_nothing() {
    new_test_ext().execute_with(|| {
        Funnel::paid(&person(1), &HARVESTER, cents(1_000), at(0));
        assert_eq!(Passes::<Test>::iter().count(), 0);
        assert_eq!(senders(HARVESTER), 0);
    });
}

#[test]
fn the_next_payout_takes_the_count_back_until_it_is_passed_on_again() {
    new_test_ext().execute_with(|| {
        Funnel::paid_out(&person(1), cents(1_000), at(0));
        Funnel::paid(&person(1), &HARVESTER, cents(1_000), at(1));
        assert_eq!(senders(HARVESTER), 1);
        Funnel::paid_out(&person(1), cents(1_000), at(365));
        assert_eq!(senders(HARVESTER), 0);
        assert!(!Senders::<Test>::contains_key(HARVESTER));
        Funnel::paid(&person(1), &HARVESTER, cents(950), at(366));
        assert_eq!(senders(HARVESTER), 1);
        consistent();
    });
}

#[test]
fn an_account_that_is_gone_no_longer_counts() {
    new_test_ext().execute_with(|| {
        for n in 1..=2 {
            Funnel::paid_out(&person(n), cents(1_000), at(0));
            Funnel::paid(&person(n), &HARVESTER, cents(1_000), at(1));
        }
        // Taken back by a new verification (a move to a new key), or closed.
        Funnel::gone(&person(1));
        assert_eq!(senders(HARVESTER), 1);
        assert_eq!(Passes::<Test>::get(person(1)), None);
        Funnel::gone(&person(1));
        assert_eq!(senders(HARVESTER), 1);
        consistent();
    });
}
