// SPDX-License-Identifier: AGPL-3.0-only
//! Listening tickets (ADR 0154): a time of listening to one seller's songs,
//! in copies of lesser quality; and the ticket's price that comes off one
//! purchase, once.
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
use std::sync::atomic::Ordering;
use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::files::fetch::{fetch, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::locked::FileKey;
use capita_chat_net::files::serve::{serve, Limits};
use capita_chat_net::files::store::{FileStore as _, MemoryFiles};
use capita_chat_net::files::PIECE;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::Transport as _;
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_core::types::{AccountId, Amount, Timestamp};
use capita_keys::encoding::sha256;
use capita_market::banned::Reason;
use capita_market::catalog::{FolderKeep, Keep as _, MemoryKeep};
use capita_market::files::FileGate;
use capita_market::net::MarketError;
use capita_market::notice::Notice;
use capita_market::offer::{FileRef, Kind, Offer};
use capita_market::order::{kept_order, keys_of, less, About, Reply, WorkKey};
use capita_market::phone::{Choice, Payment, Phone};
use capita_market::search::Query;
use capita_market::ticket::{Copy, Ear, Ring};
use capita_market::Fault;
use common::*;

type P = Phone<MemoryTransport, MemoryKeep>;
const DAY: u64 = 86_400;
/// Older than the hold on a new work.
const LONG_AGO: u64 = NOW - 20 * DAY;

struct Club {
    net: MemoryNet,
    hop: Hop,
    host: Arc<capita_market::net::Host<FolderKeep>>,
    files: Arc<FolderFiles>,
    gate: Arc<FileGate>,
    chain: Arc<Chain>,
    seller: Member,
    buyer: Member,
    sells: P,
    sold_keep: Arc<MemoryKeep>,
    buys: P,
    buys_keep: Arc<MemoryKeep>,
    bt: MemoryTransport,
    /// What is on sale, and the copy for listening.
    songs: Vec<(Vec<u8>, Vec<u8>)>,
    ticket: Offer,
    sales: std::sync::atomic::AtomicU64,
}

fn new_phone(net: &MemoryNet, chain: &Arc<Chain>, key: u8, hop: &Hop, keep: &Arc<MemoryKeep>) -> P {
    let t = net.transport([key; 32]);
    let hosts = vec![hop.clone()];
    Phone::new(t, hosts, keep.clone(), rules(), AUDIENCE, chain.ledger())
}

fn hour(id: u8) -> Offer {
    let mut o = song([id; 32]);
    (o.title, o.price, o.ticket) = ("Eine Stunde".into(), 10, Some(60));
    o
}

async fn publish(phone: &P, who: &Member, put: Vec<Offer>, end: &[[u8; 32]]) {
    let (shelf, offers) = phone.draft(who.account, who.device(), put, end).unwrap();
    let proof = who.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let done = phone.publish(shelf, &offers, &[], proof).await.unwrap();
    assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
}

fn code<T: core::fmt::Debug>(r: Result<T, MarketError>) -> Fault {
    match r.unwrap_err() {
        MarketError::Fault(f) => f,
        e => panic!("{e:?}"),
    }
}

impl Club {
    /// A host, and a seller with two songs, their copies and a ticket for an
    /// hour at 10 cents.
    async fn new(n: u8) -> Self {
        let (net, chain) = (MemoryNet::new(), Chain::new());
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tickets-{n}"));
        let _ = std::fs::remove_dir_all(&dir);
        let keep = Arc::new(FolderKeep::open(dir.join("market")).unwrap());
        let host = capita_market::net::Host::new(keep, rules(), AUDIENCE, chain.ledger(), 100);
        let host = Arc::new(host);
        let files = Arc::new(FolderFiles::open(dir.join("files"), 1 << 30).unwrap());
        let gate = FileGate::new(files.clone(), Some(host.clone()), BTreeSet::new());
        let gate = Arc::new(gate);
        let t = net.transport([101; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), host.clone()));
        let hop = t.hop();
        tokio::spawn(serve(t, files.clone(), gate.clone(), Limits::default()));
        let (seller, buyer) = (chain.member(1, true), chain.member(2, false));
        let (sold_keep, buys_keep) = (Arc::<MemoryKeep>::default(), Arc::<MemoryKeep>::default());
        let sells = new_phone(&net, &chain, 1, &hop, &sold_keep);
        let buys = new_phone(&net, &chain, 2, &hop, &buys_keep);
        let bt = net.transport([3; 32]);
        let mut club = Self {
            net,
            hop,
            host,
            files,
            gate,
            chain,
            seller,
            buyer,
            sells,
            sold_keep,
            buys,
            buys_keep,
            bt,
            songs: vec![],
            ticket: hour(200),
            sales: 1.into(),
        };
        for n in 1..=2 {
            club.sing(n, LONG_AGO).await;
        }
        publish(&club.sells, &club.seller, vec![hour(200)], &[]).await;
        club.ticket = club.own(&[200; 32]);
        club.ring().await;
        club.buys.sync().await;
        club
    }

    fn own(&self, id: &[u8; 32]) -> Offer {
        let own = self.sells.catalog().own(&self.seller.account);
        own.iter().find(|o| o.id == *id).unwrap().as_ref().clone()
    }

    async fn ring(&self) {
        let done = self.sells.give_rings(&self.seller.account).await.unwrap();
        assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
    }

    /// Another song with its copy; both at the host.
    async fn sing(&mut self, n: u8, since: u64) -> Offer {
        let work = vec![n; 3 * PIECE + usize::from(n)];
        let copy = vec![n + 100; PIECE + 50 + usize::from(n)];
        let (item, heard) = (sha256(&work), sha256(&copy));
        self.chain.register_at(item, self.seller.account, since);
        let mut o = song(item);
        (o.title, o.price) = (format!("Lied {n}"), 50);
        o.work = Some(self.sells.lock_work(&item, &work, None).unwrap().file);
        o.listen = Some(self.sells.lock_work(&heard, &copy, None).unwrap().file);
        publish(&self.sells, &self.seller, vec![o.clone()], &[]).await;
        self.sells.give_work(&item, &work, None).await.unwrap();
        self.sells.give_work(&heard, &copy, None).await.unwrap();
        self.songs.push((work, copy));
        o
    }

    fn item(&self, n: usize) -> [u8; 32] {
        sha256(&self.songs[n].0)
    }

    async fn order(&self, id: &[u8; 32], ticket: Option<[u8; 32]>) -> Result<Payment, Fault> {
        self.buys.sync().await;
        let all = self.buys.find(&Query::default());
        let hash = all
            .iter()
            .find(|f| f.offer.id == *id)
            .ok_or(Fault::Gone)?
            .hash;
        let choice = Choice {
            delivery: Delivery::Digital,
            country: None,
            address: String::new(),
            note: String::new(),
            buyer: self.buyer.account,
            ticket,
        };
        self.buys.order(&self.seller.account, &hash, choice).await
    }

    fn sale(&self, p: &Payment, stage: Stage) -> Purchase {
        Purchase {
            buyer: AccountId(self.buyer.account),
            seller: AccountId(p.seller),
            item: p.item,
            order: p.order,
            amount: Amount::from_cents(p.amount),
            delivery: p.delivery,
            stage,
            blame: Blame::None,
            bought: Timestamp::from_secs(self.chain.now.load(Ordering::SeqCst)),
            due: Timestamp::from_secs(NOW + 100),
        }
    }

    /// On the ledger; answers the number.
    fn pays(&self, p: &Payment, stage: Stage) -> u64 {
        let n = self.sales.fetch_add(1, Ordering::SeqCst);
        let sale = self.sale(p, stage);
        self.chain.buy(n, &sale);
        // As the ledger does it: the number of an order that was given back
        // is free.
        if stage == Stage::Refunded {
            self.chain.forget(n, &sale);
        }
        n
    }

    /// A ticket that was bought, and the key sent.
    async fn listener(&self) -> [u8; 32] {
        let p = self.order(&self.ticket.id, None).await.unwrap();
        self.pays(&p, Stage::Sent);
        self.buys.deliver(&p.order).await.unwrap();
        self.sells
            .send_key(&self.seller.account, &p.order)
            .await
            .unwrap();
        p.order
    }

    /// The same, and the buyer said it is fine.
    async fn settled(&self) -> ([u8; 32], Purchase) {
        let p = self.order(&self.ticket.id, None).await.unwrap();
        self.pays(&p, Stage::Paid);
        self.buys.deliver(&p.order).await.unwrap();
        (p.order, self.sale(&p, Stage::Paid))
    }

    async fn fits(&self, order: &[u8; 32]) -> Result<(), Fault> {
        self.sells.ordered(&self.seller.account, order).await?.fits
    }

    fn later(&self, secs: u64) {
        self.chain.now.fetch_add(secs, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn an_hour_of_listening_opens_the_copies_and_nothing_on_sale() {
    let c = Club::new(1).await;
    let order = c.order(&c.ticket.id, None).await.unwrap().order;
    // Not paid, not answered: nothing opens.
    assert_eq!(code(c.buys.listening(&order).await), Fault::NotBought);
    let p = c.order(&c.ticket.id, None).await.unwrap();
    c.pays(&p, Stage::Waiting);
    c.buys.deliver(&p.order).await.unwrap();
    assert_eq!(
        code(c.buys.listening(&p.order).await),
        Fault::Ticket("waiting")
    );
    assert_eq!(
        code(c.buys.hear(&p.order, &c.item(0), 0, 1).await),
        Fault::Ticket("closed")
    );
    // The seller's phone sends the key of the ring once the ledger has it as sent.
    let me = &c.seller.account;
    assert_eq!(c.fits(&p.order).await, Ok(()));
    assert!(c.sells.send_key(me, &p.order).await.is_err());
    c.pays(&p, Stage::Sent);
    c.sells.send_key(me, &p.order).await.unwrap();

    let there = c.buys.listening(&p.order).await.unwrap();
    assert_eq!((there.left, there.begun), (3_600, false));
    let songs: BTreeSet<_> = there
        .songs
        .iter()
        .map(|s| (s.found.offer.id, s.pieces))
        .collect();
    assert_eq!(songs, BTreeSet::from([(c.item(0), 2), (c.item(1), 2)]));
    // Waiting costs nothing; the first song begins the time.
    c.later(5 * DAY);
    assert_eq!(c.buys.listening(&p.order).await.unwrap().left, 3_600);
    let first = c.buys.hear(&p.order, &c.item(0), 0, 1).await.unwrap();
    assert!(first == c.songs[0].1[..first.len()] && first.len() > PIECE / 2);
    let rest = c.buys.hear(&p.order, &c.item(0), 1, 9).await.unwrap();
    assert!([first, rest].concat() == c.songs[0].1);
    assert_eq!(
        code(c.buys.hear(&p.order, &c.item(0), 2, 1).await),
        Fault::Field("piece")
    );
    c.later(1_000);
    assert_eq!(c.buys.listening(&p.order).await.unwrap().left, 2_600);

    // What the listener has: keys of the copies, none of a work on sale.
    let answers = c.buys.answers(&p.order).await.unwrap();
    let ring_key = keys_of(&c.ticket, &answers[0].text).unwrap()[0].1.clone();
    let here = Arc::new(MemoryFiles::new(1 << 30));
    let fetched = |f: FileRef| {
        let (t, here, hop) = (&c.bt, &here, c.hop.clone());
        async move {
            fetch(t, &Wish::whole(f.id, f.bytes.into(), vec![hop]), here)
                .await
                .unwrap()
        }
    };
    fetched(ring_key.file).await;
    let piece = here.piece(&ring_key.file.id, 0).unwrap();
    let ring = Ring::from_bytes(&ring_key.key.open(0, &piece).unwrap()).unwrap();
    for n in 0..2 {
        let offer = c.own(&c.item(n));
        let key = ring.copy(&offer.id).unwrap();
        assert_eq!(Some(key.file), offer.listen);
        fetched(offer.work.unwrap()).await;
        let sold = here.piece(&offer.work.unwrap().id, 0).unwrap();
        assert!(key.key.open(0, &sold).is_err() && ring_key.key.open(0, &sold).is_err());
        assert_eq!(
            key.open(&offer, &*here, &mut std::io::sink()),
            Err(Fault::Field("work"))
        );
    }
}

#[tokio::test]
async fn the_time_runs_by_the_clock_and_never_back() {
    let c = Club::new(2).await;
    let order = c.listener().await;
    let left = || async { c.buys.listening(&order).await.unwrap().left };
    left().await;
    let (one, two) = (c.item(0), c.item(1));
    c.buys.hear(&order, &one, 0, 1).await.unwrap();
    c.later(3_000);
    c.buys.hear(&order, &two, 0, 1).await.unwrap();
    assert_eq!(left().await, 600);
    // The clock is put back: not a second more.
    c.chain.now.fetch_sub(2_000, Ordering::SeqCst);
    assert_eq!(left().await, 600);
    c.buys.hear(&order, &two, 0, 1).await.unwrap();
    assert_eq!(left().await, 600);
    // A phone that starts again goes on where it was.
    let again = new_phone(&c.net, &c.chain, 4, &c.hop, &c.buys_keep);
    c.later(400);
    assert_eq!(again.listening(&order).await.unwrap().left, 200);
    c.buys.hear(&order, &two, 0, 1).await.unwrap();
    // Over in the middle of a song: this one plays to its end, no other.
    c.later(201);
    assert_eq!(left().await, 0);
    c.buys.hear(&order, &two, 1, 1).await.unwrap();
    let over = Fault::Ticket("over");
    assert_eq!(code(c.buys.hear(&order, &one, 0, 1).await), over);
    assert_eq!(code(c.buys.hear(&order, &one, 1, 1).await), over);
    assert_eq!(code(c.buys.hear(&order, &two, 0, 1).await), over);
    // Not for ever.
    c.later(900);
    assert_eq!(code(c.buys.hear(&order, &two, 1, 1).await), over);
}

#[tokio::test]
async fn what_was_ended_taken_down_held_or_is_new_does_not_play() {
    let mut c = Club::new(3).await;
    let order = c.listener().await;
    let songs = |l: capita_market::phone::Listening| l.songs.len();
    assert_eq!(songs(c.buys.listening(&order).await.unwrap()), 2);
    // A song that came later: the old ring does not have it.
    let third = c.sing(3, LONG_AGO).await;
    c.ring().await;
    assert_ne!(c.own(&c.ticket.id).work, c.ticket.work);
    c.buys.sync().await;
    assert_eq!(songs(c.buys.listening(&order).await.unwrap()), 2);
    assert_eq!(
        code(c.buys.hear(&order, &third.id, 0, 1).await),
        Fault::Gone
    );
    // A ticket bought now has it. The one sold before still opens its ring.
    c.ticket = c.own(&c.ticket.id);
    let newer = c.listener().await;
    assert_eq!(songs(c.buys.listening(&newer).await.unwrap()), 3);
    c.buys.hear(&newer, &third.id, 0, 1).await.unwrap();
    c.sells.send_key(&c.seller.account, &order).await.unwrap();

    // Found to be somebody else's, or disputed: the ledger is asked.
    c.chain.register_at(c.item(1), [66; 32], LONG_AGO);
    assert_eq!(
        code(c.buys.hear(&newer, &c.item(1), 0, 1).await),
        Fault::NotRegistered
    );
    // A yes counts for ten minutes, not longer.
    c.chain.register_at(third.id, [66; 32], LONG_AGO);
    c.buys.hear(&newer, &third.id, 1, 1).await.unwrap();
    c.later(601);
    assert_eq!(
        code(c.buys.hear(&newer, &third.id, 0, 1).await),
        Fault::NotRegistered
    );
    // Registered yesterday: somebody may still object.
    let fresh = c.sing(4, NOW - DAY).await;
    c.ring().await;
    c.ticket = c.own(&c.ticket.id);
    let last = c.listener().await;
    c.buys.listening(&last).await.unwrap();
    assert_eq!(
        code(c.buys.hear(&last, &fresh.id, 0, 1).await),
        Fault::Ticket("new")
    );
    assert_eq!(
        c.buys.listening(&last).await.unwrap().left,
        3_600,
        "it did not begin"
    );

    // Taken down by the team: gone from the ticket and from the host.
    let at = (c.seller.account, c.item(0));
    let note = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Copies, NOW);
    let copy = c.own(&c.item(0)).listen.unwrap();
    c.host.catalog().note(note, NOW).unwrap();
    c.gate.tidy();
    assert!(c.files.held(&copy.id).is_none());
    c.buys.sync().await;
    assert_eq!(
        code(c.buys.hear(&newer, &c.item(0), 0, 1).await),
        Fault::Gone
    );
    // Ended by the seller: the same.
    publish(&c.sells, &c.seller, vec![], &[c.item(1)]).await;
    c.buys.sync().await;
    let left = c.buys.listening(&newer).await.unwrap();
    assert!(
        left.songs.iter().all(|s| s.found.offer.id == third.id),
        "{left:?}"
    );
}

#[tokio::test]
async fn a_ticket_given_back_is_over() {
    let c = Club::new(4).await;
    let p = c.order(&c.ticket.id, None).await.unwrap();
    c.pays(&p, Stage::Sent);
    c.buys.deliver(&p.order).await.unwrap();
    c.sells.send_key(&c.seller.account, &p.order).await.unwrap();
    c.buys.listening(&p.order).await.unwrap();
    c.buys.hear(&p.order, &c.item(0), 0, 1).await.unwrap();
    c.pays(&p, Stage::Refunded);
    c.later(601);
    let no = Fault::Ticket("refunded");
    assert_eq!(code(c.buys.hear(&p.order, &c.item(0), 1, 1).await), no);
    assert_eq!(code(c.buys.listening(&p.order).await), no);
    // Nor does its price come off anything.
    let gone = Err(Fault::NotBought);
    assert_eq!(c.order(&c.item(0), Some(p.order)).await, gone);
}

#[tokio::test]
async fn a_ticket_stands_only_where_there_is_something_to_hear() {
    let mut c = Club::new(5).await;
    let me = c.seller.account;
    let draft = |put, end: &[[u8; 32]]| {
        let done = c.sells.draft(me, c.seller.device(), put, end);
        done.map(|(_, offers)| offers)
    };
    // The same songs: the same ring. A second ticket has one of its own.
    let work = |of: &[Offer], id| of.iter().find(|o| o.id == [id; 32]).unwrap().work;
    let two = draft(vec![hour(201)], &[]).unwrap();
    assert_eq!(work(&two, 200), c.ticket.work);
    assert!(work(&two, 201).is_some() && work(&two, 201) != c.ticket.work);
    assert_eq!(
        work(&draft(vec![hour(201)], &[]).unwrap(), 201),
        work(&two, 201)
    );
    // Without songs no ticket: old ones end, new ones are refused.
    let all = [c.item(0), c.item(1)];
    assert!(draft(vec![], &all).unwrap().is_empty());
    assert_eq!(draft(vec![hour(201)], &all), Err(Fault::Ticket("nothing")));
    assert_eq!(draft(vec![hour(201)], &[[201; 32]]).unwrap().len(), 3);
    // Too long, or none at all.
    let mut long = hour(201);
    long.ticket = Some(1_441);
    assert_eq!(draft(vec![long], &[]), Err(Fault::Field("ticket")));
    // Another phone of the seller has no key: the ring stays, a new song
    // does not come in, and this phone sends no key.
    let bare = Arc::<MemoryKeep>::default();
    let other = new_phone(&c.net, &c.chain, 5, &c.hop, &bare);
    other.sync().await;
    let (_, there) = other.draft(me, c.seller.device(), vec![], &[]).unwrap();
    assert_eq!(work(&there, 200), c.ticket.work);
    let new = other.draft(me, c.seller.device(), vec![hour(201)], &[]);
    assert_eq!(new.unwrap_err(), Fault::Ticket("no-key"));
    assert_eq!(
        other.give_rings(&me).await.unwrap_err(),
        Fault::Ticket("no-key")
    );
    assert_eq!(other.keys_for(&me, &c.ticket), Err(Fault::Gone));

    // All songs too new: nobody pays for silence.
    for n in 0..2 {
        c.chain.register_at(c.item(n), me, NOW - DAY);
    }
    let nothing = Err(Fault::Ticket("nothing"));
    assert_eq!(c.order(&c.ticket.id, None).await, nothing);
    c.sing(6, LONG_AGO).await;
    c.ring().await;
    c.ticket = c.own(&c.ticket.id);
    c.order(&c.ticket.id, None).await.unwrap();
}

#[tokio::test]
async fn only_who_has_shown_an_id_sells_tickets_and_under_no_works_name() {
    let c = Club::new(6).await;
    let ledger = c.chain.ledger();
    let who = |without_id| capita_market::chain::Seller {
        first: c.seller.account,
        without_id,
    };
    assert_eq!(ledger.work(&c.ticket, &who(false)).await, Ok(()));
    assert_eq!(
        ledger.work(&c.ticket, &who(true)).await,
        Err(Fault::MayNotSell)
    );
    // The name of a registered work, or of a package.
    let mut named = c.ticket.clone();
    named.id = c.item(0);
    let no = Err(Fault::NotRegistered);
    assert_eq!(ledger.work(&named, &who(false)).await, no);
    named.id = c.chain.pack(&[c.item(0), c.item(1)], c.seller.account);
    assert_eq!(ledger.work(&named, &who(false)).await, no);
}

#[tokio::test]
async fn keep_this_song_takes_the_ticket_off_once() {
    let c = Club::new(7).await;
    let (ticket, _) = c.settled().await;
    let p = c.order(&c.item(0), Some(ticket)).await.unwrap();
    assert_eq!(p.amount, 40);
    // Prepared once more: the same number, so the ledger cannot take both.
    let same = c.order(&c.item(0), Some(ticket)).await.unwrap();
    assert_eq!(same, p);
    // Another song meanwhile would forget this one: not while it may arrive.
    let pending = Err(Fault::Ticket("pending"));
    assert_eq!(c.order(&c.item(1), Some(ticket)).await, pending);
    c.pays(&p, Stage::Sent);
    c.buys.deliver(&p.order).await.unwrap();
    assert_eq!(c.fits(&p.order).await, Ok(()));
    c.sells.send_key(&c.seller.account, &p.order).await.unwrap();
    // Used.
    let used = Err(Fault::Ticket("used"));
    assert_eq!(c.order(&c.item(1), Some(ticket)).await, used);
    let asking = capita_market::net::Asking::from(&c.bt, &c.hop).await;
    let asking = asking.unwrap();
    let old = asking.letter(&p.order).await.unwrap().unwrap();
    let answered = c.buys.answers(&p.order).await.unwrap();
    assert_eq!(answered.len(), 1);
    // Given back, its number is free and the ticket counts again.
    c.pays(&p, Stage::Refunded);
    c.later(2 * 3_600);
    let next = c.order(&c.item(1), Some(ticket)).await.unwrap();
    assert!(next.order == p.order && next.amount == 40);
    c.pays(&next, Stage::Waiting);
    // Only the letter of the first one is there: this one's is to come.
    assert_eq!(c.fits(&next.order).await, Err(Fault::Gone));
    c.buys.deliver(&next.order).await.unwrap();
    assert_eq!(c.fits(&next.order).await, Ok(()));
    // Whoever kept the old letter cannot put it over the new one, and the
    // old answer is gone.
    let again = asking.put_letter(&old).await;
    let refused = matches!(&again, Err(MarketError::Refused { code, .. }) if code == "outdated");
    assert!(refused, "{again:?}");
    assert_eq!(c.fits(&next.order).await, Ok(()));
    assert_eq!(c.buys.answers(&next.order).await.unwrap(), vec![]);
    c.pays(&next, Stage::Sent);
    let me = &c.seller.account;
    c.sells.send_key(me, &next.order).await.unwrap();
    let answers = c.buys.answers(&next.order).await.unwrap();
    assert!(keys_of(&c.own(&c.item(1)), &answers[0].text).is_ok());
    assert_eq!(answers.len(), 1);
}

/// The same song again after a refund: the old letter fits in everything, but
/// it is not this purchase's. Phones' clocks count for nothing.
#[tokio::test]
async fn an_old_letter_for_the_same_song_is_not_taken() {
    let c = Club::new(18).await;
    let me = &c.seller.account;
    let (ticket, _) = c.settled().await;
    let p = c.order(&c.item(0), Some(ticket)).await.unwrap();
    c.pays(&p, Stage::Sent);
    c.buys.deliver(&p.order).await.unwrap();
    c.sells.send_key(me, &p.order).await.unwrap();
    let asking = capita_market::net::Asking::from(&c.bt, &c.hop).await;
    let asking = asking.unwrap();
    let old = asking.letter(&p.order).await.unwrap().unwrap();
    c.pays(&p, Stage::Refunded);
    c.later(60);
    let again = c.order(&c.item(0), Some(ticket)).await.unwrap();
    assert_eq!(again, p);
    c.pays(&again, Stage::Sent);
    // The host still has the first letter; brought again it is refused.
    assert_eq!(c.fits(&p.order).await, Err(Fault::Gone));
    assert!(c.sells.send_key(me, &p.order).await.is_err());
    assert!(asking.put_letter(&old).await.is_err());
    c.buys.deliver(&p.order).await.unwrap();
    assert!(c.buys.answers(&p.order).await.unwrap().is_empty());
    c.sells.send_key(me, &p.order).await.unwrap();
    assert_eq!(c.buys.answers(&p.order).await.unwrap().len(), 1);
    // Brought again by the buyer's phone: nothing is lost.
    c.buys.deliver(&p.order).await.unwrap();
    assert_eq!(c.buys.answers(&p.order).await.unwrap().len(), 1);
}

/// Asked before the ticket is confirmed: all that could be in the way is
/// said while the buyer can still complain, and nothing is kept.
#[tokio::test]
async fn keeping_is_tried_before_the_ticket_is_settled() {
    let c = Club::new(13).await;
    let open = c.listener().await;
    c.buys.sync().await;
    let all = c.buys.find(&Query::default());
    let hash = all.iter().find(|f| f.offer.id == c.item(0)).unwrap().hash;
    let choice = |delivery| Choice {
        delivery,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer: c.buyer.account,
        ticket: Some(open),
    };
    let me = c.seller.account;
    let tried = |d| c.buys.try_order(&me, &hash, choice(d));
    let before = c.buys_keep.names();
    assert_eq!(tried(Delivery::Digital).await, Ok(40));
    assert_eq!(c.buys_keep.names(), before);
    let open = Err(Fault::Ticket("open"));
    let bought = c.buys.order(&me, &hash, choice(Delivery::Digital)).await;
    assert_eq!(bought, open);
    // Off something that is sent by post it never comes.
    let none = Err(Fault::Ticket("none"));
    assert_eq!(tried(Delivery::Shipping).await, none);
    c.later(14 * DAY + 1);
    assert_eq!(tried(Delivery::Digital).await, Err(Fault::Ticket("late")));
}

/// One ticket taken down takes nothing from the other, and nobody pays for a
/// ticket whose keys are nowhere or whose songs are all gone.
#[tokio::test]
async fn a_ticket_nobody_can_use_is_not_sold() {
    let c = Club::new(14).await;
    let me = c.seller.account;
    publish(&c.sells, &c.seller, vec![hour(201)], &[]).await;
    // Its ring is at no host yet.
    let no_ring = Fault::Ticket("no-ring");
    assert_eq!(c.order(&[201; 32], None).await, Err(no_ring.clone()));
    c.ring().await;
    let p = c.order(&[201; 32], None).await.unwrap();
    c.pays(&p, Stage::Waiting);
    c.buys.deliver(&p.order).await.unwrap();
    assert_eq!(c.sells.can_send(&me, &p.order).await, Ok(true));
    let down = |id: [u8; 32]| {
        let note = Notice::sign(&guard(), &AUDIENCE, (me, id), true, Reason::Copies, NOW);
        c.host.catalog().note(note, NOW).unwrap();
        c.gate.tidy();
    };
    down([200; 32]);
    let ring = |id| c.own(&[id; 32]).work.unwrap().id;
    assert!(c.files.held(&ring(200)).is_none() && c.files.held(&ring(201)).is_some());
    c.order(&[201; 32], None).await.unwrap();
    // Songs taken down after the ring was made: it can still be brought,
    // whatever became of them.
    down(c.item(0));
    c.sells.sync().await;
    c.ring().await;
    c.order(&[201; 32], None).await.unwrap();
    down(c.item(1));
    assert_eq!(
        c.order(&[201; 32], None).await,
        Err(Fault::Ticket("nothing"))
    );
    // Taken down before the key went out: said before the sale is marked.
    down([201; 32]);
    assert_eq!(c.sells.can_send(&me, &p.order).await, Err(no_ring));
}

/// The ledger forgets a sale a month after its end. Time that was paid for
/// is there all the same.
#[tokio::test]
async fn time_left_outlives_the_ledgers_memory() {
    let c = Club::new(15).await;
    let order = c.listener().await;
    c.buys.listening(&order).await.unwrap();
    let at = capita_chat_net::live::entry2("Market", "Orders", &c.seller.account, &order);
    let forgotten = || c.chain.values.lock().unwrap().remove(&at);
    // So early the ledger cannot have forgotten it: it was given back.
    let number = forgotten().unwrap();
    let back = Fault::Ticket("refunded");
    assert_eq!(code(c.buys.listening(&order).await), back);
    c.chain.values.lock().unwrap().insert(at.clone(), number);
    c.buys.hear(&order, &c.item(0), 0, 1).await.unwrap();
    // Nor can it after two weeks: a complaint may take that long.
    c.later(15 * DAY);
    let number = forgotten().unwrap();
    assert_eq!(code(c.buys.listening(&order).await), back);
    c.chain.values.lock().unwrap().insert(at.clone(), number);
    c.later(16 * DAY);
    forgotten().unwrap();
    assert_eq!(c.buys.listening(&order).await.unwrap().left, 0);
    // Bought, fetched, never begun.
    let c = Club::new(16).await;
    let order = c.listener().await;
    c.buys.listening(&order).await.unwrap();
    c.later(31 * DAY);
    let at = capita_chat_net::live::entry2("Market", "Orders", &c.seller.account, &order);
    c.chain.values.lock().unwrap().remove(&at).unwrap();
    assert_eq!(c.buys.listening(&order).await.unwrap().left, 3_600);
    // Nor does a stranger end it who buys something under the free number.
    let theirs = Payment {
        seller: c.seller.account,
        item: c.item(1),
        order,
        amount: 1,
        delivery: Delivery::Digital,
    };
    c.pays(&theirs, Stage::Waiting);
    c.later(601);
    c.buys.hear(&order, &c.item(0), 0, 1).await.unwrap();
}

/// A ticket is marked for the oldest its songs are for.
#[tokio::test]
async fn the_age_mark_of_a_ticket_follows_its_songs() {
    let c = Club::new(17).await;
    let me = c.seller.account;
    let mut older = c.own(&c.item(0));
    older.age = Some(18);
    let (_, all) = c
        .sells
        .draft(me, c.seller.device(), vec![older], &[])
        .unwrap();
    let ticket = all.iter().find(|o| o.is_ticket()).unwrap();
    assert_eq!(ticket.age, Some(18));
    // A list that says less is not taken: the ticket is left out.
    let ages = &rules().ages;
    let mut young = ticket.clone();
    young.age = Some(0);
    let alone = |_: &[u8; 32]| None;
    let heard = [Some(18), Some(0)];
    assert_eq!(
        young.goes_with(ages, alone, &heard),
        Err(Fault::Field("age"))
    );
    assert_eq!(ticket.goes_with(ages, alone, &heard), Ok(()));
    young.age = None;
    assert_eq!(
        young.goes_with(ages, alone, &heard),
        Err(Fault::Field("age"))
    );
}

#[tokio::test]
async fn what_the_buyers_app_would_not_do_is_found_by_the_seller() {
    let c = Club::new(8).await;
    let (ticket, paid) = c.settled().await;
    let good = c.order(&c.item(0), Some(ticket)).await.unwrap();
    c.pays(&good, Stage::Sent);
    c.buys.deliver(&good.order).await.unwrap();
    assert_eq!(c.fits(&good.order).await, Ok(()));
    let number = |order: &[u8; 32]| {
        let at = capita_chat_net::live::entry2("Market", "Orders", &c.seller.account, order);
        let bytes = c.chain.values.lock().unwrap()[&at].clone();
        u64::from_le_bytes(bytes.try_into().unwrap())
    };
    let (of_ticket, of_song) = (number(&ticket), number(&good.order));
    let as_if = |change: &dyn Fn(&mut Purchase)| {
        let mut sale = paid;
        change(&mut sale);
        c.chain.buy(of_ticket, &sale);
    };
    let no = |why| Err(Fault::Ticket(why));
    // The ticket: given back, not settled, paid with less, by somebody else.
    as_if(&|t| t.stage = Stage::Sent);
    assert_eq!(c.fits(&good.order).await, no("open"));
    as_if(&|t| t.stage = Stage::Complained);
    assert_eq!(c.fits(&good.order).await, no("open"));
    as_if(&|t| t.amount = Amount::from_cents(1));
    assert_eq!(c.fits(&good.order).await, no("unpaid"));
    as_if(&|t| t.item = c.item(1));
    assert_eq!(c.fits(&good.order).await, no("unpaid"));
    as_if(&|t| t.buyer = AccountId([9; 32]));
    assert_eq!(c.fits(&good.order).await, no("another"));
    as_if(&|_| {});
    // The purchase: a cent less than what is left, too late, or before the ticket.
    let song_as = |change: &dyn Fn(&mut Purchase)| {
        let mut sale = c.sale(&good, Stage::Sent);
        change(&mut sale);
        c.chain.buy(of_song, &sale);
    };
    song_as(&|s| s.amount = Amount::from_cents(39));
    assert_eq!(
        c.fits(&good.order).await,
        Err(Fault::OtherPurchase("price"))
    );
    song_as(&|s| s.bought = Timestamp::from_secs(NOW + 14 * DAY));
    c.buys.deliver(&good.order).await.unwrap();
    assert_eq!(c.fits(&good.order).await, Ok(()));
    song_as(&|s| s.bought = Timestamp::from_secs(NOW + 14 * DAY + 1));
    c.buys.deliver(&good.order).await.unwrap();
    assert_eq!(c.fits(&good.order).await, no("late"));
    song_as(&|s| s.bought = Timestamp::from_secs(NOW - 1));
    c.buys.deliver(&good.order).await.unwrap();
    assert_eq!(c.fits(&good.order).await, no("late"));
    song_as(&|_| {});
    c.buys.deliver(&good.order).await.unwrap();
    assert_eq!(c.fits(&good.order).await, Ok(()));
    // The ledger does not know the ticket (any more): neither yes nor no.
    c.chain.forget(of_ticket, &paid);
    assert_eq!(c.fits(&good.order).await, no("forgotten"));
    as_if(&|_| {});
    // Another phone of the seller finds the same; one that never saw the
    // ticket's offer says that it does not know.
    let elsewhere = new_phone(&c.net, &c.chain, 6, &c.hop, &c.sold_keep);
    let got = elsewhere
        .ordered(&c.seller.account, &good.order)
        .await
        .unwrap();
    assert_eq!(got.fits, Ok(()));
    for name in c.sold_keep.names().iter().filter(|n| n.starts_with("v-")) {
        c.sold_keep.remove(name);
    }
    publish(&c.sells, &c.seller, vec![], &[c.ticket.id]).await;
    for name in c.sold_keep.names().iter().filter(|n| n.starts_with("v-")) {
        c.sold_keep.remove(name);
    }
    let blind = new_phone(&c.net, &c.chain, 7, &c.hop, &c.sold_keep);
    let got = blind.ordered(&c.seller.account, &good.order).await.unwrap();
    assert_eq!(got.fits, Err(Fault::Gone));
}

#[tokio::test]
async fn a_ticket_comes_off_only_where_it_belongs() {
    let c = Club::new(9).await;
    let no = |why| Err(Fault::Ticket(why));
    // Not settled yet: the buyer says „received" first.
    let open = c.listener().await;
    assert_eq!(c.order(&c.item(0), Some(open)).await, no("open"));
    let (ticket, _) = c.settled().await;
    // Not off another ticket, and a song is no ticket.
    assert_eq!(c.order(&c.ticket.id, Some(ticket)).await, no("none"));
    let plain = c.order(&c.item(1), None).await.unwrap();
    c.pays(&plain, Stage::Paid);
    assert_eq!(c.order(&c.item(0), Some(plain.order)).await, no("none"));
    assert_eq!(c.order(&c.item(0), Some([7; 32])).await, Err(Fault::Gone));
    // Not at another seller.
    let stranger = c.chain.member(8, true);
    let keep = Arc::<MemoryKeep>::default();
    let theirs = new_phone(&c.net, &c.chain, 8, &c.hop, &keep);
    let mut other = song([77; 32]);
    other.title = "Von wem anders".into();
    c.chain.register([77; 32], stranger.account);
    publish(&theirs, &stranger, vec![other], &[]).await;
    c.buys.sync().await;
    let all = c.buys.find(&Query::default());
    let found = all.iter().find(|f| f.offer.id == [77; 32]).unwrap();
    let choice = Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer: c.buyer.account,
        ticket: Some(ticket),
    };
    let there = c.buys.order(&stranger.account, &found.hash, choice).await;
    assert_eq!(there, no("another"));
    // A thing cheaper than the ticket costs one cent, never nothing.
    assert_eq!(
        [less(50, 10), less(10, 10), less(3, 10), less(0, 0)],
        [40, 1, 1, 1]
    );
    // Two weeks, then it does not come off.
    c.later(14 * DAY + 1);
    assert_eq!(c.order(&c.item(0), Some(ticket)).await, no("late"));
}

/// Who sees the purchase on its way to the ledger could take its number with
/// a purchase of their own. The buyer pays nothing and the ticket counts
/// again once the stranger has their money back.
#[tokio::test]
async fn a_stranger_who_takes_the_number_gets_nothing() {
    let c = Club::new(10).await;
    let (ticket, _) = c.settled().await;
    let p = c.order(&c.item(0), Some(ticket)).await.unwrap();
    let mut theirs = c.sale(&p, Stage::Waiting);
    theirs.buyer = AccountId([9; 32]);
    c.chain.buy(500, &theirs);
    let taken = Err(Fault::Ticket("taken"));
    assert_eq!(c.order(&c.item(1), Some(ticket)).await, taken);
    // The buyer's phone does not hand out the letter for it.
    assert!(c.buys.deliver(&p.order).await.is_err());
    assert_eq!(c.fits(&p.order).await, Err(Fault::Gone));
    c.chain.forget(500, &theirs);
    let mine = c.order(&c.item(0), Some(ticket)).await.unwrap();
    assert_eq!(mine, p);
    c.pays(&mine, Stage::Sent);
    c.buys.deliver(&mine.order).await.unwrap();
    assert_eq!(c.fits(&mine.order).await, Ok(()));
    let asking = capita_market::net::Asking::from(&c.bt, &c.hop).await;
    let bytes = asking.unwrap().letter(&p.order).await.unwrap().unwrap();
    let letter = capita_market::order::OrderLetter::from_bytes(&bytes, &AUDIENCE).unwrap();
    assert_eq!(kept_order(&AUDIENCE, &letter.key), p.order);
}

#[tokio::test]
async fn a_false_key_beside_the_true_one_takes_nothing_away() {
    let c = Club::new(11).await;
    let p = c.order(&c.ticket.id, None).await.unwrap();
    c.pays(&p, Stage::Sent);
    c.buys.deliver(&p.order).await.unwrap();
    let text = WorkKey {
        file: c.ticket.work.unwrap(),
        key: FileKey([1; 32]),
    }
    .text();
    let reply = Reply {
        about: About::Key,
        at: NOW,
        text,
    };
    let me = &c.seller.account;
    c.sells.answer(me, &p.order, &reply).await.unwrap();
    assert_eq!(
        code(c.buys.listening(&p.order).await),
        Fault::Malformed("work key")
    );
    c.sells.send_key(me, &p.order).await.unwrap();
    assert_eq!(c.buys.listening(&p.order).await.unwrap().songs.len(), 2);
}

/// Heard songs stay in memory, locked, to be passed on; the oldest go first.
#[tokio::test]
async fn heard_songs_are_kept_locked_within_a_limit() {
    let mut c = Club::new(12).await;
    c.sing(3, LONG_AGO).await;
    c.sing(4, LONG_AGO).await;
    c.ring().await;
    c.ticket = c.own(&c.ticket.id);
    let order = c.listener().await;
    c.buys.listening(&order).await.unwrap();
    // Room for a work: that is two copies here, not three.
    let mut small = rules();
    small.file_bytes = c.own(&c.item(3)).work.unwrap().bytes;
    let (keep, hosts) = (c.buys_keep.clone(), vec![c.hop.clone()]);
    let t = c.net.transport([9; 32]);
    let phone = Phone::new(t, hosts, keep, small, AUDIENCE, c.chain.ledger());
    phone.sync().await;
    let copy = |n: usize| c.own(&c.item(n)).listen.unwrap().id;
    let kept = phone.heard();
    for (n, there) in [
        (0, vec![0]),
        (1, vec![0, 1]),
        (0, vec![0, 1]),
        (2, vec![0, 2]),
    ] {
        phone.hear(&order, &c.item(n), 0, 9).await.unwrap();
        let wanted: BTreeSet<_> = there.into_iter().map(copy).collect();
        assert_eq!(kept.ids().into_iter().collect::<BTreeSet<_>>(), wanted);
        let piece = kept.piece(&copy(n), 0).unwrap();
        assert!(piece[..64] != c.songs[n].1[..64], "locked");
    }
}

#[test]
fn hostile_rings_and_tickets() {
    let copy = |n: u8| Copy {
        item: [n; 32],
        key: WorkKey {
            file: FileRef {
                id: [n + 1; 32],
                bytes: 9,
            },
            key: FileKey([n + 2; 32]),
        },
    };
    let ring = Ring::new([5; 32], vec![copy(3), copy(1), copy(2), copy(1)]);
    let bytes = ring.to_bytes();
    assert_eq!(Ring::from_bytes(&bytes), Ok(ring.clone()));
    assert_eq!(ring.copy(&[2; 32]), Some(&copy(2).key));
    assert!(ring.copy(&[4; 32]).is_none());
    // Twice, or in another order: another text for the same ring.
    let entry = 100;
    let head = bytes.len() - 3 * entry;
    let twice = [&bytes[..head + entry], &bytes[head..head + entry]].concat();
    let turned = [
        &bytes[..head],
        &bytes[head + entry..],
        &bytes[head..head + entry],
    ]
    .concat();
    for bad in [
        &twice[..],
        &turned,
        &bytes[..bytes.len() - 1],
        &[],
        &bytes[1..],
    ] {
        assert!(Ring::from_bytes(bad).is_err());
    }
    let ear = Ear::new(ring, 60);
    let kept = ear.to_bytes().unwrap();
    assert_eq!(Ear::from_bytes(&kept), Ok(ear.clone()));
    assert_eq!(ear.left(u64::MAX, 0), 3_600, "not begun");
    let mut old = ear;
    old.plays(&[1; 32], 0, 0);
    // A clock that is set back each time: the running app counts too.
    assert_eq!((old.left(0, 0), old.left(0, 600)), (3_600, 3_000));
    assert_eq!(old.left(700, 600), 2_900, "the longer one, not both");
    let mut turned = old.clone();
    turned.plays(&[1; 32], 0, 600);
    assert_eq!(turned.left(0, 0), 3_000);
    assert_eq!(old.left(u64::MAX, 0), 0);
    old.plays(&[1; 32], u64::MAX, u64::MAX);
    assert_eq!(old.left(0, 0), 0);

    let rules = rules();
    let file = |bytes| Some(FileRef { id: [9; 32], bytes });
    let mut good = hour(1);
    good.work = file(300);
    good.check(&rules).unwrap();
    let text = good.to_bytes().unwrap();
    assert_eq!(Offer::from_bytes(&text), Ok(good.clone()));
    let bad: &[&dyn Fn(&mut Offer)] = &[
        &|o| o.work = None,
        &|o| o.work = file(262_145),
        &|o| {
            o.sample = Some(FileRef {
                id: [8; 32],
                bytes: 9,
            })
        },
        &|o| o.corner = Some(3),
        &|o| o.label = Some(1),
        &|o| o.ticket = Some(1_441),
    ];
    for change in bad {
        let mut o = good.clone();
        change(&mut o);
        assert!(o.check(&rules).is_err(), "{o:?}");
    }
    let mut service = good.clone();
    (service.kind, service.category) = (Kind::Service, 40);
    assert!(service.check(&rules).is_err());
    // A copy for listening: beside a work, and another file than it.
    let mut copied = song([1; 32]);
    copied.listen = file(9);
    assert_eq!(copied.check(&rules), Err(Fault::Field("listen")));
    copied.work = file(9);
    assert_eq!(copied.check(&rules), Err(Fault::Field("listen")));
    copied.work = Some(FileRef {
        id: [8; 32],
        bytes: 9,
    });
    copied.check(&rules).unwrap();
    copied.listen = file(rules.file_bytes + 1);
    assert_eq!(copied.check(&rules), Err(Fault::Field("listen")));

    let rounds = capita_hostile::rounds(40_000);
    capita_hostile::feed("ring", &[bytes], rounds, |b| {
        if let Ok(r) = Ring::from_bytes(b) {
            assert_eq!(r.to_bytes(), b);
        }
    });
    capita_hostile::feed("ear", &[kept], rounds, |b| {
        if let Ok(e) = Ear::from_bytes(b) {
            assert_eq!(Ear::from_bytes(&e.to_bytes().unwrap()), Ok(e));
        }
    });
    capita_hostile::feed("ticket", &[text], rounds, |b| {
        if let Ok(o) = Offer::from_bytes(b) {
            assert_eq!(o.to_bytes().unwrap(), b);
        }
    });
}
