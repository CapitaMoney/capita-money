// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The 1-cent corner on the real chain (ADR 0153): selling without an ID,
//! earnings that wait for it, and what thieves and spammers try.

use super::market::{act, cents_of, joins, raw, sale, spendable};
use super::*;
use crate::configs::{MarketCorner, MarketOpen, MarketWithoutId};
use capita_core::escrow::{Delivery, Stage};
use capita_core::issuance::years::StepKind;
use capita_core::types::{Amount, PersonId};
use capita_goods::case::{Check, Finding};
use capita_goods::fingerprint::ContentHash;
use capita_goods::sanction::{Offence, Step};

const SELLER: u8 = 31;
const BUYER: u8 = 32;

type Shop = pallet_capita_works::Call<Runtime>;
type Trade = pallet_capita_market::Call<Runtime>;

fn first(n: u8) -> CoreId {
    CoreId(raw(n))
}

/// An account nobody stands behind.
fn opens(n: u8) {
    let open = device_opens(n, pallet_capita::Call::open {}.into());
    assert_ok!(Executive::apply_extrinsic(open).unwrap());
}

/// `who` has proven the e-mail address `n` (ADR 0120).
fn mail(who: &AccountId, n: u8) {
    use pallet_capita_credential::{StepHolders, StepsOf};
    let person = PersonId([n; 32]);
    StepsOf::<Runtime>::insert(who, StepKind::Email, person);
    StepHolders::<Runtime>::insert(StepKind::Email, person, who);
}

/// Shows an ID, as `joins` without opening the account.
fn shows_id(n: u8) {
    let now = Credential::now();
    let claim = Claim {
        issuer: IssuerId(0),
        serial: Serial([n; 16]),
        subject: first(n),
        subject_ref: SubjectRef([n; 32]),
        replaces: None,
        level: VerificationLevel(1),
        residence: None,
        born: None,
        attributes: vec![],
        issued_at: now,
        expires_at: Some(Timestamp::from_secs(now.secs() + 300 * DAY)),
    };
    assert_ok!(act(n, present(claim, None)));
}

/// The checking service compared work `item` of `seller`: it is new.
fn compared(seller: u8, item: u8) {
    let service = sp_core::ed25519::Pair::from_seed(&[77; 32]);
    let key = Some(service.public().0);
    let root = RuntimeOrigin::root();
    assert_ok!(crate::Works::set_checker(root, 0, key));
    let item = ContentHash([item; 32]);
    let check = Check {
        service: 0,
        case: pallet_capita_works::CaseOf::<Runtime>::get(first(seller), item).unwrap(),
        item,
        prints: [5; 32],
        finding: Finding::New,
    };
    let signature = service.sign(&check.bytes(&crate::Works::audience())).0;
    assert_ok!(crate::Works::found(RuntimeOrigin::none(), check, signature));
}

fn offer(item: u8) -> Shop {
    Shop::offer {
        item: ContentHash([item; 32]),
    }
}

fn buy(item: u8, order: u8, cents: u64) -> Trade {
    Trade::buy {
        seller: device(SELLER).2,
        item: [item; 32],
        order: [order; 32],
        amount: Amount::from_cents(cents),
        delivery: Delivery::Digital,
    }
}

/// The market open with the corner, a buyer with Capita, a seller without an
/// ID who has proven an e-mail address.
fn market(test: impl FnOnce()) {
    dev().execute_with(|| {
        MarketOpen::set(&true);
        MarketWithoutId::set(&true);
        PersonPerDay::set(&1_000);
        start_block(1, 0);
        joins(BUYER);
        opens(SELLER);
        mail(&device(SELLER).2, SELLER);
        end_block();
        start_block(2, 3 * DAY);
        assert_ok!(act(BUYER, pallet_capita::Call::claim {}));
        test();
        crate::Market::do_try_state().unwrap();
        crate::Works::do_try_state().unwrap();
        end_block();
    });
}

#[test]
fn the_corner_is_off_and_has_the_numbers_of_the_rules() {
    dev().execute_with(|| {
        assert!(!MarketWithoutId::get(), "only after safety.outside_sound");
        assert_eq!(MarketCorner::get(), capita_rules::alpha::MARKET_CORNER);
        assert_eq!(MarketCorner::get().validate(), Ok(()));
        start_block(1, 0);
        opens(SELLER);
        mail(&device(SELLER).2, SELLER);
        // Not even let in, so the switch costs nobody anything.
        let tx = device_acts(SELLER, offer(1).into());
        assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        end_block();
    });
}

/// Rule 36 from the first work to the payment: everyone can sell, only the
/// verified receive.
#[test]
fn sold_without_an_id_and_paid_after_it() {
    market(|| {
        let (start, had) = (cents_of(BUYER), cents_of(SELLER));
        assert_ok!(act(SELLER, offer(1)));
        compared(SELLER, 1);
        assert_eq!(
            act(BUYER, buy(1, 1, 2)),
            Err(pallet_capita_market::Error::<Runtime>::AboveStep.into())
        );
        assert_ok!(act(BUYER, buy(1, 1, 1)));
        assert_ok!(act(SELLER, Trade::sent { number: 0 }));
        assert_ok!(act(BUYER, Trade::confirm { number: 0 }));
        // The buyer has the song, the cent waits: held, not spent.
        assert_eq!(sale(0).stage, Stage::Accepted);
        assert_eq!((cents_of(BUYER), spendable(BUYER)), (start, start - 1));
        assert_eq!(cents_of(SELLER), had);
        // Nothing a key without an ID may send gets it out.
        let tx = device_acts(SELLER, Trade::settle { number: 0 }.into());
        assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        assert!(act(BUYER, Trade::settle { number: 0 }).is_err());
        end_block();

        // After the hold on new works (rule 28).
        start_block(3, 20 * DAY);
        shows_id(SELLER);
        let had = cents_of(SELLER);
        let numbers = vec![0].try_into().unwrap();
        assert_ok!(act(SELLER, Trade::settle_many { numbers }));
        assert_eq!(sale(0).stage, Stage::Paid);
        assert_eq!(cents_of(SELLER), had + 1);
        // A verified buyer opened the next place.
        let shop = pallet_capita_works::Shops::<Runtime>::get(first(SELLER)).unwrap();
        assert_eq!(shop.open(&MarketCorner::get()), 11);
        // Now a seller like any other, and the work may leave the corner.
        let works = vec![ContentHash([1; 32])].try_into().unwrap();
        assert_ok!(act(SELLER, Shop::leave { works }));
        assert_ok!(act(BUYER, buy(1, 2, 90)));
    });
}

#[test]
fn an_id_that_never_comes_gives_the_buyer_everything_back() {
    market(|| {
        let start = spendable(BUYER);
        assert_ok!(act(SELLER, offer(1)));
        compared(SELLER, 1);
        assert_ok!(act(BUYER, buy(1, 1, 1)));
        assert_ok!(act(SELLER, Trade::sent { number: 0 }));
        assert_ok!(act(BUYER, Trade::confirm { number: 0 }));
        let due = sale(0).due.secs() - T0;
        // First the hold on new works, then the wait for the ID. The block
        // hook sees the time of the block before, and a few days each time.
        let blocks = |from: u32, secs: u64| {
            for n in 0..20 {
                end_block();
                start_block(from + n, secs + 6 * u64::from(n));
            }
        };
        blocks(3, due + 2 * DAY);
        assert_eq!(sale(0).stage, Stage::Accepted);
        let within = MarketCorner::get().show_id_within.secs();
        assert_eq!(sale(0).due.secs(), sale(0).bought.secs() + within);
        let due = sale(0).due.secs() - T0;
        blocks(23, due + 2 * DAY);
        assert_eq!(sale(0).stage, Stage::Refunded);
        assert_eq!(crate::Market::held(&first(BUYER)), Amount::ZERO);
        assert!(spendable(BUYER) >= start);
    });
}

#[test]
fn who_may_open_a_shop_there_and_what_else_a_key_may_not_send() {
    market(|| {
        // No e-mail address proven: no shop.
        opens(33);
        assert_eq!(
            act(33, offer(5)),
            Err(pallet_capita_works::Error::<Runtime>::MayNotSell.into())
        );
        assert_ok!(act(SELLER, offer(1)));
        compared(SELLER, 1);
        // Answers only to running purchases of their own.
        for call in [Trade::sent { number: 0 }, Trade::give_back { number: 0 }] {
            let tx = device_acts(SELLER, call.into());
            assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        }
        assert_ok!(act(BUYER, buy(1, 1, 1)));
        let tx = device_acts(33, Trade::sent { number: 0 }.into());
        assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        assert_ok!(act(SELLER, Trade::sent { number: 0 }));
        // Once each: a purchase is no door for more.
        let tx = device_acts(SELLER, Trade::sent { number: 0 }.into());
        assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        assert_ok!(act(SELLER, Trade::give_back { number: 0 }));
        let tx = device_acts(SELLER, Trade::give_back { number: 0 }.into());
        assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        // Nor does it buy, enter or pay.
        let works = vec![ContentHash([1; 32])].try_into().unwrap();
        let more: [RuntimeCall; 3] = [Shop::enter { works }.into(), buy(1, 9, 1).into(), pay(Bob)];
        for call in more {
            let tx = device_acts(SELLER, call);
            assert_eq!(pool(tx), Err(not_let_in(NOT_FOR_NEW_KEYS)));
        }
    });
}

/// Many buyers in a day: the seller still answers every one of them, and
/// has the five of a new key for the rest.
#[test]
fn a_day_with_many_buyers_uses_up_nothing() {
    market(|| {
        assert_ok!(act(SELLER, offer(1)));
        compared(SELLER, 1);
        let left = Quota::left(&device(SELLER).2);
        for n in 0..8 {
            assert_ok!(act(BUYER, buy(1, n, 1)));
            assert_ok!(act(SELLER, Trade::sent { number: n.into() }));
        }
        assert!(left.unwrap() < 8);
        assert!(crate::Market::held(&first(BUYER)) == Amount::from_cents(8));
    });
}

#[test]
fn violations_without_an_id_are_the_persons_from_the_id_on() {
    market(|| {
        assert_ok!(act(SELLER, offer(1)));
        compared(SELLER, 1);
        let record = || pallet_capita_works::Records::<Runtime>::get(first(SELLER)).unwrap();
        assert_ok!(crate::Works::sanction(
            RuntimeOrigin::root(),
            device(SELLER).2,
            Offence::StolenWork,
            [0; 32]
        ));
        let (position, until) = (record().position, record().selling_until.unwrap());
        assert_eq!(
            act(SELLER, offer(2)),
            Err(pallet_capita_works::Error::<Runtime>::MayNotSell.into())
        );
        end_block();
        // Waited out in silence, then the ID: the ban begins only now.
        start_block(3, until.secs() - T0 + 10 * DAY);
        shows_id(SELLER);
        assert_eq!(record().position, position);
        assert!(record().selling_until.unwrap() > Capita::now());
        assert_eq!(
            act(SELLER, offer(2)),
            Err(pallet_capita_works::Error::<Runtime>::MayNotSell.into())
        );
    });
}

/// A person who moves to a key with a shop would leave its violations and
/// its sales behind: no such move, and no shop while one waits.
#[test]
fn a_shop_and_the_move_of_an_account_exclude_each_other() {
    dev().execute_with(|| {
        charlie_is_verified();
        MarketWithoutId::set(&true);
        start_block(2, 3_606);
        let dave = Dave.to_account_id();
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        mail(&dave, 4);
        assert_ok!(run(Dave, 1, offer(1)));
        let ask = |serial| {
            let mut again = claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, serial, 365);
            again.subject_ref = SubjectRef(Charlie.public().0);
            request_move(again)
        };
        assert_eq!(
            run(Dave, 2, ask(2)),
            Err(pallet_capita_credential::Error::<Runtime>::TargetNotReady.into())
        );
        // The shop is gone, a violation stays: that is the person's then.
        let shop = pallet_capita_works::Shops::<Runtime>::take(core_id(Dave));
        let _ = pallet_capita_works::Places::<Runtime>::clear_prefix(core_id(Dave), 9, None);
        assert!(shop.is_some());
        for (who, times) in [(Dave, 1), (Charlie, 1)] {
            for _ in 0..times {
                assert_ok!(crate::Works::sanction(
                    RuntimeOrigin::root(),
                    who.to_account_id(),
                    Offence::LeakedCopy,
                    [0; 32]
                ));
            }
        }
        assert_ok!(run(Dave, 3, ask(3)));
        assert_eq!(
            run(Dave, 4, offer(2)),
            Err(pallet_capita_works::Error::<Runtime>::MayNotSell.into())
        );
        end_block();
        let delay = crate::configs::KeyMoveDelay::get();
        skip_to(10);
        start_block(10, 3_606 + delay);
        assert_ok!(run(
            Bob,
            1,
            pallet_capita_credential::Call::complete_move {
                from: Charlie.to_account_id(),
            }
        ));
        let records = pallet_capita_works::Records::<Runtime>::get;
        assert_eq!(records(core_id(Dave)), None);
        let step = records(core_id(Charlie)).map(|r| Step::at(r.position));
        assert_eq!(step, Some(Step::SellingBan), "one and one");
        end_block();
    });
}
