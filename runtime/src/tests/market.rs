// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The market from offer to payment (ADR 0090): the sellers', hosts' and
//! buyers' side (`crates/capita-market`) against this very chain. Members
//! act with their device keys, as the app does; what the phones read of the
//! ledger is the runtime's own storage.

use std::sync::Arc;

use super::*;
use capita_chat::reach::Hop;
use capita_chat_net::live::Source;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::transport::BoxFuture;
use capita_core::escrow::{Delivery, Purchase, Stage, Verdict};
use capita_core::types::Amount;
use capita_goods::case::{Check, Finding};
use capita_goods::fingerprint::ContentHash;
use capita_goods::sanction::Offence;
use capita_market::catalog::MemoryKeep;
use capita_market::chain::Ledger;
use capita_market::net::{serve, Host};
use capita_market::offer::{FileRef, Kind, Offer, Postage, Ways, Zone};
use capita_market::order::{About, Reply};
use capita_market::phone::{Choice, Payment, Phone};
use capita_market::search::Query;
use capita_market::{Fault, MarketRules};
use frame_support::storage::unhashed::get_raw;

/// The state of the block being built, as a node hands it out.
struct State;

impl Source for State {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>> {
        Box::pin(async move { Ok(get_raw(&address)) })
    }
}

/// Read anew every time; the clock is the chain's.
pub(super) fn ledger() -> Arc<Ledger> {
    let clock = Arc::new(|| Capita::now().secs());
    Arc::new(Ledger::new(Arc::new(State), clock, 0, 600))
}

pub(super) fn rules(open: bool) -> MarketRules {
    let alpha = concat!(env!("CARGO_MANIFEST_DIR"), "/../rules/alpha.toml");
    let set = capita_rulefile::RuleSet::read(std::path::Path::new(alpha)).unwrap();
    let mut rules = MarketRules::read(&set).unwrap();
    assert!(!rules.open, "the market of the alpha is closed");
    rules.open = open;
    rules
}

const HOST: [u8; 32] = [101; 32];
const SELLER: u8 = 21;
const BUYER: u8 = 22;

type P = Phone<MemoryTransport, MemoryKeep>;

fn phone(net: &MemoryNet, n: u8, open: bool) -> P {
    let keep = Arc::new(MemoryKeep::default());
    let audience = Keys::audience();
    let t = net.transport([n; 32]);
    Phone::new(
        t,
        vec![Hop::key(HOST)],
        keep,
        rules(open),
        audience,
        ledger(),
    )
}

pub(super) fn raw(n: u8) -> [u8; 32] {
    device(n).2.into()
}

pub(super) fn cents_of(n: u8) -> i64 {
    pallet_capita::Balances::<Runtime>::get(CoreId(raw(n))).cents()
}

pub(super) fn spendable(n: u8) -> i64 {
    i64::try_from(Capita::spendable(&CoreId(raw(n))).cents()).unwrap()
}

/// A member's action. A device key's action always ends well for the chain;
/// how it went stands in the event, which is where the app looks too.
pub(super) fn act(n: u8, call: impl Into<RuntimeCall>) -> sp_runtime::DispatchResult {
    assert_ok!(Executive::apply_extrinsic(device_acts(n, call.into())).expect("the chain takes it"));
    let last = System::events()
        .into_iter()
        .rev()
        .find_map(|e| match e.event {
            crate::RuntimeEvent::Keys(pallet_capita_keys::Event::Acted {
                account, result, ..
            }) if account == device(n).2 => Some(result),
            _ => None,
        });
    last.expect("the event of the action")
}

/// The call the app sends for a payment the phone prepared.
pub(super) fn buy(p: &Payment) -> pallet_capita_market::Call<Runtime> {
    pallet_capita_market::Call::buy {
        seller: p.seller.into(),
        item: p.item,
        order: p.order,
        amount: Amount::from_cents(p.amount),
        delivery: p.delivery,
    }
}

/// A verified member with their own device key.
pub(super) fn joins(n: u8) {
    let open = device_opens(n, pallet_capita::Call::open {}.into());
    assert_ok!(Executive::apply_extrinsic(open).unwrap());
    let now = Credential::now();
    let claim = Claim {
        issuer: IssuerId(0),
        serial: Serial([n; 16]),
        subject: CoreId(raw(n)),
        subject_ref: SubjectRef([n; 32]),
        replaces: None,
        level: VerificationLevel(2),
        residence: None,
        born: None,
        attributes: vec![],
        issued_at: now,
        expires_at: Some(Timestamp::from_secs(now.secs() + 300 * DAY)),
    };
    assert_ok!(act(n, present(claim, None)));
    assert_ok!(act(n, pallet_capita::Call::set_tier { tier: TierId(1) }));
}

pub(super) fn bike() -> Offer {
    Offer {
        id: [1; 32],
        kind: Kind::Thing,
        category: 26,
        title: "Fahrrad".into(),
        text: String::new(),
        lang: "de".into(),
        price: 700,
        photos: vec![],
        work: None,
        sample: None,
        listen: None,
        ticket: None,
        gift: false,
        country: Some(*b"DE"),
        place: "Freiburg".into(),
        ways: Ways {
            online: false,
            pick_up: true,
            post: vec![Postage {
                zone: Zone::Country(*b"DE"),
                cash: 500,
                currency: *b"EUR",
            }],
        },
        since: 0,
        declared: true,
        age: Some(0),
        label: None,
        parts: vec![],
        corner: None,
    }
}

pub(super) fn song() -> Offer {
    Offer {
        id: [7; 32],
        kind: Kind::Work,
        category: 1,
        title: "Bitcoin Blues".into(),
        price: 500,
        country: None,
        place: String::new(),
        ways: Ways {
            online: true,
            ..Ways::default()
        },
        ..bike()
    }
}

/// The seller's app: draft, sign with the money key, publish.
async fn publish(phone: &P, put: Vec<Offer>, end: &[[u8; 32]]) -> Result<(), Fault> {
    let (pair, key, _) = device(SELLER);
    let (shelf, offers) = phone.draft(raw(SELLER), key, put, end)?;
    let challenge = shelf.challenge(&Keys::audience())?;
    let proof = Proof::Ed25519(pair.sign(&challenge).0);
    let done = phone.publish(shelf, &offers, &[], proof).await?;
    assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
    Ok(())
}

/// The buyer's app finds the offer of this title and prepares to pay.
async fn choose(phone: &P, title: &str, delivery: Delivery) -> Result<Payment, Fault> {
    phone.sync().await;
    let words = title.to_owned();
    let found = phone.find(&Query {
        words,
        ..Query::default()
    });
    let one = found.first().ok_or(Fault::Gone)?;
    let choice = Choice {
        delivery,
        country: (delivery == Delivery::Shipping).then_some(*b"DE"),
        // An address only where something is sent.
        address: match delivery {
            Delivery::Shipping => "Erika Muster, Weg 1".into(),
            _ => String::new(),
        },
        note: String::new(),
        buyer: raw(BUYER),
        ticket: None,
    };
    phone.order(&one.seller, &one.hash, choice).await
}

pub(super) fn sale(number: u64) -> Purchase {
    pallet_capita_market::Purchases::<Runtime>::get(number).unwrap()
}

/// Rule 45, „free, Capita welcome": thanks for a gift are a payment like any
/// other. No purchase, nothing held, no revenue of the market.
#[test]
fn a_gift_is_not_sold_and_thanks_for_it_are_no_sale() {
    let tokio = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    dev().execute_with(|| {
        crate::configs::MarketOpen::set(&true);
        PersonPerDay::set(&1_000);
        start_block(1, 0);
        joins(SELLER);
        joins(BUYER);
        end_block();
        start_block(2, 3 * DAY);
        assert_ok!(act(BUYER, pallet_capita::Call::claim {}));
        let (giver, fetcher) = (cents_of(SELLER), cents_of(BUYER));

        let net = MemoryNet::new();
        let keep = Arc::new(MemoryKeep::default());
        let audience = Keys::audience();
        let host = Arc::new(Host::new(keep, rules(true), audience, ledger(), 10));
        let (gives, comes) = (phone(&net, SELLER, true), phone(&net, BUYER, true));
        tokio.block_on(async {
            tokio::spawn(serve(net.transport(HOST), host.clone()));
        });
        let mut soup = bike();
        (soup.title, soup.price, soup.gift) = ("Suppentopf".into(), 300, true);
        soup.ways.post.clear();
        tokio.block_on(publish(&gives, vec![soup], &[])).unwrap();
        let no = tokio.block_on(choose(&comes, "Suppentopf", Delivery::PickUp));
        assert_eq!(no.err(), Some(Fault::Field("gift")));

        let thanks = pallet_capita::Call::transfer {
            to: raw(SELLER).into(),
            amount: Amount::from_cents(300),
        };
        assert_ok!(act(BUYER, thanks));
        assert_eq!(cents_of(SELLER) - giver, 300);
        assert_eq!(
            (cents_of(BUYER), spendable(BUYER)),
            (fetcher - 300, fetcher - 300)
        );
        assert_eq!(
            pallet_capita_market::Purchases::<Runtime>::iter().count(),
            0
        );
        assert_eq!(
            pallet_capita::MarketRevenueLast365Days::<Runtime>::get(),
            Amount::from_cents(0)
        );
        // Taken by somebody: one change, and it is on no phone any more.
        tokio.block_on(publish(&gives, vec![], &[[1; 32]])).unwrap();
        tokio.block_on(comes.sync());
        assert!(comes.find(&Query::default()).is_empty());
    });
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_purchase_goes_from_the_offer_to_the_payment_on_the_real_chain() {
    let tokio = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    dev().execute_with(|| {
        crate::configs::MarketOpen::set(&true);
        PersonPerDay::set(&1_000);
        start_block(1, 0);
        joins(SELLER);
        joins(BUYER);
        end_block();
        // Three days at a cent a minute.
        start_block(2, 3 * DAY);
        assert_ok!(act(BUYER, pallet_capita::Call::claim {}));
        let start = cents_of(BUYER);
        assert_eq!(start, 3 * 1_440);
        let seller_start = cents_of(SELLER);

        let net = MemoryNet::new();
        let keep = Arc::new(MemoryKeep::default());
        let audience = Keys::audience();
        let host = Arc::new(Host::new(keep, rules(true), audience, ledger(), 10));
        let (sells, buys) = (phone(&net, SELLER, true), phone(&net, BUYER, true));
        tokio.block_on(async {
            tokio::spawn(serve(net.transport(HOST), host.clone()));
        });

        // ---------------------------------------------- goods, all is fine
        tokio.block_on(publish(&sells, vec![bike()], &[])).unwrap();
        // A song nobody registered is not taken (rules 27, 28).
        let song_first = tokio.block_on(publish(&sells, vec![song()], &[]));
        assert_eq!(song_first, Err(Fault::NotRegistered));
        let pay = tokio
            .block_on(choose(&buys, "Fahrrad", Delivery::Shipping))
            .unwrap();
        // 7.00 and the 3.00 for packing and posting (rule 7).
        assert_eq!(pay.amount, 1_000);
        // Nothing paid yet: the letter with the address stays on the phone.
        let early = tokio.block_on(buys.deliver(&pay.order));
        assert_eq!(early.unwrap_err(), Fault::NotBought);
        assert_ok!(act(BUYER, buy(&pay)));
        // Held in the buyer's account; the same order is not paid twice.
        assert_eq!((cents_of(BUYER), spendable(BUYER)), (start, start - 1_000));
        assert_eq!(cents_of(SELLER), seller_start);
        assert!(act(BUYER, buy(&pay)).is_err());
        let (number, held) = tokio.block_on(buys.stands(&pay.order)).unwrap();
        assert_eq!((number, held.stage), (0, Stage::Waiting));
        assert!(tokio.block_on(buys.deliver(&pay.order)).unwrap()[0]
            .1
            .is_ok());

        let got = tokio
            .block_on(sells.ordered(&raw(SELLER), &pay.order))
            .unwrap();
        assert_eq!(got.fits, Ok(()));
        assert_eq!(got.slip.address, "Erika Muster, Weg 1");
        let parcel = Reply {
            about: About::Sent,
            at: Capita::now().secs(),
            text: "RR 123".into(),
        };
        tokio
            .block_on(sells.answer(&raw(SELLER), &pay.order, &parcel))
            .unwrap();
        assert_ok!(act(SELLER, pallet_capita_market::Call::sent { number }));
        let answers = tokio.block_on(buys.answers(&pay.order)).unwrap();
        assert_eq!(answers, vec![parcel]);
        assert_ok!(act(BUYER, pallet_capita_market::Call::confirm { number }));
        assert_eq!(cents_of(BUYER), start - 1_000);
        assert_eq!(cents_of(SELLER), seller_start + 1_000);
        let (_, paid) = tokio.block_on(buys.stands(&pay.order)).unwrap();
        assert_eq!(paid.stage, Stage::Paid);

        // ---------------------- a digital work: registry, complaint, refund
        let service = sp_core::ed25519::Pair::from_seed(&[9; 32]);
        let item = ContentHash(song().id);
        assert_ok!(crate::Works::set_checker(
            RuntimeOrigin::root(),
            0,
            Some(service.public().0)
        ));
        assert_ok!(act(SELLER, pallet_capita_works::Call::offer { item }));
        // Being looked at: not yet.
        let early = tokio.block_on(publish(&sells, vec![song()], &[]));
        assert_eq!(early, Err(Fault::NotRegistered));
        let check = Check {
            service: 0,
            case: 0,
            item,
            prints: [0; 32],
            finding: Finding::New,
        };
        let signature = service.sign(&check.bytes(&crate::Works::audience())).0;
        let found = RuntimeCall::from(pallet_capita_works::Call::found { check, signature });
        assert_ok!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(found)).unwrap());
        tokio.block_on(publish(&sells, vec![song()], &[])).unwrap();
        let pay = tokio
            .block_on(choose(&buys, "Blues", Delivery::Digital))
            .unwrap();
        assert_eq!(pay.amount, 500);
        assert_ok!(act(BUYER, buy(&pay)));
        let (number, _) = tokio.block_on(buys.stands(&pay.order)).unwrap();
        assert_ok!(act(SELLER, pallet_capita_market::Call::sent { number }));
        let reason = [3; 32];
        assert_ok!(act(
            BUYER,
            pallet_capita_market::Call::complain { number, reason }
        ));
        assert_eq!(spendable(BUYER), start - 1_500);
        assert_ok!(crate::Market::decide(
            RuntimeOrigin::root(),
            number,
            Verdict::Refund,
            true
        ));
        assert_eq!(sale(number).stage, Stage::Refunded);
        assert_eq!(spendable(BUYER), start - 1_000);
        assert_eq!(cents_of(SELLER), seller_start + 1_000);

        // -------------- nobody says anything: paid when the time is over
        let pay = tokio
            .block_on(choose(&buys, "Fahrrad", Delivery::Shipping))
            .unwrap();
        assert_ok!(act(BUYER, buy(&pay)));
        let (number, _) = tokio.block_on(buys.stands(&pay.order)).unwrap();
        assert_ok!(act(SELLER, pallet_capita_market::Call::sent { number }));
        assert!(act(BUYER, pallet_capita_market::Call::settle { number }).is_err());
        // Never sent: the buyer cancels when the time for it is over.
        let late = tokio
            .block_on(choose(&buys, "Fahrrad", Delivery::PickUp))
            .unwrap();
        assert_eq!(late.amount, 700);
        assert_ok!(act(BUYER, buy(&late)));
        let (never, _) = tokio.block_on(buys.stands(&late.order)).unwrap();
        assert!(act(BUYER, pallet_capita_market::Call::cancel { number: never }).is_err());
        let due = sale(number).due.secs() - T0;
        end_block();
        start_block(3, due + 6);
        assert_ok!(act(BUYER, pallet_capita_market::Call::settle { number }));
        assert_eq!(cents_of(SELLER), seller_start + 2_000);
        assert_ok!(act(
            BUYER,
            pallet_capita_market::Call::cancel { number: never }
        ));
        assert_eq!(sale(never).stage, Stage::Refunded);
        assert_eq!(cents_of(BUYER), start - 2_000);
        assert_eq!(spendable(BUYER), start - 2_000);

        // --------- a price the seller did not ask is seen before delivery
        let mut wrong = tokio
            .block_on(choose(&buys, "Fahrrad", Delivery::PickUp))
            .unwrap();
        wrong.amount = 1;
        assert_ok!(act(BUYER, buy(&wrong)));
        let stands = tokio.block_on(buys.stands(&wrong.order));
        assert!(matches!(stands, Err(Fault::OtherPurchase(_))));

        // --------------- a banned seller: out of the market everywhere
        for _ in 0..3 {
            assert_ok!(crate::Works::sanction(
                RuntimeOrigin::root(),
                device(SELLER).2,
                Offence::LeakedCopy,
                [0; 32]
            ));
        }
        let banned = tokio.block_on(choose(&buys, "Fahrrad", Delivery::PickUp));
        assert_eq!(banned.unwrap_err(), Fault::MayNotSell);
        tokio.block_on(host.tend());
        assert_eq!(host.catalog().sellers().len(), 0);
        let again = tokio.block_on(publish(&sells, vec![bike()], &[]));
        assert_eq!(again, Err(Fault::MayNotSell));

        // ------------------- closed, as the alpha is: nothing goes at all
        let shut = phone(&net, 23, false);
        assert_eq!(
            tokio.block_on(publish(&shut, vec![bike()], &[])),
            Err(Fault::Closed)
        );
        crate::configs::MarketOpen::set(&false);
        assert_eq!(
            act(BUYER, buy(&pay)),
            Err(pallet_capita_market::Error::<Runtime>::Closed.into())
        );
        crate::Market::do_try_state().unwrap();
        end_block();
    });
}

/// A package (ADR 0152): registered by its seller, checked work by work at
/// the purchase and once more before the seller is paid.
#[test]
fn a_package_goes_back_when_one_work_in_it_was_stolen() {
    let tokio = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert_eq!(
        u32::try_from(capita_market::offer::MAX_PARTS),
        Ok(pallet_capita_works::MOST_IN_PACKAGE)
    );
    dev().execute_with(|| {
        crate::configs::MarketOpen::set(&true);
        PersonPerDay::set(&1_000);
        start_block(1, 0);
        joins(SELLER);
        joins(BUYER);
        end_block();
        start_block(2, 3 * DAY);
        assert_ok!(act(BUYER, pallet_capita::Call::claim {}));
        let (start, seller_start) = (cents_of(BUYER), cents_of(SELLER));
        let first = Capita::id(device(SELLER).2);
        let songs: Vec<Offer> = [7u8, 8, 9]
            .map(|n| Offer {
                id: [n; 32],
                title: format!("Song {n}"),
                price: 60,
                work: Some(FileRef {
                    id: [n + 100; 32],
                    bytes: 99,
                }),
                ..song()
            })
            .to_vec();
        for song in &songs {
            pallet_capita_works::Works::<Runtime>::insert(
                ContentHash(song.id),
                pallet_capita_works::Work {
                    seller: first,
                    registered: Capita::now(),
                    prints: [0; 32],
                    stolen: false,
                },
            );
        }
        let pack = |works: &[u8]| pallet_capita_works::Call::pack {
            works: works
                .iter()
                .map(|n| ContentHash([*n; 32]))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
        };
        let offer = |works: &[u8]| {
            let ids: Vec<_> = works.iter().map(|n| ContentHash([*n; 32])).collect();
            Offer {
                id: crate::Works::package_name(&first, &ids),
                title: format!("Package of {}", works.len()),
                price: 100,
                // In the order of the seller.
                parts: works.iter().rev().map(|n| [*n; 32]).collect(),
                ..song()
            }
        };
        let net = MemoryNet::new();
        let keep = Arc::new(MemoryKeep::default());
        let host = Arc::new(Host::new(keep, rules(true), Keys::audience(), ledger(), 10));
        let (sells, buys) = (phone(&net, SELLER, true), phone(&net, BUYER, true));
        tokio.block_on(async {
            tokio::spawn(serve(net.transport(HOST), host.clone()));
        });

        // Not on the ledger yet, and not for somebody else.
        let (two, three) = (offer(&[7, 8]), offer(&[7, 8, 9]));
        let all = [songs, vec![two.clone(), three.clone()]].concat();
        let early = tokio.block_on(publish(&sells, all.clone(), &[]));
        assert_eq!(early, Err(Fault::NotRegistered));
        assert!(act(BUYER, pack(&[7, 8])).is_err());
        assert_ok!(act(SELLER, pack(&[7, 8])));
        assert_ok!(act(SELLER, pack(&[7, 8, 9])));
        tokio.block_on(publish(&sells, all, &[])).unwrap();

        let bought = |title: &str| {
            let pay = tokio
                .block_on(choose(&buys, title, Delivery::Digital))
                .unwrap();
            assert_ok!(act(BUYER, buy(&pay)));
            let (number, _) = tokio.block_on(buys.stands(&pay.order)).unwrap();
            assert_ok!(act(SELLER, pallet_capita_market::Call::sent { number }));
            number
        };
        let (good, bad) = (bought("Package of 2"), bought("Package of 3"));
        // Content at once: the earnings of new works still wait (rule 28).
        assert_ok!(act(
            BUYER,
            pallet_capita_market::Call::confirm { number: good }
        ));
        assert_ok!(act(
            BUYER,
            pallet_capita_market::Call::confirm { number: bad }
        ));
        assert_eq!(sale(good).stage, Stage::Accepted);
        assert_eq!(sale(good).due, sale(bad).due);
        assert_eq!(spendable(BUYER), start - 200);

        let gone = tokio
            .block_on(choose(&buys, "Package of 3", Delivery::Digital))
            .unwrap();

        // The ninth is somebody else's: the package of three comes back
        // whole, the one without it is paid.
        assert_ok!(crate::Works::take_down(
            RuntimeOrigin::root(),
            ContentHash([9; 32]),
            false,
            [0; 32]
        ));
        // The phone says so; a payment prepared before is refused.
        let late = tokio.block_on(choose(&buys, "Package of 3", Delivery::Digital));
        assert_eq!(late.unwrap_err(), Fault::NotRegistered);
        assert_eq!(
            act(BUYER, buy(&gone)),
            Err(pallet_capita_market::Error::<Runtime>::NotForSale.into())
        );
        let due = sale(good).due.secs() - T0;
        end_block();
        start_block(3, due + 6);
        for number in [good, bad] {
            // The block hook may have been here first.
            let _ = act(BUYER, pallet_capita_market::Call::settle { number });
        }
        assert_eq!(sale(good).stage, Stage::Paid);
        assert_eq!(sale(bad).stage, Stage::Refunded);
        assert_eq!(cents_of(SELLER), seller_start + 100);
        assert_eq!(
            (cents_of(BUYER), spendable(BUYER)),
            (start - 100, start - 100)
        );
        crate::Market::do_try_state().unwrap();
        crate::Works::do_try_state().unwrap();
        end_block();
    });
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold("0x".to_string(), |mut out, b| {
        out.push_str(&format!("{b:02x}"));
        out
    })
}

/// What the app's market reads (`app/chain/market.js`), written by
/// the runtime. Written anew with `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime the_app_reads_purchases`.
#[test]
fn the_app_reads_purchases_and_works_as_the_runtime_wrote_them() {
    use capita_core::escrow::Blame;
    use capita_goods::case::{Case, Report, Stage as Held};
    use pallet_capita_market::{Before, First, Orders, Purchases, SalesOf};
    use pallet_capita_works::{CaseOf, Cases, MissedOf, Work, Works};
    use serde_json::json;
    let (buyer, seller, first) = (CoreId([1; 32]), CoreId([2; 32]), CoreId([5; 32]));
    let item = ContentHash([3; 32]);
    let purchase = |delivery, stage, blame| Purchase {
        buyer,
        seller,
        item: item.0,
        order: [4; 32],
        amount: Amount::from_cents(123_456),
        delivery,
        stage,
        blame,
        bought: Timestamp::from_secs(T0),
        due: Timestamp::from_secs(T0 + 7 * DAY),
    };
    let purchases: Vec<_> = [
        purchase(Delivery::Digital, Stage::Waiting, Blame::None),
        purchase(Delivery::PickUp, Stage::Sent, Blame::None),
        purchase(Delivery::Shipping, Stage::Complained, Blame::Complaint),
        purchase(Delivery::Digital, Stage::Accepted, Blame::None),
        purchase(Delivery::Digital, Stage::Paid, Blame::None),
        purchase(Delivery::Digital, Stage::Refunded, Blame::Violation),
    ]
    .iter()
    .map(|p| hex(&p.encode()))
    .collect();
    let work = Work {
        seller: first,
        registered: Timestamp::from_secs(T0),
        prints: [6; 32],
        stolen: false,
    };
    let day = |n| Timestamp::from_secs(T0 + n * DAY);
    let report = Report {
        finder: buyer,
        price: Amount::from_cents(256),
    };
    let cases = [
        (Held::Checking, Some(day(14))),
        (Held::SameFile, Some(day(14))),
        (Held::Alike(ContentHash([7; 32])), Some(day(14))),
        (Held::Objected, None),
        (Held::Reported(report), Some(day(14))),
        (
            Held::Disputed {
                report: Some(report),
                heard: false,
            },
            None,
        ),
        (
            Held::Disputed {
                report: None,
                heard: true,
            },
            None,
        ),
        (
            Held::Missed {
                punished: true,
                finder: Some(buyer),
            },
            Some(day(14)),
        ),
        (
            Held::Late {
                punished: false,
                finder: None,
            },
            None,
        ),
    ]
    .map(|(stage, due)| Case {
        seller: first,
        item,
        offered: day(0),
        stage,
        due,
    })
    .map(|c| hex(&c.encode()));
    let works = [ContentHash([8; 32]), ContentHash([9; 32])];
    let name = crate::Works::package_name(&first, &works);
    let package = pallet_capita_works::Package {
        seller: first,
        works: works.to_vec().try_into().unwrap(),
    };
    // Places 1, 2, 3 and 9; 300 people bought.
    let shop = capita_goods::corner::Shop {
        taken: 0b1_0000_0111,
        buyers: 300,
    };
    let rewards: frame_support::BoundedVec<
        _,
        frame_support::traits::ConstU32<{ pallet_capita_market::MOST_REWARDS }>,
    > = [(1_u8, 256, 300), (4, 1, 7)]
        .map(|(finder, left, case)| pallet_capita_market::Reward {
            finder: CoreId([finder; 32]),
            left: Amount::from_cents(left),
            decided: day(1),
            case,
        })
        .to_vec()
        .try_into()
        .unwrap();
    let made = json!({
        "note": "Written by runtime/src/tests/market.rs. Do not edit.",
        "package": {
            "works": works.map(|w| hex(&w.0)),
            "name": hex(&name),
            "bytes": hex(&package.encode()),
            "at": hex(&pallet_capita_works::Packages::<Runtime>::hashed_key_for(name)),
        },
        "corner": {
            "shop": hex(&shop.encode()),
            "shopAt": hex(&pallet_capita_works::Shops::<Runtime>::hashed_key_for(first)),
            "place": hex(&300_u16.encode()),
            "placeAt": hex(&pallet_capita_works::Places::<Runtime>::hashed_key_for(first, item)),
        },
        "account": hex(&seller.0),
        "first": hex(&first.0),
        "item": hex(&item.0),
        "purchases": purchases,
        "work": hex(&work.encode()),
        "cases": cases,
        "rewards": hex(&rewards.encode()),
        "at": {
            "purchase300": hex(&Purchases::<Runtime>::hashed_key_for(300)),
            "unpaid300": hex(&pallet_capita_market::Unpaid::<Runtime>::hashed_key_for(300)),
            "salesOf300": hex(&SalesOf::<Runtime>::hashed_key_for(seller, 300)),
            "before": hex(&Before::<Runtime>::hashed_key_for(seller)),
            "first": hex(&First::<Runtime>::hashed_key_for(seller)),
            "open": hex(&crate::configs::MarketOpen::key()),
            "order": hex(&Orders::<Runtime>::hashed_key_for(first, [4; 32])),
            "work": hex(&Works::<Runtime>::hashed_key_for(item)),
            "case300": hex(&Cases::<Runtime>::hashed_key_for(300)),
            "caseOf": hex(&CaseOf::<Runtime>::hashed_key_for(first, item)),
            "reportOf": hex(&pallet_capita_works::ReportOf::<Runtime>::hashed_key_for(item)),
            "rewards": hex(&pallet_capita_market::Rewards::<Runtime>::hashed_key_for(first)),
            "missedOf": hex(&MissedOf::<Runtime>::hashed_key_for(first, item)),
        },
    });
    let made = serde_json::to_string_pretty(&made).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/tests/market-vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    assert!(
        std::fs::read_to_string(path).unwrap_or_default() == made,
        "app/tests/market-vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_purchases"
    );
}

/// The app's calls of the market (`app/tests/call-vectors.json`).
#[test]
fn the_apps_calls_of_the_market_are_the_runtimes() {
    use pallet_capita_market::Call;
    let v: Value =
        serde_json::from_str(include_str!("../../../app/tests/call-vectors.json")).unwrap();
    let v = &v["calls"];
    let account: [u8; 32] = core::array::from_fn(|i| u8::try_from(i).unwrap());
    let number = 300;
    let calls: [(&Value, RuntimeCall); 16] = [
        (
            &v["marketBuy"]["call"],
            Call::buy {
                seller: account.into(),
                item: [0xaa; 32],
                order: [0xbb; 32],
                amount: Amount::from_cents(1_250),
                delivery: Delivery::Shipping,
            }
            .into(),
        ),
        (&v["marketSent"], Call::sent { number }.into()),
        (&v["marketConfirm"], Call::confirm { number }.into()),
        (
            &v["marketComplain"]["call"],
            Call::complain {
                number,
                reason: [0xcc; 32],
            }
            .into(),
        ),
        (&v["marketCancel"], Call::cancel { number }.into()),
        (&v["marketGiveBack"], Call::give_back { number }.into()),
        (&v["marketSettle"], Call::settle { number }.into()),
        (
            &v["marketSettleMany"],
            Call::settle_many {
                numbers: vec![number, 301].try_into().unwrap(),
            }
            .into(),
        ),
        (
            &v["worksEnter"],
            pallet_capita_works::Call::enter {
                works: vec![ContentHash([0xaa; 32]), ContentHash([0xbb; 32])]
                    .try_into()
                    .unwrap(),
            }
            .into(),
        ),
        (
            &v["worksLeave"],
            pallet_capita_works::Call::leave {
                works: vec![ContentHash([0xaa; 32])].try_into().unwrap(),
            }
            .into(),
        ),
        (
            &v["worksOffer"]["call"],
            pallet_capita_works::Call::offer {
                item: ContentHash([0xaa; 32]),
            }
            .into(),
        ),
        (
            &v["worksObject"]["call"],
            pallet_capita_works::Call::object {
                number,
                reason: [0xcc; 32],
            }
            .into(),
        ),
        (
            &v["worksReport"]["call"],
            pallet_capita_works::Call::report {
                item: ContentHash([0xaa; 32]),
                within: None,
                reason: [0xcc; 32],
            }
            .into(),
        ),
        (
            &v["worksReportIn"]["call"],
            pallet_capita_works::Call::report {
                item: ContentHash([0xaa; 32]),
                within: Some([0xbb; 32]),
                reason: [0xcc; 32],
            }
            .into(),
        ),
        (
            &v["worksOfferMany"]["call"],
            pallet_capita_works::Call::offer_many {
                items: [[0xaa; 32], [0xbb; 32]]
                    .map(ContentHash)
                    .to_vec()
                    .try_into()
                    .unwrap(),
            }
            .into(),
        ),
        (
            &v["worksPack"]["call"],
            pallet_capita_works::Call::pack {
                works: [[0xaa; 32], [0xbb; 32]]
                    .map(ContentHash)
                    .to_vec()
                    .try_into()
                    .unwrap(),
            }
            .into(),
        ),
    ];
    for (app, call) in calls {
        assert_eq!(app.as_str().unwrap(), hex(&call.encode()), "{call:?}");
    }
}
