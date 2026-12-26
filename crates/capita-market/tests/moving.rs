// SPDX-License-Identifier: AGPL-3.0-only
//! What was bought on one phone, on another one of the same person (ADR
//! 0188): handed over by the old phone, or its key asked for again. Nobody
//! else gets either.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::content::hex;
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::serve::{serve, Limits};
use capita_chat_net::live::entry;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::Transport as _;
use capita_core::account::AccountStatus;
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_core::types::{AccountId, Amount, Timestamp};
use capita_keys::encoding::{blake2_256, sha256};
use capita_market::catalog::{FolderKeep, Keep as _, MemoryKeep};
use capita_market::door::Door;
use capita_market::files::FileGate;
use capita_market::net::{Asking, Host};
use capita_market::offer::Offer;
use capita_market::order::{offer_of, offer_text, About, Answer, Reply};
use capita_market::phone::{Bag, Bring, Choice, Phone};
use capita_market::search::Query;
use capita_market::word::{Again, Says, Word};
use capita_market::Fault;
use codec::Encode as _;
use common::*;

type P = Phone<MemoryTransport, MemoryKeep>;
const NAME: &str = "00112233445566778899aabbccddeeff";

/// A host, a seller with one song on it, and the first phone of a buyer.
struct World {
    net: MemoryNet,
    chain: Arc<Chain>,
    host: Arc<Host<FolderKeep>>,
    held: Arc<FolderKeep>,
    hop: Hop,
    seller: Member,
    sells: P,
    stock: Arc<MemoryKeep>,
    buyer: Member,
    old: P,
    had: Arc<MemoryKeep>,
    offer: Offer,
    work: Vec<u8>,
}

impl World {
    async fn new(name: u8) -> Self {
        let (net, chain) = (MemoryNet::new(), Chain::new());
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("moving-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        let held = Arc::new(FolderKeep::open(dir.join("market")).unwrap());
        let host = Host::new(held.clone(), rules(), AUDIENCE, chain.ledger(), 100);
        let host = Arc::new(host);
        let files = Arc::new(FolderFiles::open(dir.join("files"), 1 << 30).unwrap());
        let gate = FileGate::new(files.clone(), Some(host.clone()), BTreeSet::new());
        let t = net.transport([100; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), host.clone()));
        let hop = t.hop();
        tokio::spawn(serve(t, files, Arc::new(gate), Limits::default()));
        let (seller, buyer) = (chain.member(1, true), chain.member(2, false));
        let phone = |key, keep: &Arc<MemoryKeep>| {
            let (t, at) = (net.transport([key; 32]), vec![hop.clone()]);
            Phone::new(t, at, keep.clone(), rules(), AUDIENCE, chain.ledger())
        };
        let stock = Arc::new(MemoryKeep::default());
        let sells = phone(1, &stock);
        let had = Arc::new(MemoryKeep::default());
        let old = phone(2, &had);

        let work = b"la la la".repeat(1000);
        let mut offer = song(sha256(&work));
        offer.title = "Winterlied".into();
        offer.text = "Schnee. ".repeat(60);
        let own = sells.lock_work(&offer.id, &work, None).unwrap();
        offer.work = Some(own.file);
        chain.register(offer.id, seller.account);
        let (shelf, offers) = sells
            .draft(seller.account, seller.device(), vec![offer.clone()], &[])
            .unwrap();
        let proof = seller.sign(&shelf.challenge(&AUDIENCE).unwrap());
        sells.publish(shelf, &offers, &[], proof).await.unwrap();
        let given = sells.give_work(&offer.id, &work, None).await.unwrap();
        assert!(given[0].1.is_ok());
        Self {
            net,
            chain,
            host,
            held,
            hop,
            seller,
            sells,
            stock,
            buyer,
            old,
            had,
            offer,
            work,
        }
    }

    fn phone(&self, key: u8) -> (P, Arc<MemoryKeep>) {
        let keep = Arc::new(MemoryKeep::default());
        let (t, at) = (self.net.transport([key; 32]), vec![self.hop.clone()]);
        let ledger = self.chain.ledger();
        let phone = Phone::new(t, at, keep.clone(), rules(), AUDIENCE, ledger);
        (phone, keep)
    }

    /// Bought on the old phone, sent, with its letter at the host.
    async fn buy(&self) -> ([u8; 32], Purchase) {
        self.old.sync().await;
        let hash = self.old.find(&Query::default())[0].hash;
        let choice = Choice {
            delivery: Delivery::Digital,
            country: None,
            address: String::new(),
            note: String::new(),
            buyer: self.buyer.account,
            ticket: None,
        };
        let p = self.old.order(&self.seller.account, &hash, choice).await;
        let p = p.unwrap();
        let sale = Purchase {
            buyer: AccountId(self.buyer.account),
            seller: AccountId(p.seller),
            item: p.item,
            order: p.order,
            amount: Amount::from_cents(p.amount),
            delivery: p.delivery,
            stage: Stage::Sent,
            blame: Blame::None,
            bought: Timestamp::from_secs(NOW - 50),
            due: Timestamp::from_secs(NOW + 100),
        };
        self.chain.buy(7, &sale);
        self.old.deliver(&p.order).await.unwrap();
        (p.order, sale)
    }

    /// Another account that began as the buyer's, as after a lost phone.
    fn moved(&self, seed: u8) -> Member {
        let next = self.chain.member(seed, false);
        let at = entry("Market", "First", &next.account);
        self.chain.put(at, self.buyer.account.encode());
        next
    }
}

fn signed(mut word: Word, by: &Member) -> Word {
    word.proof = Some(by.sign(&word.challenge(&AUDIENCE).unwrap()));
    word
}

fn ask(phone: &P, who: &Member) -> (Bring, Word) {
    let bring = phone.bring(&who.account, who.device(), NAME).unwrap();
    let word = signed(bring.word.clone(), who);
    (bring, word)
}

impl World {
    async fn give(&self, word: &Word, orders: &[[u8; 32]]) -> Result<Bag, Fault> {
        let me = &self.buyer;
        let given = self
            .old
            .give(&me.account, me.device(), NAME, word, orders, b"{}");
        given.await
    }
}

#[tokio::test]
async fn the_old_phone_hands_its_purchases_to_the_new_one() {
    let w = World::new(1).await;
    let (order, _) = w.buy().await;
    let (seller, item) = (&w.seller.account, &w.offer.id);
    w.sells.send_key(seller, &order).await.unwrap();
    assert!(w.old.open_bought(&order, item).await.unwrap() == w.work);

    // The new phone has the account the person moved to.
    let next = w.moved(3);
    let (new, keep) = w.phone(3);
    let (bring, word) = ask(&new, &next);
    let word = Word::from_bytes(&word.to_bytes().unwrap(), Says::Bring).unwrap();
    let bag = w.give(&word, &[order, [9; 32]]).await.unwrap();
    assert_eq!((bag.count, bag.left), (1, 0));
    // Nothing of it can be read on its way.
    let secret = &w.old.bought()[0].secret.0;
    assert!(!bag.sealed.windows(32).any(|b| b == secret));
    let give = signed(bag.word.clone(), &w.buyer);
    let give = Word::from_bytes(&give.to_bytes().unwrap(), Says::Give).unwrap();
    let me = &next.account;
    let (came, beside) = new
        .take_bag(me, NAME, &bring, &give, &bag.sealed)
        .await
        .unwrap();
    assert_eq!((came.len(), came[0].order, came[0].new), (1, order, true));
    assert_eq!(beside, b"{}");
    assert_eq!(new.bought(), w.old.bought());

    // It opens, also when the seller is gone and the hosts have forgotten the letters.
    for name in w.held.names() {
        if name.starts_with("a-") {
            w.held.remove(&name);
        }
    }
    assert!(new.open_bought(&order, item).await.unwrap() == w.work);
    // A second time changes nothing.
    let was: Vec<_> = keep.names().iter().map(|n| keep.get(n)).collect();
    let twice = new.take_bag(me, NAME, &bring, &give, &bag.sealed).await;
    assert!(!twice.unwrap().0[0].new);
    let is: Vec<_> = keep.names().iter().map(|n| keep.get(n)).collect();
    assert_eq!(was, is);
}

#[tokio::test]
async fn only_the_same_person_gets_a_bag_or_fills_one() {
    let w = World::new(2).await;
    let (order, _) = w.buy().await;
    let (new, keep) = w.phone(3);
    let stranger = w.chain.member(8, true);
    let me = &w.buyer;

    // Somebody else asks; or in the name of the person; or changed something.
    let (_, word) = ask(&new, &stranger);
    let person = Fault::OtherPurchase("person");
    assert_eq!(w.give(&word, &[order]).await.unwrap_err(), person);
    let (_, mut word) = ask(&new, &stranger);
    word.account = me.account;
    let word = signed(word, &stranger);
    let no = w.give(&word, &[order]).await.unwrap_err();
    assert_eq!(no, Fault::KeyNotOnAccount);
    let (bring, good) = ask(&new, me);
    let mut other = good.clone();
    other.box_key = capita_chat::seal::BoxKey::generate().unwrap().public();
    let no = w.give(&other, &[order]).await.unwrap_err();
    assert_eq!(no, Fault::BadSignature);
    other = good.clone();
    other.proof = None;
    let no = w.give(&other, &[order]).await.unwrap_err();
    assert_eq!(no, Fault::BadSignature);
    // Signed for another hand-over, or for another purpose.
    let one = [order];
    let elsewhere = w.old.give(&me.account, me.device(), "ff", &good, &one, b"");
    let malformed = Fault::Malformed("word");
    assert_eq!(elsewhere.await.unwrap_err(), malformed);
    let mut again = good.clone();
    again.says = Says::Again;
    assert_eq!(w.give(&again, &[order]).await.unwrap_err(), malformed);
    // The ledger is not there: no.
    w.chain
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(w.give(&good, &[order]).await.unwrap_err(), Fault::NotNow);
    w.chain
        .down
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // Nothing to give.
    let none = w.give(&good, &[[9; 32]]).await.unwrap_err();
    assert_eq!(none, Fault::Gone);

    let bag = w.give(&good, &[order]).await.unwrap();
    let account = &me.account;
    let take = |bring, word, sealed| new.take_bag(account, NAME, bring, word, sealed);
    let give = signed(bag.word.clone(), me);
    // Changed on its way; for another question; signed by a stranger.
    let mut spoilt = bag.sealed.clone();
    *spoilt.last_mut().unwrap() ^= 1;
    let no = take(&bring, &give, &spoilt[..]).await.unwrap_err();
    assert_eq!(no, malformed);
    let (another, _) = ask(&new, me);
    let no = take(&another, &give, &bag.sealed[..]).await.unwrap_err();
    assert_eq!(no, malformed);
    let mut theirs = bag.word.clone();
    (theirs.account, theirs.signer) = (stranger.account, stranger.device());
    let theirs = signed(theirs, &stranger);
    let no = take(&bring, &theirs, &bag.sealed[..]).await.unwrap_err();
    assert_eq!(no, person);
    assert!(new.bought().is_empty() && keep.names().iter().all(|n| !n.starts_with("b-")));
    assert_eq!(
        take(&bring, &give, &bag.sealed[..]).await.unwrap().0.len(),
        1
    );
}

#[tokio::test]
async fn purchases_of_others_and_other_numbers_do_not_come_along() {
    let w = World::new(3).await;
    let (order, _) = w.buy().await;
    let (new, keep) = w.phone(3);
    let me = &w.buyer;
    let name = format!("b-{}", hex(&order));
    let real = w.had.get(&name).unwrap();
    // The buyer (after version and secret) is another person.
    let stranger = w.chain.member(8, true);
    let mut theirs = real.clone();
    theirs[33..65].copy_from_slice(&stranger.account);
    w.had.put(&name, &theirs).unwrap();
    let (bring, word) = ask(&new, me);
    let bag = w.give(&word, &[order]).await.unwrap();
    let give = signed(bag.word.clone(), me);
    let took = new.take_bag(&me.account, NAME, &bring, &give, &bag.sealed);
    assert!(took.await.unwrap().0.is_empty() && new.bought().is_empty());

    // This phone has another purchase under the number: it stays.
    w.had.put(&name, &real).unwrap();
    // (The price stands after version, secret, buyer, seller, work and order.)
    let mut mine = real.clone();
    mine[161] ^= 1;
    keep.put(&name, &mine).unwrap();
    let (bring, word) = ask(&new, me);
    let bag = w.give(&word, &[order]).await.unwrap();
    let give = signed(bag.word.clone(), me);
    let took = new.take_bag(&me.account, NAME, &bring, &give, &bag.sealed);
    assert!(took.await.unwrap().0.is_empty());
    assert_eq!(keep.get(&name), Some(mine));
}

/// Signs the question on a phone and gives it to the hosts.
async fn question(w: &World, phone: &P, who: &Member, order: &[u8; 32]) -> Result<(), String> {
    let (secret, word) = phone.ask_again(&who.account, who.device()).unwrap();
    let proof = who.sign(&word.challenge(&AUDIENCE).unwrap());
    let asked = phone.asked_again(&who.account, &secret, word, proof);
    asked.await.map_err(|e| e.to_string())?;
    let put = phone.put_again(&who.account, &w.seller.account, order);
    let done = put.await.unwrap();
    done[0].1.clone().map_err(|e| e.to_string())
}

#[tokio::test]
async fn a_lost_phones_purchase_is_asked_for_again() {
    let w = World::new(4).await;
    let (order, mut sale) = w.buy().await;
    let (seller, item) = (&w.seller.account, &w.offer.id);
    let next = w.moved(3);
    let (new, _) = w.phone(3);
    new.sync().await;
    let me = &next.account;
    let gone = new.take_again(me, seller, &order).await.unwrap_err();
    assert_eq!(gone, Fault::Gone);
    question(&w, &new, &next, &order).await.unwrap();
    assert_eq!(new.take_again(me, seller, &order).await, Ok(None));

    // Not sent yet: as with the first answer, nothing goes out; then it does, once.
    sale.stage = Stage::Waiting;
    w.chain.buy(7, &sale);
    assert_eq!(w.sells.answer_again(seller).await, Ok(0));
    sale.stage = Stage::Accepted;
    w.chain.buy(7, &sale);
    assert_eq!(w.sells.answer_again(seller).await, Ok(1));
    assert_eq!(w.sells.answer_again(seller).await, Ok(0));

    let at = new.take_again(me, seller, &order).await.unwrap();
    assert_eq!(at, Some(NOW - 50));
    let bought = &new.bought()[0];
    assert_eq!(bought.buyer, w.buyer.account);
    assert_eq!(
        (&*bought.offer.title, bought.offer.work),
        ("Winterlied", w.offer.work)
    );
    assert_eq!(new.stands(&order).await.unwrap().1.stage, Stage::Accepted);
    assert!(new.open_bought(&order, item).await.unwrap() == w.work);
    // What is for the phone alone is no answer to read; nothing to deliver.
    let answers = new.answers(&order).await.unwrap();
    assert!(answers.iter().all(|a| a.about == About::Key) && !answers.is_empty());
    assert_eq!(new.deliver(&order).await.unwrap_err(), Fault::Gone);
    // The first phone cannot read what went to the new one.
    assert!(w.old.answers(&order).await.unwrap().is_empty());

    // And on from there by hand, to a third one.
    let (third, _) = w.phone(5);
    let (bring, word) = ask(&third, &next);
    let bag = new
        .give(me, next.device(), NAME, &word, &[order], b"")
        .await
        .unwrap();
    let give = signed(bag.word.clone(), &next);
    let took = third.take_bag(me, NAME, &bring, &give, &bag.sealed).await;
    assert_eq!(took.unwrap().0.len(), 1);
    assert!(third.open_bought(&order, item).await.unwrap() == w.work);

    // The ledger forgets the sale: so do the hosts, and then the seller's phone.
    let held = |c: &str| w.held.names().iter().filter(|n| n.starts_with(c)).count();
    assert_eq!(held("q-"), 1);
    w.chain.forget(7, &sale);
    w.host.tend().await;
    assert_eq!(held("q-") + held("a-") + held("l-"), 0);
    let (late, _) = w.phone(6);
    assert!(question(&w, &late, &next, &order)
        .await
        .unwrap_err()
        .contains("not"));
}

#[tokio::test]
async fn no_host_and_no_seller_answers_a_stranger() {
    let w = World::new(5).await;
    let (order, sale) = w.buy().await;
    let seller = &w.seller.account;
    let stranger = w.chain.member(8, true);
    let (theirs, _) = w.phone(8);
    let refused = question(&w, &theirs, &stranger, &order).await.unwrap_err();
    assert!(refused.contains("person"), "{refused}");
    assert_eq!(
        theirs.take_again(&stranger.account, seller, &order).await,
        Err(Fault::OtherPurchase("person"))
    );

    // A host that lets it through: the seller's phone asks the ledger itself.
    let (_, word) = theirs
        .ask_again(&stranger.account, stranger.device())
        .unwrap();
    let mut own = word.clone();
    own.account = w.buyer.account;
    for word in [signed(word, &stranger), signed(own, &stranger)] {
        let again = Again {
            seller: *seller,
            order,
            word,
        };
        let bytes = again.to_bytes().unwrap();
        w.held.put(&format!("q-{}", hex(&order)), &bytes).unwrap();
        // Started anew, the host finds it among what it keeps.
        let host = Host::new(w.held.clone(), rules(), AUDIENCE, w.chain.ledger(), 100);
        let t = w.net.transport([101; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), Arc::new(host)));
        let (_, keep) = w.phone(9);
        let at = vec![t.hop()];
        let sells = Phone::new(
            w.net.transport([1; 32]),
            at,
            keep,
            rules(),
            AUDIENCE,
            w.chain.ledger(),
        );
        let asks = Asking::from(&w.net.transport([7; 32]), &t.hop())
            .await
            .unwrap();
        assert_eq!(asks.agains(seller, [0; 32]).await.unwrap().len(), 1);
        assert_eq!(sells.answer_again(seller).await, Ok(0));
        assert!(asks.answers(&order).await.unwrap().is_empty());
    }

    // Given back: nobody is asked, and nothing is taken.
    w.held.remove(&format!("q-{}", hex(&order)));
    let (new, _) = w.phone(3);
    let back = Purchase {
        stage: Stage::Refunded,
        ..sale
    };
    w.chain.buy(7, &back);
    let no = question(&w, &new, &w.buyer, &order).await.unwrap_err();
    assert!(no.contains("stage"), "{no}");
}

#[tokio::test]
async fn hosts_keep_the_newest_question_and_the_seller_cannot_pass_another_work() {
    let w = World::new(6).await;
    let (order, _) = w.buy().await;
    let (seller, me) = (&w.seller.account, &w.buyer);
    let (new, _) = w.phone(3);
    new.sync().await;
    question(&w, &new, me, &order).await.unwrap();
    // The same again is fine; an older one of another phone is not.
    let put = new.put_again(&me.account, seller, &order).await.unwrap();
    assert!(put[0].1.is_ok());
    let at = |now: u64| w.chain.now.store(now, std::sync::atomic::Ordering::SeqCst);
    at(NOW - 5);
    let (older, _) = w.phone(4);
    let late = question(&w, &older, me, &order).await.unwrap_err();
    assert!(!late.is_empty());
    // A clock far ahead would keep every other phone out.
    at(NOW + 1000);
    let (fast, _) = w.phone(5);
    let (secret, word) = fast.ask_again(&me.account, me.device()).unwrap();
    let proof = me.sign(&word.challenge(&AUDIENCE).unwrap());
    at(NOW);
    fast.asked_again(&me.account, &secret, word, proof)
        .await
        .unwrap();
    let ahead = fast.put_again(&me.account, seller, &order).await.unwrap();
    assert!(ahead[0].1.is_err());

    // The seller's phone says something else was bought.
    let bytes = w.held.get(&format!("q-{}", hex(&order))).unwrap();
    let again = Again::from_bytes(&bytes).unwrap();
    let mut other = w.offer.clone();
    other.id = [4; 32];
    let mut package = w.offer.clone();
    package.work = None;
    package.parts = vec![[4; 32], [5; 32]];
    let desk = w.stock.get(&format!("d-{}", hex(seller))).unwrap();
    let desk = blake2_256(&[b"capita/market-desk/answer/v1", &desk[..]].concat());
    let desk = ed25519_dalek::SigningKey::from_bytes(&desk);
    let host = Asking::from(&w.net.transport([7; 32]), &w.hop)
        .await
        .unwrap();
    let say = |offer: &Offer| {
        let reply = Reply {
            about: About::Offer,
            at: NOW,
            text: offer_text(offer).unwrap(),
        };
        let to = &again.word.box_key;
        let answer = Answer::write(&desk, &AUDIENCE, *seller, order, to, &reply);
        answer.unwrap().to_bytes().unwrap()
    };
    for offer in [other, package] {
        host.put_answer(&say(&offer)).await.unwrap();
        assert_eq!(new.take_again(&me.account, seller, &order).await, Ok(None));
    }
    host.put_answer(&say(&w.offer)).await.unwrap();
    let true_one = new.take_again(&me.account, seller, &order).await;
    assert_eq!(true_one, Ok(Some(NOW - 50)));
}

/// A host that puts false questions before the true one keeps nobody from an
/// answer; and the old phone may still turn up afterwards.
#[tokio::test]
async fn a_false_question_does_not_stand_before_the_true_one() {
    let w = World::new(9).await;
    let (order, _) = w.buy().await;
    let (seller, me) = (&w.seller.account, &w.buyer);
    let (new, keep) = w.phone(3);
    new.sync().await;
    question(&w, &new, me, &order).await.unwrap();

    let stranger = w.chain.member(8, true);
    let (theirs, _) = w.phone(8);
    let (_, mut word) = theirs.ask_again(&me.account, stranger.device()).unwrap();
    word.at = NOW + 500;
    let lie = |word: Word| {
        let again = Again {
            seller: *seller,
            order,
            word: signed(word, &stranger),
        };
        again.to_bytes().unwrap()
    };
    let (_, held) = w.phone(9);
    let name = format!("q-{}", hex(&order));
    let mut hops = Vec::new();
    for (n, at) in [(102, NOW + 500), (103, u64::MAX)] {
        word.at = at;
        held.put(&name, &lie(word.clone())).unwrap();
        let host = Host::new(held.clone(), rules(), AUDIENCE, w.chain.ledger(), 100);
        let t = w.net.transport([n; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), Arc::new(host)));
        hops.push(t.hop());
        let asks = Asking::from(&w.net.transport([7; 32]), &t.hop()).await;
        assert_eq!(
            asks.unwrap().agains(seller, [0; 32]).await.unwrap().len(),
            1
        );
    }
    hops.push(w.hop.clone());
    let sells = Phone::new(
        w.net.transport([1; 32]),
        hops,
        w.stock.clone(),
        rules(),
        AUDIENCE,
        w.chain.ledger(),
    );
    assert_eq!(sells.answer_again(seller).await, Ok(1));
    assert_eq!(sells.answer_again(seller).await, Ok(0));
    let took = new.take_again(&me.account, seller, &order).await;
    assert_eq!(took, Ok(Some(NOW - 50)));

    // The old phone's keys are added, though its secret is another one.
    let keys = format!("g-{}", hex(&order));
    new.take_keys(&order).await.unwrap();
    w.had.put(&keys, &keep.get(&keys).unwrap()).unwrap();
    keep.remove(&keys);
    let was = keep.get(&format!("b-{}", hex(&order)));
    let ((bring, word), orders) = (ask(&new, me), [order]);
    let bag = w
        .old
        .give(&me.account, me.device(), NAME, &word, &orders, b"");
    let bag = bag.await.unwrap();
    let give = signed(bag.word.clone(), me);
    let took = new.take_bag(&me.account, NAME, &bring, &give, &bag.sealed);
    let (came, _) = took.await.unwrap();
    assert_eq!((came.len(), came[0].new), (1, false));
    assert!(keep.has(&keys));
    assert_eq!(keep.get(&format!("b-{}", hex(&order))), was);
}

#[tokio::test]
async fn a_seller_with_many_questions_reads_them_all() {
    let w = World::new(10).await;
    let (_, sale) = w.buy().await;
    let (seller, me) = (&w.seller.account, &w.buyer);
    let (new, _) = w.phone(3);
    let (_, word) = new.ask_again(&me.account, me.device()).unwrap();
    let word = signed(word, me);
    let (_, held) = w.phone(9);
    let _ = sale;
    for n in 0..1_300u32 {
        let mut order = [0; 32];
        order[..4].copy_from_slice(&n.wrapping_mul(0x9e37_79b9).to_be_bytes());
        let again = Again {
            seller: *seller,
            order,
            word: word.clone(),
        };
        let bytes = again.to_bytes().unwrap();
        held.put(&format!("q-{}", hex(&order)), &bytes).unwrap();
    }
    let host = Host::new(held, rules(), AUDIENCE, w.chain.ledger(), 5_000);
    let t = w.net.transport([102; 32]);
    tokio::spawn(capita_market::net::serve(t.clone(), Arc::new(host)));
    let asks = Asking::from(&w.net.transport([7; 32]), &t.hop()).await;
    let asks = asks.unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for from in [0u8, 0x80, 0xff] {
        let some = asks.agains(seller, [from; 32]).await.unwrap();
        let orders: std::collections::BTreeSet<_> = some.iter().map(|a| a.order).collect();
        assert!(orders.len() == some.len() && some.len() >= 1_000);
        seen.extend(orders);
    }
    assert_eq!(seen.len(), 1_300);
}

#[test]
fn an_offer_goes_into_an_answer_in_short() {
    let mut o = song([1; 32]);
    o.text = "ä".repeat(4000);
    o.photos = vec![photo_of(&photo(1)), photo_of(&photo(2))];
    let short = offer_of(&offer_text(&o).unwrap()).unwrap();
    assert_eq!(short.text.chars().count(), 200);
    assert_eq!(
        (short.id, &short.title, short.photos.len()),
        (o.id, &o.title, 1)
    );
    for bad in ["", "0", "zz", "ää", "00"] {
        assert!(offer_of(bad).is_err());
    }
}

#[test]
fn hostile_words_and_questions() {
    use capita_hostile::{feed, rounds};
    let chain = Chain::new();
    let me = chain.member(1, true);
    let word = |says| {
        let word = Word {
            says,
            account: me.account,
            signer: me.device(),
            at: NOW,
            box_key: [5; 32],
            about: [6; 32],
            proof: None,
        };
        assert_eq!(word.to_bytes(), Err(Fault::BadSignature));
        signed(word, &me)
    };
    for says in [Says::Bring, Says::Give, Says::Again] {
        let good = word(says);
        let bytes = good.to_bytes().unwrap();
        assert_eq!(Word::from_bytes(&bytes, says), Ok(good));
        feed("own word", &[bytes], rounds(20_000), |b| {
            if let Ok(w) = Word::from_bytes(b, says) {
                assert_eq!(w.to_bytes().unwrap(), b);
            }
        });
    }
    let again = Again {
        seller: [1; 32],
        order: [2; 32],
        word: word(Says::Again),
    };
    let bytes = again.to_bytes().unwrap();
    assert_eq!(Again::from_bytes(&bytes), Ok(again));
    feed("question for a key", &[bytes], rounds(20_000), |b| {
        let _ = Again::from_bytes(b);
    });
}

/// The same as text, as the app calls it.
#[tokio::test]
async fn both_ways_through_the_door() {
    let w = World::new(7).await;
    let (order, _) = w.buy().await;
    w.sells.send_key(&w.seller.account, &order).await.unwrap();
    let me = &w.buyer;
    let (account, key) = (hex(&me.account), me.device().encode());
    let door = |t: u8, keep: &Arc<MemoryKeep>| {
        let (t, at) = (w.net.transport([t; 32]), vec![w.hop.clone()]);
        Door::new(t, at, keep.clone(), rules(), AUDIENCE, w.chain.ledger())
    };
    let sign = |c: &[u8]| me.sign(c.try_into().unwrap()).encode();
    let (old, new) = (door(2, &w.had), door(3, &Arc::default()));
    assert!(new.brought(&[]).is_err() && old.given(&[]).is_err());
    let challenge = new.bring(&account, &key, NAME).unwrap();
    let asked = new.brought(&sign(&challenge)).unwrap();
    let orders = format!("[\"{}\"]", hex(&order));
    let given = old
        .give_bag(&account, &key, NAME, &asked, &orders, "{\"a\":1}")
        .await
        .unwrap();
    let given: serde_json::Value = serde_json::from_str(&given).unwrap();
    assert_eq!((&given["count"], &given["left"]), (&1.into(), &0.into()));
    let text = given["challenge"].as_str().unwrap();
    let challenge: [u8; 32] = capita_chat_net::content::unhex(text).unwrap();
    let bag = old.given(&sign(&challenge)).unwrap();
    assert!(new.take_bag(&account, &bag[..40]).await.is_err());
    let came = new.take_bag(&account, &bag).await.unwrap();
    let came: serde_json::Value = serde_json::from_str(&came).unwrap();
    assert_eq!(came["beside"], "{\"a\":1}");
    assert_eq!(came["came"][0]["order"], hex(&order));
    let item = hex(&w.offer.id);
    assert!(new.open_bought(&hex(&order), &item).await.unwrap() == w.work);
    assert!(new.keys_of(&hex(&order)).unwrap().contains(&item));

    let third = door(4, &Arc::default());
    let seller = hex(&w.seller.account);
    let challenge = third.ask_again(&account, &key).unwrap();
    let asked = third.asked_again(&account, &sign(&challenge)).await;
    assert_eq!(asked, Ok(()));
    third.sync().await;
    let put = third.put_again(&account, &seller, &hex(&order)).await;
    assert!(!put.unwrap().contains("code"));
    let none = third.take_again(&account, &seller, &hex(&order)).await;
    assert_eq!(none.unwrap(), "null");
    let sells = Phone::answer_again(&w.sells, &w.seller.account).await;
    assert_eq!(sells, Ok(1));
    let at = third.take_again(&account, &seller, &hex(&order)).await;
    assert_eq!(at.unwrap(), (NOW - 50).to_string());
    assert!(third.open_bought(&hex(&order), &item).await.unwrap() == w.work);
}

/// After a move to a new phone the old account keeps its key on the ledger:
/// whoever has the old phone gets nothing that was bought since.
#[tokio::test]
async fn a_stolen_phone_asks_in_vain() {
    let w = World::new(8).await;
    let (order, _) = w.buy().await;
    let (thief, _) = w.phone(3);
    let next = w.moved(3);
    let (_, word) = ask(&thief, &w.buyer);
    w.chain.status(&w.buyer.account, AccountStatus::Closed);
    let me = &next.account;
    let theirs = w
        .old
        .give(me, next.device(), NAME, &word, &[order], b"")
        .await;
    assert_eq!(theirs.unwrap_err(), Fault::KeyNotOnAccount);
    let refused = question(&w, &thief, &w.buyer, &order).await.unwrap_err();
    assert_eq!(refused, Fault::KeyNotOnAccount.to_string());
    // The old phone may still give to the new one.
    let (new, _) = w.phone(4);
    let (bring, word) = ask(&new, &next);
    let bag = w.give(&word, &[order]).await.unwrap();
    let give = signed(bag.word.clone(), &w.buyer);
    let came = new.take_bag(me, NAME, &bring, &give, &bag.sealed).await;
    assert_eq!(came.unwrap().0.len(), 1);
    // A key that was removed a moment ago counts no more, although this
    // phone read the account just before.
    let keys: Vec<capita_keys::types::DeviceKey> = vec![w.seller.device()];
    let at = entry("Keys", "Keys", &next.account);
    w.chain.put(at, keys.encode());
    let (_, word) = ask(&new, &next);
    let no = w.give(&word, &[order]).await.unwrap_err();
    assert_eq!(no, Fault::KeyNotOnAccount);
}
