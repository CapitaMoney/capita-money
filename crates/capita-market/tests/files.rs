// SPDX-License-Identifier: AGPL-3.0-only
//! A work sold as a file (ADR 0130): hosts keep it locked and give it to
//! everybody, only who paid can open it, and what no offer names any more
//! or was taken down does not stay.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::files::fetch::{fetch, Asking, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::locked::{lock, FileKey};
use capita_chat_net::files::serve::{serve, Gate, Limits};
use capita_chat_net::files::store::{FileStore, MemoryFiles, StoreError};
use capita_chat_net::files::{FileId, Held, PieceList, PIECE};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::{NetError, Refusal, Transport as _};
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_core::types::{AccountId, Amount, Timestamp};
use capita_keys::encoding::sha256;
use capita_market::banned::Reason;
use capita_market::catalog::{Catalog, FolderKeep, Keep as _, MemoryKeep};
use capita_market::chain::Seller;
use capita_market::files::FileGate;
use capita_market::net::MarketError;
use capita_market::notice::Notice;
use capita_market::offer::{FileRef, Offer};
use capita_market::order::{keys_of, keys_text, About, Answer, Reply, Secret, WorkKey};
use capita_market::phone::{Choice, Phone};
use capita_market::search::Query;
use capita_market::shelf::{Desk, Head, Listed, Shelf, SignedShelf};
use capita_market::{Account, Fault, MarketRules};
use common::*;

type P = Phone<MemoryTransport, MemoryKeep>;

struct Kept {
    host: Arc<capita_market::net::Host<FolderKeep>>,
    files: Arc<FolderFiles>,
    gate: Arc<FileGate>,
    hop: Hop,
}

fn host(net: &MemoryNet, chain: &Arc<Chain>, key: u8, blocked: BTreeSet<FileId>) -> Kept {
    host_with(net, chain, key, blocked, rules())
}

fn host_with(
    net: &MemoryNet,
    chain: &Arc<Chain>,
    key: u8,
    blocked: BTreeSet<FileId>,
    rules: MarketRules,
) -> Kept {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("market-files-{key}"));
    let _ = std::fs::remove_dir_all(&dir);
    let keep = Arc::new(FolderKeep::open(dir.join("market")).unwrap());
    let host = capita_market::net::Host::new(keep, rules, AUDIENCE, chain.ledger(), 100);
    let host = Arc::new(host);
    let files = Arc::new(FolderFiles::open(dir.join("files"), 1 << 30).unwrap());
    let gate = Arc::new(FileGate::new(files.clone(), Some(host.clone()), blocked));
    let t = net.transport([key; 32]);
    tokio::spawn(capita_market::net::serve(t.clone(), host.clone()));
    let hop = t.hop();
    tokio::spawn(serve(t, files.clone(), gate.clone(), Limits::default()));
    Kept {
        host,
        files,
        gate,
        hop,
    }
}

fn phone(net: &MemoryNet, chain: &Arc<Chain>, key: u8, host: &Hop) -> (P, MemoryTransport) {
    let t = net.transport([key; 32]);
    let keep = Arc::new(MemoryKeep::default());
    let hosts = vec![host.clone()];
    let phone = Phone::new(t.clone(), hosts, keep, rules(), AUDIENCE, chain.ledger());
    (phone, t)
}

fn put(store: &MemoryFiles, bytes: &[u8]) -> FileRef {
    let list = PieceList::of(bytes).unwrap();
    store.begin(&list).unwrap();
    for (i, piece) in (0u32..).zip(bytes.chunks(PIECE)) {
        store.put(&list.id(), i, piece).unwrap();
    }
    FileRef {
        id: list.id(),
        bytes: u32::try_from(bytes.len()).unwrap(),
    }
}

async fn publish(phone: &P, who: &Member, offers: Vec<Offer>, end: &[[u8; 32]]) {
    let (shelf, offers) = phone.draft(who.account, who.device(), offers, end).unwrap();
    let proof = who.sign(&shelf.challenge(&AUDIENCE).unwrap());
    let done = phone.publish(shelf, &offers, &[], proof).await.unwrap();
    assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
}

#[tokio::test]
async fn hosts_give_the_locked_work_to_all_and_only_the_buyer_opens_it() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let h = host(&net, &chain, 101, BTreeSet::new());
    let (seller, buyer) = (chain.member(1, true), chain.member(2, false));
    let (sells, st) = phone(&net, &chain, 1, &h.hop);
    let (buys, bt) = phone(&net, &chain, 2, &h.hop);

    let work: Vec<u8> = (0..3 * PIECE + 77)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let mut locked = Vec::new();
    let key = lock(&work[..], &mut locked).unwrap();
    let mine = Arc::new(MemoryFiles::new(1 << 30));
    let mut offer = song(sha256(&work));
    offer.title = "Winterlied".into();
    offer.work = Some(put(&mine, &locked));
    offer.sample = Some(put(&mine, &work[..PIECE]));
    let (file, sample) = (offer.work.unwrap(), offer.sample.unwrap());
    chain.register(offer.id, seller.account);

    // Before an offer names it, the host does not want the file.
    let to = Asking::from(&st, &h.hop).await.unwrap();
    let denied = Err(NetError::Refused(Refusal::Denied));
    assert_eq!(to.give(&mine, &file.id).await, denied);
    publish(&sells, &seller, vec![offer.clone()], &[]).await;
    assert_eq!(h.gate.missing().len(), 2);
    to.give(&mine, &file.id).await.unwrap();
    to.give(&mine, &sample.id).await.unwrap();
    assert!(h.gate.missing().is_empty());

    // Everybody gets both, and can use the sample only.
    let anybody = net.transport([9; 32]);
    let theirs = Arc::new(MemoryFiles::new(1 << 30));
    let from = vec![h.hop.clone()];
    for f in [&file, &sample] {
        let wish = Wish::whole(f.id, u64::from(f.bytes), from.clone());
        fetch(&anybody, &wish, &theirs).await.unwrap();
    }
    assert_eq!(theirs.piece(&sample.id, 0).unwrap(), work[..PIECE]);
    let first = theirs.piece(&file.id, 0).unwrap();
    assert!(FileKey([0; 32]).open(0, &first).is_err());
    assert_ne!(first[..64], work[..64]);

    // Bought: the key comes sealed, and opens it.
    buys.sync().await;
    let hash = buys.find(&Query::default())[0].hash;
    let choice = Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer: buyer.account,
        ticket: None,
    };
    let p = buys.order(&seller.account, &hash, choice).await.unwrap();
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
    chain.buy(7, &sale);
    buys.deliver(&p.order).await.unwrap();
    let got = sells.ordered(&seller.account, &p.order).await.unwrap();
    assert_eq!(got.fits, Ok(()));
    let reply = Reply {
        about: About::Key,
        at: NOW + 5,
        text: WorkKey { file, key }.text(),
    };
    sells
        .answer(&seller.account, &p.order, &reply)
        .await
        .unwrap();
    let answers = buys.answers(&p.order).await.unwrap();
    let bought = WorkKey::read(&answers[0].text).unwrap();
    let here = Arc::new(MemoryFiles::new(1 << 30));
    let wish = Wish::whole(bought.file.id, u64::from(bought.file.bytes), from);
    fetch(&bt, &wish, &here).await.unwrap();
    let mut opened = Vec::new();
    bought.open(&offer, &*here, &mut opened).unwrap();
    assert!(opened == work);
    // Another file, another key, another work than the registry names.
    let mut other = bought.clone();
    other.file = sample;
    let no = |key: &WorkKey, offer: &Offer| key.open(offer, &*here, &mut std::io::sink());
    assert_eq!(no(&other, &offer), Err(Fault::Field("work")));
    other = bought.clone();
    other.key.0[0] ^= 1;
    assert_eq!(no(&other, &offer), Err(Fault::Malformed("work key")));
    let mut false_work = offer.clone();
    false_work.id = [6; 32];
    let wrong = Err(Fault::Malformed("another work"));
    assert_eq!(no(&bought, &false_work), wrong);

    // The offer ends: buyers can still fetch it, new hosts do not want it.
    publish(&sells, &seller, vec![], &[offer.id]).await;
    h.gate.tidy();
    assert!(h.files.held(&file.id).unwrap().is_full());
    assert!(ended(&h.files, &file.id));
    let again = Arc::new(MemoryFiles::new(1 << 30));
    fetch(&bt, &wish, &again).await.unwrap();
    // Offered again: it stays.
    publish(&sells, &seller, vec![offer.clone()], &[]).await;
    h.gate.tidy();
    assert!(!ended(&h.files, &file.id));

    // The operator's own files stay, whatever becomes of offers.
    h.files.set_own(&sample.id, true).unwrap();
    // Taken down by the team: given to nobody from now on, then deleted;
    // also when the seller ended the offer quickly, has another one with
    // the same file, and the host was started anew meanwhile.
    let mut second = offer.clone();
    second.id = [8; 32];
    chain.register(second.id, seller.account);
    publish(&sells, &seller, vec![second], &[offer.id]).await;
    h.gate.tidy();
    let mut gate = FileGate::new(h.files.clone(), Some(h.host.clone()), BTreeSet::new());
    assert!(gate.gives(&file.id));
    let at = (seller.account, offer.id);
    let note = Notice::sign(&guard(), &AUDIENCE, at, true, Reason::Copies, NOW);
    h.host.catalog().note(note, NOW).unwrap();
    assert!(!gate.gives(&file.id) && !gate.wants(&file.id, None));
    let late = Arc::new(MemoryFiles::new(1 << 30));
    assert!(fetch(&anybody, &wish, &late).await.is_err());
    // Nor does it come back: not with the second offer, not after a start.
    for _ in 0..2 {
        gate.tidy();
        assert!(h.files.held(&file.id).is_none());
        assert!(!gate.wants(&file.id, None));
        assert!(gate.missing().iter().all(|(id, _)| *id != file.id));
        gate = FileGate::new(h.files.clone(), Some(h.host.clone()), BTreeSet::new());
    }
    assert!(h.files.held(&sample.id).is_some());
}

/// Whether the host noted that no offer names a file any more.
fn ended(files: &FolderFiles, id: &FileId) -> bool {
    files.remark(id).unwrap()[..8] != [0; 8]
}

/// Changing offers again and again fills no host.
#[tokio::test]
async fn files_of_ended_offers_count_as_their_sellers() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let mut rules = rules();
    rules.seller_file_bytes = 2500;
    let h = host_with(&net, &chain, 103, BTreeSet::new(), rules);
    let (seller, honest) = (chain.member(1, true), chain.member(2, true));
    let (sells, t) = phone(&net, &chain, 1, &h.hop);
    let (honestly, ht) = phone(&net, &chain, 2, &h.hop);
    let mine = Arc::new(MemoryFiles::new(1 << 30));
    let offer = |n: u8, seller: &Member| {
        let mut o = song([n; 32]);
        o.title = "Winterlied".into();
        o.work = Some(put(&mine, &[n; 1000]));
        chain.register(o.id, seller.account);
        o
    };
    let first = offer(100, &honest);
    publish(&honestly, &honest, vec![first.clone()], &[]).await;
    let to = Asking::from(&ht, &h.hop).await.unwrap();
    to.give(&mine, &first.work.unwrap().id).await.unwrap();
    publish(&honestly, &honest, vec![], &[first.id]).await;
    h.gate.tidy();

    let to = Asking::from(&t, &h.hop).await.unwrap();
    let mut last: Option<Offer> = None;
    let mut all = Vec::new();
    for n in 1..6 {
        let o = offer(n, &seller);
        let ends: Vec<_> = last.iter().map(|o| o.id).collect();
        publish(&sells, &seller, vec![o.clone()], &ends).await;
        to.give(&mine, &o.work.unwrap().id).await.unwrap();
        all.push(o.work.unwrap().id);
        last = Some(o);
        if n % 2 == 0 {
            h.gate.tidy();
        }
    }
    h.gate.tidy();
    // The newest two of this seller; the other seller's is not touched.
    let kept = |id: &FileId| h.files.held(id).is_some();
    assert_eq!(all.iter().filter(|id| kept(id)).count(), 2);
    assert!(kept(&all[4]) && kept(&all[3]) && kept(&first.work.unwrap().id));

    // A piece of an ended file spoilt: it stays and is mended, by anybody.
    let id = first.work.unwrap().id;
    h.files.lose(&id, 0);
    h.gate.tidy();
    assert!(kept(&id));
    assert_eq!(h.gate.missing(), [(id, 1000)]);
    to.give(&mine, &id).await.unwrap();
    assert!(h.files.held(&id).unwrap().is_full());
    assert!(h.gate.missing().is_empty() && !h.gate.wants(&id, None));

    // Begun, never finished, and its offer ended: gone at once.
    let half = PieceList::of(&[9; PIECE + 1][..]).unwrap();
    h.files.begin(&half).unwrap();
    h.gate.tidy();
    assert!(!kept(&half.id()));
    // Thirty days after the end the rest goes too, on the clock noted.
    let mut noted = h.files.remark(&id).unwrap();
    let at = u64::from_le_bytes(noted[..8].try_into().unwrap()) - 31 * 86_400;
    noted[..8].copy_from_slice(&at.to_le_bytes());
    h.files.set_remark(&id, &noted).unwrap();
    FileGate::new(h.files.clone(), Some(h.host.clone()), BTreeSet::new()).tidy();
    assert!(!kept(&id) && kept(&all[4]) && kept(&all[3]));
}

#[tokio::test]
async fn a_blocked_file_is_neither_taken_nor_given() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let mine = Arc::new(MemoryFiles::new(1 << 30));
    let f = put(&mine, b"not this one");
    let h = host(&net, &chain, 102, BTreeSet::from([f.id]));
    let seller = chain.member(1, true);
    let (sells, t) = phone(&net, &chain, 1, &h.hop);
    let mut offer = song([5; 32]);
    offer.title = "Winterlied".into();
    offer.work = Some(f);
    chain.register(offer.id, seller.account);
    publish(&sells, &seller, vec![offer], &[]).await;
    assert!(h.gate.missing().is_empty());
    let to = Asking::from(&t, &h.hop).await.unwrap();
    let denied = Err(NetError::Refused(Refusal::Denied));
    assert_eq!(to.give(&mine, &f.id).await, denied);
    let list = mine.list(&f.id).unwrap();
    h.files.begin(&list).unwrap();
    assert_eq!(to.list(&f.id).await, Ok(None));
    h.gate.tidy();
    assert!(h.files.ids().is_empty());
}

#[test]
fn files_belong_to_works_and_within_the_rules() {
    let rules = rules();
    let file = |n: u8, bytes| Some(FileRef { id: [n; 32], bytes });
    let mut o = song([1; 32]);
    o.title = "Winterlied".into();
    o.work = file(2, rules.file_bytes);
    o.sample = file(3, rules.sample_bytes);
    assert_eq!(o.check(&rules), Ok(()));
    assert_eq!(Offer::from_bytes(&o.to_bytes().unwrap()).unwrap(), o);
    for (work, sample, wrong) in [
        (file(2, rules.file_bytes + 1), None, "work"),
        (file(2, 0), None, "work"),
        (None, file(3, rules.sample_bytes + 1), "sample"),
        // the work itself as its own free sample
        (file(2, 9), file(2, 9), "sample"),
    ] {
        (o.work, o.sample) = (work, sample);
        assert_eq!(o.check(&rules), Err(Fault::Field(wrong)));
    }
    let mut thing = bike(1);
    thing.sample = file(3, 9);
    assert_eq!(thing.check(&rules), Err(Fault::Field("sample")));
}

#[test]
fn a_seller_brings_only_so_much() {
    let chain = Chain::new();
    let seller = chain.member(1, true);
    let mut rules = rules();
    rules.seller_file_bytes = 300;
    let catalog = Catalog::open(Arc::new(MemoryKeep::default()), rules, AUDIENCE);
    let offer = |n: u8, file: u8| {
        let mut o = song([n; 32]);
        o.title = "Winterlied".into();
        o.work = Some(FileRef {
            id: [file; 32],
            bytes: 150,
        });
        o
    };
    let put = |version: u64, offers: &[Offer]| {
        let listed = |o: &Offer| Listed {
            category: o.category,
            offer: o.hash().unwrap(),
        };
        let shelf = Shelf {
            account: seller.account,
            signer: seller.device(),
            version: NOW + version,
            after: Head::default(),
            trail: vec![],
            from_day: TODAY - 1,
            until_day: TODAY + 59,
            desks: vec![Desk {
                box_key: [1; 32],
                answer_key: [2; 32],
            }],
            offers: offers.iter().map(listed).collect(),
        };
        let proof = seller.sign(&shelf.challenge(&AUDIENCE).unwrap());
        let signed = SignedShelf { shelf, proof };
        let bytes: BTreeMap<_, _> = offers
            .iter()
            .map(|o| (o.hash().unwrap(), o.to_bytes().unwrap()))
            .collect();
        let who = Seller {
            first: seller.account,
            without_id: false,
        };
        catalog.put(signed, &bytes, true, &who, NOW)
    };
    // the same file at two offers counts once
    assert_eq!(put(1, &[offer(1, 1), offer(2, 2), offer(3, 2)]), Ok(()));
    assert_eq!(catalog.files().len(), 2);
    assert_eq!(
        put(2, &[offer(1, 1), offer(2, 2), offer(3, 3)]),
        Err(Fault::TooMuch)
    );
}

#[test]
fn hostile_work_keys_and_offers() {
    use capita_hostile::{feed, rounds};
    let key = WorkKey {
        file: FileRef {
            id: [7; 32],
            bytes: 12_345,
        },
        key: FileKey([8; 32]),
    };
    assert_eq!(WorkKey::read(&key.text()), Ok(key.clone()));
    feed(
        "work key",
        &[key.text().into_bytes()],
        rounds(40_000),
        |b| {
            let text = String::from_utf8_lossy(b);
            if let Ok(k) = WorkKey::read(&text) {
                assert_eq!(k.text(), text);
            }
        },
    );
    let mut o = song([1; 32]);
    o.work = Some(key.file);
    let good = [o.to_bytes().unwrap(), bike(1).to_bytes().unwrap()];
    feed("offer with files", &good, rounds(40_000), |bytes| {
        if let Ok(offer) = Offer::from_bytes(bytes) {
            assert_eq!(offer.to_bytes().unwrap(), bytes);
        }
    });
}

/// The way of the upload tool (ADR 0151): lock, offer, give, and the key to
/// who paid as offered.
#[tokio::test]
async fn a_work_is_locked_offered_given_and_its_key_goes_to_who_paid() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let h = host(&net, &chain, 105, BTreeSet::new());
    let (seller, buyer) = (chain.member(1, true), chain.member(2, false));
    let keep = Arc::new(MemoryKeep::default());
    let at = vec![h.hop.clone(), Hop::key([99; 32])];
    let open = |keep: &Arc<MemoryKeep>| {
        let t = net.transport([1; 32]);
        Phone::new(
            t,
            at.clone(),
            keep.clone(),
            rules(),
            AUDIENCE,
            chain.ledger(),
        )
    };
    let sells = open(&keep);
    let (bt, had) = (net.transport([2; 32]), Arc::new(MemoryKeep::default()));
    let there = vec![h.hop.clone()];
    let buys = Phone::new(
        bt.clone(),
        there,
        had.clone(),
        rules(),
        AUDIENCE,
        chain.ledger(),
    );
    let work: Vec<u8> = (0..2 * PIECE + 5)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let (item, taste) = (sha256(&work), work[..1000].to_vec());

    // Another work under this name, nothing at all, or all of it for free.
    let mut other = work.clone();
    other[7] ^= 1;
    let no = |work: &[u8], sample: Option<&[u8]>| sells.lock_work(&item, work, sample).unwrap_err();
    assert_eq!(no(&other, None), Fault::Malformed("another work"));
    assert_eq!(no(&work, Some(&work)), Fault::Field("sample"));
    assert_eq!(no(&work, Some(&[])), Fault::Field("sample"));
    let empty = sells.lock_work(&sha256(b""), b"", None).unwrap_err();
    assert_eq!(empty, Fault::Field("work"));
    assert!(
        sells.own_work(&item).is_none(),
        "no key for what was refused"
    );
    let gone = sells.give_work(&item, &work, None).await.unwrap_err();
    assert_eq!(gone, Fault::Gone);

    // The same file and key again after a break; another work, another key.
    let own = sells.lock_work(&item, &work, Some(&taste)).unwrap();
    let again = open(&keep).lock_work(&item, &work, Some(&taste)).unwrap();
    assert_eq!(own, again);
    let second = sells.lock_work(&sha256(&other), &other, None).unwrap();
    assert!(second.key != own.key && second.file.id != own.file.id);
    // The key of the first never touches the second.
    assert_eq!(no(&other, None), Fault::Malformed("another work"));

    chain.register(item, seller.account);
    let mut offer = song(item);
    offer.title = "Winterlied".into();
    (offer.work, offer.sample, offer.label) = (Some(own.file), own.sample, Some(2));
    // Before an offer names it no host takes it.
    let early = sells.give_work(&item, &work, Some(&taste)).await.unwrap();
    assert!(early.iter().all(|(_, r)| r.is_err()));
    let (shelf, offers) = sells
        .draft(seller.account, seller.device(), vec![offer.clone()], &[])
        .unwrap();
    let proof = seller.sign(&shelf.challenge(&AUDIENCE).unwrap());
    sells.publish(shelf, &offers, &[], proof).await.unwrap();
    // One host is not there: said so, the other has all of it. Twice is fine.
    for _ in 0..2 {
        let done = sells.give_work(&item, &work, Some(&taste)).await.unwrap();
        assert!(done[0].1.is_ok() && done[1].1.is_err(), "{done:?}");
    }
    assert!(h.gate.missing().is_empty());

    buys.sync().await;
    let labelled = |l: u8| Query {
        labels: vec![l],
        ..Query::default()
    };
    assert!(buys.find(&labelled(1)).is_empty());
    let hash = buys.find(&labelled(2))[0].hash;
    // Everybody hears the free sample, bought or not.
    assert_eq!(buys.sample(&seller.account, &hash).await.unwrap(), taste);
    let none = buys.sample(&seller.account, &[9; 32]).await.unwrap_err();
    assert_eq!(none.code(), "gone");
    let choice = |buyer: Account| Choice {
        delivery: Delivery::Digital,
        country: None,
        address: String::new(),
        note: String::new(),
        buyer,
        ticket: None,
    };
    let sale = |p: &capita_market::phone::Payment, cents: u64| Purchase {
        buyer: AccountId(buyer.account),
        seller: AccountId(p.seller),
        item: p.item,
        order: p.order,
        amount: Amount::from_cents(cents),
        delivery: p.delivery,
        stage: Stage::Sent,
        blame: Blame::None,
        bought: Timestamp::from_secs(NOW),
        due: Timestamp::from_secs(NOW + 100),
    };
    let me = &seller.account;
    let p = buys.order(me, &hash, choice(buyer.account)).await.unwrap();
    assert_eq!(
        sells.send_key(me, &p.order).await.unwrap_err(),
        Fault::NotBought
    );
    chain.buy(7, &sale(&p, p.amount));
    buys.deliver(&p.order).await.unwrap();

    // Paid and not sent yet: the buyer could still cancel. Given back.
    let stage = |s: Stage| Purchase {
        stage: s,
        ..sale(&p, p.amount)
    };
    for s in [Stage::Waiting, Stage::Refunded] {
        chain.buy(7, &stage(s));
        let early = sells.send_key(me, &p.order).await.unwrap_err();
        assert_eq!(early, Fault::OtherPurchase("stage"));
    }
    // Paid less than asked: the letter is there, the key is not sent.
    chain.buy(7, &sale(&p, 0));
    let less = sells.send_key(me, &p.order).await.unwrap_err();
    assert!(matches!(less, Fault::OtherPurchase(_)), "{less:?}");
    assert!(buys.answers(&p.order).await.unwrap().is_empty());
    chain.buy(7, &sale(&p, p.amount));
    // Another phone of the seller, without the key, says so.
    keep.remove(&format!("w-{}", capita_chat_net::content::hex(&item)));
    assert_eq!(
        open(&keep).send_key(me, &p.order).await.unwrap_err(),
        Fault::Gone
    );
    // Locked anew there: another file than the buyer saw, so no key either.
    let anew = open(&keep).lock_work(&item, &work, None).unwrap();
    assert_ne!(anew.file.id, own.file.id);
    assert_eq!(
        open(&keep).send_key(me, &p.order).await.unwrap_err(),
        Fault::Gone
    );
    let kept = WorkKey {
        file: own.file,
        key: own.key,
    }
    .text();
    keep.put(
        &format!("w-{}", capita_chat_net::content::hex(&item)),
        kept.as_bytes(),
    )
    .unwrap();
    // The library: without a key it waits. A key of another file counts as
    // none; a wrong one for this file is found out by the first piece.
    let id = |code: &str, about: &str, e: MarketError| {
        assert_eq!(
            (e.code(), e.to_string().contains(about)),
            (code, true),
            "{e}"
        );
    };
    let none = buys.open_bought(&p.order, &item).await.unwrap_err();
    id("ticket", "waiting", none);
    let bad = |file: FileRef, key: FileKey| WorkKey { file, key }.text();
    let wrong = [
        (bad(second.file, second.key.clone()), 0),
        (bad(own.file, second.key.clone()), 1),
    ];
    for (text, counts) in wrong.clone() {
        let (about, at) = (About::Key, NOW + 20);
        let reply = Reply { about, at, text };
        sells.answer(me, &p.order, &reply).await.unwrap();
        assert_eq!(buys.take_keys(&p.order).await.unwrap().len(), counts);
    }
    let closed = buys.open_bought(&p.order, &item).await.unwrap_err();
    id("malformed", "work key", closed);
    assert!(buys.on_its_way(&p.order, &item).is_none());
    sells.send_key(me, &p.order).await.unwrap();
    let answers = buys.answers(&p.order).await.unwrap();
    let key = WorkKey::read(&answers[0].text).unwrap();
    let here = Arc::new(MemoryFiles::new(1 << 30));
    let wish = Wish::whole(key.file.id, u64::from(key.file.bytes), vec![h.hop.clone()]);
    fetch(&bt, &wish, &here).await.unwrap();
    let mut opened = Vec::new();
    key.open(&offer, &*here, &mut opened).unwrap();
    assert!(opened == work);

    // The library: the good key is fetched when the one it had does not open.
    assert_eq!(buys.size_of(&p.order, &item).unwrap(), Some(own.file.bytes));
    assert!(buys.open_bought(&p.order, &item).await.unwrap() == work);
    assert!(
        buys.on_its_way(&p.order, &item).is_none(),
        "nothing is held afterwards"
    );
    let not_mine = buys.open_bought(&[9; 32], &item).await.unwrap_err();
    assert_eq!(not_mine.code(), "gone");
    let other_work = buys.open_bought(&p.order, &[9; 32]).await.unwrap_err();
    id("ticket", "waiting", other_work);

    // Worse keys that come later take nothing away: of another file, and one
    // that opens nothing.
    for (text, _) in wrong {
        let reply = Reply {
            about: About::Key,
            at: NOW + 5,
            text,
        };
        sells.answer(me, &p.order, &reply).await.unwrap();
    }
    assert_eq!(buys.take_keys(&p.order).await.unwrap(), vec![item]);
    assert!(buys.open_bought(&p.order, &item).await.unwrap() == work);

    // Given back: it does not open any more, and forgotten nothing is left.
    chain.buy(7, &stage(Stage::Refunded));
    let back = buys.open_bought(&p.order, &item).await.unwrap_err();
    id("ticket", "refunded", back);
    buys.forget(&p.order);
    assert_eq!(buys.has_keys_of(&p.order).unwrap_err(), Fault::Gone);
    let left = had.names();
    assert!(
        !left
            .iter()
            .any(|n| n.starts_with("g-") || n.starts_with("u-")),
        "{left:?}"
    );
}

/// Says it has every file it ever heard of, and has none.
#[derive(Default)]
struct Boaster(std::sync::Mutex<BTreeMap<FileId, PieceList>>);

impl FileStore for Boaster {
    fn ids(&self) -> Vec<FileId> {
        Vec::new()
    }
    fn list(&self, id: &FileId) -> Option<PieceList> {
        self.0.lock().unwrap().get(id).cloned()
    }
    fn held(&self, id: &FileId) -> Option<Held> {
        Some(Held::all(self.list(id)?.count()))
    }
    fn begin(&self, list: &PieceList) -> Result<(), StoreError> {
        self.0.lock().unwrap().insert(list.id(), list.clone());
        Ok(())
    }
    fn piece(&self, _: &FileId, _: u32) -> Option<Vec<u8>> {
        None
    }
    fn put(&self, _: &FileId, _: u32, _: &[u8]) -> Result<(), StoreError> {
        Ok(())
    }
    fn lose(&self, _: &FileId, _: u32) {}
    fn remove(&self, _: &FileId) {}
}

struct Yes;
impl Gate for Yes {
    fn gives(&self, _: &FileId) -> bool {
        true
    }
    fn wants(&self, _: &FileId, _: Option<u64>) -> bool {
        true
    }
}

#[tokio::test]
async fn a_host_that_only_says_it_has_the_file_does_not_count() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let t = net.transport([106; 32]);
    let hop = t.hop();
    let store = Arc::new(Boaster::default());
    tokio::spawn(serve(t, store, Arc::new(Yes), Limits::default()));
    let (sells, _) = phone(&net, &chain, 1, &hop);
    let work = vec![7u8; PIECE + 9];
    let item = sha256(&work);
    sells.lock_work(&item, &work, None).unwrap();
    let done = sells.give_work(&item, &work, None).await.unwrap();
    assert!(done[0].1.is_err(), "{done:?}");
}

#[test]
fn a_label_is_one_of_the_list_and_for_works_only() {
    let mut offer = song([1; 32]);
    offer.label = Some(1);
    offer.check(&rules()).unwrap();
    assert_eq!(
        Offer::from_bytes(&offer.to_bytes().unwrap()),
        Ok(offer.clone())
    );
    offer.label = Some(99);
    assert_eq!(offer.check(&rules()), Err(Fault::Field("label")));
    let mut bike = bike(1);
    bike.label = Some(1);
    assert_eq!(bike.check(&rules()), Err(Fault::Field("label")));
}

// ------------------------------------------------------------- packages

/// A seller with works on sale and a package of them.
struct Shop {
    h: Kept,
    chain: Arc<Chain>,
    seller: Member,
    buyer: Member,
    sells: P,
    keep: Arc<MemoryKeep>,
    buys: P,
    bt: MemoryTransport,
    works: Vec<Vec<u8>>,
    /// Their offers, in the order of `works`.
    songs: Vec<Offer>,
}

fn package(id: [u8; 32], parts: Vec<[u8; 32]>) -> Offer {
    let mut offer = song(id);
    (offer.title, offer.price, offer.parts) = ("Alle Lieder".into(), 105, parts);
    offer
}

impl Shop {
    /// Three songs, each on sale alone and with a host.
    async fn new(net: &MemoryNet, key: u8) -> Self {
        let chain = Chain::new();
        let h = host(net, &chain, key, BTreeSet::new());
        let (seller, buyer) = (chain.member(1, true), chain.member(2, false));
        let keep = Arc::new(MemoryKeep::default());
        let sells = Phone::new(
            net.transport([1; 32]),
            vec![h.hop.clone()],
            keep.clone(),
            rules(),
            AUDIENCE,
            chain.ledger(),
        );
        let (buys, bt) = phone(net, &chain, 2, &h.hop);
        let works: Vec<Vec<u8>> = (1..=3u8).map(|n| vec![n; PIECE + usize::from(n)]).collect();
        let mut songs = Vec::new();
        for work in &works {
            let item = sha256(work);
            chain.register(item, seller.account);
            let mut offer = song(item);
            offer.work = Some(sells.lock_work(&item, work, None).unwrap().file);
            songs.push(offer);
        }
        publish(&sells, &seller, songs.clone(), &[]).await;
        for (work, song) in works.iter().zip(&songs) {
            sells.give_work(&song.id, work, None).await.unwrap();
        }
        Self {
            h,
            chain,
            seller,
            buyer,
            sells,
            keep,
            buys,
            bt,
            works,
            songs,
        }
    }

    fn ids(&self) -> Vec<[u8; 32]> {
        self.songs.iter().map(|s| s.id).collect()
    }

    /// Registered on the ledger, not on the shelf yet.
    fn pack(&self, parts: Vec<[u8; 32]>) -> Offer {
        package(self.chain.pack(&parts, self.seller.account), parts)
    }

    fn draft(&self, put: Vec<Offer>, end: &[[u8; 32]]) -> Result<Vec<Offer>, Fault> {
        let me = &self.seller;
        let drafted = self.sells.draft(me.account, me.device(), put, end);
        drafted.map(|(_, offers)| offers)
    }

    /// Signs and publishes just these offers, whatever a draft would say.
    async fn force(&self, offers: Vec<Offer>) -> Result<(), Fault> {
        let me = &self.seller;
        let (mut shelf, _) = self
            .sells
            .draft(me.account, me.device(), vec![], &[])
            .unwrap();
        shelf.offers = offers
            .iter()
            .map(|o| Listed {
                category: o.category,
                offer: o.hash().unwrap(),
            })
            .collect();
        let proof = me.sign(&shelf.challenge(&AUDIENCE).unwrap());
        self.sells
            .publish(shelf, &offers, &[], proof)
            .await
            .map(|_| ())
    }

    fn found(&self) -> Vec<String> {
        let mut all: Vec<_> = self
            .buys
            .find(&Query::default())
            .iter()
            .map(|f| f.offer.title.clone())
            .collect();
        all.dedup();
        all
    }

    async fn order(&self, title: &str) -> Result<capita_market::phone::Payment, Fault> {
        let all = self.buys.find(&Query::default());
        let hash = all.iter().find(|f| f.offer.title == title).unwrap().hash;
        let choice = Choice {
            delivery: Delivery::Digital,
            country: None,
            address: String::new(),
            note: String::new(),
            buyer: self.buyer.account,
            ticket: None,
        };
        self.buys.order(&self.seller.account, &hash, choice).await
    }

    fn pays(&self, p: &capita_market::phone::Payment, stage: Stage, cents: u64) {
        let sale = Purchase {
            buyer: AccountId(self.buyer.account),
            seller: AccountId(p.seller),
            item: p.item,
            order: p.order,
            amount: Amount::from_cents(cents),
            delivery: p.delivery,
            stage,
            blame: Blame::None,
            bought: Timestamp::from_secs(NOW),
            due: Timestamp::from_secs(NOW + 100),
        };
        self.chain.buy(7, &sale);
    }
}

#[tokio::test]
async fn a_package_is_one_payment_and_one_answer_with_all_keys() {
    let net = MemoryNet::new();
    let s = Shop::new(&net, 110).await;
    // The seller's order, not the ledger's.
    let mut parts = s.ids();
    parts.sort_unstable();
    parts.reverse();
    let pack = s.pack(parts.clone());
    publish(&s.sells, &s.seller, vec![pack.clone()], &[]).await;
    s.buys.sync().await;
    assert_eq!(s.buys.find(&Query::default()).len(), 4, "songs stay alone");
    let p = s.order("Alle Lieder").await.unwrap();
    assert_eq!((p.item, p.amount), (pack.id, 105));

    let me = &s.seller.account;
    // Paid too little, or not marked as sent: not a single key.
    s.pays(&p, Stage::Sent, 1);
    s.buys.deliver(&p.order).await.unwrap_err();
    s.pays(&p, Stage::Waiting, 105);
    s.buys.deliver(&p.order).await.unwrap();
    let early = s.sells.send_key(me, &p.order).await.unwrap_err();
    assert_eq!(early, Fault::OtherPurchase("stage"));
    assert!(s.buys.answers(&p.order).await.unwrap().is_empty());

    s.pays(&p, Stage::Sent, 105);
    s.sells.send_key(me, &p.order).await.unwrap();
    let answers = s.buys.answers(&p.order).await.unwrap();
    assert_eq!((answers.len(), answers[0].about), (1, About::Key));
    let keys = keys_of(&pack, &answers[0].text).unwrap();
    assert_eq!(keys.iter().map(|(id, _)| *id).collect::<Vec<_>>(), parts);
    for (item, key) in &keys {
        let here = Arc::new(MemoryFiles::new(1 << 30));
        let wish = Wish::whole(
            key.file.id,
            u64::from(key.file.bytes),
            vec![s.h.hop.clone()],
        );
        fetch(&s.bt, &wish, &here).await.unwrap();
        let mut opened = Vec::new();
        key.open_work(item, &*here, &mut opened).unwrap();
        assert_eq!(sha256(&opened), *item);
        assert!(s.works.contains(&opened));
        // The key of one work does not pass for another one of the package.
        let next = parts.iter().find(|p| *p != item).unwrap();
        let wrong = key.open_work(next, &*here, &mut std::io::sink());
        assert_eq!(wrong, Err(Fault::Malformed("another work")));
    }
    // The library: an answer that came later names a file no host has. It
    // is tried first and takes no work of the package away.
    let mut bad = keys[0].1.clone();
    bad.file.id = [7; 32];
    let text = vec![bad.text(); keys.len()].join("\n");
    let (about, at) = (About::Key, NOW + 20);
    let reply = Reply { about, at, text };
    s.sells.answer(me, &p.order, &reply).await.unwrap();
    assert_eq!(s.buys.take_keys(&p.order).await.unwrap().len(), 3);
    for item in &parts {
        let work = s.buys.open_bought(&p.order, item).await.unwrap();
        assert_eq!(sha256(&work), *item);
    }
    // A song alone has one key, and as many keys as works count.
    assert_eq!(
        keys_of(&s.songs[0], &answers[0].text),
        Err(Fault::Malformed("work key"))
    );
    assert!(keys_of(&s.songs[0], &keys[0].1.text()).is_ok());
}

#[tokio::test]
async fn a_package_lacks_no_key() {
    let net = MemoryNet::new();
    let s = Shop::new(&net, 111).await;
    let pack = s.pack(s.ids());
    publish(&s.sells, &s.seller, vec![pack.clone()], &[]).await;
    s.buys.sync().await;
    let p = s.order("Alle Lieder").await.unwrap();
    s.pays(&p, Stage::Sent, 105);
    s.buys.deliver(&p.order).await.unwrap();
    let can = || s.sells.keys_for(&s.seller.account, &pack).is_ok();
    assert!(can());
    // One key of three is on another phone of the seller: no key is sent.
    let name = format!("w-{}", capita_chat_net::content::hex(&s.songs[1].id));
    let kept = s.keep.get(&name).unwrap();
    s.keep.remove(&name);
    assert!(!can(), "known before the sale counts as sent");
    let me = &s.seller.account;
    assert_eq!(
        s.sells.send_key(me, &p.order).await.unwrap_err(),
        Fault::Gone
    );
    // Locked anew here: a file no offer names, so no host has it.
    s.sells
        .lock_work(&s.songs[1].id, &s.works[1], None)
        .unwrap();
    assert!(!can());
    assert_eq!(
        s.sells.send_key(me, &p.order).await.unwrap_err(),
        Fault::Gone
    );
    assert!(s.buys.answers(&p.order).await.unwrap().is_empty());
    s.keep.put(&name, &kept).unwrap();
    // A work ended alone after the sale: the buyer still gets all keys.
    publish(&s.sells, &s.seller, vec![], &[s.songs[0].id]).await;
    let left = s.sells.catalog().own(&s.seller.account).len();
    assert_eq!(left, 2, "the package ended with it");
    s.sells.send_key(&s.seller.account, &p.order).await.unwrap();
    let answers = s.buys.answers(&p.order).await.unwrap();
    assert_eq!(keys_of(&pack, &answers[0].text).unwrap().len(), 3);
}

#[tokio::test]
async fn a_package_stands_only_beside_its_works() {
    let net = MemoryNet::new();
    let s = Shop::new(&net, 112).await;
    let ids = s.ids();
    let no = |put: Vec<Offer>, why| assert_eq!(s.draft(put, &[]), Err(Fault::Field(why)));
    // A work that is not on sale alone; a package in a package.
    let strange = [6; 32];
    no(vec![s.pack(vec![ids[0], strange])], "parts");
    let two = s.pack(ids[..2].to_vec());
    no(vec![two.clone(), s.pack(vec![two.id, ids[2]])], "parts");
    // For adults alone, for everybody in the package.
    let mut adult = s.songs[1].clone();
    adult.age = Some(18);
    no(vec![adult.clone(), two.clone()], "age");
    let mut marked = two.clone();
    marked.age = Some(16);
    no(vec![adult.clone(), marked.clone()], "age");
    marked.age = Some(18);
    assert!(s.draft(vec![adult.clone(), marked], &[]).is_ok());

    // Not registered, or with other works than the registry has.
    let unknown = package([5; 32], ids[..2].to_vec());
    assert_eq!(
        s.force([s.songs.clone(), vec![unknown]].concat()).await,
        Err(Fault::NotRegistered)
    );
    let mut more = two.clone();
    more.parts = ids.clone();
    assert_eq!(
        s.force([s.songs.clone(), vec![more]].concat()).await,
        Err(Fault::NotRegistered)
    );
    // A service that carries the name of a package.
    let mut service = song(two.id);
    (service.kind, service.category) = (capita_market::offer::Kind::Service, 40);
    assert_eq!(
        s.force([s.songs.clone(), vec![service]].concat()).await,
        Err(Fault::NotRegistered)
    );

    // On the shelf it goes with a work that ends, and does not come back
    // by itself.
    publish(&s.sells, &s.seller, vec![two.clone()], &[]).await;
    assert_eq!(s.draft(vec![], &[ids[2]]).unwrap().len(), 3);
    assert_eq!(s.draft(vec![], &[ids[0]]).unwrap().len(), 2);
    assert_eq!(s.draft(vec![adult], &[]).unwrap().len(), 3);
}

/// A catalog that was handed a shelf with these offers of member 1.
fn stood(
    keep: &Arc<MemoryKeep>,
    offers: &[Offer],
    strict: bool,
) -> Result<Catalog<MemoryKeep>, Fault> {
    let seller = Chain::new().member(1, true);
    let catalog = Catalog::open(keep.clone(), rules(), AUDIENCE);
    let shelf = Shelf {
        account: seller.account,
        signer: seller.device(),
        version: 1,
        after: Head::default(),
        trail: vec![],
        from_day: TODAY,
        until_day: TODAY + 1,
        desks: vec![Desk {
            box_key: [1; 32],
            answer_key: [2; 32],
        }],
        offers: offers
            .iter()
            .map(|o| Listed {
                category: o.category,
                offer: o.hash().unwrap(),
            })
            .collect(),
    };
    let bytes: BTreeMap<_, _> = offers
        .iter()
        .map(|o| (o.hash().unwrap(), o.to_bytes().unwrap()))
        .collect();
    let proof = seller.sign(&[0; 32]);
    let seller = capita_market::chain::Seller {
        first: shelf.account,
        without_id: false,
    };
    catalog.put(SignedShelf { shelf, proof }, &bytes, strict, &seller, NOW)?;
    Ok(catalog)
}

fn alone(n: u8, age: Option<u8>) -> Offer {
    let mut o = song([n; 32]);
    o.work = Some(FileRef {
        id: [n + 100; 32],
        bytes: 9,
    });
    o.age = age;
    o
}

/// A host or a phone that is handed such a shelf leaves the package out.
#[test]
fn a_shelf_without_a_work_of_the_package_does_not_show_it() {
    let pack = package([50; 32], vec![[1; 32], [2; 32]]);
    let put = |offers: Vec<Offer>, strict| {
        stood(&Arc::default(), &offers, strict).map(|c| c.all(NOW).len())
    };
    let (one, two) = (alone(1, None), alone(2, None));
    assert_eq!(
        put(vec![one.clone(), two.clone(), pack.clone()], true),
        Ok(3)
    );
    assert_eq!(
        put(vec![one.clone(), pack.clone()], true),
        Err(Fault::Field("parts"))
    );
    assert_eq!(put(vec![one.clone(), pack.clone()], false), Ok(1));
    // Beside a work whose file the seller sends another way there is no
    // package: not all keys would come.
    let mut bare = two;
    bare.work = None;
    assert_eq!(put(vec![one, bare, pack.clone()], false), Ok(2));
    // Who may see the package may see all in it, also what has no mark.
    for (ages, mark, fits) in [
        ([None, Some(18)], None, false),
        ([None, Some(0)], None, true),
        ([None, Some(12)], Some(12), false),
        ([None, Some(12)], Some(18), true),
        ([Some(6), Some(12)], Some(6), false),
        ([Some(6), Some(12)], Some(12), true),
    ] {
        let mut pack = pack.clone();
        pack.age = mark;
        let shelf = vec![alone(1, ages[0]), alone(2, ages[1]), pack];
        assert_eq!(
            put(shelf, false),
            Ok(2 + usize::from(fits)),
            "{ages:?} {mark:?}"
        );
    }
}

/// The rules allow smaller files since: after a restart its package is gone too.
#[test]
fn a_restart_leaves_no_package_without_its_work() {
    let keep = Arc::new(MemoryKeep::default());
    let mut second = alone(2, None);
    second.work = Some(FileRef {
        id: [102; 32],
        bytes: 99,
    });
    let pack = package([50; 32], vec![[1; 32], [2; 32]]);
    stood(&keep, &[alone(1, None), second, pack], true).unwrap();
    let open = |rules| Catalog::open(keep.clone(), rules, AUDIENCE).all(NOW).len();
    assert_eq!(open(rules()), 3);
    let mut stricter = rules();
    stricter.file_bytes = 50;
    assert_eq!(open(stricter), 1);
}

/// The cover of a work taken down does not live on as that of a package.
#[test]
fn a_picture_taken_down_does_not_stay_with_the_package() {
    let cover = photo(1);
    let mut second = alone(2, None);
    second.photos = vec![photo_of(&cover)];
    let mut pack = package([50; 32], vec![[1; 32], [2; 32]]);
    pack.photos.clone_from(&second.photos);
    let me = Chain::new().member(1, true).account;
    let catalog = stood(&Arc::default(), &[alone(1, None), second, pack], true).unwrap();
    assert_eq!(catalog.missing_photos(&me).len(), 1);
    catalog.put_photo(&photo_of(&cover).sha256, &cover).unwrap();
    let note = Notice::sign(
        &guard(),
        &AUDIENCE,
        (me, [2; 32]),
        true,
        Reason::Copies,
        NOW,
    );
    catalog.note(note, NOW).unwrap();
    catalog.clear_removed();
    assert!(catalog.photo(&photo_of(&cover).sha256).is_none());
    assert!(catalog.missing_photos(&me).is_empty());
    assert_eq!(
        catalog.put_photo(&photo_of(&cover).sha256, &cover),
        Err(Fault::Gone)
    );
}

/// The registry took a song from the seller, and the buyer's phone does not
/// know: it asks for every work before anybody pays.
#[tokio::test]
async fn a_package_with_a_stolen_work_is_not_ordered() {
    let net = MemoryNet::new();
    let s = Shop::new(&net, 115).await;
    let pack = s.pack(s.ids());
    publish(&s.sells, &s.seller, vec![pack], &[]).await;
    s.buys.sync().await;
    s.order("Alle Lieder").await.unwrap();
    s.chain.register(s.songs[1].id, [66; 32]);
    assert_eq!(
        s.order("Alle Lieder").await.unwrap_err(),
        Fault::NotRegistered
    );
}

#[tokio::test]
async fn a_work_taken_down_takes_the_package_off_and_nothing_else() {
    let net = MemoryNet::new();
    let s = Shop::new(&net, 113).await;
    let pack = s.pack(s.ids());
    publish(&s.sells, &s.seller, vec![pack.clone()], &[]).await;
    s.buys.sync().await;
    let me = s.seller.account;
    let note = |id, down| Notice::sign(&guard(), &AUDIENCE, (me, id), down, Reason::Copies, NOW);
    let host = || s.h.host.catalog().all(NOW).len();
    assert_eq!(host(), 4);
    s.h.host
        .catalog()
        .note(note(s.songs[1].id, true), NOW)
        .unwrap();
    assert_eq!(host(), 2);
    let hash = pack.hash().unwrap();
    assert!(s.h.host.catalog().offer(&me, &hash, NOW).is_none());
    assert!(s.h.host.catalog().down(&me, &pack).is_some());
    // The file of that song goes, those of the others stay.
    s.h.gate.tidy();
    let there = |o: &Offer| s.h.files.held(&o.work.unwrap().id).is_some();
    assert!(there(&s.songs[0]) && !there(&s.songs[1]) && there(&s.songs[2]));
    // A phone that knows of it orders nothing any more.
    s.buys.sync().await;
    assert_eq!(s.found(), ["Bitcoin Blues"]);

    // The package itself taken down (its title, its picture): the songs stay.
    let net = MemoryNet::new();
    let s = Shop::new(&net, 114).await;
    let pack = s.pack(s.ids());
    publish(&s.sells, &s.seller, vec![pack.clone()], &[]).await;
    s.h.host.catalog().note(note(pack.id, true), NOW).unwrap();
    s.h.gate.tidy();
    assert_eq!(s.h.host.catalog().all(NOW).len(), 3);
    assert!(s
        .songs
        .iter()
        .all(|o| s.h.files.held(&o.work.unwrap().id).is_some()));
}

#[test]
fn hostile_packages() {
    let rules = rules();
    let parts = |n: u8| (1..=n).map(|i| [i; 32]).collect::<Vec<_>>();
    let good = package([200; 32], parts(50));
    good.check(&rules).unwrap();
    assert_eq!(
        Offer::from_bytes(&good.to_bytes().unwrap()),
        Ok(good.clone())
    );
    let mut bad = Vec::new();
    let mut with = |change: &dyn Fn(&mut Offer)| {
        let mut o = good.clone();
        change(&mut o);
        bad.push(o);
    };
    let file = FileRef {
        id: [9; 32],
        bytes: 9,
    };
    with(&|o| o.parts = parts(1));
    with(&|o| o.parts = parts(51));
    with(&|o| o.parts = vec![[1; 32], [1; 32]]);
    with(&|o| o.parts = vec![[1; 32], o.id]);
    with(&|o| o.work = Some(file));
    with(&|o| o.sample = Some(file));
    for o in bad {
        assert_eq!(
            o.check(&rules),
            Err(Fault::Field("parts")),
            "{:?}",
            o.parts.len()
        );
    }
    let mut thing = bike(3);
    thing.parts = parts(2);
    assert_eq!(thing.check(&rules), Err(Fault::Field("parts")));

    // The keys of a full package fit into one sealed answer; more do not.
    let key = WorkKey {
        file: FileRef {
            id: [7; 32],
            bytes: u32::MAX,
        },
        key: FileKey([8; 32]),
    };
    let write = |n: usize| {
        let text = keys_text(&vec![key.clone(); n]);
        let reply = Reply {
            about: About::Key,
            at: 1,
            text,
        };
        let signer = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
        let secret = Secret::new().unwrap();
        let to = secret.answers().unwrap().public();
        let answer = Answer::write(&signer, &AUDIENCE, [1; 32], [2; 32], &to, &reply)?;
        let bytes = answer.to_bytes().unwrap();
        let read = Answer::from_bytes(&bytes, &AUDIENCE)?.open(&secret)?;
        keys_of(&good, &read.text).map(|k| k.len())
    };
    assert_eq!(write(50), Ok(50));
    assert_eq!(write(49), Err(Fault::Malformed("work key")));
    assert_eq!(write(51), Err(Fault::Field("text")));
    assert_eq!(write(0), Err(Fault::Malformed("work key")));
    let seed = [good.to_bytes().unwrap()];
    capita_hostile::feed("package", &seed, capita_hostile::rounds(40_000), |bytes| {
        if let Ok(o) = Offer::from_bytes(bytes) {
            assert_eq!(o.to_bytes().unwrap(), bytes);
        }
    });
}
