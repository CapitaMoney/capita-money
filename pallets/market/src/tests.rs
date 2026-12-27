// SPDX-License-Identifier: AGPL-3.0-only
//! Buying, delivering, complaining, moving, closing and the passing of time
//! (ADR 0057).

use capita_core::escrow::{Delivery, Stage, Verdict};
use capita_core::types::{AccountId as CoreId, Amount};
use capita_goods::sanction::Step;
use frame_support::traits::Hooks;
use frame_support::{assert_noop, assert_ok};
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{Before, DueOn, Error, Event, Orders, Purchases, SalesOf, Sellers, SETTLED_PER_BLOCK};

const BUYER: u8 = 1;
const SELLER: u8 = 2;
const STRANGER: u8 = 3;
const NOBODY: u8 = 4;
const ITEM: [u8; 32] = [7; 32];

fn account(n: u8) -> AccountId32 {
    AccountId32::new([n; 32])
}
fn origin(n: u8) -> RuntimeOrigin {
    RuntimeOrigin::signed(account(n))
}
fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}
fn cid(n: u8) -> CoreId {
    CoreId([n; 32])
}
fn balance(n: u8) -> u64 {
    with(|l| l.balances.get(&cid(n)).copied().unwrap_or(0))
}
fn held(n: u8) -> u64 {
    Market::held(&cid(n)).cents()
}
fn day(n: u64) {
    with(|l| l.now = T0 + n * DAY);
}
fn block() {
    Market::on_initialize(1);
    Market::do_try_state().unwrap();
}
fn stage(number: u64) -> Option<Stage> {
    Purchases::<Test>::get(number).map(|p| p.stage)
}
fn buy(order: u8, cents: u64, delivery: Delivery) -> u64 {
    let number = crate::NextNumber::<Test>::get();
    assert_ok!(Market::buy(
        origin(BUYER),
        account(SELLER),
        ITEM,
        [order; 32],
        Amount::from_cents(cents),
        delivery
    ));
    Market::do_try_state().unwrap();
    number
}
fn run(test: impl FnOnce()) {
    new_test_ext().execute_with(|| {
        with(|l| {
            l.balances.insert(cid(BUYER), 1_000);
            l.members.extend([cid(BUYER), cid(SELLER), cid(STRANGER)]);
        });
        test();
        Market::do_try_state().unwrap();
    });
}

#[test]
fn the_price_is_locked_with_the_buyer_until_confirmed() {
    run(|| {
        let n = buy(1, 600, Delivery::Shipping);
        assert_eq!((balance(BUYER), held(BUYER)), (1_000, 600));
        assert_eq!(Orders::<Test>::get(cid(SELLER), [1; 32]), Some(n));
        // held Capita buy nothing else
        assert_noop!(
            Market::buy(
                origin(BUYER),
                account(SELLER),
                ITEM,
                [2; 32],
                Amount::from_cents(401),
                Delivery::Digital
            ),
            Error::<Test>::NotEnough
        );
        assert_noop!(Market::sent(origin(BUYER), n), Error::<Test>::NotYours);
        assert_ok!(Market::sent(origin(SELLER), n));
        assert_noop!(Market::confirm(origin(SELLER), n), Error::<Test>::NotYours);
        assert_noop!(
            Market::confirm(origin(STRANGER), n),
            Error::<Test>::NotYours
        );
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert_eq!((balance(BUYER), held(BUYER)), (400, 0));
        assert_eq!(balance(SELLER), 600);
        assert_eq!(
            with(|l| l.sold.clone()),
            vec![(cid(BUYER), cid(SELLER), ITEM, 600)]
        );
        // paid once
        assert_noop!(Market::confirm(origin(BUYER), n), Error::<Test>::Ended);
        assert_noop!(Market::give_back(origin(SELLER), n), Error::<Test>::Ended);
        // the shop still finds its order, and nobody pays it twice
        assert_eq!(stage(n), Some(Stage::Paid));
        assert_noop!(
            Market::buy(
                origin(BUYER),
                account(SELLER),
                ITEM,
                [1; 32],
                Amount::from_cents(1),
                Delivery::Digital
            ),
            Error::<Test>::OrderTaken
        );
        day(31);
        block();
        assert_eq!(stage(n), None);
        assert_eq!(Orders::<Test>::iter().count(), 0);
        assert_eq!(SalesOf::<Test>::iter().count(), 0);
        assert_eq!(DueOn::<Test>::iter().count(), 0);
    });
}

#[test]
fn time_pays_the_seller_or_the_buyer_without_anybody() {
    run(|| {
        block();
        let digital = buy(1, 100, Delivery::Digital);
        let shipped = buy(2, 200, Delivery::Shipping);
        let never = buy(3, 300, Delivery::Shipping);
        assert_ok!(Market::sent(origin(SELLER), digital));
        assert_ok!(Market::sent(origin(SELLER), shipped));
        assert_noop!(
            Market::settle(origin(STRANGER), digital),
            Error::<Test>::TooEarly
        );
        day(6);
        block();
        assert_eq!(balance(SELLER), 0);
        day(8);
        block();
        assert_eq!(balance(SELLER), 100);
        day(30);
        // at the very moment, if somebody asks
        assert_ok!(Market::settle(origin(STRANGER), shipped));
        assert_eq!(balance(SELLER), 300);
        assert_eq!(held(BUYER), 300);
        for d in 31..=61 {
            day(d);
            block();
        }
        assert_eq!(stage(never), Some(Stage::Refunded));
        assert_eq!((balance(BUYER), held(BUYER)), (700, 0));
        assert_eq!(balance(SELLER), 300);
    });
}

#[test]
fn a_block_settles_a_few_and_the_next_ones_the_rest() {
    run(|| {
        block();
        for n in 0..12 {
            let number = buy(n, 10, Delivery::Digital);
            assert_ok!(Market::sent(origin(SELLER), number));
        }
        // the chain stood still for weeks
        day(29);
        let mut blocks = 0;
        while balance(SELLER) < 120 {
            block();
            blocks += 1;
            assert!(blocks < 10, "{} paid", balance(SELLER));
            assert!(balance(SELLER) <= u64::from(SETTLED_PER_BLOCK) * 10 * blocks);
        }
        assert_eq!(held(BUYER), 0);
    });
}

#[test]
fn a_complaint_waits_for_the_decider_and_goes_on_the_record() {
    run(|| {
        for (n, step) in [(0_u8, Step::Warning), (1, Step::SellingBan)] {
            let number = buy(n, 100, Delivery::Shipping);
            assert_noop!(
                Market::complain(origin(BUYER), number, [9; 32]),
                Error::<Test>::WrongStage
            );
            assert_ok!(Market::sent(origin(SELLER), number));
            assert_ok!(Market::complain(origin(BUYER), number, [9; 32]));
            day(u64::from(n) + 40);
            block();
            assert_eq!(held(BUYER), 100, "held until decided");
            assert_noop!(
                Market::decide(origin(BUYER), number, Verdict::Refund, true),
                sp_runtime::DispatchError::BadOrigin
            );
            assert_noop!(
                Market::decide(root(), number, Verdict::Release, true),
                Error::<Test>::WrongStage
            );
            assert_ok!(Market::decide(root(), number, Verdict::Refund, true));
            assert_eq!((balance(BUYER), held(BUYER)), (1_000, 0));
            let record = Sellers::<Test>::get(cid(SELLER)).unwrap();
            assert_eq!(Step::at(record.position), step);
            day(u64::from(n) + 1);
        }
        let again = |who: u8| {
            Market::buy(
                origin(who),
                account(SELLER),
                ITEM,
                [9; 32],
                Amount::from_cents(1),
                Delivery::Digital,
            )
        };
        day(50);
        assert_noop!(again(BUYER), Error::<Test>::SellerBanned);
        // the objection was right
        assert_noop!(
            Market::forgive(origin(SELLER), account(SELLER)),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_ok!(Market::forgive(root(), account(SELLER)));
        assert_ok!(again(BUYER));
    });
}

#[test]
fn an_undecided_complaint_ends_with_the_buyer() {
    run(|| {
        let n = buy(1, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        day(8);
        assert_noop!(
            Market::complain(origin(BUYER), n, [9; 32]),
            Error::<Test>::TooLate
        );
        day(1);
        assert_ok!(Market::complain(origin(BUYER), n, [9; 32]));
        for d in 2..=62 {
            day(d);
            block();
        }
        assert_eq!((balance(BUYER), held(BUYER)), (1_000, 0));
        assert_eq!(stage(n), Some(Stage::Refunded));
    });
}

#[test]
fn the_earnings_of_a_new_work_are_paid_when_its_hold_ends() {
    run(|| {
        assert_ok!(Market::buy(
            origin(BUYER),
            account(SELLER),
            NEW_WORK,
            [1; 32],
            Amount::from_cents(100),
            Delivery::Digital
        ));
        assert_ok!(Market::confirm(origin(BUYER), 0));
        assert_eq!((balance(SELLER), held(BUYER)), (0, 100));
        for d in 1..=15 {
            day(d);
            block();
        }
        assert_eq!((balance(SELLER), held(BUYER)), (100, 0));
    });
}

#[test]
fn nobody_is_paid_for_a_work_taken_from_them() {
    run(|| {
        let before = balance(BUYER);
        let a = buy(1, 100, Delivery::Digital);
        let b = buy(2, 50, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), a));
        assert_ok!(Market::sent(origin(SELLER), b));
        let item = crate::Purchases::<Test>::get(a).unwrap().item;
        with(|s| s.taken.push(item));
        // neither when the buyer confirms nor when time is up
        assert_ok!(Market::confirm(origin(BUYER), a));
        for d in 0..9 {
            day(d);
            block();
        }
        assert_eq!(
            (stage(a), stage(b)),
            (Some(Stage::Refunded), Some(Stage::Refunded))
        );
        assert_eq!((balance(BUYER), held(BUYER)), (before, 0));
    });
}

#[test]
fn who_may_buy_and_sell() {
    run(|| {
        let buy = |who: u8, from: u8, cents: u64| {
            Market::buy(
                origin(who),
                account(from),
                ITEM,
                [1; 32],
                Amount::from_cents(cents),
                Delivery::PickUp,
            )
        };
        assert_noop!(buy(BUYER, SELLER, 0), Error::<Test>::NothingToPay);
        assert_noop!(buy(BUYER, BUYER, 1), Error::<Test>::OwnGoods);
        assert_noop!(buy(BUYER, NOBODY, 1), Error::<Test>::SellerNotVerified);
        with(|l| {
            l.members.push(cid(66));
            l.balances.insert(cid(66), 10);
            l.balances.insert(cid(NOBODY), 10);
        });
        // banned by the other ladder
        assert_noop!(buy(66, SELLER, 1), Error::<Test>::BuyerBanned);
        assert_noop!(buy(BUYER, 66, 1), Error::<Test>::SellerBanned);
        assert_noop!(
            Market::buy(
                origin(BUYER),
                account(SELLER),
                STOLEN,
                [1; 32],
                Amount::from_cents(1),
                Delivery::Digital,
            ),
            Error::<Test>::NotForSale
        );
        // anyone may buy
        assert_ok!(buy(NOBODY, SELLER, 1));
        Open::set(&false);
        assert_noop!(buy(BUYER, SELLER, 1), Error::<Test>::Closed);
        // what was bought goes on when the market closes
        assert_ok!(Market::confirm(origin(NOBODY), 0));
        assert_eq!(balance(SELLER), 1);
    });
}

#[test]
fn cancelled_and_given_back() {
    run(|| {
        let a = buy(1, 100, Delivery::PickUp);
        assert_noop!(Market::cancel(origin(BUYER), a), Error::<Test>::TooEarly);
        assert_noop!(Market::sent(origin(SELLER), a), Error::<Test>::WrongStage);
        day(7);
        assert_ok!(Market::cancel(origin(BUYER), a));
        let b = buy(2, 100, Delivery::Shipping);
        assert_ok!(Market::sent(origin(SELLER), b));
        assert_noop!(Market::give_back(origin(BUYER), b), Error::<Test>::NotYours);
        assert_ok!(Market::give_back(origin(SELLER), b));
        assert_eq!((balance(BUYER), held(BUYER)), (1_000, 0));
        assert_eq!(with(|l| l.sold.len()), 0);
    });
}

#[test]
fn a_new_key_takes_the_sales_along() {
    run(|| {
        let n = buy(1, 100, Delivery::Shipping);
        let (new_buyer, new_seller) = (11, 12);
        with(|l| {
            for (from, to) in [(BUYER, new_buyer), (SELLER, new_seller)] {
                l.moved.insert(cid(from), cid(to));
                l.members.push(cid(to));
                let all = l.balances.remove(&cid(from)).unwrap_or(0);
                l.balances.insert(cid(to), all);
            }
        });
        Market::moved(&cid(BUYER), &cid(new_buyer));
        Market::moved(&cid(SELLER), &cid(new_seller));
        assert_eq!((held(BUYER), held(new_buyer)), (0, 100));
        assert_eq!(Before::<Test>::get(cid(new_buyer)), Some(cid(BUYER)));
        Market::do_try_state().unwrap();
        assert_noop!(Market::sent(origin(SELLER), n), Error::<Test>::NotYours);
        assert_ok!(Market::sent(origin(new_seller), n));
        assert_ok!(Market::confirm(origin(new_buyer), n));
        assert_eq!((balance(new_buyer), balance(new_seller)), (900, 100));
    });
}

#[test]
fn a_locked_account_is_tried_again_and_a_closed_one_ends_the_sale() {
    run(|| {
        block();
        let n = buy(1, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        with(|l| l.frozen.push(cid(BUYER)));
        day(8);
        block();
        // the seller's word stands: locking an account opens no complaint
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Accepted), 100));
        assert_noop!(
            Market::complain(origin(BUYER), n, [9; 32]),
            Error::<Test>::WrongStage
        );
        System::assert_last_event(
            Event::Changed {
                number: n,
                stage: Stage::Accepted,
                due: capita_core::types::Timestamp::from_secs(T0 + 9 * DAY),
            }
            .into(),
        );
        with(|l| l.frozen.clear());
        day(10);
        block();
        assert_eq!(balance(SELLER), 100);
        // the seller's account is closed: the buyer has the Capita back
        let n = buy(2, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        with(|l| l.closed.push(cid(SELLER)));
        day(19);
        block();
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Refunded), 0));
        with(|l| l.closed.clear());
        // the buyer's, by the authority: nothing is left to pay with
        let n = buy(3, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        with(|l| {
            l.closed.push(cid(BUYER));
            l.balances.remove(&cid(BUYER));
        });
        Market::closed(&cid(BUYER));
        Market::do_try_state().unwrap();
        day(28);
        block();
        assert_eq!((stage(n), balance(SELLER)), (None, 100));
    });
}

#[test]
fn a_sale_nobody_can_pay_is_tried_after_longer_and_longer_waits() {
    run(|| {
        block();
        let n = buy(1, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        // The buyer's verification ran out, perhaps for ever.
        with(|l| l.frozen.push(cid(BUYER)));
        let mut tried = vec![];
        for d in 7..1_400 {
            day(d);
            let before = crate::Unpaid::<Test>::get(n);
            block();
            if crate::Unpaid::<Test>::get(n) != before {
                tried.push(d);
            }
        }
        // Due times fall on 8 in the morning here, tries on the midnight after.
        assert_eq!(
            tried,
            [8, 10, 13, 18, 27, 44, 77, 142, 271, 528, 894, 1_260]
        );
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Accepted), 100));
        // Asking in vain changes nothing; once the buyer is back it is paid.
        assert_noop!(
            Market::settle(origin(STRANGER), n),
            Error::<Test>::StillUnpaid
        );
        with(|l| l.frozen.clear());
        assert_ok!(Market::settle(origin(SELLER), n));
        assert_eq!((balance(SELLER), held(BUYER)), (100, 0));
        assert_eq!(crate::Unpaid::<Test>::iter().count(), 0);
    });
}

#[test]
fn while_the_ledger_catches_up_no_sale_is_taken_for_unpaid() {
    run(|| {
        block();
        let n = buy(1, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        with(|l| l.catching_up = true);
        day(20);
        block();
        assert_noop!(Market::settle(origin(SELLER), n), Error::<Test>::TooEarly);
        assert_noop!(Market::confirm(origin(BUYER), n), Error::<Test>::TooEarly);
        assert_eq!(stage(n), Some(Stage::Sent));
        with(|l| l.catching_up = false);
        for _ in 0..3 {
            block();
        }
        assert_eq!((stage(n), balance(SELLER)), (Some(Stage::Paid), 100));
        assert_eq!(crate::Unpaid::<Test>::iter().count(), 0);
    });
}

#[test]
fn an_unpaid_sale_ends_when_the_seller_is_gone_or_gives_it_back() {
    run(|| {
        block();
        let (back, gone) = (
            buy(1, 50, Delivery::Digital),
            buy(2, 100, Delivery::Digital),
        );
        for n in [back, gone] {
            assert_ok!(Market::sent(origin(SELLER), n));
        }
        with(|l| l.frozen.push(cid(BUYER)));
        for d in 7..100 {
            day(d);
            block();
        }
        assert_eq!(held(BUYER), 150);
        assert_ok!(Market::give_back(origin(SELLER), back));
        assert_eq!((stage(back), held(BUYER)), (Some(Stage::Refunded), 100));
        // Nobody has to ask: the next try finds the seller's account closed.
        with(|l| l.closed.push(cid(SELLER)));
        for d in 100..150 {
            day(d);
            block();
        }
        assert_eq!(held(BUYER), 0);
        assert_eq!(crate::Unpaid::<Test>::iter().count(), 0);
    });
}

#[test]
fn a_buyer_who_locks_the_account_pays_all_the_same() {
    run(|| {
        block();
        let n = buy(1, 100, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), n));
        assert_ok!(Market::complain(origin(BUYER), n, [9; 32]));
        with(|l| l.frozen.push(cid(BUYER)));
        assert_ok!(Market::decide(root(), n, Verdict::Release, false));
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Accepted), 100));
        assert_noop!(Market::sanction(root(), n), Error::<Test>::WrongStage);
        for d in 1..=70 {
            day(d);
            block();
        }
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Accepted), 100));
        with(|l| l.frozen.clear());
        for d in 71..=140 {
            day(d);
            block();
        }
        assert_eq!((stage(n), balance(SELLER)), (Some(Stage::Paid), 100));
    });
}

#[test]
fn a_stolen_key_of_a_locked_account_moves_nothing() {
    run(|| {
        let n = buy(1, 100, Delivery::Shipping);
        with(|l| l.frozen.extend([cid(BUYER), cid(SELLER)]));
        assert_noop!(Market::sent(origin(SELLER), n), Error::<Test>::Locked);
        assert_noop!(Market::give_back(origin(SELLER), n), Error::<Test>::Locked);
        assert_noop!(Market::confirm(origin(BUYER), n), Error::<Test>::Locked);
    });
}

#[test]
fn paying_off_whoever_complains_keeps_no_record_clean() {
    run(|| {
        let n = buy(1, 100, Delivery::Shipping);
        assert_ok!(Market::sent(origin(SELLER), n));
        assert_ok!(Market::complain(origin(BUYER), n, [9; 32]));
        assert_ok!(Market::give_back(origin(SELLER), n));
        assert_noop!(
            Market::sanction(origin(BUYER), n),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_ok!(Market::sanction(root(), n));
        assert_eq!(
            Sellers::<Test>::get(cid(SELLER)).unwrap().position,
            1,
            "a warning"
        );
        // once per sale
        assert_noop!(Market::sanction(root(), n), Error::<Test>::WrongStage);
        // given back without a complaint: nothing to find
        let n = buy(2, 100, Delivery::Shipping);
        assert_ok!(Market::give_back(origin(SELLER), n));
        assert_noop!(Market::sanction(root(), n), Error::<Test>::WrongStage);
    });
}

#[test]
fn an_order_is_paid_once_also_after_a_new_key_and_free_after_a_refund() {
    run(|| {
        let n = buy(1, 100, Delivery::Shipping);
        assert_ok!(Market::sent(origin(SELLER), n));
        assert_ok!(Market::complain(origin(BUYER), n, [9; 32]));
        let new = 12;
        with(|l| {
            l.moved.insert(cid(SELLER), cid(new));
            l.members.push(cid(new));
        });
        Market::moved(&cid(SELLER), &cid(new));
        let again = || {
            Market::buy(
                origin(BUYER),
                account(new),
                ITEM,
                [1; 32],
                Amount::from_cents(50),
                Delivery::Digital,
            )
        };
        assert_noop!(again(), Error::<Test>::OrderTaken);
        assert_ok!(Market::decide(root(), n, Verdict::Refund, true));
        assert_ok!(again());
        assert_eq!(Orders::<Test>::get(cid(SELLER), [1; 32]), Some(1));
        Market::do_try_state().unwrap();
        // forgetting the refunded sale leaves the order of the new one
        for d in 1..=31 {
            day(d);
            block();
        }
        assert_eq!(stage(n), None);
        assert_eq!(Orders::<Test>::get(cid(SELLER), [1; 32]), Some(1));
        // the violation follows the account, whatever its key
        assert!(Sellers::<Test>::contains_key(Market::first(&cid(new))));
    });
}

// ------------------------------------- the 1-cent corner, without an ID

/// Has shown no ID; the work stands on place 5 of the corner.
const NEW: u8 = 50;
const FIFTH: [u8; 32] = {
    let mut item = [0; 32];
    item[0] = CORNER;
    item[1] = 5;
    item
};

fn buy_new(order: u8, cents: u64, delivery: Delivery) -> sp_runtime::DispatchResult {
    let amount = Amount::from_cents(cents);
    Market::buy(
        origin(BUYER),
        account(NEW),
        FIFTH,
        [order; 32],
        amount,
        delivery,
    )
}
/// A download of `NEW`, bought on `on` and with the buyer.
fn delivered(order: u8, on: u64) -> u64 {
    day(on);
    let number = crate::NextNumber::<Test>::get();
    assert_ok!(buy_new(order, 5, Delivery::Digital));
    assert_ok!(Market::sent(origin(NEW), number));
    number
}
fn corner(test: impl FnOnce()) {
    run(|| {
        WithoutId::set(&true);
        test();
    });
}

#[test]
fn without_an_id_only_in_the_corner_and_only_while_the_switch_is_on() {
    run(|| {
        let no = Error::<Test>::SellerNotVerified;
        assert_noop!(buy_new(1, 5, Delivery::Digital), no);
        WithoutId::set(&true);
        // A work on no place, one cent too much, a parcel.
        assert_noop!(
            Market::buy(
                origin(BUYER),
                account(NEW),
                ITEM,
                [1; 32],
                Amount::from_cents(1),
                Delivery::Digital
            ),
            Error::<Test>::SellerNotVerified
        );
        assert_noop!(buy_new(1, 6, Delivery::Digital), Error::<Test>::AboveStep);
        assert_noop!(buy_new(1, 5, Delivery::Shipping), Error::<Test>::AboveStep);
        assert_ok!(buy_new(1, 4, Delivery::Digital));
        // Who is verified asks what they like, also for a work in there.
        with(|l| l.members.push(cid(NEW)));
        assert_ok!(buy_new(2, 90, Delivery::Digital));
    });
}

#[test]
fn the_earnings_wait_for_the_id_and_are_paid_at_once_then() {
    corner(|| {
        let n = delivered(1, 0);
        // The buyer's yes ends the complaint, and pays nobody yet.
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert_eq!((stage(n), balance(NEW)), (Some(Stage::Accepted), 0));
        assert_eq!((balance(BUYER), held(BUYER)), (1_000, 5));
        // Neither asking nor switching the corner off changes that.
        assert_noop!(Market::settle(origin(NEW), n), Error::<Test>::StillUnpaid);
        WithoutId::set(&false);
        until_day(20);
        assert_eq!(stage(n), Some(Stage::Accepted));
        // In the hold of a new member: still nothing.
        with(|l| l.in_hold.push(cid(NEW)));
        assert_noop!(Market::settle(origin(NEW), n), Error::<Test>::StillUnpaid);
        with(|l| l.members.push(cid(NEW)));
        assert_ok!(Market::settle(origin(STRANGER), n));
        assert_eq!((stage(n), balance(NEW)), (Some(Stage::Paid), 5));
        assert_eq!((balance(BUYER), held(BUYER)), (995, 0));
        // Counted once, when the work was the buyer's.
        assert_eq!(
            with(|l| l.bought.clone()),
            vec![(FIFTH, cid(NEW), cid(BUYER), 5)]
        );
    });
}

/// Every day from today to `last`, with its block.
fn until_day(last: u64) {
    for d in with(|l| (l.now - T0) / DAY)..=last {
        day(d);
        block();
    }
}

#[test]
fn no_id_in_time_and_the_buyer_has_the_capita_back() {
    corner(|| {
        block();
        let (first, later) = (delivered(1, 0), delivered(2, 10));
        until_day(59);
        assert_eq!(stage(first), Some(Stage::Accepted));
        assert_eq!(held(BUYER), 10);
        until_day(61);
        // 60 days from the purchase, each sale by itself.
        assert_eq!(
            (stage(first), stage(later)),
            (Some(Stage::Refunded), Some(Stage::Accepted))
        );
        assert_eq!((held(BUYER), balance(NEW)), (5, 0));
        // An ID later brings back nothing that was refunded.
        with(|l| l.members.push(cid(NEW)));
        assert_noop!(Market::settle(origin(NEW), first), Error::<Test>::TooEarly);
        assert_ok!(Market::settle(origin(NEW), later));
        assert_eq!((balance(NEW), balance(BUYER)), (5, 995));
    });
}

#[test]
fn an_id_shown_in_time_is_not_too_late_because_of_the_hold() {
    corner(|| {
        block();
        let n = delivered(1, 0);
        until_day(58);
        with(|l| l.in_hold.push(cid(NEW)));
        until_day(66);
        assert_eq!((stage(n), held(BUYER)), (Some(Stage::Accepted), 5));
        with(|l| l.members.push(cid(NEW)));
        assert_ok!(Market::settle(origin(NEW), n));
        assert_eq!(balance(NEW), 5);
        assert_eq!(with(|l| l.bought.len()), 1);
    });
}

#[test]
fn a_stolen_work_pays_nobody_also_after_the_id() {
    corner(|| {
        let n = delivered(1, 0);
        assert_ok!(Market::confirm(origin(BUYER), n));
        with(|l| {
            l.taken.push(FIFTH);
            l.members.push(cid(NEW));
        });
        assert_ok!(Market::settle(origin(NEW), n));
        assert_eq!((stage(n), balance(NEW)), (Some(Stage::Refunded), 0));
        assert_eq!((balance(BUYER), held(BUYER)), (1_000, 0));
    });
}

#[test]
fn many_sales_are_settled_with_one_signature_and_a_bad_one_stops_none() {
    corner(|| {
        let numbers: Vec<_> = (1..=3).map(|order| delivered(order, 0)).collect();
        assert_ok!(Market::confirm(origin(BUYER), numbers[0]));
        assert_ok!(Market::confirm(origin(BUYER), numbers[2]));
        with(|l| l.members.push(cid(NEW)));
        System::reset_events();
        // One twice, one whose time is not over, one that never was.
        let all = vec![numbers[0], numbers[0], numbers[1], 99, numbers[2]];
        assert_ok!(Market::settle_many(origin(NEW), all.try_into().unwrap()));
        assert_eq!(balance(NEW), 10);
        // As the events carry it, without the text.
        let stripped = |e: Error<Test>| sp_runtime::DispatchError::from(e).stripped();
        let no: Vec<_> = System::events()
            .into_iter()
            .filter_map(|e| match e.event {
                RuntimeEvent::Market(Event::NotSettled { number, why }) => Some((number, why)),
                _ => None,
            })
            .collect();
        assert_eq!(
            no,
            vec![
                (numbers[0], stripped(Error::TooEarly)),
                (numbers[1], stripped(Error::TooEarly)),
                (99, stripped(Error::UnknownSale)),
            ]
        );
    });
}

#[test]
fn a_buyer_without_an_id_or_a_refund_opens_no_place() {
    corner(|| {
        let n = delivered(1, 0);
        assert_ok!(Market::give_back(origin(NEW), n));
        with(|l| l.members.retain(|m| *m != cid(BUYER)));
        let n = delivered(2, 0);
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert!(with(|l| l.bought.is_empty()));
    });
}

/// A friend buys, says yes and has the Capita back: the place closes again.
#[test]
fn a_sale_given_back_after_the_buyers_yes_is_none_for_the_ladder() {
    corner(|| {
        let n = delivered(1, 0);
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert_eq!(with(|l| (l.bought.len(), l.returned.len())), (1, 0));
        assert_ok!(Market::give_back(origin(NEW), n));
        assert_eq!(with(|l| l.returned.clone()), vec![n]);
        // Never the buyer's for good: nothing to take back.
        let n = delivered(2, 0);
        assert_ok!(Market::give_back(origin(NEW), n));
        assert_eq!(with(|l| l.returned.len()), 1);
    });
}

/// Also what the market itself found: waited out as nobody, served as
/// somebody; two keys of one person have one record.
#[test]
fn violations_in_sales_wait_for_the_person_as_well() {
    use capita_core::types::Timestamp;
    use capita_goods::sanction::{Offence, Record};
    corner(|| {
        let bad = |who: u8| {
            let mut record = Sellers::<Test>::get(cid(who)).unwrap_or(Record::CLEAN);
            let now = Timestamp::from_secs(with(|l| l.now));
            for _ in 0..2 {
                record
                    .apply(Seller::get(), Offence::NotAsDescribed, now)
                    .unwrap();
            }
            Sellers::<Test>::insert(cid(who), record);
        };
        let until = || Sellers::<Test>::get(cid(NEW)).unwrap().selling_until;
        bad(NEW);
        let old = until().unwrap();
        day(300);
        Market::known(&cid(NEW));
        assert_eq!(until().unwrap().secs(), old.secs() + 300 * DAY);
        bad(SELLER);
        Market::joined(&cid(SELLER), &cid(NEW));
        assert_eq!(Sellers::<Test>::get(cid(NEW)), None);
        assert_eq!(Sellers::<Test>::get(cid(SELLER)).unwrap().position, 4);
    });
}

#[test]
fn what_was_paid_is_counted_by_the_way_it_came() {
    run(|| {
        let ways = [
            Delivery::Digital,
            Delivery::PickUp,
            Delivery::PickUp,
            Delivery::Shipping,
        ];
        for (order, way) in (1..).zip(ways) {
            let n = buy(order, 10, way);
            // handed over in person: the buyer's yes is the handover
            if way != Delivery::PickUp {
                assert_ok!(Market::sent(origin(SELLER), n));
            }
            assert_ok!(Market::confirm(origin(BUYER), n));
        }
        // what is given back was not got
        let back = buy(9, 10, Delivery::Digital);
        assert_ok!(Market::give_back(origin(SELLER), back));
        assert_eq!(crate::PaidBy::<Test>::get(), [1, 2, 1]);
    });
}

fn owes(seller: u8, finder: u8, cents: u64, case: u64) {
    Market::owe(&cid(seller), &cid(finder), Amount::from_cents(cents), case);
    Market::do_try_state().unwrap();
}
fn left(seller: u8) -> Vec<(u8, u64)> {
    let list = crate::Rewards::<Test>::get(cid(seller));
    list.iter()
        .map(|r| (r.finder.0[0], r.left.cents()))
        .collect()
}

/// Rule 28: a finder's reward comes out of what was held when it was decided,
/// goes from sale to sale, and never out of what comes later.
#[test]
fn a_finder_is_paid_out_of_what_was_held() {
    run(|| {
        let first = buy(1, 100, Delivery::Digital);
        let second = buy(2, 200, Delivery::Digital);
        day(1);
        owes(SELLER, STRANGER, 250, 7);
        day(2);
        let later = buy(3, 300, Delivery::Digital);
        for n in [first, later, second] {
            assert_ok!(Market::sent(origin(SELLER), n));
            assert_ok!(Market::confirm(origin(BUYER), n));
            Market::do_try_state().unwrap();
        }
        assert_eq!((balance(STRANGER), balance(SELLER)), (250, 350));
        assert_eq!((balance(BUYER), held(BUYER)), (400, 0));
        assert!(left(SELLER).is_empty());
        // as earnings of the seller only what the seller had
        let sold: Vec<u64> = with(|l| l.sold.iter().map(|s| s.3).collect());
        assert_eq!(sold, vec![300, 50]);
        // delivered for the whole price all the same
        assert_eq!(with(|l| l.sent.len()), 3);
        System::assert_has_event(
            Event::Rewarded {
                number: second,
                finder: cid(STRANGER),
                amount: Amount::from_cents(150),
            }
            .into(),
        );
    });
}

/// What is not covered lapses: the buyer of the stolen work has theirs back
/// first, and the thief owes nothing.
#[test]
fn what_is_not_held_lapses() {
    run(|| {
        with(|l| l.balances.insert(cid(SELLER), 5_000));
        let stolen = buy(1, 400, Delivery::Digital);
        let other = buy(2, 30, Delivery::Digital);
        assert_ok!(Market::sent(origin(SELLER), stolen));
        with(|l| l.taken.push(ITEM));
        owes(SELLER, STRANGER, 400, 7);
        assert_ok!(Market::confirm(origin(BUYER), stolen));
        assert_eq!((balance(BUYER), balance(STRANGER)), (1_000, 0));
        with(|l| l.taken.clear());
        assert_ok!(Market::confirm(origin(BUYER), other));
        assert_eq!((balance(BUYER), balance(STRANGER)), (970, 30));
        // the thief's own Capita are not touched, whatever is left
        assert_eq!((balance(SELLER), left(SELLER)), (5_000, vec![(3, 370)]));
        day(3);
        let later = buy(3, 500, Delivery::Digital);
        assert_ok!(Market::confirm(origin(BUYER), later));
        assert_eq!((balance(SELLER), balance(STRANGER)), (5_500, 30));
    });
}

#[test]
fn finders_wait_their_turn_and_a_locked_one_stops_nobody() {
    run(|| {
        with(|l| {
            l.members.push(cid(NOBODY));
            l.frozen.push(cid(STRANGER));
        });
        let sales: Vec<u64> = (1..=5).map(|n| buy(n, 100, Delivery::Digital)).collect();
        owes(SELLER, STRANGER, 100, 7);
        owes(SELLER, NOBODY, 60, 8);
        owes(SELLER, BUYER, 70, 9);
        owes(SELLER, 5, 1_000, 10);
        let pay = |n: usize| {
            assert_ok!(Market::confirm(origin(BUYER), sales[n]));
            Market::do_try_state().unwrap();
        };
        // locked: it is the next one's turn at once
        pay(0);
        assert_eq!((balance(NOBODY), balance(SELLER)), (60, 40));
        assert_eq!(left(SELLER), vec![(1, 70), (5, 1_000), (3, 100)]);
        // the buyer found it: they keep that part of the price
        let before = balance(BUYER);
        pay(1);
        assert_eq!((before - balance(BUYER), balance(SELLER)), (30, 70));
        // one turn each: a large reward does not take everything
        pay(2);
        assert_eq!((balance(5), balance(SELLER)), (100, 70));
        assert_eq!(left(SELLER), vec![(3, 100), (5, 900)]);
        with(|l| l.frozen.clear());
        pay(3);
        assert_eq!((balance(STRANGER), left(SELLER)), (100, vec![(5, 900)]));
        // decided otherwise after all
        Market::withdraw(&cid(SELLER), 10);
        pay(4);
        assert_eq!((balance(SELLER), held(BUYER)), (170, 0));
        let all: u64 = with(|l| l.balances.values().sum());
        assert_eq!(all, 1_000);
    });
}

#[test]
fn a_seller_who_cannot_be_paid_now_keeps_the_finder_waiting() {
    run(|| {
        let n = buy(1, 100, Delivery::Digital);
        owes(SELLER, STRANGER, 40, 7);
        with(|l| l.frozen.push(cid(SELLER)));
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert_eq!(stage(n), Some(Stage::Accepted));
        // The accounts of these tests forget nothing; that the finder's part
        // is undone as well: `runtime/src/tests/deciders.rs`.
        assert_eq!(left(SELLER), vec![(3, 40)]);
        with(|l| {
            l.frozen.clear();
            l.balances.remove(&cid(STRANGER));
        });
        assert_ok!(Market::settle(origin(STRANGER), n));
        assert_eq!((balance(STRANGER), balance(SELLER)), (40, 60));
        assert!(left(SELLER).is_empty());
    });
}

/// An account that is closed for good holds nobody up.
#[test]
fn a_finder_who_is_gone_leaves_the_line() {
    run(|| {
        let n = buy(1, 100, Delivery::Digital);
        owes(SELLER, 5, 40, 7);
        owes(SELLER, STRANGER, 40, 8);
        with(|l| {
            l.closed.push(cid(5));
            l.frozen.push(cid(5));
        });
        assert_ok!(Market::confirm(origin(BUYER), n));
        assert_eq!((balance(STRANGER), balance(SELLER)), (40, 60));
        assert!(left(SELLER).is_empty());
    });
}

#[test]
fn only_so_many_finders_wait() {
    run(|| {
        for case in 0..=u64::from(crate::MOST_REWARDS) {
            owes(SELLER, STRANGER, 1, case);
        }
        let list = crate::Rewards::<Test>::get(cid(SELLER));
        assert_eq!((list.len(), list[0].case), (20, 1));
    });
}
