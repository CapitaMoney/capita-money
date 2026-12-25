// SPDX-License-Identifier: AGPL-3.0-only
//! Escrow (rule 42, ADR 0057): every way a purchase can go.

#![allow(missing_docs, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use capita_core::escrow::{
    Delivery, EscrowError as E, EscrowRules, Purchase, Stage, Step, Verdict,
};
use capita_core::types::{AccountId, Amount, Duration, Timestamp};

const DAY: u64 = 86_400;
const T0: u64 = 1_800_000_000;

fn rules() -> EscrowRules {
    let days = |n: u64| Duration::from_secs(n * DAY);
    EscrowRules {
        send_within: days(7),
        release_digital: days(7),
        release_shipping: days(30),
        max_hold: days(60),
        keep_ended: days(30),
    }
}
fn day(n: u64) -> Timestamp {
    Timestamp::from_secs(T0 + n * DAY)
}
fn bought(delivery: Delivery) -> Purchase {
    Purchase::new(
        AccountId([1; 32]),
        AccountId([2; 32]),
        [3; 32],
        [4; 32],
        Amount::from_cents(500),
        delivery,
        &rules(),
        day(0),
    )
    .unwrap()
}
fn go(p: Purchase, step: Step, on: u64) -> Result<Purchase, E> {
    p.after(step, &rules(), None, day(on))
}

#[test]
fn confirmed_is_paid_at_once() {
    for delivery in [Delivery::Digital, Delivery::PickUp, Delivery::Shipping] {
        let p = go(bought(delivery), Step::Confirm, 1).unwrap();
        assert_eq!((p.stage, p.due), (Stage::Paid, day(31)));
        for step in [Step::Confirm, Step::GiveBack, Step::TimeUp, Step::Cancel] {
            assert_eq!(go(p, step, 40), Err(E::Ended));
        }
    }
}

#[test]
fn no_complaint_in_time_pays_the_seller() {
    for (delivery, days) in [(Delivery::Digital, 7), (Delivery::Shipping, 30)] {
        let p = go(bought(delivery), Step::Send, 2).unwrap();
        assert_eq!((p.stage, p.due), (Stage::Sent, day(2 + days)));
        assert_eq!(go(p, Step::TimeUp, 1 + days), Err(E::TooEarly));
        assert_eq!(go(p, Step::TimeUp, 2 + days).unwrap().stage, Stage::Paid);
        assert_eq!(go(p, Step::Complain, 2 + days), Err(E::TooLate));
        assert_eq!(go(p, Step::Cancel, 20), Err(E::WrongStage));
    }
    // a handover in person has no "sent": the buyer confirms
    assert_eq!(
        go(bought(Delivery::PickUp), Step::Send, 1),
        Err(E::WrongStage)
    );
}

#[test]
fn what_is_never_sent_goes_back() {
    let p = bought(Delivery::Shipping);
    assert_eq!(go(p, Step::Cancel, 6), Err(E::TooEarly));
    assert_eq!(go(p, Step::Cancel, 7).unwrap().stage, Stage::Refunded);
    assert_eq!(go(p, Step::Complain, 7), Err(E::WrongStage));
    assert_eq!(go(p, Step::TimeUp, 59), Err(E::TooEarly));
    assert_eq!(go(p, Step::TimeUp, 60).unwrap().stage, Stage::Refunded);
    // sent late, but before the buyer cancelled
    assert_eq!(go(p, Step::Send, 9).unwrap().stage, Stage::Sent);
}

#[test]
fn a_complaint_is_decided_or_ends_with_the_buyer() {
    let sent = go(bought(Delivery::Digital), Step::Send, 1).unwrap();
    let p = go(sent, Step::Complain, 3).unwrap();
    assert_eq!((p.stage, p.due), (Stage::Complained, day(63)));
    let decided = |v| go(p, Step::Decide(v), 10).unwrap().stage;
    assert_eq!(decided(Verdict::Refund), Stage::Refunded);
    assert_eq!(decided(Verdict::Release), Stage::Paid);
    assert_eq!(go(p, Step::Confirm, 10).unwrap().stage, Stage::Paid);
    assert_eq!(go(p, Step::GiveBack, 10).unwrap().stage, Stage::Refunded);
    assert_eq!(go(p, Step::TimeUp, 63).unwrap().stage, Stage::Refunded);
    // nobody decides where nobody complained
    assert_eq!(
        go(sent, Step::Decide(Verdict::Refund), 3),
        Err(E::WrongStage)
    );
}

#[test]
fn the_earnings_of_a_new_work_wait() {
    let free = Some(day(14));
    let p = bought(Delivery::Digital)
        .after(Step::Confirm, &rules(), free, day(1))
        .unwrap();
    assert_eq!((p.stage, p.due), (Stage::Accepted, day(14)));
    assert!(p.stage.open(), "still held");
    let on = |step, n| p.after(step, &rules(), free, day(n));
    assert_eq!(on(Step::TimeUp, 13), Err(E::TooEarly));
    assert_eq!(on(Step::TimeUp, 14).unwrap().stage, Stage::Paid);
    // the work turns out to be stolen meanwhile
    let refund = on(Step::Decide(Verdict::Refund), 5).unwrap();
    assert_eq!(refund.stage, Stage::Refunded);
    assert_eq!(on(Step::Complain, 5), Err(E::WrongStage));
    // over before the buyer confirms: paid at once
    let late = bought(Delivery::Digital).after(Step::Confirm, &rules(), free, day(20));
    assert_eq!(late.unwrap().stage, Stage::Paid);
}

/// Rule 36: everyone can sell, only the verified receive.
#[test]
fn without_an_id_the_capita_wait_and_go_back() {
    let within = Duration::from_secs(60 * DAY);
    let p = go(bought(Delivery::Digital), Step::Send, 2).unwrap();
    let waits = p.without_id(within, &rules(), day(9)).unwrap();
    assert_eq!((waits.stage, waits.due), (Stage::Accepted, day(60)));
    assert_eq!(waits.without_id(within, &rules(), day(59)).unwrap(), waits);
    // The seller can still give them back, the decider as well.
    for step in [Step::GiveBack, Step::Decide(Verdict::Refund)] {
        assert_eq!(go(waits, step, 10).unwrap().stage, Stage::Refunded);
    }
    assert_eq!(go(waits, Step::Complain, 10), Err(E::WrongStage));
    let back = waits.without_id(within, &rules(), day(60)).unwrap();
    assert_eq!((back.stage, back.due), (Stage::Refunded, day(90)));
}
