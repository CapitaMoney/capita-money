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
use capita_market::net::{serve, Asking, Host, MarketError};
use capita_market::notice::Notice;
use capita_market::offer::{Kind, Offer};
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
    // The seller raised the price meanwhile: the old order still fits the
    // offer the buyer saw.
    let mut dearer = bike(1);
    dearer.price = 20_000;
    w.pay(7, &buyer, &p);
    fine(&w.publish(&sells, &seller, vec![dearer], &[]).await.unwrap());
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!(got.fits, Ok(()));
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
    };
    let order = buys.order(&seller.account, &found[0].hash, choice.clone());
    assert_eq!(order.await.unwrap().amount, 1);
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
    assert_eq!(why.reason, Reason::Junk);
    assert_eq!(sells.catalog().own(&seller.account).len(), 2);
    // Taken back.
    let back = Notice::sign(&guard(), &AUDIENCE, at, false, Reason::Junk, NOW + 1);
    ask.put_notice(&back).await.unwrap();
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
    let r = ask.publish(&raw, far.catalog(), NOW).await;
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
