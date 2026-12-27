// SPDX-License-Identifier: AGPL-3.0-only
//! Offering, finding, objecting, deciding and the passing of time (ADR
//! 0058).

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use capita_goods::case::{Check, Finding, Stage, Verdict};
use capita_goods::fingerprint::ContentHash;
use capita_goods::sanction::{Action, Offence, Step};
use capita_goods::GoodsParams;
use frame_support::dispatch::GetDispatchInfo;
use frame_support::pallet_prelude::{
    InvalidTransaction, TransactionSource, TransactionValidityError, ValidateUnsigned,
};
use frame_support::traits::Hooks;
use frame_support::weights::Weight;
use frame_support::{assert_noop, assert_ok};
use sp_core::{ed25519, Pair};
use sp_runtime::{AccountId32, DispatchError};

use crate::mock::*;
use crate::{
    Buyers, Call, CaseOf, Cases, DueOn, Error, NextCase, Records, Shops, Works as Registry,
};

const AUTHOR: u8 = 1;
const OTHER: u8 = 2;
const BOOK: ContentHash = ContentHash([7; 32]);
const COPY: ContentHash = ContentHash([8; 32]);

fn origin(n: u8) -> RuntimeOrigin {
    RuntimeOrigin::signed(AccountId32::new([n; 32]))
}
fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}
fn cid(n: u8) -> CoreId {
    CoreId([n; 32])
}
fn day(n: u64) {
    with(|s| s.now = T0 + n * DAY);
}
fn block() {
    Works::on_initialize(1);
    Works::do_try_state().unwrap();
}
fn until(last: u64) {
    let from = with(|s| (s.now - T0) / DAY);
    for d in from..=last {
        day(d);
        block();
    }
}
fn key() -> ed25519::Pair {
    ed25519::Pair::from_seed(&[3; 32])
}
fn offer(who: u8, item: ContentHash) -> u64 {
    let number = NextCase::<Test>::get();
    assert_ok!(Works::offer(origin(who), item));
    number
}
fn signed(case: u64, item: ContentHash, finding: Finding) -> (Check, [u8; 64]) {
    let check = Check {
        service: 0,
        case,
        item,
        prints: [5; 32],
        finding,
    };
    let signature = key().sign(&check.bytes(&Works::audience())).0;
    (check, signature)
}
fn found(case: u64, item: ContentHash, finding: Finding) {
    let (check, signature) = signed(case, item, finding);
    assert_ok!(Works::found(RuntimeOrigin::none(), check, signature));
}
fn stage(number: u64) -> Option<Stage> {
    Cases::<Test>::get(number).map(|c| c.stage)
}
/// It went against the seller unheard; `finder` had reported it.
fn missed(punished: bool, finder: Option<u8>) -> Stage {
    let finder = finder.map(cid);
    Stage::Missed { punished, finder }
}
fn late(punished: bool, finder: Option<u8>) -> Stage {
    let finder = finder.map(cid);
    Stage::Late { punished, finder }
}
fn step_of(who: u8) -> Option<Step> {
    Records::<Test>::get(cid(who)).map(|r| Step::at(r.position))
}
fn sells(who: u8, item: ContentHash) -> bool {
    Works::for_sale(&item.0, &cid(who))
}
fn run(test: impl FnOnce()) {
    new_test_ext().execute_with(|| {
        assert_ok!(Works::set_checker(root(), 0, Some(key().public().0)));
        test();
        Works::do_try_state().unwrap();
    });
}

#[test]
fn a_new_work_is_registered_with_the_day_it_was_offered() {
    run(|| {
        let n = offer(AUTHOR, BOOK);
        assert!(!sells(AUTHOR, BOOK), "not before it was compared");
        assert_noop!(
            Works::offer(origin(AUTHOR), BOOK),
            Error::<Test>::AlreadyOffered
        );
        day(2);
        found(n, BOOK, Finding::New);
        let work = Registry::<Test>::get(BOOK).unwrap();
        assert_eq!(work.seller, cid(AUTHOR));
        assert_eq!(work.registered, Timestamp::from_secs(T0));
        assert_eq!(work.prints, [5; 32]);
        assert!(sells(AUTHOR, BOOK) && !sells(OTHER, BOOK));
        // the earnings of a new work wait (rule 28)
        assert_eq!(
            Works::free_from(&BOOK.0),
            Some(Timestamp::from_secs(T0 + 14 * DAY))
        );
        assert_noop!(
            Works::offer(origin(AUTHOR), BOOK),
            Error::<Test>::AlreadyYours
        );
        assert_noop!(Works::offer(origin(200), COPY), Error::<Test>::MayNotSell);
        assert_eq!(DueOn::<Test>::iter().count(), 0);
    });
}

#[test]
fn only_the_service_finds_and_once() {
    run(|| {
        let n = offer(AUTHOR, BOOK);
        let (check, good) = signed(n, BOOK, Finding::New);
        let refused = |check: Check, signature: [u8; 64]| {
            assert_noop!(
                Works::found(RuntimeOrigin::none(), check, signature),
                Error::<Test>::BadCheck
            );
        };
        refused(check, [0; 64]);
        // signed for another file, another finding, by nobody on the list
        refused(
            Check {
                item: COPY,
                ..check
            },
            good,
        );
        refused(
            Check {
                finding: Finding::Alike(COPY),
                ..check
            },
            good,
        );
        refused(
            Check {
                service: 1,
                ..check
            },
            good,
        );
        assert_noop!(
            Works::found(origin(AUTHOR), check, good),
            sp_runtime::DispatchError::BadOrigin
        );
        let call = Call::<Test>::found {
            check,
            signature: good,
        };
        let pool = || Works::validate_unsigned(TransactionSource::External, &call);
        assert!(pool().is_ok());
        assert_ok!(Works::found(RuntimeOrigin::none(), check, good));
        assert_eq!(
            pool(),
            Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
        );
        // off the list: its word counts no more
        assert_ok!(Works::set_checker(root(), 0, None));
        let n = offer(AUTHOR, COPY);
        let (check, good) = signed(n, COPY, Finding::New);
        refused(check, good);
        // nobody compared it: the offer lapses
        until(9);
        assert_eq!((stage(n), step_of(AUTHOR)), (None, None));
        assert_eq!(CaseOf::<Test>::iter().count(), 0);
    });
}

#[test]
fn the_same_file_of_somebody_else_is_held_and_goes_on_the_ladder() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        let n = offer(OTHER, BOOK);
        assert_eq!(stage(n), Some(Stage::SameFile));
        assert!(!sells(OTHER, BOOK));
        until(13);
        assert_eq!(stage(n), Some(Stage::SameFile));
        until(16);
        // rule 28: no warning first
        let unheard = Some(missed(true, None));
        assert_eq!(
            (stage(n), step_of(OTHER)),
            (unheard, Some(Step::SellingBan))
        );
        assert_noop!(Works::offer(origin(OTHER), COPY), Error::<Test>::MayNotSell);
        assert!(Works::allows(
            &cid(OTHER),
            Action::Buy,
            Timestamp::from_secs(T0 + 16 * DAY)
        ));
        assert!(sells(AUTHOR, BOOK));
        // taken back by the decider
        assert_ok!(Works::forgive(root(), AccountId32::new([OTHER; 32])));
        assert_ok!(Works::offer(origin(OTHER), COPY));
    });
}

#[test]
fn an_objection_waits_for_a_person() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        // the real author comes second
        let n = offer(OTHER, BOOK);
        assert_noop!(
            Works::object(origin(AUTHOR), n, [1; 32]),
            Error::<Test>::NotYours
        );
        assert_ok!(Works::object(origin(OTHER), n, [1; 32]));
        until(60);
        assert_eq!(stage(n), Some(Stage::Objected));
        assert_noop!(
            Works::decide(origin(OTHER), n, Verdict::Sellers, [2; 32]),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_ok!(Works::decide(root(), n, Verdict::Sellers, [2; 32]));
        assert!(sells(OTHER, BOOK) && !sells(AUTHOR, BOOK));
        assert_eq!((step_of(OTHER), step_of(AUTHOR)), (None, None));
        // an honest mistake costs nothing, a theft does
        for (verdict, step) in [
            (Verdict::Mistake, None),
            (Verdict::Stolen, Some(Step::SellingBan)),
        ] {
            let n = offer(AUTHOR, BOOK);
            assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
            assert_ok!(Works::decide(root(), n, verdict, [2; 32]));
            assert_eq!((stage(n), step_of(AUTHOR)), (None, step));
        }
        // too late to object
        let n = offer(3, BOOK);
        with(|s| s.now += 14 * DAY);
        assert_noop!(Works::object(origin(3), n, [1; 32]), Error::<Test>::TooLate);
    });
}

#[test]
fn what_is_only_alike_never_sanctions_by_itself() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        let n = offer(OTHER, COPY);
        found(n, COPY, Finding::Alike(BOOK));
        assert_eq!(stage(n), Some(Stage::Alike(BOOK)));
        assert!(!sells(OTHER, COPY));
        until(16);
        assert_eq!((stage(n), step_of(OTHER)), (None, None));
        assert!(!Registry::<Test>::contains_key(COPY));
    });
}

#[test]
fn two_offers_of_one_file_the_earlier_wins() {
    run(|| {
        let first = offer(AUTHOR, BOOK);
        day(1);
        let second = offer(OTHER, BOOK);
        // the later one was compared first
        found(second, BOOK, Finding::New);
        found(first, BOOK, Finding::New);
        // clear to a person only, and no sanction by time
        assert_eq!(stage(first), Some(Stage::Alike(BOOK)));
        // the other way round it is clear
        let first = offer(AUTHOR, COPY);
        day(2);
        let second = offer(OTHER, COPY);
        found(first, COPY, Finding::New);
        found(second, COPY, Finding::New);
        assert_eq!(stage(second), Some(Stage::SameFile));
    });
}

#[test]
fn taken_down_after_a_report() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        assert_ok!(Works::take_down(root(), BOOK, true, [2; 32]));
        assert_eq!(step_of(AUTHOR), Some(Step::SellingBan));
        assert!(!sells(AUTHOR, BOOK));
        assert_noop!(
            Works::take_down(root(), BOOK, true, [2; 32]),
            Error::<Test>::FoundStolen
        );
        // the one it was stolen from is not taken for a thief
        let n = offer(OTHER, BOOK);
        assert_eq!(stage(n), Some(Stage::Alike(BOOK)));
        assert_ok!(Works::object(origin(OTHER), n, [1; 32]));
        assert_ok!(Works::decide(root(), n, Verdict::Sellers, [2; 32]));
        assert!(sells(OTHER, BOOK));
    });
}

#[test]
fn the_one_it_was_stolen_from_is_not_sanctioned_by_time() {
    run(|| {
        // the thief came first; the author offers it, is held, and reports
        found(offer(OTHER, BOOK), BOOK, Finding::New);
        let n = offer(AUTHOR, BOOK);
        assert_eq!(stage(n), Some(Stage::SameFile));
        assert_ok!(Works::take_down(root(), BOOK, true, [2; 32]));
        until(20);
        assert_eq!((stage(n), step_of(AUTHOR)), (None, None));
        // what the thief sold is given back, what the author sells is not
        assert!(Works::taken(&BOOK.0, &cid(OTHER)));
        let n = offer(AUTHOR, BOOK);
        assert_ok!(Works::decide(root(), n, Verdict::Sellers, [2; 32]));
        assert!(!Works::taken(&BOOK.0, &cid(AUTHOR)) && Works::taken(&BOOK.0, &cid(OTHER)));
    });
}

#[test]
fn offers_in_one_block_and_too_many_offers() {
    run(|| {
        let first = offer(AUTHOR, BOOK);
        let second = offer(OTHER, BOOK);
        found(second, BOOK, Finding::New);
        found(first, BOOK, Finding::New);
        // nobody was earlier: a person decides, no sanction by time
        assert_eq!(stage(first), Some(Stage::Alike(BOOK)));
        for n in 0..19 {
            offer(AUTHOR, ContentHash([100 + n; 32]));
        }
        assert_noop!(Works::offer(origin(AUTHOR), COPY), Error::<Test>::TooMany);
        assert_ok!(Works::offer(origin(OTHER), COPY));
    });
}

#[test]
fn a_record_follows_the_member_to_a_new_key() {
    run(|| {
        let member = AccountId32::new([OTHER; 32]);
        assert_noop!(
            Works::sanction(root(), member.clone(), Offence::NotAsDescribed, [2; 32]),
            Error::<Test>::WrongStage
        );
        for step in [Step::Warning, Step::SellingBan, Step::FullBan] {
            assert_ok!(Works::sanction(
                root(),
                member.clone(),
                Offence::LeakedCopy,
                [2; 32]
            ));
            assert_eq!(step_of(OTHER), Some(step));
        }
        let new = 12;
        with(|s| s.first.insert(cid(new), cid(OTHER)));
        assert_noop!(Works::offer(origin(new), COPY), Error::<Test>::MayNotSell);
        let now = Timestamp::from_secs(T0);
        assert!(!Works::allows(&cid(OTHER), Action::Send, now));
        assert!(Works::allows(&cid(OTHER), Action::Vote, now));
    });
}

#[test]
fn a_block_settles_a_few() {
    run(|| {
        block();
        for n in 0..12 {
            offer(AUTHOR, ContentHash([n; 32]));
        }
        day(20);
        for _ in 0..5 {
            block();
        }
        assert_eq!(Cases::<Test>::iter().count(), 0);
        assert_eq!(step_of(AUTHOR), None);
    });
}

fn many(who: u8, items: impl IntoIterator<Item = u8>) {
    let items: Vec<_> = items.into_iter().map(|n| ContentHash([n; 32])).collect();
    assert_ok!(Works::offer_many(origin(who), items.try_into().unwrap()));
}
fn waiting(who: u8) -> usize {
    CaseOf::<Test>::iter_prefix(cid(who)).count()
}
/// What the last call said no to.
fn not_offered() -> Vec<(u8, DispatchError)> {
    let no = |e: frame_system::EventRecord<RuntimeEvent, _>| match e.event {
        RuntimeEvent::Works(crate::Event::NotOffered { item, why }) => Some((item.0[0], why)),
        _ => None,
    };
    let out = System::events().into_iter().filter_map(no).collect();
    System::reset_events();
    out
}

#[test]
fn many_works_are_offered_with_one_signature_and_a_bad_one_stops_none() {
    run(|| {
        // 7: in the registry already; 8: waits already; 9: somebody else's,
        // held as if offered alone; 11 comes twice.
        let case = offer(AUTHOR, BOOK);
        found(case, BOOK, Finding::New);
        offer(AUTHOR, COPY);
        let case = offer(OTHER, ContentHash([9; 32]));
        found(case, ContentHash([9; 32]), Finding::New);
        System::reset_events();
        many(AUTHOR, [10, 7, 11, 8, 9, 11, 12]);
        assert_eq!(
            not_offered(),
            [
                (7, Error::<Test>::AlreadyYours.into()),
                (8, Error::<Test>::AlreadyOffered.into()),
                (11, Error::<Test>::AlreadyOffered.into())
            ]
        );
        // 8, 10, 11, 9 and 12, numbered one after the other.
        assert_eq!((waiting(AUTHOR), NextCase::<Test>::get()), (5, 7));
        assert_eq!(stage(5), Some(Stage::SameFile));
        assert_eq!(stage(6), Some(Stage::Checking));
    });
}

#[test]
fn many_works_at_once_do_not_get_round_the_limit_or_a_ban() {
    run(|| {
        many(AUTHOR, 1..=15);
        many(AUTHOR, 11..=30);
        assert_eq!(waiting(AUTHOR), 20);
        let mut no = not_offered();
        // 11 to 15 wait already, 16 to 20 are taken, the rest is too many.
        assert_eq!(no.len(), 15);
        let no = no.split_off(5);
        assert!(no.iter().all(|(_, e)| *e == Error::<Test>::TooMany.into()));
        assert_eq!(NextCase::<Test>::get(), 20);
        // Nothing at all is nothing.
        many(AUTHOR, []);
        assert!(crate::pallet::Call::<Test>::offer_many {
            items: Default::default()
        }
        .get_dispatch_info()
        .call_weight
        .all_gt(Weight::zero()));
        // Not a member; banned from selling.
        let none = || vec![BOOK].try_into().unwrap();
        assert_noop!(
            Works::offer_many(origin(200), none()),
            Error::<Test>::MayNotSell
        );
        for _ in 0..2 {
            assert_ok!(Works::sanction(
                root(),
                AccountId32::new([OTHER; 32]),
                Offence::StolenWork,
                [0; 32]
            ));
        }
        assert_noop!(
            Works::offer_many(origin(OTHER), none()),
            Error::<Test>::MayNotSell
        );
        assert_noop!(
            Works::offer_many(RuntimeOrigin::none(), none()),
            frame_support::error::BadOrigin
        );
    });
}

// ------------------------------------------------------------- packages

fn works(items: impl IntoIterator<Item = u8>) -> Vec<ContentHash> {
    items.into_iter().map(|n| ContentHash([n; 32])).collect()
}
/// `who` registers these works.
fn owns(who: u8, items: impl IntoIterator<Item = u8>) {
    for item in works(items) {
        let case = offer(who, item);
        found(case, item, Finding::New);
    }
}
fn pack(who: u8, items: impl IntoIterator<Item = u8>) -> sp_runtime::DispatchResult {
    Works::pack(origin(who), works(items).try_into().unwrap())
}
fn name(who: u8, items: impl IntoIterator<Item = u8>) -> [u8; 32] {
    Works::package_name(&cid(who), &works(items))
}

#[test]
fn a_package_is_sold_only_while_every_work_in_it_is_the_sellers() {
    run(|| {
        owns(AUTHOR, [1, 2, 3]);
        assert_ok!(pack(AUTHOR, [1, 2, 3]));
        let package = name(AUTHOR, [1, 2, 3]);
        assert!(Works::for_sale(&package, &cid(AUTHOR)));
        // Nobody else sells it, and each work stays on sale alone.
        assert!(!Works::for_sale(&package, &cid(OTHER)));
        assert!(sells(AUTHOR, ContentHash([2; 32])));
        assert!(!Works::taken(&package, &cid(AUTHOR)));
        // One of three is somebody else's: the package is off, and what was
        // sold of it goes back. The two others stay on sale alone.
        let two = ContentHash([2; 32]);
        assert_ok!(Works::take_down(root(), two, false, [0; 32]));
        assert!(!Works::for_sale(&package, &cid(AUTHOR)));
        assert!(Works::taken(&package, &cid(AUTHOR)));
        assert!(sells(AUTHOR, ContentHash([1; 32])) && !sells(AUTHOR, two));
        // It is no way to bring the work back.
        assert_noop!(pack(AUTHOR, [2, 3]), Error::<Test>::NotYourWork);
        assert_ok!(pack(AUTHOR, [1, 3]));
    });
}

#[test]
fn a_package_has_works_of_the_seller_each_once_and_in_order() {
    run(|| {
        owns(AUTHOR, [1, 2, 3]);
        owns(OTHER, [4]);
        let not = |items: &[u8], why: Error<Test>| {
            assert_noop!(pack(AUTHOR, items.iter().copied()), why);
        };
        for bad in [&[][..], &[1], &[1, 1], &[2, 1], &[1, 2, 2]] {
            not(bad, Error::<Test>::NotAPackage);
        }
        // Somebody else's; one nobody registered; one that is held.
        not(&[1, 4], Error::<Test>::NotYourWork);
        not(&[1, 9], Error::<Test>::NotYourWork);
        offer(AUTHOR, ContentHash([4; 32]));
        not(&[1, 4], Error::<Test>::NotYourWork);
        assert_noop!(pack(200, [1, 2]), Error::<Test>::MayNotSell);
        // Once; and only so many (three in these tests).
        assert_ok!(pack(AUTHOR, [1, 2]));
        not(&[1, 2], Error::<Test>::AlreadyYours);
        // No package in a package: its name is no work.
        let mut both = vec![ContentHash([1; 32]), ContentHash(name(AUTHOR, [1, 2]))];
        both.sort();
        assert_noop!(
            Works::pack(origin(AUTHOR), both.try_into().unwrap()),
            Error::<Test>::NotYourWork
        );
        assert_ok!(pack(AUTHOR, [1, 3]));
        assert_ok!(pack(AUTHOR, [2, 3]));
        not(&[1, 2, 3], Error::<Test>::TooManyPackages);
    });
}

#[test]
fn the_earnings_of_a_package_wait_for_its_newest_work() {
    run(|| {
        owns(AUTHOR, [1]);
        day(30);
        owns(AUTHOR, [2]);
        assert_ok!(pack(AUTHOR, [1, 2]));
        let free = |item: [u8; 32]| Works::free_from(&item).map(|t| (t.secs() - T0) / DAY);
        assert_eq!(free([1; 32]), Some(14));
        // An old work beside a new one frees nothing earlier.
        assert_eq!(free(name(AUTHOR, [1, 2])), Some(44));
    });
}

#[test]
fn a_work_that_goes_to_who_had_it_first_ends_the_package() {
    run(|| {
        let first = offer(OTHER, COPY);
        day(1);
        // Offered later, compared sooner.
        let case = offer(AUTHOR, COPY);
        found(case, COPY, Finding::New);
        owns(AUTHOR, [1]);
        assert_ok!(pack(AUTHOR, [1, 8]));
        let package = name(AUTHOR, [1, 8]);
        assert!(Works::for_sale(&package, &cid(AUTHOR)));
        assert_noop!(pack(OTHER, [1, 8]), Error::<Test>::NotYourWork);
        // The one who offered it first gets it: held, objected, decided.
        found(first, COPY, Finding::New);
        assert_ok!(Works::object(origin(OTHER), first, [1; 32]));
        assert_ok!(Works::decide(root(), first, Verdict::Sellers, [0; 32]));
        assert_eq!(Registry::<Test>::get(COPY).unwrap().seller, cid(OTHER));
        assert!(!Works::for_sale(&package, &cid(AUTHOR)));
        assert!(Works::taken(&package, &cid(AUTHOR)));
    });
}

// ------------------------------------------------- the 1-cent corner

/// Has shown no ID (`mock::Book`).
const NEW: u8 = 100;

fn corner(who: u8, item: u8) -> Option<u64> {
    Works::corner(&[item; 32], &cid(who)).map(|most| most.cents())
}
fn bought(who: u8, item: u8, buyer: u8, cents: u64) {
    Works::bought(
        &[item; 32],
        &cid(who),
        &cid(buyer),
        Amount::from_cents(cents),
        buyer.into(),
    );
}
fn open(who: u8) -> u16 {
    let shop = Shops::<Test>::get(cid(who)).unwrap_or_default();
    shop.open(&Corner::get())
}
fn enter(who: u8, items: impl IntoIterator<Item = u8>) -> sp_runtime::DispatchResult {
    Works::enter(origin(who), works(items).try_into().unwrap())
}
fn leave(who: u8, items: impl IntoIterator<Item = u8>) -> sp_runtime::DispatchResult {
    Works::leave(origin(who), works(items).try_into().unwrap())
}

#[test]
fn without_an_id_every_work_takes_the_next_place_and_buyers_open_more() {
    run(|| {
        owns(NEW, [1, 2, 3]);
        assert_eq!(
            [1, 2, 3].map(|item| corner(NEW, item)),
            [Some(1), Some(2), Some(3)]
        );
        assert!(sells(NEW, ContentHash([3; 32])) && corner(OTHER, 1).is_none());
        assert_noop!(
            Works::offer(origin(NEW), ContentHash([4; 32])),
            Error::<Test>::NoPlace
        );
        bought(NEW, 1, 11, 1);
        assert_eq!(open(NEW), 4);
        owns(NEW, [4]);
        assert_eq!(corner(NEW, 4), Some(4));
        // Nobody goes beyond the most, whoever buys.
        for buyer in 12..20 {
            bought(NEW, 2, buyer, 2);
        }
        assert_eq!(open(NEW), 5);
        // Beyond it no buyer is noted: the list has an end as well.
        assert_eq!(Buyers::<Test>::iter().count(), 2);
    });
}

#[test]
fn the_same_buyer_or_a_price_above_the_step_opens_nothing() {
    run(|| {
        owns(NEW, [1, 2]);
        for item in [1, 2, 1] {
            bought(NEW, item, 11, 1);
        }
        assert_eq!(open(NEW), 4);
        bought(NEW, 1, 12, 2);
        bought(NEW, 9, 12, 1);
        assert_eq!(open(NEW), 4);
        // Less than the step counts: the seller may go lower.
        bought(NEW, 2, 12, 1);
        assert_eq!(open(NEW), 5);
        // A work outside the corner opens nothing there.
        owns(AUTHOR, [7]);
        bought(AUTHOR, 7, 11, 1);
        assert_eq!(open(AUTHOR), 3);
    });
}

#[test]
fn a_place_is_free_again_only_if_nobody_is_to_blame() {
    run(|| {
        block();
        // Never compared: dropped, the place is free.
        offer(NEW, ContentHash([1; 32]));
        until(8);
        assert_eq!((corner(NEW, 1), Works::has_shop(&cid(NEW))), (None, false));
        // Somebody else's work: a violation, and the place is gone.
        owns(AUTHOR, [7]);
        offer(NEW, ContentHash([7; 32]));
        until(30);
        assert_eq!(step_of(NEW), Some(Step::SellingBan));
        let place = |item| crate::Places::<Test>::get(cid(NEW), ContentHash([item; 32]));
        assert_eq!((place(7), corner(NEW, 7)), (Some(1), None));
        assert!(!sells(NEW, ContentHash([7; 32])));
        assert_ok!(Works::forgive(root(), AccountId32::new([NEW; 32])));
        // Never heard, they object to that instead of handing it in again.
        assert_noop!(
            Works::offer(origin(NEW), ContentHash([7; 32])),
            Error::<Test>::MayObject
        );
        // Handed in once more after that and never delivered, it would come
        // free.
        crate::MissedOf::<Test>::remove(cid(NEW), ContentHash([7; 32]));
        Cases::<Test>::remove(2);
        let _ = DueOn::<Test>::clear(u32::MAX, None);
        assert_noop!(
            Works::offer(origin(NEW), ContentHash([7; 32])),
            Error::<Test>::HasPlace
        );
        owns(NEW, [2]);
        assert_eq!(corner(NEW, 2), Some(2));
    });
}

/// An altered copy is in nobody's name: judged stolen, only the place it
/// had is left, and that sells nothing.
#[test]
fn a_copy_judged_stolen_is_not_sold_from_its_place() {
    run(|| {
        owns(AUTHOR, [7]);
        let case = offer(NEW, ContentHash([8; 32]));
        found(
            case,
            ContentHash([8; 32]),
            Finding::Alike(ContentHash([7; 32])),
        );
        assert_ok!(Works::object(origin(NEW), case, [1; 32]));
        assert_ok!(Works::decide(root(), case, Verdict::Stolen, [0; 32]));
        assert_ok!(Works::forgive(root(), AccountId32::new([NEW; 32])));
        assert_eq!(corner(NEW, 8), None);
        let shop = Shops::<Test>::get(cid(NEW)).unwrap();
        assert_eq!(shop.used(), 1);
        bought(NEW, 8, 11, 1);
        assert_eq!(open(NEW), 3);
    });
}

/// Friends who have their money back open nothing.
#[test]
fn a_place_closes_with_the_sale_that_opened_it() {
    run(|| {
        owns(NEW, [1]);
        bought(NEW, 1, 11, 1);
        bought(NEW, 1, 12, 1);
        assert_eq!(open(NEW), 5);
        let back = |buyer: u8, sale| Works::returned(&cid(NEW), &cid(buyer), sale);
        // Another sale of the same buyer, or one that opened nothing.
        back(11, 99);
        back(13, 13);
        assert_eq!(open(NEW), 5);
        back(11, 11);
        back(11, 11);
        assert_eq!((open(NEW), Buyers::<Test>::iter().count()), (4, 1));
        // The next purchase counts again.
        bought(NEW, 1, 11, 1);
        assert_eq!(open(NEW), 5);
    });
}

#[test]
fn many_at_once_stop_at_the_last_place() {
    run(|| {
        many(NEW, 1..=6);
        assert_eq!(waiting(NEW), 3);
        let no = Error::<Test>::NoPlace.into();
        assert_eq!(not_offered(), vec![(4, no), (5, no), (6, no)]);
        // All of them or none.
        owns(AUTHOR, [11, 12, 13, 14]);
        assert_noop!(enter(AUTHOR, 11..=14), Error::<Test>::NoPlace);
        assert_ok!(enter(AUTHOR, 11..=13));
    });
}

#[test]
fn who_is_verified_joins_and_leaves_freely_and_nobody_else_leaves() {
    run(|| {
        owns(AUTHOR, [1, 2]);
        assert_eq!(corner(AUTHOR, 1), None);
        assert_noop!(enter(OTHER, [1]), Error::<Test>::NotYourWork);
        assert_noop!(enter(AUTHOR, [3]), Error::<Test>::NotYourWork);
        assert_ok!(enter(AUTHOR, [2, 1]));
        assert_eq!((corner(AUTHOR, 2), corner(AUTHOR, 1)), (Some(1), Some(2)));
        assert_noop!(enter(AUTHOR, [1]), Error::<Test>::HasPlace);
        assert_ok!(leave(AUTHOR, [2]));
        assert_noop!(leave(AUTHOR, [2]), Error::<Test>::NotInCorner);
        assert!(sells(AUTHOR, ContentHash([2; 32])), "still on sale");
        // The buyers stay counted after the last work left.
        bought(AUTHOR, 1, 11, 2);
        assert_ok!(leave(AUTHOR, [1]));
        assert_eq!(open(AUTHOR), 4);
        // Without an ID: a place is the limit, so it is not given back.
        owns(NEW, [21]);
        assert_noop!(leave(NEW, [21]), Error::<Test>::MayNotSell);
        with(|s| s.verified.push(cid(NEW)));
        assert_ok!(leave(NEW, [21]));
        assert!(sells(NEW, ContentHash([21; 32])));
    });
}

#[test]
fn a_package_costs_at_most_what_its_works_may_cost() {
    run(|| {
        owns(NEW, [1, 2, 3]);
        assert_ok!(pack(NEW, [1, 2, 3]));
        let all = name(NEW, [1, 2, 3]);
        let most = || Works::corner(&all, &cid(NEW)).map(|a| a.cents());
        assert_eq!(most(), Some(6));
        // It takes no place, and its sale opens one like any other.
        Works::bought(&all, &cid(NEW), &cid(11), Amount::from_cents(7), 1);
        assert_eq!(open(NEW), 3);
        Works::bought(&all, &cid(NEW), &cid(11), Amount::from_cents(6), 2);
        assert_eq!(open(NEW), 4);
        // One work outside the corner: the package is outside as well.
        with(|s| s.verified.push(cid(NEW)));
        assert_ok!(leave(NEW, [2]));
        assert_eq!(most(), None);
    });
}

#[test]
fn violations_wait_for_the_person_and_add_up() {
    run(|| {
        let ban = |who: u8| Records::<Test>::get(cid(who)).unwrap().selling_until;
        let punish = |who: u8| {
            assert_ok!(Works::sanction(
                root(),
                AccountId32::new([who; 32]),
                Offence::StolenWork,
                [0; 32]
            ));
        };
        punish(NEW);
        let old = ban(NEW).unwrap();
        // Waiting in silence serves no ban: it begins with the ID.
        day(300);
        Works::known(&cid(NEW));
        assert_eq!(step_of(NEW), Some(Step::SellingBan));
        let served = |until: Timestamp, from: u64| until.secs() - (T0 + from * DAY);
        assert_eq!(served(ban(NEW).unwrap(), 300), served(old, 0));
        // Two keys of one person, one record: the next step for both.
        punish(OTHER);
        Works::joined(&cid(OTHER), &cid(NEW));
        assert_eq!(step_of(NEW), None);
        assert_eq!(Records::<Test>::get(cid(OTHER)).unwrap().position, 4);
        // Nothing to add, nothing written.
        Works::known(&cid(AUTHOR));
        Works::joined(&cid(AUTHOR), &cid(NEW));
        assert_eq!(step_of(AUTHOR), None);
    });
}

const FINDER: u8 = 3;

fn report(who: u8, item: ContentHash) -> u64 {
    let number = NextCase::<Test>::get();
    assert_ok!(Works::report(origin(who), item, None, [9; 32]));
    number
}
fn sold(who: u8, item: [u8; 32], cents: u64) {
    Works::sent(&item, &cid(who), Amount::from_cents(cents));
}
fn owed() -> Vec<(CoreId, CoreId, u64, u64)> {
    with(|s| s.owed.clone())
}
fn decide(number: u64, verdict: Verdict) {
    assert_ok!(Works::decide(root(), number, verdict, [2; 32]));
    Works::do_try_state().unwrap();
}

/// Nothing happens to a reported work until a person has decided; then the
/// finder has one times the most it was delivered for.
#[test]
fn a_report_is_answered_decided_and_rewarded() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        sold(AUTHOR, BOOK.0, 300);
        sold(AUTHOR, BOOK.0, 200);
        sold(OTHER, BOOK.0, 9_000);
        let n = report(FINDER, BOOK);
        assert!(sells(AUTHOR, BOOK));
        assert_noop!(
            Works::report(origin(OTHER), BOOK, None, [9; 32]),
            Error::<Test>::LookedAt
        );
        // only its seller answers it
        assert_noop!(
            Works::object(origin(FINDER), n, [1; 32]),
            Error::<Test>::NotYours
        );
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        until(40);
        assert!(sells(AUTHOR, BOOK) && owed().is_empty());
        decide(n, Verdict::Stolen);
        assert!(!sells(AUTHOR, BOOK) && Works::taken(&BOOK.0, &cid(AUTHOR)));
        assert_eq!(owed(), vec![(cid(AUTHOR), cid(FINDER), 300, n)]);
        // heard, so there is no second time
        assert_eq!((stage(n), step_of(AUTHOR)), (None, Some(Step::SellingBan)));
        assert_eq!(crate::Finders::<Test>::iter().count(), 0);
    });
}

#[test]
fn who_may_report_what() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        let try_it = |who: u8, item| Works::report(origin(who), item, None, [9; 32]);
        assert_noop!(try_it(AUTHOR, BOOK), Error::<Test>::OwnWork);
        assert_noop!(try_it(NEW, BOOK), Error::<Test>::MayNotReport);
        assert_noop!(try_it(FINDER, COPY), Error::<Test>::UnknownWork);
        assert_ok!(Works::take_down(root(), BOOK, false, [2; 32]));
        assert_noop!(try_it(FINDER, BOOK), Error::<Test>::FoundStolen);
        owns(AUTHOR, 20..=23);
        for item in 20..=22 {
            report(FINDER, ContentHash([item; 32]));
        }
        assert_noop!(
            try_it(FINDER, ContentHash([23; 32])),
            Error::<Test>::TooMany
        );
        Rules::set(&GoodsParams {
            reports: false,
            ..Rules::get()
        });
        assert_noop!(
            try_it(OTHER, ContentHash([23; 32])),
            Error::<Test>::ReportsOff
        );
    });
}

/// A wrong report earns nothing; the third brings a pause. The work has its
/// peace for a while.
#[test]
fn wrong_reports_earn_nothing_and_then_pause() {
    run(|| {
        owns(AUTHOR, 20..=24);
        let item = |n: u8| ContentHash([n; 32]);
        for n in 20..=22 {
            sold(AUTHOR, [n; 32], 500);
            decide(report(FINDER, item(n)), Verdict::Sellers);
            assert!(sells(AUTHOR, item(n)));
        }
        assert!(owed().is_empty() && step_of(AUTHOR).is_none());
        let again = |who: u8, n| Works::report(origin(who), item(n), None, [9; 32]);
        assert_noop!(again(FINDER, 23), Error::<Test>::Paused);
        assert_noop!(again(OTHER, 20), Error::<Test>::LookedAt);
        // it stops nothing else
        assert!(sells(FINDER, COPY) && step_of(FINDER).is_none());
        day(32);
        assert_ok!(again(FINDER, 23));
        // an honest mistake of the seller is no wrong report, and no reward
        decide(NextCase::<Test>::get() - 1, Verdict::Mistake);
        assert!(owed().is_empty() && !sells(AUTHOR, item(23)));
        assert_eq!(step_of(AUTHOR), None);
        assert_eq!(crate::Finders::<Test>::get(cid(FINDER)).wrong, 3);
        day(181);
        assert_ok!(again(OTHER, 20));
    });
}

/// Of a work sold in a package its share of the price counts.
#[test]
fn a_work_found_in_a_package() {
    run(|| {
        owns(AUTHOR, [20, 21, 22]);
        assert_ok!(pack(AUTHOR, [20, 21]));
        let package = name(AUTHOR, [20, 21]);
        sold(AUTHOR, package, 701);
        let within = |item: u8| {
            Works::report(
                origin(FINDER),
                ContentHash([item; 32]),
                Some(package),
                [9; 32],
            )
        };
        assert_noop!(within(22), Error::<Test>::NotAPackage);
        assert_ok!(within(20));
        let n = NextCase::<Test>::get() - 1;
        // the authority takes it down: the same case ends
        assert_ok!(Works::take_down(
            root(),
            ContentHash([20; 32]),
            true,
            [2; 32]
        ));
        assert_eq!(owed(), vec![(cid(AUTHOR), cid(FINDER), 350, n)]);
        assert_eq!(stage(n), Some(missed(true, Some(FINDER))));
        // never sold: nothing to reward
        decide(report(FINDER, ContentHash([22; 32])), Verdict::Stolen);
        assert_eq!(owed().len(), 1);
    });
}

/// The message was missed, the time ran out, the ban came: one objection, and
/// everything is as if it had never been.
#[test]
fn who_missed_the_message_objects_once_later() {
    run(|| {
        // the thief was first
        found(offer(OTHER, BOOK), BOOK, Finding::New);
        let n = offer(AUTHOR, BOOK);
        until(16);
        assert_eq!(stage(n), Some(missed(true, None)));
        assert_noop!(
            Works::object(origin(OTHER), n, [1; 32]),
            Error::<Test>::NotYours
        );
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        assert_eq!(stage(n), Some(late(true, None)));
        // the ban goes on until somebody has decided
        assert_eq!(step_of(AUTHOR), Some(Step::SellingBan));
        decide(n, Verdict::Sellers);
        assert_eq!((stage(n), step_of(AUTHOR)), (None, None));
        assert!(sells(AUTHOR, BOOK) && !sells(OTHER, BOOK));
        assert_eq!(crate::Violations::<Test>::iter().count(), 0);

        // an honest mistake costs nothing either, and the work stays where it
        // is
        let n = offer(OTHER, BOOK);
        until(32);
        assert_eq!(step_of(OTHER), Some(Step::SellingBan));
        assert_ok!(Works::object(origin(OTHER), n, [1; 32]));
        decide(n, Verdict::Mistake);
        assert_eq!((stage(n), step_of(OTHER)), (None, None));
        assert!(sells(AUTHOR, BOOK) && !sells(OTHER, BOOK));
        // a thief gains nothing by it, and has no third time
        let n = offer(OTHER, BOOK);
        until(48);
        assert_ok!(Works::object(origin(OTHER), n, [1; 32]));
        decide(n, Verdict::Stolen);
        assert_eq!((stage(n), step_of(OTHER)), (None, Some(Step::SellingBan)));
        assert_noop!(
            Works::object(origin(OTHER), n, [1; 32]),
            Error::<Test>::UnknownCase
        );
    });
}

/// Whoever finds an old phone does not use up the one objection.
#[test]
fn a_key_given_up_objects_to_nothing() {
    run(|| {
        found(offer(OTHER, BOOK), BOOK, Finding::New);
        let n = offer(AUTHOR, BOOK);
        until(16);
        with(|s| s.first.insert(cid(50), cid(AUTHOR)));
        assert_noop!(
            Works::object(origin(AUTHOR), n, [1; 32]),
            Error::<Test>::NotYours
        );
        assert_ok!(Works::object(origin(50), n, [1; 32]));
    });
}

/// What the authority takes back itself ends the finder's reward too; what
/// left the list costs one step, and does not come back with a later one.
#[test]
fn what_was_taken_back_does_not_return() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        sold(AUTHOR, BOOK.0, 300);
        let n = report(FINDER, BOOK);
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        decide(n, Verdict::Stolen);
        assert_eq!(owed().len(), 1);
        let author = || AccountId32::new([AUTHOR; 32]);
        assert_ok!(Works::forgive(root(), author()));
        assert!(owed().is_empty() && step_of(AUTHOR).is_none());

        // more violations than the list keeps
        owns(OTHER, 20..=40);
        let cases: Vec<u64> = (20..=40)
            .map(|n| {
                let n = offer(AUTHOR, ContentHash([n; 32]));
                assert_ok!(Works::decide(root(), n, Verdict::Stolen, [2; 32]));
                crate::Records::<Test>::mutate(cid(AUTHOR), |r| {
                    if let Some(r) = r {
                        (r.selling_until, r.full_until) = (None, None);
                    }
                });
                n
            })
            .collect();
        let position = || Records::<Test>::get(cid(AUTHOR)).map_or(0, |r| r.position);
        assert_eq!(position(), 22);
        // the first is not on it any more
        for (n, then) in [(cases[0], 21), (cases[20], 20), (cases[19], 19)] {
            assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
            decide(n, Verdict::Mistake);
            assert_eq!(position(), then);
        }
    });
}

/// Of several violations exactly the wrong one goes.
#[test]
fn only_the_wrong_step_is_taken_back() {
    run(|| {
        owns(AUTHOR, [20, 21, 22]);
        let cases: Vec<u64> = (20..=22)
            .map(|n| offer(OTHER, ContentHash([n; 32])))
            .collect();
        until(16);
        let record = || Records::<Test>::get(cid(OTHER));
        assert_eq!(record().unwrap().position, 4);
        for n in [cases[1], cases[0]] {
            assert_ok!(Works::object(origin(OTHER), n, [1; 32]));
            decide(n, Verdict::Mistake);
        }
        // the third alone: a ban from selling, as for a first theft
        let left = record().unwrap();
        assert_eq!((left.position, left.full_until), (2, None));
        // the authority takes that one back itself: nothing is left for a
        // late objection to take back
        assert_ok!(Works::forgive(root(), AccountId32::new([OTHER; 32])));
        assert_eq!(record(), None);
        assert_eq!(stage(cases[2]), Some(missed(false, None)));
        assert_ok!(Works::sanction(
            root(),
            AccountId32::new([OTHER; 32]),
            Offence::LeakedCopy,
            [0; 32]
        ));
        assert_ok!(Works::object(origin(OTHER), cases[2], [1; 32]));
        decide(cases[2], Verdict::Sellers);
        assert_eq!(record().unwrap().position, 1);
        assert!(sells(OTHER, ContentHash([22; 32])));
    });
}

/// Judged on a report without a word of the seller: the same second chance.
/// What the finder has not had yet, they do not get.
#[test]
fn a_silent_seller_of_a_reported_work_is_heard_later() {
    run(|| {
        found(offer(AUTHOR, BOOK), BOOK, Finding::New);
        sold(AUTHOR, BOOK.0, 300);
        let n = report(FINDER, BOOK);
        until(16);
        // Late, but nobody has decided: the deciders get the words. Some may
        // have answered without them, so the later objection is not lost.
        let waits = |n| matches!(stage(n), Some(Stage::Disputed { heard: false, .. }));
        assert!(waits(n));
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        assert!(waits(n));
        decide(n, Verdict::Sellers);

        let n = {
            day(200);
            report(FINDER, BOOK)
        };
        until(216);
        let _ = Works::settle(origin(OTHER), n);
        assert!(waits(n));
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        decide(n, Verdict::Stolen);
        assert_eq!(owed().len(), 1);
        assert_eq!(stage(n), Some(missed(true, Some(FINDER))));
        assert_ok!(Works::object(origin(AUTHOR), n, [1; 32]));
        decide(n, Verdict::Sellers);
        assert!(owed().is_empty() && sells(AUTHOR, BOOK));
        // the report was wrong after all, and the work has its peace
        assert_eq!(crate::Finders::<Test>::get(cid(FINDER)).wrong, 2);
        assert_noop!(
            Works::report(origin(OTHER), BOOK, None, [9; 32]),
            Error::<Test>::LookedAt
        );
        assert!(!Works::taken(&BOOK.0, &cid(AUTHOR)));
        assert_eq!(step_of(AUTHOR), None);
        assert_eq!(Registry::<Test>::get(BOOK).unwrap().prints, [5; 32]);

        // two years later it is over
        decide(
            {
                day(400);
                report(OTHER, BOOK)
            },
            Verdict::Mistake,
        );
        let n = NextCase::<Test>::get() - 1;
        assert_eq!(stage(n), Some(missed(false, Some(OTHER))));
        day(1_130);
        assert_noop!(
            Works::object(origin(AUTHOR), n, [1; 32]),
            Error::<Test>::TooLate
        );
        assert_ok!(Works::settle(origin(OTHER), n));
        assert_eq!(stage(n), None);
        assert!(!sells(AUTHOR, BOOK));
    });
}

/// The author wins the work while it is reported: the report ends, and its
/// finder was not wrong.
#[test]
fn a_report_ends_when_the_work_changes_hands() {
    run(|| {
        found(offer(OTHER, BOOK), BOOK, Finding::New);
        let n = report(FINDER, BOOK);
        let mine = offer(AUTHOR, BOOK);
        assert_ok!(Works::object(origin(AUTHOR), mine, [1; 32]));
        decide(mine, Verdict::Sellers);
        assert_eq!(stage(n), None);
        assert_eq!(crate::Finders::<Test>::iter().count(), 0);
        assert!(sells(AUTHOR, BOOK));
    });
}

/// More violations than are kept one by one: the oldest are only counted, and
/// one of them taken back is one step down.
#[test]
fn a_long_list_forgets_its_beginning() {
    run(|| {
        let member = || AccountId32::new([OTHER; 32]);
        for n in 0..=u64::from(crate::MOST_KEPT) {
            day(n);
            assert_ok!(Works::sanction(
                root(),
                member(),
                Offence::LeakedCopy,
                [0; 32]
            ));
        }
        let position = || Records::<Test>::get(cid(OTHER)).map_or(0, |r| r.position);
        assert_eq!(position(), 21);
        for left in (0..=20).rev() {
            assert_ok!(Works::forgive(root(), member()));
            Works::do_try_state().unwrap();
            assert_eq!(position(), left);
        }
    });
}
