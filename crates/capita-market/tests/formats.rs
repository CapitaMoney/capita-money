// SPDX-License-Identifier: AGPL-3.0-only
//! Offers, shelves, notes, letters: what holds and what does not.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use capita_chat::seal::BoxKey;
use capita_core::escrow::Delivery;
use capita_market::banned::{check, fold, Pattern, Reason};
use capita_market::notice::Notice;
use capita_market::offer::{category_of, Offer, CATEGORIES};
use capita_market::order::{amount, About, Answer, OrderLetter, Reply, Secret, Slip};
use capita_market::shelf::{Desk, Head, Listed, Shelf, SignedShelf};
use capita_market::{photo, Fault};
use common::*;
use ed25519_dalek::SigningKey;

#[test]
fn an_offer_reads_back_and_nothing_else_does() {
    let mut offer = bike(1);
    offer.photos = vec![photo_of(&photo(1)), photo_of(&photo(2))];
    let bytes = offer.to_bytes().unwrap();
    assert_eq!(Offer::from_bytes(&bytes).unwrap(), offer);
    for n in 0..bytes.len() {
        assert!(Offer::from_bytes(&bytes[..n]).is_err(), "cut at {n}");
    }
    assert!(Offer::from_bytes(&[&bytes[..], &[0]].concat()).is_err());
    // A changed offer is another one under the same id.
    let mut dearer = offer.clone();
    dearer.price += 1;
    assert_ne!(dearer.hash().unwrap(), offer.hash().unwrap());
}

#[test]
fn the_fields_have_to_fit_each_other() {
    let rules = rules();
    assert_eq!(bike(1).check(&rules), Ok(()));
    assert_eq!(song([1; 32]).check(&rules), Ok(()));
    let wrong = |f: fn(&mut Offer), field: &'static str| {
        let mut o = bike(1);
        f(&mut o);
        assert_eq!(o.check(&rules), Err(Fault::Field(field)));
    };
    wrong(|o| o.title = "  ".into(), "title");
    wrong(|o| o.title = "x".repeat(81), "title");
    wrong(|o| o.title = "zwei\nZeilen".into(), "title");
    wrong(|o| o.title = "gedreht \u{202e}".into(), "title");
    wrong(|o| o.text = "x".repeat(4001), "text");
    wrong(|o| o.lang = "DE".into(), "language");
    wrong(|o| o.price = 0, "price");
    wrong(|o| o.price = u64::MAX, "price");
    wrong(|o| o.category = 1, "category");
    wrong(|o| o.category = 200, "category");
    wrong(|o| o.photos = vec![photo_of(&photo(1)); 9], "photos");
    wrong(|o| o.country = None, "country");
    wrong(|o| o.country = Some(*b"de"), "country");
    wrong(|o| o.place = String::new(), "place");
    wrong(|o| o.ways.online = true, "delivery");
    wrong(
        |o| {
            o.ways.pick_up = false;
            o.ways.post.clear();
        },
        "delivery",
    );
    wrong(|o| o.ways.post[1].zone = o.ways.post[0].zone, "postage");
    wrong(|o| o.ways.post[1].currency = *b"eur", "postage");
    // In the 1-cent corner: digital works, within the places there are.
    wrong(|o| o.corner = Some(1), "corner");
    let corner = |n, price| {
        let offer = Offer {
            corner: Some(n),
            price,
            ..song([1; 32])
        };
        assert_eq!(
            Offer::from_bytes(&offer.to_bytes().unwrap()).as_ref(),
            Ok(&offer)
        );
        offer.check(&rules)
    };
    assert_eq!(corner(100, 100), Ok(()));
    assert_eq!(corner(3, 4), Err(Fault::Field("price")));
    assert_eq!(corner(101, 1), Err(Fault::Field("corner")));
    let mut in_person = song([1; 32]);
    in_person.ways.pick_up = true;
    assert_eq!(in_person.check(&rules), Err(Fault::Field("delivery")));
    let mut silent = bike(1);
    silent.declared = false;
    assert_eq!(silent.check(&rules), Err(Fault::NotDeclared));
}

#[test]
fn no_category_code_is_used_twice() {
    for c in CATEGORIES {
        assert_eq!(category_of(c.code), Some(c));
        assert_eq!(CATEGORIES.iter().filter(|d| d.name == c.name).count(), 1);
    }
}

#[test]
fn money_in_another_shape_and_banned_goods_are_refused_by_their_title() {
    let rules = rules();
    let titled = |t: &str| {
        let mut o = bike(1);
        o.title = t.into();
        o
    };
    for (title, reason) in [
        ("Amazon-Gutschein 50 €", Reason::Money),
        ("AMAZON GIFT CARDS", Reason::Money),
        ("Büchergutscheine", Reason::Money),
        ("Paysafecard 10", Reason::Money),
        ("0.01 Bitcoin", Reason::Money),
        ("Bit\u{ad}coin", Reason::Money),
        ("Lottoschein", Reason::Gambling),
        ("Pistole, gebraucht", Reason::Weapons),
        ("Ke\u{301}y\u{200b}logger", Reason::Malware),
        ("Gefälschte Uhr", Reason::Law),
    ] {
        match titled(title).check(&rules) {
            Err(Fault::Banned(r, _)) => assert_eq!(r, reason, "{title}"),
            other => panic!("{title}: {other:?}"),
        }
    }
    // Harmless things that sound alike.
    for title in [
        "Fahrrad",
        "Ford Escort, Modellauto",
        "Sextant",
        "Tabakdose",
        "Kidney beans plate",
        "Reisepasshülle",
        "Ivory dress",
        "Munitionskiste aus Holz",
        "Guthaben an Büchern",
    ] {
        assert_eq!(titled(title).check(&rules), Ok(()), "{title}");
    }
    // Only a question: in the description, and what a work is about.
    let mut o = bike(1);
    o.text = "Tausche auch gegen Gutschein".into();
    assert_eq!(o.check(&rules), Ok(()));
    assert_eq!(
        check(&o, &rules.banned).unwrap().unwrap().reason,
        Reason::Money
    );
    let blues = song([1; 32]);
    assert_eq!(
        check(&blues, &rules.banned).unwrap().unwrap().words,
        "bitcoin"
    );
    let mut book = titled("Bitcoin für Anfänger, Taschenbuch");
    book.category = 23;
    assert_eq!(book.check(&rules), Ok(()));
}

#[test]
fn words_are_compared_without_accents_and_signs() {
    assert_eq!(fold("  Größe: «ÉTÉ»  2,5 "), "groesse ete 2 5");
    assert_eq!(fold("ЧАСЫ 手表"), "часы 手表");
    // Written another way it is the same word: dots as a sign of their own,
    // signs nobody sees, letters of double width.
    assert_eq!(fold("Gro\u{308}\u{df}e E\u{301}te\u{301}"), "groesse ete");
    assert_eq!(fold("Gut\u{200e}sch\u{2066}ein\u{200f}"), "gutschein");
    assert_eq!(fold("Ｇｕｔｓｃｈｅｉｎ！ ja"), "gutschein ja");
    assert!(Pattern::read("money/").is_none());
    assert!(Pattern::read("money/ * ").is_none());
    assert!(Pattern::read("nonsense/word").is_none());
    assert!(Pattern::read("word").is_none());
}

#[test]
fn a_photo_tells_nothing_about_where_it_was_taken() {
    assert_eq!(photo::check(&photo(1)), Ok(()));
    let mut noted = vec![0xff, 0xd8, 0xff, 0xe1, 0, 4, 1, 2];
    noted.extend_from_slice(&photo(1)[2..]);
    assert_eq!(photo::check(&noted), Err(Fault::Field("photo-notes")));
    let chunk = |name: &[u8], body: &[u8]| {
        [
            name,
            &u32::try_from(body.len()).unwrap().to_le_bytes(),
            body,
            &vec![0; body.len() % 2],
        ]
        .concat()
    };
    let webp = |chunks: &[Vec<u8>]| {
        let body = chunks.concat();
        let size = (u32::try_from(body.len()).unwrap() + 4).to_le_bytes();
        [&b"RIFF"[..], &size, b"WEBP", &body].concat()
    };
    let picture = chunk(b"VP8 ", &[1, 2, 3]);
    assert_eq!(photo::check(&webp(std::slice::from_ref(&picture))), Ok(()));
    assert_eq!(
        photo::check(&webp(&[picture, chunk(b"EXIF", &[1])])),
        Err(Fault::Field("photo-notes"))
    );
    for bad in [&b""[..], b"GIF89a", &[0xff, 0xd8], &webp(&[])] {
        assert_eq!(photo::check(bad), Err(Fault::Field("photo")));
    }
}

fn shelf(seller: &Member) -> Shelf {
    Shelf {
        account: seller.account,
        signer: seller.device(),
        version: NOW,
        after: Head::default(),
        trail: vec![],
        from_day: TODAY - 1,
        until_day: TODAY + 59,
        desks: vec![Desk {
            box_key: [1; 32],
            answer_key: [2; 32],
        }],
        offers: vec![Listed {
            category: 26,
            offer: [3; 32],
        }],
    }
}

#[test]
fn a_shelf_reads_back_and_holds_for_its_days() {
    let (chain, rules) = (Chain::new(), rules());
    let seller = chain.member(1, true);
    let s = shelf(&seller);
    let proof = seller.sign(&s.challenge(&AUDIENCE).unwrap());
    let signed = SignedShelf {
        shelf: s.clone(),
        proof,
    };
    let bytes = signed.to_bytes().unwrap();
    assert_eq!(SignedShelf::from_bytes(&bytes).unwrap(), signed);
    for n in 0..bytes.len() {
        assert!(SignedShelf::from_bytes(&bytes[..n]).is_err(), "cut at {n}");
    }
    assert_eq!(s.check(&rules, NOW), Ok(()));
    let day = 86_400;
    assert_eq!(s.check(&rules, NOW + 60 * day), Err(Fault::Expired));
    assert_eq!(s.check(&rules, NOW - 2 * day), Err(Fault::Expired));
    let wrong = |f: fn(&mut Shelf), fault: Fault| {
        let mut w = s.clone();
        f(&mut w);
        assert_eq!(w.check(&rules, NOW), Err(fault));
    };
    wrong(|w| w.until_day += 1, Fault::Expired);
    wrong(|w| w.version += 2 * 86_400, Fault::Field("version"));
    wrong(|w| w.after.version = w.version, Fault::Field("after"));
    wrong(|w| w.offers = vec![w.offers[0]; 2], Fault::Field("offers"));
    wrong(|w| w.desks.clear(), Fault::Field("desks"));
    wrong(|w| w.desks = vec![w.desks[0]; 5], Fault::Field("desks"));
    let mut full = s.clone();
    full.offers = (0..501u32)
        .map(|n| Listed {
            category: 1,
            offer: capita_keys::encoding::sha256(&n.to_le_bytes()),
        })
        .collect();
    assert_eq!(full.check(&rules, NOW), Err(Fault::TooMuch));
}

#[test]
fn only_a_guard_takes_an_offer_down() {
    let rules = rules();
    let at = ([1; 32], [2; 32]);
    let n = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Weapons, NOW);
    assert_eq!(n.verify(&rules, &AUDIENCE, NOW), Ok(()));
    assert_eq!(Notice::from_bytes(&n.to_bytes()).unwrap(), n);
    let mut other = n;
    other.offer = [3; 32];
    assert_eq!(
        other.verify(&rules, &AUDIENCE, NOW),
        Err(Fault::BadSignature)
    );
    let stranger = SigningKey::from_bytes(&[5; 32]);
    let fake = Notice::sign(&stranger, &AUDIENCE, at, true, Reason::Weapons, NOW);
    assert_eq!(
        fake.verify(&rules, &AUDIENCE, NOW),
        Err(Fault::BadSignature)
    );
    let ahead = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Junk, NOW + 200_000);
    assert_eq!(ahead.verify(&rules, &AUDIENCE, NOW), Err(Fault::Expired));
    let back = Notice::sign(&guard(), &AUDIENCE, at, false, Reason::Weapons, NOW + 1);
    assert!(back.beats(&n) && !n.beats(&back) && !n.beats(&n));
}

#[test]
fn posting_costs_the_effort_on_top() {
    let rules = rules();
    // The owner's example: 100, and 3 for the effort.
    assert_eq!(amount(&bike(1), Delivery::Shipping, &rules), Ok(10_300));
    assert_eq!(amount(&bike(1), Delivery::PickUp, &rules), Ok(10_000));
    assert!(amount(&bike(1), Delivery::Digital, &rules).is_err());
    assert_eq!(amount(&song([1; 32]), Delivery::Digital, &rules), Ok(1));
}

#[test]
fn only_the_sellers_desk_opens_the_letter_and_only_the_buyer_the_answer() {
    let desks: Vec<BoxKey> = (0..2).map(|_| BoxKey::generate().unwrap()).collect();
    let answer_key = SigningKey::from_bytes(&[8; 32]);
    let public: Vec<Desk> = desks
        .iter()
        .map(|d| Desk {
            box_key: d.public(),
            answer_key: answer_key.verifying_key().to_bytes(),
        })
        .collect();
    let secret = Secret::new().unwrap();
    let slip = Slip {
        offer: bike(1).hash().unwrap(),
        item: [1; 32],
        buyer: [2; 32],
        amount: 10_300,
        delivery: Delivery::Shipping,
        address: "Erika Muster\nWeg 1\n79098 Freiburg".into(),
        note: String::new(),
        answer_box: secret.answers().unwrap().public(),
        keep: secret.kept().public(),
        ticket: None,
    };
    let seller = [4; 32];
    let letter = OrderLetter::write(&secret, &AUDIENCE, seller, &public, &slip, false).unwrap();
    let bytes = letter.to_bytes().unwrap();
    let read = OrderLetter::from_bytes(&bytes, &AUDIENCE).unwrap();
    assert_eq!(read, letter);
    for d in &desks {
        assert_eq!(read.open(d).unwrap(), slip);
    }
    assert!(read.open(&BoxKey::generate().unwrap()).is_err());
    // Nothing readable, on the ledger or at the host.
    assert!(!bytes.windows(8).any(|w| w == b"Freiburg"));
    // Changed on the way.
    for at in [1, 40, 80, 200, bytes.len() - 1] {
        let mut b = bytes.clone();
        b[at] ^= 1;
        assert!(OrderLetter::from_bytes(&b, &AUDIENCE).is_err(), "{at}");
    }
    // Another chain, another seller: another order.
    let order = letter.order(&AUDIENCE);
    let mut elsewhere = letter.clone();
    elsewhere.seller = [5; 32];
    assert_ne!(elsewhere.order(&AUDIENCE), order);
    // Sent needs an address, picked up has none.
    let mut nowhere = slip.clone();
    nowhere.address = String::new();
    assert!(OrderLetter::write(&secret, &AUDIENCE, seller, &public, &nowhere, false).is_err());

    let reply = Reply {
        about: About::Sent,
        at: NOW,
        text: "DHL 0034…".into(),
    };
    let to = &slip.answer_box;
    let a = Answer::write(&answer_key, &AUDIENCE, seller, order, to, &reply).unwrap();
    let mut read = Answer::from_bytes(&a.to_bytes().unwrap(), &AUDIENCE).unwrap();
    assert!(read.is_from(&public));
    assert_eq!(read.open(&secret).unwrap(), reply);
    assert!(read.open(&Secret::new().unwrap()).is_err());
    // An answer to one order is none to another.
    read.order = [0; 32];
    assert!(read.open(&secret).is_err());
}
