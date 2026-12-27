// SPDX-License-Identifier: AGPL-3.0-only
//! The goods rules as the owner decided them (rules diary 27, 28).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use capita_core::types::{AccountId, Amount, Date, Duration, Share, Timestamp};
use capita_goods::calendar::add_months;
use capita_goods::compensation::{compensation, finder_reward};
use capita_goods::corner::{CornerParams, Shop};
use capita_goods::finder::Finder;
use capita_goods::fingerprint::{word_hashes, ContentHash, Fingerprint, TextPrint, PRINT_LEN};
use capita_goods::licence::{earnings_free_from, Licence};
use capita_goods::registry::{judge, Decision, Match, Work};
use capita_goods::sanction::{
    known_later, take_out, Action, Offence, Record, Step, Trust, Violation,
};
use capita_goods::{GoodsError, GoodsParams};

fn alpha() -> GoodsParams {
    capita_rules::alpha::goods().unwrap()
}

/// 10:00 UTC on the given day.
fn at(y: u16, m: u8, d: u8) -> Timestamp {
    Date::new(y, m, d)
        .unwrap()
        .start()
        .unwrap()
        .checked_add(Duration::from_secs(10 * 3600))
        .unwrap()
}

fn account(n: u8) -> AccountId {
    AccountId([n; 32])
}

#[test]
fn every_rule_set_has_valid_goods_rules() {
    for set in capita_rules::SETS {
        let g = match *set {
            "alpha" => capita_rules::alpha::goods(),
            "dev-fast" => capita_rules::dev_fast::goods(),
            other => panic!("unknown set {other}"),
        };
        g.unwrap().validate().unwrap();
    }
    capita_rules::alpha::MARKET_CORNER.validate().unwrap();
}

#[test]
fn the_corner_is_a_ladder_that_grows_with_its_buyers() {
    let rules = capita_rules::alpha::MARKET_CORNER;
    let mut shop = Shop::default();
    for n in 1..=10 {
        assert_eq!(shop.take(&rules), Some(n));
        assert_eq!(rules.price(n).cents(), u64::from(n));
    }
    assert_eq!(shop.take(&rules), None);
    shop.buyers = 1;
    assert_eq!(shop.take(&rules), Some(11));
    // A place given back is the next one taken: nobody climbs by leaving the
    // cheap ones empty.
    shop.give_back(3);
    shop.give_back(11);
    assert!(!shop.has(3) && shop.has(4) && shop.used() == 9);
    assert_eq!(shop.take(&rules), Some(3));
    assert_eq!(shop.take(&rules), Some(11));
    // It ends somewhere, whoever buys.
    shop.buyers = u16::MAX;
    assert!(!shop.grows(&rules));
    let mut last = 0;
    while let Some(n) = shop.take(&rules) {
        last = n;
    }
    assert_eq!((last, shop.used()), (100, 100));
    for nothing in [0, 129, u16::MAX] {
        shop.give_back(nothing);
        assert!(!shop.has(nothing));
    }
    assert_eq!(shop.used(), 100);
    let full = CornerParams { most: 128, ..rules };
    while shop.take(&full).is_some() {}
    assert_eq!((shop.used(), shop.take(&full)), (128, None));
}

#[test]
fn corner_rules_that_make_no_sense_are_refused() {
    let good = capita_rules::alpha::MARKET_CORNER;
    for bad in [
        CornerParams { most: 0, ..good },
        CornerParams { most: 129, ..good },
        CornerParams { places: 0, ..good },
        CornerParams {
            places: 101,
            ..good
        },
        CornerParams {
            step: Amount::ZERO,
            ..good
        },
        CornerParams {
            show_id_within: Duration::from_secs(0),
            ..good
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

/// A ban is meant for a person: what ran while nobody was known runs again
/// from the day the ID is shown, as long as it would have.
#[test]
fn a_ban_begins_when_the_person_is_known() {
    let ladder = alpha().ladder();
    let mut r = Record::CLEAN;
    assert_eq!(r.known_from(ladder, at(2027, 1, 1)).unwrap(), r);
    // Three stolen songs in one upload: three violations.
    for _ in 0..3 {
        r.apply(ladder, Offence::StolenWork, at(2027, 1, 10))
            .unwrap();
    }
    assert_eq!(r.position, 4);
    assert!(!r.allows(Action::Receive, at(2027, 3, 9)));
    assert!(r.allows(Action::Sell, at(2027, 5, 1)));
    let known = r.known_from(ladder, at(2027, 5, 1)).unwrap();
    assert_eq!(known.position, 4);
    assert!(!known.allows(Action::Receive, at(2027, 6, 28)));
    assert!(known.allows(Action::Sell, at(2027, 7, 1)));
    // Whoever was clean for as long as the rule asks stays so.
    let late = r.known_from(ladder, at(2029, 2, 1)).unwrap();
    assert!(late.allows(Action::Sell, at(2029, 2, 1)));
    assert_eq!(late.position_at(ladder, at(2029, 2, 1)).unwrap(), 0);
    assert!(r.known_from(ladder, at(2026, 12, 1)).is_err());
}

#[test]
fn a_month_is_the_17th_to_the_17th() {
    assert_eq!(add_months(at(2026, 11, 17), 1).unwrap(), at(2026, 12, 17));
    assert_eq!(add_months(at(2026, 12, 17), 1).unwrap(), at(2027, 1, 17));
    // a day the month lacks becomes its last day
    assert_eq!(add_months(at(2027, 1, 31), 1).unwrap(), at(2027, 2, 28));
    assert_eq!(add_months(at(2028, 1, 31), 1).unwrap(), at(2028, 2, 29));
    assert_eq!(add_months(at(2026, 3, 31), 1).unwrap(), at(2026, 4, 30));
    assert_eq!(add_months(at(2026, 5, 2), 12).unwrap(), at(2027, 5, 2));
}

#[test]
fn the_ladder_warns_then_bans_selling_then_everything() {
    let p = alpha();
    let mut r = Record::CLEAN;
    let first = r
        .apply(p.ladder(), Offence::LeakedCopy, at(2026, 11, 17))
        .unwrap();
    assert_eq!(first.step, Step::Warning);
    assert_eq!(first.selling_until, None);
    assert!(r.allows(Action::Sell, at(2026, 11, 18)));
    assert_eq!(
        r.trust(p.ladder(), at(2026, 11, 18)).unwrap(),
        Trust::Reduced
    );

    let second = r
        .apply(p.ladder(), Offence::LeakedCopy, at(2027, 1, 5))
        .unwrap();
    assert_eq!(second.step, Step::SellingBan);
    assert_eq!(second.selling_until, Some(at(2027, 2, 5)));
    assert!(!r.allows(Action::Sell, at(2027, 1, 20)));
    assert!(r.allows(Action::Buy, at(2027, 1, 20)));
    assert!(r.allows(Action::Send, at(2027, 1, 20)));
    assert!(r.allows(Action::Chat, at(2027, 1, 20)));
    assert!(r.allows(Action::Sell, at(2027, 2, 5)));

    let third = r
        .apply(p.ladder(), Offence::LeakedCopy, at(2027, 3, 1))
        .unwrap();
    assert_eq!(third.step, Step::FullBan);
    assert_eq!(third.full_until, Some(at(2027, 4, 1)));
    let during = at(2027, 3, 15);
    for banned in [
        Action::Sell,
        Action::Buy,
        Action::Send,
        Action::Receive,
        Action::PayInPerson,
        Action::EuroDoor,
        Action::Chat,
        Action::VideoChat,
        Action::Social,
    ] {
        assert!(!r.allows(banned, during), "{banned:?}");
    }
    for open in [
        Action::View,
        Action::Object,
        Action::Reverify,
        Action::ClaimIssuance,
        Action::Vote,
    ] {
        assert!(r.allows(open, during), "{open:?}");
    }
    assert!(r.allows(Action::Send, at(2027, 4, 1)));

    // every further violation: the same full ban again
    let fourth = r
        .apply(p.ladder(), Offence::LeakedCopy, at(2027, 6, 1))
        .unwrap();
    assert_eq!((fourth.position, fourth.step), (4, Step::FullBan));
}

#[test]
fn bans_add_up() {
    let p = alpha();
    let mut r = Record::CLEAN;
    let day = at(2026, 11, 17);
    r.apply(p.ladder(), Offence::LeakedCopy, day).unwrap();
    r.apply(p.ladder(), Offence::LeakedCopy, day).unwrap();
    let third = r.apply(p.ladder(), Offence::LeakedCopy, day).unwrap();
    let fourth = r.apply(p.ladder(), Offence::LeakedCopy, day).unwrap();
    assert_eq!(third.full_until, Some(at(2026, 12, 17)));
    // the 4th ban starts when the 3rd ends
    assert_eq!(fourth.full_until, Some(at(2027, 1, 17)));
    // selling stays banned as long as the full ban runs
    assert_eq!(fourth.selling_until, Some(at(2027, 1, 17)));
    assert!(!r.allows(Action::Buy, at(2027, 1, 1)));
}

#[test]
fn two_clean_years_start_the_ladder_again() {
    let p = alpha();
    let mut r = Record::CLEAN;
    r.apply(p.ladder(), Offence::LeakedCopy, at(2026, 1, 1))
        .unwrap();
    r.apply(p.ladder(), Offence::LeakedCopy, at(2026, 2, 1))
        .unwrap();
    assert_eq!(
        r.trust(p.ladder(), at(2027, 12, 1)).unwrap(),
        Trust::Reduced
    );
    let later = at(2028, 3, 1);
    assert_eq!(r.position_at(p.ladder(), later).unwrap(), 0);
    assert_eq!(r.trust(p.ladder(), later).unwrap(), Trust::Ok);
    let again = r.apply(p.ladder(), Offence::LeakedCopy, later).unwrap();
    assert_eq!(again.step, Step::Warning);
}

#[test]
fn a_seller_of_a_stolen_work_skips_the_warning() {
    let p = alpha();
    let mut r = Record::CLEAN;
    let first = r
        .apply(p.ladder(), Offence::StolenWork, at(2026, 11, 17))
        .unwrap();
    assert_eq!(first.step, Step::SellingBan);
    let second = r
        .apply(p.ladder(), Offence::StolenWork, at(2027, 1, 1))
        .unwrap();
    assert_eq!(second.step, Step::FullBan);

    // a warned buyer who then sells a stolen work: the next step
    let mut r = Record::CLEAN;
    r.apply(p.ladder(), Offence::LeakedCopy, at(2026, 11, 17))
        .unwrap();
    let next = r
        .apply(p.ladder(), Offence::StolenWork, at(2026, 12, 1))
        .unwrap();
    assert_eq!(next.step, Step::SellingBan);
}

/// Puts violations on a clean record, each with the number of its place.
fn ladder_of(all: &[(Offence, Timestamp)]) -> (Vec<Violation>, Record) {
    let mut record = Record::CLEAN;
    let mut list = Vec::new();
    for (n, (offence, at)) in (0_u64..).zip(all) {
        list.push(Violation {
            case: Some(n),
            offence: *offence,
            at: *at,
            before: record,
        });
        record.apply(alpha().ladder(), *offence, *at).unwrap();
    }
    (list, record)
}

#[test]
fn one_violation_taken_back_leaves_the_others_as_if_it_had_never_been() {
    let ladder = alpha().ladder();
    let all = [
        (Offence::LeakedCopy, at(2026, 11, 17)),
        (Offence::StolenWork, at(2026, 11, 20)),
        // ten files at once are ten violations of one moment
        (Offence::StolenWork, at(2026, 12, 1)),
        (Offence::StolenWork, at(2026, 12, 1)),
        (Offence::LeakedCopy, at(2027, 2, 3)),
    ];
    for gone in 0..all.len() {
        let (mut list, _) = ladder_of(&all);
        let mut rest = all.to_vec();
        rest.remove(gone);
        let (_, expected) = ladder_of(&rest);
        let record = take_out(&mut list, gone, ladder).unwrap();
        assert_eq!(record, Some(expected), "without number {gone}");
        // and all others after it, in whatever order
        while !list.is_empty() {
            let last = take_out(&mut list, 0, ladder).unwrap();
            assert_eq!(last.is_some_and(|r| r == Record::CLEAN), list.is_empty());
        }
    }
    let (mut list, _) = ladder_of(&all);
    assert_eq!(take_out(&mut list, 5, ladder).unwrap(), None);
}

#[test]
fn a_record_that_begins_later_keeps_its_list() {
    let ladder = alpha().ladder();
    let all = [
        (Offence::StolenWork, at(2026, 11, 17)),
        (Offence::StolenWork, at(2026, 11, 20)),
    ];
    let (mut list, record) = ladder_of(&all);
    let now = at(2027, 3, 20);
    let late = now.duration_since(all[1].1).unwrap();
    known_later(&mut list, late).unwrap();
    let begun = record.known_from(ladder, now).unwrap();
    assert_eq!((list[1].at, begun.last), (now, Some(now)));
    let only_the_first = take_out(&mut list, 1, ladder).unwrap().unwrap();
    assert_eq!(only_the_first.position, 2);
    assert!(!only_the_first.allows(Action::Sell, now));
    assert!(only_the_first.allows(Action::Buy, now));
}

#[test]
fn wrong_reports_bring_a_pause_from_the_third_on() {
    let p = alpha();
    let wrong = |f: Finder, y, m, d| f.was_wrong(&p, at(y, m, d)).unwrap();
    let two = wrong(wrong(Finder::default(), 2027, 1, 1), 2027, 2, 1);
    assert!(!two.paused(at(2027, 2, 1)));
    let three = wrong(two, 2027, 3, 1);
    assert!(three.paused(at(2027, 3, 31)) && !three.paused(at(2027, 4, 1)));
    // the next one on top of it, and one by itself after it
    assert!(wrong(three, 2027, 3, 1).paused(at(2027, 4, 30)));
    assert!(wrong(three, 2027, 6, 1).paused(at(2027, 6, 30)));
    // two clean years later it begins anew
    let again = wrong(three, 2029, 6, 1);
    assert!(!again.paused(at(2029, 6, 1)) && again.wrong == 1);
}

#[test]
fn a_clock_running_backwards_is_refused() {
    let p = alpha();
    let mut r = Record::CLEAN;
    r.apply(p.ladder(), Offence::LeakedCopy, at(2026, 11, 17))
        .unwrap();
    let e = r
        .apply(p.ladder(), Offence::LeakedCopy, at(2026, 11, 1))
        .unwrap_err();
    assert_eq!(e, GoodsError::Clock);
}

#[test]
fn compensation_comes_from_the_balance_only() {
    let p = alpha();
    let price = Amount::from_cents(500);
    let full = compensation(&p, price, Amount::from_cents(2_000)).unwrap();
    assert_eq!((full.paid.cents(), full.lapsed.cents()), (500, 0));
    let part = compensation(&p, price, Amount::from_cents(120)).unwrap();
    assert_eq!((part.paid.cents(), part.lapsed.cents()), (120, 380));
    let none = compensation(&p, price, Amount::ZERO).unwrap();
    assert_eq!((none.paid.cents(), none.lapsed.cents()), (0, 500));
    assert_eq!(finder_reward(&p, price).unwrap().cents(), 500);
}

#[test]
fn downloads_and_gifts() {
    let p = alpha();
    let mut l = Licence::new(account(1));
    for _ in 0..p.max_downloads {
        l.download(&p).unwrap();
    }
    assert_eq!(l.download(&p).unwrap_err(), GoodsError::DownloadsUsed);
    // gifts are off in alpha
    assert_eq!(l.give(&p, account(2)).unwrap_err(), GoodsError::GiftOff);
    let on = GoodsParams { gift: true, ..p };
    l.give(&on, account(2)).unwrap();
    assert_eq!((l.holder, l.downloads, l.generation), (account(2), 0, 1));
    assert_eq!(l.give(&on, account(2)).unwrap_err(), GoodsError::SameHolder);
    let reg = at(2026, 11, 17);
    assert_eq!(earnings_free_from(&p, reg).unwrap(), at(2026, 12, 1));
}

const BOOK: &str = "It was a bright cold day in April, and the clocks were striking \
    thirteen. The hallway smelt of boiled cabbage and old rag mats. At one end of it a \
    coloured poster, too large for indoor display, had been tacked to the wall. It \
    depicted simply an enormous face, more than a metre wide: the face of a man of \
    about forty-five, with a heavy black moustache and ruggedly handsome features. \
    He made for the stairs. It was no use trying the lift. Even at the best of times \
    it was seldom working, and at present the electric current was cut off during \
    daylight hours. It was part of the economy drive in preparation for Hate Week.";

const OTHER: &str = "Call the river by its old name and it answers slowly, carrying \
    the reeds of the north and the voices of fishermen who left long ago. The town \
    on its bank keeps a market every second morning, where bread, salt and copper \
    pans change hands under striped awnings, and children run between the stalls \
    with kites made of newspaper and string, laughing at the wind from the sea.";

#[test]
fn the_text_print_survives_small_changes() {
    let a = TextPrint::of_text(BOOK).unwrap();
    // case, punctuation, line breaks, invisible characters: no change at all
    let restyled = BOOK
        .to_uppercase()
        .replace(", ", " \u{200b}")
        .replace(". ", "\n\n");
    assert_eq!(TextPrint::of_text(&restyled).unwrap(), a);
    // a few words edited: still far above the threshold
    let edited = BOOK
        .replace("thirteen", "fourteen")
        .replace("cabbage", "potatoes");
    let s = a.similarity(&TextPrint::of_text(&edited).unwrap());
    assert!(s >= alpha().match_threshold, "{}", s.ppm());
    // a different text: near zero
    let other = a.similarity(&TextPrint::of_text(OTHER).unwrap());
    assert!(other.ppm() < 100_000, "{}", other.ppm());
    assert_eq!(a.similarity(&a), Share::ONE);
    assert!(TextPrint::of_text(" .,;! ").is_none());
    assert_eq!(word_hashes("Ünïcode wörds, 42!").len(), 3);
}

#[test]
fn the_text_print_is_fixed_for_all_time() {
    // A print stored on the chain must stay comparable: these numbers may
    // never change.
    let p = TextPrint::of_text("one two three four five six").unwrap();
    assert_eq!(p.0.len(), PRINT_LEN);
    let again = TextPrint::of_text("ONE, two; three four – five six.").unwrap();
    assert_eq!(p, again);
    assert_golden(&p);
}

#[cfg(feature = "serde")]
#[test]
fn a_text_print_travels_as_json() {
    let p = TextPrint::of_text(BOOK).unwrap();
    let json = serde_json::to_string(&p).unwrap();
    let back: TextPrint = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p);
    assert!(serde_json::from_str::<TextPrint>("[1,2,3]").is_err());
}

/// The first values of a known print (golden numbers).
fn assert_golden(p: &TextPrint) {
    let head: Vec<u32> = p.0.iter().take(4).copied().collect();
    assert_eq!(head, GOLDEN.to_vec(), "the print changed: {head:?}");
}

const GOLDEN: [u32; 4] = [1_802_744_596, 1_781_048_275, 600_121_677, 2_563_667_859];

#[test]
fn first_registration_wins() {
    let p = alpha();
    let print = |text: &str, h: u8| Fingerprint {
        hash: ContentHash([h; 32]),
        text: TextPrint::of_text(text),
    };
    let early = Work {
        print: print(BOOK, 1),
        seller: account(1),
        registered: at(2026, 1, 1),
        stolen: false,
    };
    let late = Work {
        registered: at(2026, 6, 1),
        seller: account(3),
        ..early
    };
    let works = [late, early];

    // another seller uploads the same text in another file: held, earliest wins
    let copy = print(&BOOK.replace("thirteen", "fourteen"), 9);
    match judge(&p, &copy, &account(2), &works) {
        Decision::Hold { earlier, why } => {
            assert_eq!(earlier.seller, account(1));
            assert!(matches!(why, Match::Similar(_)));
        }
        other => panic!("{other:?}"),
    }
    // the very same file
    let same = print(BOOK, 1);
    assert!(matches!(
        judge(&p, &same, &account(2), &works),
        Decision::Hold {
            why: Match::SameFile,
            ..
        }
    ));
    // the first seller's own file again, and a new edition of their own
    // work: no conflict with themselves (the later seller still conflicts)
    let early_again = early;
    let solo = [early];
    assert!(matches!(
        judge(&p, &same, &account(1), &solo),
        Decision::AlreadyYours(_)
    ));
    assert_eq!(judge(&p, &copy, &account(1), &solo), Decision::Register);
    // somebody copied it later: the first seller's next edition goes on
    assert_eq!(judge(&p, &copy, &account(1), &works), Decision::Register);
    // the later one is held by the earlier one all the same
    assert!(matches!(
        judge(&p, &copy, &account(3), &works),
        Decision::Hold { .. }
    ));
    // a different work
    assert_eq!(
        judge(&p, &print(OTHER, 7), &account(2), &works),
        Decision::Register
    );
    // an own work answers only for what is like it: not for a book of
    // somebody else under one cover with it
    let (mine, theirs) = (print(OTHER, 7), print(BOOK, 1));
    let both = [
        Work {
            print: mine,
            seller: account(2),
            registered: at(2026, 1, 1),
            stolen: false,
        },
        Work {
            print: theirs,
            seller: account(1),
            registered: at(2026, 2, 1),
            stolen: false,
        },
    ];
    let bound = print(&format!("{OTHER} {BOOK}"), 5);
    assert!(matches!(
        judge(&p, &bound, &account(2), &both),
        Decision::Hold { earlier, .. } if earlier.seller == account(1)
    ));
    // found stolen: held whoever brings it, also who brought it before
    let stolen = [Work {
        stolen: true,
        ..early_again
    }];
    for who in [1, 2] {
        assert!(matches!(
            judge(&p, &copy, &account(who), &stolen),
            Decision::Hold { .. }
        ));
    }
}

#[test]
fn a_violation_taken_back_opens_everything_again() {
    let p = alpha();
    let mut r = Record::CLEAN;
    r.apply(p.ladder(), Offence::NotAsDescribed, at(2026, 1, 1))
        .unwrap();
    let ban = r
        .apply(p.ladder(), Offence::NotAsDescribed, at(2026, 2, 1))
        .unwrap();
    assert_eq!(ban.step, Step::SellingBan);
    let r = r.forgiven();
    assert!(r.allows(Action::Sell, at(2026, 2, 2)));
    assert_eq!(r.position, 1);
    assert_eq!(r.forgiven(), Record::CLEAN);
    assert_eq!(Record::CLEAN.forgiven(), Record::CLEAN);
}
