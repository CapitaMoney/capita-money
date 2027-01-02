// SPDX-License-Identifier: AGPL-3.0-only
//! Sellers, hosts and buyers on a network in memory, against a ledger laid
//! out as the runtime writes it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::Transport as _;
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_core::types::{AccountId, Amount, Timestamp};
use capita_market::banned::Reason;
use capita_market::catalog::{FolderKeep, Keep, MemoryKeep};
use capita_market::countries::Line;
use capita_market::net::{serve, Asking, Host, MarketError};
use capita_market::notice::{Down, Notice};
use capita_market::offer::{FileRef, Kind, Offer};
use capita_market::order::{About, Reply};
use capita_market::phone::{Choice, Payment, PerHost, Phone};
use capita_market::search::{tiers, Query, Sort};
use capita_market::{Fault, MarketRules};
use common::*;

struct World {
    net: MemoryNet,
    chain: Arc<Chain>,
    rules: MarketRules,
}

type P = Phone<MemoryTransport, MemoryKeep>;

impl World {
    fn new() -> Self {
        Self {
            net: MemoryNet::new(),
            chain: Chain::new(),
            rules: rules(),
        }
    }
    fn host_with<K: Keep>(&self, key: u8, keep: Arc<K>) -> (Arc<Host<K>>, MemoryTransport) {
        let t = self.net.transport([key; 32]);
        let ledger = self.chain.ledger();
        let host = Arc::new(Host::new(keep, self.rules.clone(), AUDIENCE, ledger, 100));
        tokio::spawn(serve(t.clone(), host.clone()));
        (host, t)
    }
    fn host(&self, key: u8) -> Arc<Host<MemoryKeep>> {
        self.host_with(key, Arc::new(MemoryKeep::default())).0
    }
    fn phone(&self, key: u8, hosts: &[u8]) -> P {
        self.phone_with(key, hosts, Arc::new(MemoryKeep::default()))
    }
    fn phone_with(&self, key: u8, hosts: &[u8], keep: Arc<MemoryKeep>) -> P {
        let hosts = hosts.iter().map(|k| Hop::key([*k; 32])).collect();
        let t = self.net.transport([key; 32]);
        let ledger = self.chain.ledger();
        Phone::new(t, hosts, keep, self.rules.clone(), AUDIENCE, ledger)
    }
    /// The seller's app: draft, sign, publish.
    async fn publish(
        &self,
        phone: &P,
        who: &Member,
        put: Vec<Offer>,
        end: &[[u8; 32]],
    ) -> Result<PerHost<()>, Fault> {
        let (shelf, offers) = phone.draft(who.account, who.device(), put, end)?;
        let proof = who.sign(&shelf.challenge(&AUDIENCE).unwrap());
        phone.publish(shelf, &offers, &[photo(1)], proof).await
    }
    fn pay(&self, number: u64, buyer: &Member, p: &Payment) -> Purchase {
        let sale = Purchase {
            buyer: AccountId(buyer.account),
            seller: AccountId(p.seller),
            item: p.item,
            order: p.order,
            amount: Amount::from_cents(p.amount),
            delivery: p.delivery,
            stage: Stage::Waiting,
            blame: Blame::None,
            bought: Timestamp::from_secs(NOW),
            due: Timestamp::from_secs(NOW + 100),
        };
        self.chain.buy(number, &sale);
        sale
    }
}

fn fine<R: core::fmt::Debug>(r: &PerHost<R>) {
    for (_, r) in r {
        assert!(r.is_ok(), "{r:?}");
    }
}

fn titles(phone: &P, q: &Query) -> Vec<String> {
    let found = phone.find(q);
    found.iter().map(|f| f.offer.title.clone()).collect()
}

fn post() -> Choice {
    Choice {
        delivery: Delivery::Shipping,
        country: Some(*b"FR"),
        address: "Erika Muster, 1 Rue, Paris".into(),
        note: "bitte klingeln".into(),
        buyer: account(2),
        ticket: None,
    }
}

#[tokio::test]
async fn an_offer_travels_from_seller_to_buyer_changes_and_ends() {
    let w = World::new();
    let (h1, h2) = (w.host(101), w.host(102));
    let seller = w.chain.member(1, true);
    // The seller knows one host, the buyer the other; the hosts copy.
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[102]));
    let mut offer = bike(1);
    offer.photos = vec![photo_of(&photo(1))];
    fine(&w.publish(&sells, &seller, vec![offer], &[]).await.unwrap());
    assert_eq!(h1.catalog().all(NOW).len(), 1);
    let t = w.net.transport([103; 32]);
    assert_eq!(h2.copy_from(&t, &Hop::key([101; 32])).await, Ok(1));
    assert_eq!(h2.copy_from(&t, &Hop::key([101; 32])).await, Ok(0));
    fine(&buys.sync().await);
    let found = buys.find(&Query::default());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].offer.since, TODAY);
    // The photo, through the second host.
    let hash = found[0].offer.photos[0].sha256;
    assert_eq!(buys.photo(&hash).await.unwrap(), photo(1));

    // Changed: the same id, another price; the old one is gone everywhere.
    let mut cheaper = (*found[0].offer).clone();
    cheaper.price = 9_000;
    cheaper.since = 1; // nobody makes an offer older than it is
    w.chain.now.fetch_add(86_400, Ordering::SeqCst);
    fine(
        &w.publish(&sells, &seller, vec![cheaper], &[])
            .await
            .unwrap(),
    );
    h2.copy_from(&t, &Hop::key([101; 32])).await.unwrap();
    buys.sync().await;
    let now = buys.find(&Query::default());
    assert_eq!((now.len(), now[0].offer.price), (1, 9_000));
    assert_eq!(now[0].offer.since, TODAY);

    // Ended: nothing is left, nor at the hosts.
    fine(
        &w.publish(&sells, &seller, vec![], &[[1; 32]])
            .await
            .unwrap(),
    );
    h2.copy_from(&t, &Hop::key([101; 32])).await.unwrap();
    buys.sync().await;
    assert!(buys.find(&Query::default()).is_empty());
    assert!(h1.catalog().all(NOW).is_empty() && h2.catalog().all(NOW).is_empty());
    assert_eq!(h2.catalog().photo(&hash), None);
}

#[tokio::test]
async fn an_order_is_paid_read_and_answered() {
    let w = World::new();
    let host = w.host(101);
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, false));
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[101]));
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    buys.sync().await;
    let hash = buys.find(&Query::default())[0].hash;
    let p = buys.order(&seller.account, &hash, post()).await.unwrap();
    assert_eq!((p.amount, p.item), (10_300, [1; 32]));
    // Not paid: no letter leaves the phone, and no host would take it.
    assert_eq!(buys.deliver(&p.order).await, Err(Fault::NotBought));
    let raw = buys.bought()[0].letter.clone();
    let t = w.net.transport([9; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    assert_eq!(ask.put_letter(&raw).await.unwrap_err().code(), "not-bought");
    assert_eq!(
        sells.ordered(&seller.account, &p.order).await,
        Err(Fault::NotBought)
    );
    // Paid.
    let sale = w.pay(7, &buyer, &p);
    assert_eq!(
        sells.ordered(&seller.account, &p.order).await,
        Err(Fault::Gone),
        "no letter yet"
    );
    fine(&buys.deliver(&p.order).await.unwrap());
    fine(&buys.deliver(&p.order).await.unwrap());
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!((got.number, got.fits.clone()), (7, Ok(())));
    assert_eq!(got.slip.address, "Erika Muster, 1 Rue, Paris");
    let reply = Reply {
        about: About::Sent,
        at: NOW + 5,
        text: "RR 123".into(),
    };
    fine(
        &sells
            .answer(&seller.account, &p.order, &reply)
            .await
            .unwrap(),
    );
    assert_eq!(
        buys.answers(&p.order).await.unwrap(),
        std::slice::from_ref(&reply)
    );
    // A stranger answers in the seller's name: refused by the host.
    let mine = w.phone(3, &[101]);
    assert!(mine
        .answer(&seller.account, &p.order, &reply)
        .await
        .is_err());

    // Once the ledger has forgotten the sale, the host does too.
    host.tend().await;
    assert!(ask.letter(&p.order).await.unwrap().is_some());
    w.chain.forget(7, &sale);
    host.tend().await;
    assert!(ask.letter(&p.order).await.unwrap().is_none());
    assert!(ask.answers(&p.order).await.unwrap().is_empty());
}

#[tokio::test]
async fn whoever_pays_less_or_something_else_is_found_out() {
    let w = World::new();
    w.host(101);
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, true));
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[101]));
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    buys.sync().await;
    let hash = buys.find(&Query::default())[0].hash;
    let p = buys.order(&seller.account, &hash, post()).await.unwrap();
    let letter = buys.bought()[0].letter.clone();
    let t = w.net.transport([9; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    for (change, what) in [
        ((|p| p.amount = 1) as fn(&mut Payment), "price"),
        (|p| p.item = [9; 32], "item"),
        (|p| p.delivery = Delivery::PickUp, "delivery"),
    ] {
        let mut other = p;
        change(&mut other);
        w.pay(7, &buyer, &other);
        // The own phone does not give the letter away for it …
        assert_eq!(
            buys.deliver(&p.order).await,
            Err(Fault::OtherPurchase("order"))
        );
        // … and if somebody does, the seller sees what is wrong.
        ask.put_letter(&letter).await.unwrap();
        let got = sells.ordered(&seller.account, &p.order).await.unwrap();
        assert_eq!(got.fits, Err(Fault::OtherPurchase(what)));
    }
    // Somebody else pays under this order number, all else as ordered: the
    // buyer has bought nothing, and the seller is told.
    let thief = w.chain.member(3, true);
    w.pay(7, &thief, &p);
    assert_eq!(
        buys.stands(&p.order).await,
        Err(Fault::OtherPurchase("order"))
    );
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!(got.fits, Err(Fault::OtherPurchase("buyer")));
    // The seller raised the price meanwhile: the old order still fits the
    // offer the buyer saw.
    let mut dearer = bike(1);
    dearer.price = 20_000;
    w.pay(7, &buyer, &p);
    fine(&w.publish(&sells, &seller, vec![dearer], &[]).await.unwrap());
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!(got.fits, Ok(()));
    // Bought long after it was taken off the list, with an app that looks
    // away: that is no order.
    let mut late = w.pay(7, &buyer, &p);
    late.bought = Timestamp::from_secs(NOW + 7_200);
    w.chain.buy(7, &late);
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!(got.fits, Err(Fault::OtherPurchase("time")));
    // A new order for the old price is not even written.
    assert_eq!(
        buys.order(&seller.account, &hash, post()).await,
        Err(Fault::Gone)
    );
}

#[tokio::test]
async fn who_may_not_sell_does_not_get_in_and_falls_out() {
    let w = World::new();
    let host = w.host(101);
    let (seller, stranger) = (w.chain.member(1, true), w.chain.member(3, false));
    let sells = w.phone(1, &[101]);
    assert_eq!(
        w.publish(&w.phone(3, &[101]), &stranger, vec![bike(3)], &[])
            .await,
        Err(Fault::MayNotSell)
    );
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let hash = buys.find(&Query::default())[0].hash;
    // Banned by the ladder: no purchase, no new shelf, and the host drops
    // the old one. A break of the node alone drops nothing.
    w.chain.ban(&seller.account, NOW + 1000);
    assert_eq!(
        buys.order(&seller.account, &hash, post()).await,
        Err(Fault::MayNotSell)
    );
    assert_eq!(
        w.publish(&sells, &seller, vec![bike(2)], &[]).await,
        Err(Fault::MayNotSell)
    );
    w.chain.down.store(true, Ordering::SeqCst);
    host.tend().await;
    assert_eq!(host.catalog().all(NOW).len(), 1);
    w.chain.down.store(false, Ordering::SeqCst);
    host.tend().await;
    assert!(host.catalog().all(NOW).is_empty());
    // The ban is over.
    w.chain.now.store(NOW + 1001, Ordering::SeqCst);
    fine(&w.publish(&sells, &seller, vec![], &[]).await.unwrap());
    assert_eq!(host.catalog().all(NOW + 1001).len(), 1);
}

#[tokio::test]
async fn somebody_elses_name_or_key_counts_nowhere() {
    let w = World::new();
    w.host(101);
    let (seller, thief) = (w.chain.member(1, true), w.chain.member(3, true));
    let phone = w.phone(3, &[101]);
    // Signed with the thief's key.
    let (shelf, offers) = phone
        .draft(seller.account, thief.device(), vec![bike(1)], &[])
        .unwrap();
    let proof = thief.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let r = phone.publish(shelf, &offers, &[], proof).await;
    assert_eq!(r, Err(Fault::KeyNotOnAccount));
    // Signed with the thief's key, the seller's written on it.
    let (shelf, offers) = phone
        .draft(seller.account, seller.device(), vec![bike(1)], &[])
        .unwrap();
    let proof = thief.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let r = phone.publish(shelf.clone(), &offers, &[], proof).await;
    assert_eq!(r, Err(Fault::BadSignature));
    // Signed for another chain.
    let proof = seller.sign(
        &shelf
            .challenge(&capita_keys::types::Audience([1; 32]))
            .unwrap(),
    );
    let r = phone.publish(shelf, &offers, &[], proof).await;
    assert_eq!(r, Err(Fault::BadSignature));
}

#[tokio::test]
async fn a_digital_work_has_to_be_in_the_registry() {
    let w = World::new();
    let host = w.host(101);
    let (seller, thief) = (w.chain.member(1, true), w.chain.member(3, true));
    let (sells, steals, buys) = (w.phone(1, &[101]), w.phone(3, &[101]), w.phone(2, &[101]));
    let file = [42; 32];
    let refused = Err(Fault::NotRegistered);
    assert_eq!(
        w.publish(&sells, &seller, vec![song(file)], &[]).await,
        refused
    );
    w.chain.register(file, seller.account);
    fine(
        &w.publish(&sells, &seller, vec![song(file)], &[])
            .await
            .unwrap(),
    );
    // Not by somebody else, nor dressed up as a thing.
    assert_eq!(
        w.publish(&steals, &thief, vec![song(file)], &[]).await,
        refused
    );
    let mut dressed = bike(1);
    dressed.id = file;
    assert_eq!(
        w.publish(&steals, &thief, vec![dressed], &[]).await,
        refused
    );
    // Found to be stolen later: the buyer's phone sees it before paying.
    buys.sync().await;
    let found = buys.find(&Query::default());
    assert_eq!((found.len(), found[0].offer.kind), (1, Kind::Work));
    let mut work = capita_market::chain::Work {
        seller: seller.account,
        registered: Timestamp::from_secs(NOW),
        prints: [0; 32],
        stolen: false,
    };
    let choice = Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer: account(2),
        ticket: None,
    };
    let order = buys.order(&seller.account, &found[0].hash, choice.clone());
    let p = order.await.unwrap();
    assert_eq!(p.amount, 1);
    // Paid with more: the seller delivers nothing for it, else a buyer would
    // say what the work costs.
    let buyer = w.chain.member(2, true);
    let t = w.net.transport([9; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    for (amount, fits) in [(5_000, Err(Fault::OtherPurchase("price"))), (1, Ok(()))] {
        w.pay(7, &buyer, &Payment { amount, ..p });
        ask.put_letter(&buys.bought()[0].letter).await.unwrap();
        let got = sells.ordered(&seller.account, &p.order).await.unwrap();
        assert_eq!(got.fits, fits);
    }
    work.stolen = true;
    let at = capita_chat_net::live::entry("Works", "Works", &file);
    w.chain.put(at, codec::Encode::encode(&work));
    let order = buys.order(&seller.account, &found[0].hash, choice);
    assert_eq!(order.await, Err(Fault::NotRegistered));
    drop(host);
}

#[tokio::test]
async fn the_team_takes_an_offer_down_everywhere() {
    let w = World::new();
    let (h1, h2) = (w.host(101), w.host(102));
    let seller = w.chain.member(1, true);
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[102]));
    let offers = vec![bike(1), bike(2)];
    fine(&w.publish(&sells, &seller, offers, &[]).await.unwrap());
    let t = w.net.transport([103; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    let at = (seller.account, [1; 32]);
    let fake = Notice::sign(&seller.key, &AUDIENCE, at, true, Reason::Junk, NOW);
    assert_eq!(ask.put_notice(&fake).await.unwrap_err().code(), "signature");
    let note = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Junk, NOW);
    ask.put_notice(&note).await.unwrap();
    assert_eq!(h1.catalog().all(NOW).len(), 1);
    h2.copy_from(&t, &Hop::key([101; 32])).await.unwrap();
    buys.sync().await;
    assert_eq!(buys.find(&Query::default()).len(), 1);
    // Another description does not bring it back; the seller sees why.
    let mut again = bike(1);
    again.text = "Ganz anders".into();
    fine(&w.publish(&sells, &seller, vec![again], &[]).await.unwrap());
    assert_eq!(h1.catalog().all(NOW).len(), 1);
    sells.sync().await;
    let why = sells.catalog().removed(&seller.account, &[1; 32]).unwrap();
    assert_eq!(why, Down::Guard(Reason::Junk));
    assert_eq!(sells.catalog().own(&seller.account).len(), 2);
    // Taken back.
    let back = Notice::sign(&guard(), &AUDIENCE, at, false, Reason::Junk, NOW + 1);
    ask.put_notice(&back).await.unwrap();
    assert_eq!(h1.catalog().all(NOW).len(), 2);
}

#[tokio::test]
async fn what_the_board_took_down_is_shown_nowhere() {
    let w = World::new();
    let (h1, h2) = (w.host(101), w.host(102));
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, true));
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[102]));
    let offers = vec![bike(1), bike(2), bike(3)];
    fine(&w.publish(&sells, &seller, offers, &[]).await.unwrap());
    let hash = |n| {
        h1.catalog()
            .by_id(&seller.account, &[n; 32], NOW)
            .unwrap()
            .hash
    };
    let hashes = [hash(1), hash(2)];
    let t = w.net.transport([103; 32]);
    h2.copy_from(&t, &Hop::key([101; 32])).await.unwrap();
    buys.sync().await;
    assert_eq!(buys.find(&Query::default()).len(), 3);

    // One is taken down, one stays; about the third nobody has asked.
    let says = |offer: &[u8; 32], answer: u8| {
        let at = capita_chat_net::live::twox64_entry("Deciders", "Offers", offer);
        w.chain.put(at, vec![answer]);
    };
    says(&hashes[0], 1);
    says(&hashes[1], 0);
    // A buyer's phone that has not heard of it sells nothing of it.
    let choice = Choice {
        delivery: Delivery::PickUp,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer: buyer.account,
        ticket: None,
    };
    let order = buys.order(&seller.account, &hashes[0], choice);
    assert_eq!(order.await.map(|_| ()), Err(Fault::Gone));
    // Each host asks for itself; phones hear it from their host and ask too.
    w.chain.down.store(true, Ordering::SeqCst);
    h1.tend().await;
    assert_eq!(h1.catalog().all(NOW).len(), 3, "no answer changes nothing");
    w.chain.down.store(false, Ordering::SeqCst);
    for host in [&h1, &h2] {
        host.tend().await;
        assert_eq!(host.catalog().all(NOW).len(), 2);
    }
    buys.sync().await;
    assert_eq!(buys.find(&Query::default()).len(), 2);
    // The seller sees it, and who it was.
    sells.sync().await;
    let down = |phone: &capita_market::phone::Phone<_, _>| {
        phone.catalog().removed(&seller.account, &[1; 32])
    };
    assert_eq!(down(&sells), Some(Down::Board));
    assert_eq!(sells.catalog().own(&seller.account).len(), 3);
    // Who comes later does not get it either.
    let h3 = w.host(104);
    h3.copy_from(&t, &Hop::key([101; 32])).await.unwrap();
    assert_eq!(h3.catalog().all(NOW).len(), 2);

    // A changed offer is another one, for the seller and for everybody.
    let mut other = bike(1);
    other.text = "Ohne das, was nicht sein darf".into();
    fine(&w.publish(&sells, &seller, vec![other], &[]).await.unwrap());
    assert_eq!(h1.catalog().all(NOW).len(), 3);
    assert_eq!(down(&sells), None);
    // The first one does not come back by being offered once more.
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    assert_eq!(h1.catalog().all(NOW).len(), 2);
}

#[tokio::test]
async fn two_phones_of_one_seller_and_an_old_shelf() {
    let w = World::new();
    let host = w.host(101);
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, true));
    let (one, two) = (w.phone(1, &[101]), w.phone(4, &[101]));
    fine(&w.publish(&one, &seller, vec![bike(1)], &[]).await.unwrap());
    // The second phone takes over what there is and adds something.
    fine(&two.sync_own(&seller.account).await);
    fine(&w.publish(&two, &seller, vec![bike(2)], &[]).await.unwrap());
    assert_eq!(host.catalog().all(NOW).len(), 2);
    assert_eq!(host.catalog().desks(&seller.account).len(), 2);
    // The first one does not know yet: it is told so, and loses nothing.
    let late = w.publish(&one, &seller, vec![bike(3)], &[]).await;
    assert_eq!(late, Err(Fault::Outdated));
    fine(&w.publish(&one, &seller, vec![bike(3)], &[]).await.unwrap());
    assert_eq!(host.catalog().all(NOW).len(), 3);
    // Quicker than its own look around: the host says it.
    let far = w.phone(4, &[]);
    let r = w.publish(&far, &seller, vec![bike(4)], &[]).await;
    assert_eq!(r, Ok(vec![]));
    let raw = far.catalog().shelf(&seller.account, NOW).unwrap();
    let ask = Asking::from(&w.net.transport([9; 32]), &Hop::key([101; 32]))
        .await
        .unwrap();
    let r = ask.publish(&raw, far.catalog()).await;
    assert_eq!(r.unwrap_err().code(), "outdated");
    assert_eq!(host.catalog().all(NOW).len(), 3);
    // Both read an order.
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let hash = bike_hash(&buys, 1);
    let p = buys.order(&seller.account, &hash, post()).await.unwrap();
    w.pay(1, &buyer, &p);
    fine(&buys.deliver(&p.order).await.unwrap());
    for phone in [&one, &two] {
        let got = phone.ordered(&seller.account, &p.order).await.unwrap();
        assert_eq!(got.slip.note, "bitte klingeln");
    }
}

fn bike_hash(phone: &P, id: u8) -> [u8; 32] {
    let all = phone.find(&Query::default());
    all.iter().find(|f| f.offer.id == [id; 32]).unwrap().hash
}

#[tokio::test]
async fn a_host_that_starts_again_has_everything_and_an_expired_shelf_is_not_shown() {
    let dir = std::env::temp_dir().join(format!("capita-market-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let w = World::new();
    let keep = Arc::new(FolderKeep::open(dir.clone()).unwrap());
    let (host, t) = w.host_with(101, keep.clone());
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, true));
    let sells = w.phone(1, &[101]);
    let mut offer = bike(1);
    offer.photos = vec![photo_of(&photo(1))];
    fine(&w.publish(&sells, &seller, vec![offer], &[]).await.unwrap());
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let p = buys
        .order(&seller.account, &bike_hash(&buys, 1), post())
        .await
        .unwrap();
    w.pay(1, &buyer, &p);
    fine(&buys.deliver(&p.order).await.unwrap());
    t.shutdown().await;
    drop(host);
    // Something that does not belong there, and half a file.
    std::fs::write(dir.join("s-00"), b"x").unwrap();
    std::fs::write(dir.join("README"), b"x").unwrap();
    let (host, _) = w.host_with(105, keep);
    assert_eq!(host.catalog().all(NOW).len(), 1);
    assert!(host.catalog().photo(&photo_of(&photo(1)).sha256).is_some());
    assert!(!dir.join("s-00").exists() && dir.join("README").exists());
    let ask = Asking::from(&w.net.transport([9; 32]), &Hop::key([105; 32]))
        .await
        .unwrap();
    assert!(ask.letter(&p.order).await.unwrap().is_some());
    // After its days nobody sees it, a month later it is gone.
    let day = 86_400;
    w.chain.now.store(NOW + 61 * day, Ordering::SeqCst);
    assert!(host.catalog().all(NOW + 61 * day).is_empty());
    host.tend().await;
    assert_eq!(host.catalog().sellers().len(), 1);
    w.chain.now.store(NOW + 95 * day, Ordering::SeqCst);
    host.tend().await;
    assert!(host.catalog().sellers().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_phone_that_starts_again_still_knows_its_purchase() {
    let w = World::new();
    w.host(101);
    let (seller, buyer) = (w.chain.member(1, true), w.chain.member(2, true));
    let sells = w.phone(1, &[101]);
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    let keep = Arc::new(MemoryKeep::default());
    let buys = w.phone_with(2, &[101], keep.clone());
    buys.sync().await;
    let p = buys
        .order(&seller.account, &bike_hash(&buys, 1), post())
        .await
        .unwrap();
    // What the app writes to its database before it pays.
    let saved = keep.changes().into_iter();
    let saved = saved.filter_map(|(n, b)| Some((n, b?))).collect();
    assert!(keep.changes().is_empty());
    drop(buys);
    w.pay(1, &buyer, &p);
    let buys = w.phone_with(5, &[101], Arc::new(MemoryKeep::with(saved)));
    assert_eq!(buys.bought()[0].payment, p);
    assert_eq!(buys.stands(&p.order).await.unwrap().0, 1);
    fine(&buys.deliver(&p.order).await.unwrap());
    assert!(sells.ordered(&seller.account, &p.order).await.is_ok());
    buys.forget(&p.order);
    assert!(buys.bought().is_empty());
}

#[tokio::test]
async fn the_phone_searches_alone() {
    let w = World::new();
    w.host(101);
    let sells = w.phone(1, &[101]);
    let (one, two) = (w.chain.member(1, true), w.chain.member(3, true));
    let mut lamp = bike(2);
    lamp.title = "Schöne Tischlampe".into();
    lamp.text = "passt zum Fahrrad".into();
    lamp.category = 20;
    lamp.price = 200;
    lamp.place = "10115 Berlin".into();
    lamp.ways.post.clear();
    w.chain.register([42; 32], one.account);
    let mut art = song([42; 32]);
    art.title = "Ein Lied".into();
    let offers = vec![bike(1), lamp, art];
    fine(&w.publish(&sells, &one, offers, &[]).await.unwrap());
    let mut other = bike(3);
    other.title = "Rad".into();
    other.price = 100;
    let theirs = w.phone(3, &[101]);
    fine(&w.publish(&theirs, &two, vec![other], &[]).await.unwrap());
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let q = Query::default;
    let words = |s: &str| Query {
        words: s.into(),
        ..q()
    };
    // In the title counts more than in the text.
    assert_eq!(
        titles(&buys, &words("FAHRR")),
        ["Fahrrad, 26 Zoll", "Schöne Tischlampe"]
    );
    assert_eq!(titles(&buys, &words("schoene lampe")), [""; 0]);
    assert_eq!(titles(&buys, &words("schön tisch")), ["Schöne Tischlampe"]);
    let cheapest = Query {
        sort: Sort::Cheapest,
        ..q()
    };
    assert_eq!(
        titles(&buys, &cheapest),
        ["Ein Lied", "Rad", "Schöne Tischlampe", "Fahrrad, 26 Zoll"]
    );
    let count = |q: Query| buys.find(&q).len();
    assert_eq!(
        count(Query {
            kind: Some(Kind::Work),
            ..q()
        }),
        1
    );
    assert_eq!(
        count(Query {
            categories: vec![20, 1],
            ..q()
        }),
        2
    );
    assert_eq!(
        count(Query {
            min: Some(100),
            max: Some(200),
            ..q()
        }),
        2
    );
    assert_eq!(
        count(Query {
            near: Some("berl".into()),
            ..q()
        }),
        1
    );
    assert_eq!(
        count(Query {
            near: Some("101".into()),
            ..q()
        }),
        1
    );
    // The lamp is not sent, so nobody in France is shown it.
    assert_eq!(
        count(Query {
            country: Some(*b"FR"),
            ..q()
        }),
        3
    );
    assert_eq!(
        count(Query {
            country: Some(*b"DE"),
            ..q()
        }),
        4
    );
    assert_eq!(
        count(Query {
            lang: Some("en".into()),
            ..q()
        }),
        0
    );
    assert_eq!(
        count(Query {
            seller: Some(two.account),
            ..q()
        }),
        1
    );
    // Hidden sellers are hidden.
    let hidden = [two.account].into();
    assert_eq!(count(Query { hidden, ..q() }), 3);
    let t = tiers(&buys.find(&q()), 500);
    assert_eq!(
        t.into_iter().collect::<Vec<_>>(),
        [(1, 1), (100, 1), (200, 1)]
    );
}

#[tokio::test]
async fn a_gift_is_shown_and_fetched_and_never_sold() {
    let w = World::new();
    w.host(101);
    let sells = w.phone(1, &[101]);
    let one = w.chain.member(1, true);
    let mut soup = bike(2);
    soup.title = "Suppentopf".into();
    (soup.gift, soup.price) = (true, 300);
    // A parcel needs an address, and that travels only with a purchase.
    assert_eq!(soup.check(&rules()), Err(Fault::Field("gift")));
    soup.ways.post.clear();
    assert_eq!(soup.check(&rules()), Ok(()));
    let mut lent = song([8; 32]);
    lent.gift = true;
    assert_eq!(lent.check(&rules()), Err(Fault::Field("gift")));
    let read = Offer::from_bytes(&soup.to_bytes().unwrap()).unwrap();
    assert_eq!(read, soup);

    let mut dear = bike(1);
    dear.price = 100;
    let offers = vec![dear, soup.clone()];
    fine(&w.publish(&sells, &one, offers, &[]).await.unwrap());
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let q = Query::default;
    let gifts = Query { gifts: true, ..q() };
    assert_eq!(titles(&buys, &gifts), ["Suppentopf"]);
    // What its giver would like in thanks is no price: it is the cheapest,
    // and stands in no row of prices.
    let cheapest = Query {
        sort: Sort::Cheapest,
        ..q()
    };
    assert_eq!(titles(&buys, &cheapest)[0], "Suppentopf");
    let dearer = Query {
        min: Some(1),
        ..q()
    };
    assert_eq!(titles(&buys, &dearer), ["Fahrrad, 26 Zoll"]);
    let prices = tiers(&buys.find(&q()), 1_000);
    assert_eq!(prices.into_iter().collect::<Vec<_>>(), [(100, 1)]);
    let hash = buys.find(&gifts)[0].hash;
    let fetched = Choice {
        delivery: Delivery::PickUp,
        country: None,
        address: String::new(),
        ..post()
    };
    let bought = buys.order(&one.account, &hash, fetched).await;
    assert_eq!(bought.unwrap_err(), Fault::Field("gift"));
}

#[tokio::test]
async fn a_closed_market_takes_nothing_new() {
    let mut w = World::new();
    w.rules.open = false;
    w.host(101);
    let seller = w.chain.member(1, true);
    let phone = w.phone(1, &[101]);
    assert_eq!(
        w.publish(&phone, &seller, vec![bike(1)], &[]).await,
        Err(Fault::Closed)
    );
    assert_eq!(
        phone.sync().await[0].1.as_ref().unwrap_err().code(),
        "closed"
    );
    // A phone with other rules: the host says it.
    w.rules.open = true;
    let eager = w.phone(1, &[101]);
    let r = w
        .publish(&eager, &seller, vec![bike(1)], &[])
        .await
        .unwrap();
    let Err(MarketError::Refused { code, .. }) = &r[0].1 else {
        panic!("{r:?}")
    };
    assert_eq!(code, "closed");
}

#[tokio::test]
async fn a_host_does_not_take_more_than_the_rules_allow() {
    let mut w = World::new();
    w.rules.changes_per_day = 2;
    w.rules.seller_bytes = 20;
    w.host(101);
    let seller = w.chain.member(1, true);
    let phone = w.phone(1, &[101]);
    for n in 1..=2 {
        fine(
            &w.publish(&phone, &seller, vec![bike(n)], &[])
                .await
                .unwrap(),
        );
    }
    // The same list again is no change.
    fine(&phone.push(&seller.account).await);
    let r = w
        .publish(&phone, &seller, vec![bike(3)], &[])
        .await
        .unwrap();
    assert_eq!(r[0].1.as_ref().unwrap_err().code(), "too-much");
    let mut heavy = bike(4);
    heavy.photos = vec![photo_of(&photo(1)), photo_of(&photo(2))];
    assert_eq!(
        w.publish(&phone, &seller, vec![heavy], &[]).await,
        Err(Fault::TooMuch)
    );
}

#[tokio::test]
async fn garbage_ends_nothing() {
    let w = World::new();
    w.host(101);
    let t = w.net.transport([9; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    for bytes in [&b""[..], &[0; 40], &[255; 300], &[1; 500]] {
        assert!(ask.put_letter(bytes).await.is_err());
        assert!(ask.put_answer(bytes).await.is_err());
    }
    assert!(ask.answers(&[0; 32]).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_real_connections() {
    use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
    let bind = |secret: u8| {
        IrohTransport::bind(IrohConfig {
            secret: [secret; 32],
            direct: true,
            publish_direct: true,
            bind: vec!["127.0.0.1:0".parse().unwrap()],
            ..IrohConfig::default()
        })
    };
    let w = World::new();
    let (at, mine) = (bind(41).await.unwrap(), bind(42).await.unwrap());
    let keep = Arc::new(MemoryKeep::default());
    let host = Host::new(keep, w.rules.clone(), AUDIENCE, w.chain.ledger(), 10);
    tokio::spawn(serve(at.clone(), Arc::new(host)));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let seller = w.chain.member(1, true);
    let phone = Phone::new(
        mine.clone(),
        vec![at.hop()],
        Arc::new(MemoryKeep::default()),
        w.rules.clone(),
        AUDIENCE,
        w.chain.ledger(),
    );
    let mut offer = bike(1);
    // Larger than one packet.
    let picture = [photo(1), vec![7; 150_000]].concat();
    offer.photos = vec![photo_of(&picture)];
    let (shelf, offers) = phone
        .draft(seller.account, seller.device(), vec![offer], &[])
        .unwrap();
    let proof = seller.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let photos = [picture.clone()];
    fine(&phone.publish(shelf, &offers, &photos, proof).await.unwrap());
    let buyer = Phone::new(
        mine.clone(),
        vec![at.hop()],
        Arc::new(MemoryKeep::default()),
        w.rules.clone(),
        AUDIENCE,
        w.chain.ledger(),
    );
    assert!(matches!(buyer.sync().await[0].1, Ok(1)));
    let hash = photo_of(&picture).sha256;
    assert_eq!(buyer.photo(&hash).await.unwrap(), picture);
    at.shutdown().await;
    mine.shutdown().await;
}

/// The second phone changed something without having seen the first one's
/// list. Nothing is lost on either side.
#[tokio::test]
async fn two_phones_that_did_not_see_each_other_are_brought_together() {
    let w = World::new();
    let seller = w.chain.member(1, true);
    let me = seller.account;
    let keep = Arc::new(MemoryKeep::default());
    let one = w.phone(1, &[101]);
    let two = w.phone_with(4, &[101], keep.clone());
    let host = w.host(101);
    fine(
        &w.publish(&one, &seller, vec![bike(1), bike(2), bike(5)], &[])
            .await
            .unwrap(),
    );
    fine(&two.sync_own(&me).await);
    // The second one is cut off, changes 1, ends 2, adds 3.
    let far = w.phone_with(5, &[], keep.clone());
    let mut other = bike(1);
    other.price = 9_000;
    let ended = [[2; 32]];
    w.publish(&far, &seller, vec![other, bike(3)], &ended)
        .await
        .unwrap();
    // Meanwhile the first one adds 4 and ends 5.
    w.chain.now.fetch_add(60, Ordering::SeqCst);
    fine(
        &w.publish(&one, &seller, vec![bike(4)], &[[5; 32]])
            .await
            .unwrap(),
    );
    // Back again, the second one changes something else. (Its list has the
    // greater number by now: that alone wins nothing.)
    w.chain.now.fetch_add(60, Ordering::SeqCst);
    let back = w.phone_with(6, &[101], keep);
    w.publish(&far, &seller, vec![], &[]).await.unwrap();
    back.sync().await;
    fine(&w.publish(&back, &seller, vec![], &[]).await.unwrap());
    let mut there: Vec<_> = host
        .catalog()
        .all(NOW + 120)
        .iter()
        .map(|f| (f.offer.id[0], f.offer.price))
        .collect();
    there.sort_unstable();
    assert_eq!(there, [(1, 9_000), (3, 10_000), (4, 10_000)]);
    assert_eq!(host.catalog().desks(&me).len(), 2);
    // And the first one takes that over.
    one.sync().await;
    assert_eq!(one.catalog().own(&me).len(), 3);
    fine(&w.publish(&one, &seller, vec![], &[]).await.unwrap());
    assert_eq!(host.catalog().all(NOW + 120).len(), 3);
}

#[tokio::test]
async fn what_was_taken_down_is_not_kept_and_keeps_nothing_else_out() {
    let w = World::new();
    let h1 = w.host(101);
    let seller = w.chain.member(1, true);
    let keep = Arc::new(MemoryKeep::default());
    let sells = w.phone_with(1, &[101], keep.clone());
    let mut offer = bike(1);
    offer.photos = vec![photo_of(&photo(1))];
    let hash = offer.photos[0].sha256;
    let offers = vec![offer, bike(2)];
    fine(&w.publish(&sells, &seller, offers, &[]).await.unwrap());
    assert!(h1.catalog().photo(&hash).is_some());
    let t = w.net.transport([103; 32]);
    let ask = Asking::from(&t, &Hop::key([101; 32])).await.unwrap();
    let at = (seller.account, [1; 32]);
    let note = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Junk, NOW);
    ask.put_notice(&note).await.unwrap();
    // The host has the photo no more and does not take it again.
    assert!(ask.photo(&hash, &w.rules).await.unwrap().is_none());
    assert_eq!(h1.catalog().put_photo(&hash, &photo(1)), Err(Fault::Gone));
    assert!(h1.catalog().missing_photos(&seller.account).is_empty());
    // A second host takes the list, though one offer on it is taken down.
    sells.sync().await;
    let h2 = w.host(102);
    let both = w.phone_with(7, &[101, 102], keep);
    fine(&both.push(&seller.account).await);
    let ask2 = Asking::from(&t, &Hop::key([102; 32])).await.unwrap();
    ask2.put_notice(&note).await.unwrap();
    assert_eq!(h2.catalog().all(NOW).len(), 1);
    // Taken back: the seller's phone still has the photo.
    let back = Notice::sign(&guard(), &AUDIENCE, at, false, Reason::Junk, NOW + 1);
    ask.put_notice(&back).await.unwrap();
    both.sync().await;
    fine(&both.push(&seller.account).await);
    assert!(h1.catalog().photo(&hash).is_some());
}

#[tokio::test]
async fn an_older_list_does_not_come_back_after_a_ban() {
    let w = World::new();
    let dir = std::env::temp_dir().join(format!("capita-market-floor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keep = Arc::new(FolderKeep::open(dir.clone()).unwrap());
    let (host, t) = w.host_with(101, keep.clone());
    let seller = w.chain.member(1, true);
    let sells = w.phone(1, &[101]);
    fine(
        &w.publish(&sells, &seller, vec![bike(1)], &[])
            .await
            .unwrap(),
    );
    let old = sells.catalog().shelf(&seller.account, NOW).unwrap();
    // Somebody kept the old list, with its offer.
    let thief = w.phone(3, &[101]);
    thief.sync().await;
    w.chain.now.fetch_add(10, Ordering::SeqCst);
    let end = [[1; 32]];
    fine(
        &w.publish(&sells, &seller, vec![bike(2)], &end)
            .await
            .unwrap(),
    );
    w.chain.ban(&seller.account, NOW + 1000);
    host.tend().await;
    assert!(host.catalog().sellers().is_empty());
    t.shutdown().await;
    let (host, _) = w.host_with(105, keep);
    w.chain.now.store(NOW + 1001, Ordering::SeqCst);
    let ask = Asking::from(&w.net.transport([9; 32]), &Hop::key([105; 32]))
        .await
        .unwrap();
    let r = ask.publish(&old, thief.catalog()).await;
    assert_eq!(r.unwrap_err().code(), "outdated");
    // The list that was dropped may come back once the ban is over.
    let new = sells.catalog().shelf(&seller.account, NOW).unwrap();
    ask.publish(&new, sells.catalog()).await.unwrap();
    assert_eq!(host.catalog().all(NOW + 1001).len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn photos_as_large_as_said_and_offers_of_today() {
    let w = World::new();
    let host = w.host(101);
    let seller = w.chain.member(1, true);
    let sells = w.phone(1, &[101]);
    let mut offer = bike(1);
    offer.photos = vec![photo_of(&photo(1))];
    offer.photos[0].bytes -= 1;
    let r = w.publish(&sells, &seller, vec![offer], &[]).await;
    assert_eq!(r, Err(Fault::Field("photos")));
    assert!(host.catalog().sellers().is_empty());
    // An offer of next month, first in „newest" for weeks: signed by hand.
    let mut early = bike(2);
    early.since = TODAY + 30;
    let (mut shelf, _) = sells
        .draft(seller.account, seller.device(), vec![bike(2)], &[])
        .unwrap();
    shelf.offers = vec![capita_market::shelf::Listed {
        category: early.category,
        offer: early.hash().unwrap(),
    }];
    let proof = seller.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let r = sells.publish(shelf, &[early], &[], proof).await;
    assert_eq!(r, Err(Fault::Field("since")));
}

#[tokio::test]
async fn what_the_store_did_not_take_is_handed_over_again() {
    let keep = MemoryKeep::default();
    keep.put("b-01", &[1]).unwrap();
    keep.put("b-02", &[1]).unwrap();
    keep.remove("b-02");
    let first = keep.changes();
    assert_eq!(first.len(), 2);
    assert!(keep.changes().is_empty());
    keep.again(first.iter().map(|(n, _)| n.clone()));
    keep.put("b-01", &[2]).unwrap();
    assert_eq!(
        keep.changes(),
        [
            ("b-01".to_owned(), Some(vec![2])),
            ("b-02".to_owned(), None)
        ]
    );
}

#[tokio::test]
async fn one_device_does_not_take_all_places() {
    let w = World::new();
    w.host(101);
    let t = w.net.transport([9; 32]);
    let at = Hop::key([101; 32]);
    let mut open = Vec::new();
    for _ in 0..4 {
        open.push(Asking::from(&t, &at).await.unwrap());
        assert!(open.last().unwrap().letter(&[0; 32]).await.is_ok());
    }
    let more = Asking::from(&t, &at).await;
    assert!(match more {
        Ok(more) => more.letter(&[0; 32]).await.is_err(),
        Err(_) => true,
    });
    // Others still get in, and it too once it lets go.
    let other = w.net.transport([10; 32]);
    let ask = Asking::from(&other, &at).await.unwrap();
    assert!(ask.letter(&[0; 32]).await.is_ok());
    open.pop().unwrap().close();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let ask = Asking::from(&t, &at).await.unwrap();
    assert!(ask.letter(&[0; 32]).await.is_ok());
}

/// The first phone's list was at a host the second one could not reach; the
/// second made two lists of its own. Seen afterwards, they were not built on
/// the first one's, though their number says nothing about it.
#[tokio::test]
async fn a_list_that_was_not_built_on_the_own_one_does_not_replace_it() {
    let w = World::new();
    let (_h1, h2) = (w.host(101), w.host(102));
    let seller = w.chain.member(1, true);
    let keep = Arc::new(MemoryKeep::default());
    let one = w.phone_with(1, &[101], keep.clone());
    fine(&w.publish(&one, &seller, vec![bike(1)], &[]).await.unwrap());
    let other = w.phone(4, &[102]);
    for n in 2..=3 {
        w.chain.now.fetch_add(60, Ordering::SeqCst);
        fine(
            &w.publish(&other, &seller, vec![bike(n)], &[])
                .await
                .unwrap(),
        );
    }
    let one = w.phone_with(5, &[102], keep);
    one.sync().await;
    assert_eq!(one.catalog().own(&seller.account).len(), 1);
    fine(&w.publish(&one, &seller, vec![], &[]).await.unwrap());
    assert_eq!(h2.catalog().all(NOW + 120).len(), 3);
    // The other phone takes that over as it is: it was built on its own.
    fine(&w.publish(&one, &seller, vec![], &[[3; 32]]).await.unwrap());
    other.sync().await;
    assert_eq!(other.catalog().own(&seller.account).len(), 2);
}

// ------------------------------------------------- the 1-cent corner

/// A work on place `n` of the corner, sold for `price`.
fn cheap(id: u8, n: u16, price: u64) -> Offer {
    Offer {
        title: format!("Song {id}"),
        price,
        corner: Some(n),
        work: Some(FileRef {
            id: [id + 100; 32],
            bytes: 90,
        }),
        ..song([id; 32])
    }
}

#[tokio::test]
async fn who_has_shown_no_id_sells_in_the_corner_only_and_only_if_the_rules_say_so() {
    let mut w = World::new();
    let new = w.chain.nobody(1);
    w.chain.place([5; 32], new.account, 1);
    w.chain.register([6; 32], new.account);
    let closed = w.phone(1, &[]);
    assert_eq!(
        w.publish(&closed, &new, vec![cheap(5, 1, 1)], &[]).await,
        Err(Fault::MayNotSell)
    );
    w.rules.corner.without_id = true;
    let host = w.host(101);
    let sells = w.phone(1, &[101]);
    fine(
        &w.publish(&sells, &new, vec![cheap(5, 1, 1)], &[])
            .await
            .unwrap(),
    );
    // Nothing else: no thing, no work outside, no place the ledger does not
    // name, no price above it.
    let outside = Offer {
        id: [6; 32],
        ..song([6; 32])
    };
    for (offer, fault) in [
        (bike(1), Fault::MayNotSell),
        (outside, Fault::MayNotSell),
        (cheap(6, 1, 1), Fault::Field("corner")),
        (cheap(5, 2, 2), Fault::Field("corner")),
        (cheap(5, 1, 2), Fault::Field("price")),
    ] {
        let got = w.publish(&sells, &new, vec![offer], &[]).await;
        assert_eq!(got, Err(fault));
    }
    // A buyer finds it in the corner and prepares to pay.
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    let corner = Query {
        corner: true,
        ..Query::default()
    };
    assert_eq!(titles(&buys, &corner), ["Song 5"]);
    let hash = buys.find(&corner)[0].hash;
    let choice = Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        ..post()
    };
    let pay = buys.order(&new.account, &hash, choice.clone()).await;
    assert_eq!(pay.unwrap().amount, 1);
    // The place is another's meanwhile: said before paying.
    w.chain.place([5; 32], new.account, 3);
    assert_eq!(
        buys.order(&new.account, &hash, choice).await,
        Err(Fault::Field("corner"))
    );
    drop(host);
}

#[tokio::test]
async fn who_is_not_verified_any_more_keeps_nothing_outside_the_corner() {
    let mut w = World::new();
    w.rules.corner.without_id = true;
    let host = w.host(101);
    let sells = w.phone(1, &[101]);
    let seller = w.chain.member(1, true);
    w.chain.place([5; 32], seller.account, 1);
    // Verified: the corner beside everything else.
    fine(
        &w.publish(&sells, &seller, vec![bike(1), cheap(5, 1, 1)], &[])
            .await
            .unwrap(),
    );
    let corner = Query {
        corner: true,
        ..Query::default()
    };
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    assert_eq!(titles(&buys, &corner), ["Song 5"]);
    assert_eq!(buys.find(&Query::default()).len(), 2);
    // The verification ran out. Signing the same list again does not help,
    // and the host drops it.
    w.chain.member(1, false);
    assert_eq!(
        w.publish(&sells, &seller, vec![], &[]).await,
        Err(Fault::MayNotSell)
    );
    host.tend().await;
    assert!(host.catalog().all(NOW).is_empty());
    // Without the thing it is a corner like any other.
    fine(
        &w.publish(&sells, &seller, vec![], &[[1; 32]])
            .await
            .unwrap(),
    );
    host.tend().await;
    assert_eq!(host.catalog().all(NOW).len(), 1);
}

/// As the ledger does it: known, and still not free to sell.
#[tokio::test]
async fn a_new_member_in_the_hold_sells_in_the_corner_until_it_is_over() {
    let mut w = World::new();
    let new = w.chain.in_hold(1, NOW - 60);
    w.chain.place([5; 32], new.account, 1);
    let got = w.publish(&w.phone(1, &[]), &new, vec![bike(1)], &[]).await;
    assert_eq!(got, Err(Fault::MayNotSell));
    w.rules.corner.without_id = true;
    let sells = w.phone(1, &[]);
    let got = w.publish(&sells, &new, vec![bike(1)], &[]).await;
    assert_eq!(got, Err(Fault::MayNotSell));
    fine(
        &w.publish(&sells, &new, vec![cheap(5, 1, 1)], &[])
            .await
            .unwrap(),
    );
    // Its time was over all along; the claim ends it.
    w.chain.member(1, true);
    fine(&w.publish(&sells, &new, vec![bike(1)], &[]).await.unwrap());
}

/// Accounts cost nothing: empty lists of them would fill every host.
#[tokio::test]
async fn an_empty_list_without_an_id_takes_no_place_at_a_host() {
    let mut w = World::new();
    w.rules.corner.without_id = true;
    let host = w.host(101);
    let new = w.chain.nobody(1);
    let sells = w.phone(1, &[101]);
    let got = w.publish(&sells, &new, vec![], &[]).await;
    assert_eq!(got, Err(Fault::MayNotSell));
    assert!(host.catalog().sellers().is_empty());
    // Whoever had something there may end it.
    w.chain.place([5; 32], new.account, 1);
    fine(
        &w.publish(&sells, &new, vec![cheap(5, 1, 1)], &[])
            .await
            .unwrap(),
    );
    fine(&w.publish(&sells, &new, vec![], &[[5; 32]]).await.unwrap());
    assert!(host.catalog().all(NOW).is_empty());
}

#[tokio::test]
async fn files_without_an_id_have_less_room_at_the_hosts() {
    let mut w = World::new();
    w.rules.corner.without_id = true;
    w.rules.corner.seller_file_bytes = 100;
    let (new, seller) = (w.chain.nobody(1), w.chain.member(3, true));
    for who in [&new, &seller] {
        for n in [1, 2] {
            let id = [n + who.account[0] % 100; 32];
            w.chain.place(id, who.account, n.into());
        }
    }
    let two = |who: &Member| {
        [1, 2]
            .map(|n| cheap(n + who.account[0] % 100, n.into(), 1))
            .to_vec()
    };
    let got = w.publish(&w.phone(1, &[]), &new, two(&new), &[]).await;
    assert_eq!(got, Err(Fault::TooMuch));
    let got = w
        .publish(&w.phone(3, &[]), &seller, two(&seller), &[])
        .await;
    fine(&got.unwrap());
}

#[tokio::test]
async fn a_package_stands_in_the_corner_with_all_its_works() {
    let mut w = World::new();
    w.rules.corner.without_id = true;
    let new = w.chain.nobody(1);
    for n in [1, 2] {
        w.chain.place([n; 32], new.account, n.into());
    }
    let id = w.chain.pack(&[[1; 32], [2; 32]], new.account);
    let package = |steps, price| Offer {
        price,
        corner: steps,
        parts: vec![[1; 32], [2; 32]],
        ..song(id)
    };
    let sells = w.phone(1, &[]);
    let works = vec![cheap(1, 1, 1), cheap(2, 2, 2)];
    let with = |p: Offer| [works.clone(), vec![p]].concat();
    for (p, fault) in [
        (package(Some(4), 4), Fault::Field("corner")),
        (package(Some(3), 4), Fault::Field("price")),
        (package(None, 3), Fault::MayNotSell),
    ] {
        let got = w.publish(&sells, &new, with(p), &[]).await;
        assert_eq!(got, Err(fault));
    }
    fine(
        &w.publish(&sells, &new, with(package(Some(3), 3)), &[])
            .await
            .unwrap(),
    );
}

fn law(lines: &[&str]) -> Vec<Line> {
    lines.iter().filter_map(|l| Line::read(l)).collect()
}

#[tokio::test]
async fn a_thing_is_not_sold_where_the_law_bans_it_nor_sent_there() {
    let mut w = World::new();
    w.rules.countries = law(&["DE/leisure/sell"]);
    let _host = w.host(101);
    let seller = w.chain.member(1, true);
    w.chain.member(2, true);
    let sells = w.phone(1, &[101]);
    let refused = Err(Fault::NotInCountry(*b"DE"));
    assert_eq!(sells.look_over(&bike(1)).map(|_| ()), refused);
    let got = w.publish(&sells, &seller, vec![bike(1)], &[]).await;
    assert_eq!(got.map(|_| ()), refused);
    // The same thing from the country beside it.
    let mut there = bike(1);
    there.country = Some(*b"AT");
    fine(&w.publish(&sells, &seller, vec![there], &[]).await.unwrap());

    // Buyers with a newer table: not to France, which every other country
    // still gets, and not to be picked up in Austria.
    w.rules.countries = law(&["FR/things/buy"]);
    let buys = w.phone(2, &[101]);
    buys.sync().await;
    assert_eq!(titles(&buys, &Query::default()).len(), 1);
    let to = |c: &[u8; 2]| Query {
        country: Some(*c),
        ..Query::default()
    };
    assert_eq!(titles(&buys, &to(b"FR")).len(), 0);
    assert_eq!(titles(&buys, &to(b"DE")).len(), 1);
    let hash = buys.find(&Query::default())[0].hash;
    let order = |country: &[u8; 2]| Choice {
        country: Some(*country),
        ..post()
    };
    let got = buys.try_order(&seller.account, &hash, order(b"FR")).await;
    assert_eq!(got, Err(Fault::NotInCountry(*b"FR")));
    assert!(buys
        .try_order(&seller.account, &hash, order(b"DE"))
        .await
        .is_ok());

    // Banned where it stands: no phone shows it any more.
    w.rules.countries = law(&["AT/*/sell"]);
    let later = w.phone(4, &[101]);
    later.sync().await;
    assert_eq!(titles(&later, &Query::default()).len(), 0);
}

#[tokio::test]
async fn work_asks_only_the_phone_where_its_person_lives() {
    let mut w = World::new();
    w.rules.countries = law(&["DE/music", "FR/books"]);
    let host = w.host(101);
    let seller = w.chain.member(1, true);
    w.chain.member(2, true);
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[101]));
    let file = [42; 32];
    w.chain.register(file, seller.account);
    let home = Fault::Field("home");
    let banned = Fault::NotInCountry(*b"DE");
    // The seller: first unknown, then banned, then fine.
    for (lives, fault) in [(None, &home), (Some(*b"DE"), &banned)] {
        sells.live_in(lives);
        assert_eq!(sells.look_over(&song(file)).as_ref(), Err(fault));
        let got = w.publish(&sells, &seller, vec![song(file)], &[]).await;
        assert_eq!(got.as_ref().err(), Some(fault));
    }
    sells.live_in(Some(*b"FR"));
    fine(
        &w.publish(&sells, &seller, vec![song(file)], &[])
            .await
            .unwrap(),
    );
    // Nobody is told the country: the offer at the host has none.
    let shown = host.catalog().all(NOW);
    assert_eq!((shown.len(), shown[0].offer.country), (1, None));

    buys.sync().await;
    let hash = shown[0].hash;
    let choice = || Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        ..post()
    };
    for (lives, seen, fault) in [(None, 1, home), (Some(*b"DE"), 0, banned)] {
        buys.live_in(lives);
        assert_eq!(titles(&buys, &Query::default()).len(), seen);
        let got = buys.order(&seller.account, &hash, choice()).await;
        assert_eq!(got.err(), Some(fault));
    }
    assert!(buys.bought().is_empty());
    buys.live_in(Some(*b"AT"));
    assert_eq!(titles(&buys, &Query::default()).len(), 1);
    assert!(buys.order(&seller.account, &hash, choice()).await.is_ok());
}

#[tokio::test]
async fn a_package_and_a_thing_with_two_ways_are_looked_at_whole() {
    let mut w = World::new();
    w.rules.countries = law(&["DE/books/buy", "DE/things/buy"]);
    let _host = w.host(101);
    let seller = w.chain.member(1, true);
    let (sells, buys) = (w.phone(1, &[101]), w.phone(2, &[101]));
    let works = [[41; 32], [42; 32]];
    for id in works {
        w.chain.register(id, seller.account);
    }
    let whole = |id| Offer {
        work: Some(FileRef { id, bytes: 9 }),
        ..song(id)
    };
    let book = Offer {
        category: 2,
        title: "Ein Buch".into(),
        ..whole(works[1])
    };
    let package = Offer {
        parts: works.to_vec(),
        title: "Beides".into(),
        ..song(w.chain.pack(&works, seller.account))
    };
    let mut there = bike(1);
    there.country = Some(*b"AT");
    let put = vec![whole(works[0]), book, package, there];
    fine(&w.publish(&sells, &seller, put, &[]).await.unwrap());
    buys.sync().await;
    let sorted = |country: Option<[u8; 2]>| {
        let mut all = titles(
            &buys,
            &Query {
                country,
                ..Query::default()
            },
        );
        all.sort();
        all
    };
    let (bike, blues) = ("Fahrrad, 26 Zoll", "Bitcoin Blues");
    assert_eq!(sorted(None).len(), 4);
    buys.live_in(Some(*b"DE"));
    // The book is banned, so the package is; the bike waits in Austria, and
    // can be sent to a friend in France.
    assert_eq!(sorted(None), [blues, bike]);
    assert_eq!(sorted(Some(*b"DE")), [blues]);
    assert_eq!(sorted(Some(*b"FR")), [blues, bike]);
}
