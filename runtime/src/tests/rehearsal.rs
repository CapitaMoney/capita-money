// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The dress rehearsal of the market (ADR 0190): invented people sell and
//! buy for weeks, each with an own phone, through hosts of which one hands
//! out false pieces and one never answers, on this very ledger. Lines break,
//! phones start again, sellers go away, works are taken down. At the end
//! every cent and every file is where it belongs.
//!
//! A short form runs with the tests. By hand, longer:
//! `CAPITA_REHEARSAL_PEOPLE=120 CAPITA_REHEARSAL_DAYS=30 CAPITA_REHEARSAL_SEEDS=3
//! cargo test --release -p capita-runtime --features try-runtime rehearsal -- --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use super::market::{act, buy, joins, raw, rules, song};
use super::*;
use capita_chat::reach::Hop;
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::locked::OPEN_PIECE;
use capita_chat_net::files::serve::{serve as serve_files, Limits};
use capita_chat_net::files::store::{FileStore, StoreError};
use capita_chat_net::files::{FileId, Held, PieceList, PIECE};
use capita_chat_net::live::Source;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::transport::BoxFuture;
use capita_core::escrow::{Delivery, Stage, Verdict};
use capita_economy::people::Dice;
use capita_goods::case::{Check, Finding};
use capita_goods::fingerprint::ContentHash;
use capita_keys::encoding::sha256;
use capita_market::catalog::{FolderKeep, Keep, MemoryKeep};
use capita_market::chain::Ledger;
use capita_market::files::FileGate;
use capita_market::net::{serve, Host};
use capita_market::offer::Offer;
use capita_market::order::{About, Reply};
use capita_market::phone::{Choice, Payment, Phone};
use capita_market::search::Query;
use capita_market::Fault;
use frame_support::storage::unhashed::get_raw;

type P = Phone<MemoryTransport, Pocket>;
/// A host: its shelves, its files, and who may have them.
type Serves = (Arc<Host<FolderKeep>>, Arc<FolderFiles>, Arc<FileGate>);
type Trade = pallet_capita_market::Call<Runtime>;
type Shop = pallet_capita_works::Call<Runtime>;

/// Hands out changed pieces, whatever it was given.
const LIAR: [u8; 32] = [240; 32];
/// Takes every connection and never says a word.
const SILENT: [u8; 32] = [241; 32];
const HONEST: [[u8; 32]; 2] = [[242; 32], [243; 32]];
/// New works wait this long before their sellers are paid (rule 28).
const HOLD_DAYS: u64 = 14;
/// Longer than any sale can stay open (`market.escrow.max_hold`).
const QUIET_DAYS: u64 = 62;

/// The node the phones ask; it can be cut off.
struct Node {
    cut_off: Arc<AtomicBool>,
    asked: Arc<AtomicU64>,
    /// How long an answer takes, in milliseconds.
    far: Arc<AtomicU64>,
}

impl Source for Node {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let answer = if self.cut_off.load(Ordering::SeqCst) {
            Err("cut off".to_string())
        } else {
            Ok(get_raw(&address))
        };
        let far = Duration::from_millis(self.far.load(Ordering::SeqCst));
        Box::pin(async move {
            if !far.is_zero() {
                tokio::time::sleep(far).await;
            }
            answer
        })
    }
}

/// A store whose pieces are not what the list says.
struct Liar(Arc<FolderFiles>);

impl FileStore for Liar {
    fn ids(&self) -> Vec<FileId> {
        self.0.ids()
    }
    fn list(&self, id: &FileId) -> Option<PieceList> {
        self.0.list(id)
    }
    fn held(&self, id: &FileId) -> Option<Held> {
        self.0.held(id)
    }
    fn begin(&self, list: &PieceList) -> Result<(), StoreError> {
        self.0.begin(list)
    }
    fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>> {
        let mut bytes = self.0.piece(id, index)?;
        bytes.iter_mut().take(9).for_each(|b| *b ^= 0x55);
        Some(bytes)
    }
    fn put(&self, id: &FileId, index: u32, bytes: &[u8]) -> Result<(), StoreError> {
        self.0.put(id, index, bytes)
    }
    fn lose(&self, _: &FileId, _: u32) {}
    fn remove(&self, id: &FileId) {
        self.0.remove(id);
    }
}

/// What a phone keeps; it can be full.
#[derive(Default)]
struct Pocket {
    keep: MemoryKeep,
    full: AtomicBool,
}

impl Pocket {
    fn fills(&self, full: bool) {
        self.full.store(full, Ordering::SeqCst);
    }
}

impl Keep for Pocket {
    fn names(&self) -> Vec<String> {
        self.keep.names()
    }
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.keep.get(name)
    }
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.full.load(Ordering::SeqCst) {
            return Err("no room".into());
        }
        self.keep.put(name, bytes)
    }
    fn remove(&self, name: &str) {
        self.keep.remove(name);
    }
}

/// What a buyer and a seller do with a sale once it is paid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    /// Sent, looked at, „received, all fine".
    Fine,
    /// Sent; the buyer never says anything.
    Silent,
    /// Never sent; the buyer cancels when the time for it is over.
    Late,
    /// Never sent, and the buyer forgets it, too.
    Forgotten,
    /// The seller gives the Capita back instead of sending.
    GivenBack,
    /// Sent, complained; decided for the buyer.
    Refund,
    /// Sent, complained; decided for the seller.
    Release,
    /// Sent, complained; nobody ever decides.
    Undecided,
}

impl Fate {
    const ALL: [Self; 8] = [
        Self::Fine,
        Self::Silent,
        Self::Late,
        Self::Forgotten,
        Self::GivenBack,
        Self::Refund,
        Self::Release,
        Self::Undecided,
    ];
    const fn is_sent(self) -> bool {
        !matches!(self, Self::Late | Self::Forgotten | Self::GivenBack)
    }
    const fn end(self) -> Stage {
        match self {
            Self::Fine | Self::Silent | Self::Release => Stage::Paid,
            _ => Stage::Refunded,
        }
    }
}

struct Human {
    n: u8,
    keep: Arc<Pocket>,
    phone: P,
    /// What the ledger must say at the end, kept beside it.
    cents: i64,
}

/// What a finder still gets out of a seller's sales with a number below
/// `before`.
struct Owed {
    seller: usize,
    finder: usize,
    left: i64,
    before: u64,
}

#[derive(Clone)]
struct Good {
    seller: usize,
    id: [u8; 32],
    price: u64,
    delivery: Delivery,
    /// The works in it with their bytes: one, those of a package, or none.
    works: Vec<([u8; 32], Arc<Vec<u8>>)>,
    taken_down: bool,
}

struct Sale {
    number: u64,
    buyer: usize,
    good: usize,
    pay: Payment,
    fate: Fate,
    day: u64,
    end: Option<Stage>,
}

struct World {
    dice: Dice,
    tokio: tokio::runtime::Runtime,
    net: MemoryNet,
    cut_off: Arc<AtomicBool>,
    asked: Arc<AtomicU64>,
    far: Arc<AtomicU64>,
    dir: PathBuf,
    hosts: Vec<Serves>,
    _silent: MemoryTransport,
    people: Vec<Human>,
    goods: Vec<Good>,
    sales: Vec<Sale>,
    block: BlockNumber,
    secs: u64,
    songs: u32,
    owed: Option<Owed>,
    seen: BTreeMap<String, u32>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn service() -> sp_core::ed25519::Pair {
    sp_core::ed25519::Pair::from_seed(&[9; 32])
}

/// Runs `f` until it has been asked `polls` times, then lets it fall: a
/// line that breaks, an app that is closed in the middle.
async fn cut<F: Future>(f: F, polls: u32) -> Option<F::Output> {
    let (mut f, mut n) = (pin!(f), 0);
    std::future::poll_fn(|cx| {
        n += 1;
        if n > polls {
            return Poll::Ready(None);
        }
        f.as_mut().poll(cx).map(Some)
    })
    .await
}

fn sign(n: u8, challenge: &[u8; 32]) -> Proof {
    Proof::Ed25519(device(n).0.sign(challenge).0)
}

impl World {
    fn new(seed: u64, people: u8) -> Self {
        let tokio = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            // Waiting for a host that says nothing takes no real time.
            .start_paused(true)
            .build()
            .unwrap();
        let name = format!("capita-rehearsal-{}-{seed}-{people}", std::process::id());
        let mut w = Self {
            dice: Dice::new(seed),
            tokio,
            net: MemoryNet::new(),
            cut_off: Arc::default(),
            asked: Arc::default(),
            far: Arc::default(),
            dir: std::env::temp_dir().join(name),
            hosts: vec![],
            _silent: MemoryNet::new().transport(SILENT),
            people: vec![],
            goods: vec![],
            sales: vec![],
            block: 1,
            secs: 0,
            songs: 0,
            owed: None,
            seen: BTreeMap::new(),
        };
        crate::configs::MarketOpen::set(&true);
        PersonPerDay::set(&100_000);
        start_block(1, 0);
        crate::configs::DecidersRules::set(&pallet_capita_deciders::Rules {
            on: true,
            ..crate::deciders::rules()
        });
        let board = [Alice, Bob, Eve].map(|who| who.to_account_id()).to_vec();
        assert_ok!(crate::Deciders::set_board(
            RuntimeOrigin::root(),
            board.try_into().unwrap()
        ));
        for n in 1..=people {
            joins(n);
            w.next_block(6);
        }
        w._silent = w.net.transport(SILENT);
        for key in [LIAR, HONEST[0], HONEST[1]] {
            w.opens_host(key);
        }
        for n in 1..=people {
            let keep = Arc::new(Pocket::default());
            let phone = w.phone(n, &keep);
            w.people.push(Human {
                n,
                keep,
                phone,
                cents: 0,
            });
        }
        let key = Some(service().public().0);
        assert_ok!(crate::Works::set_checker(RuntimeOrigin::root(), 0, key));
        w.pass(3 * DAY);
        w.payday();
        w
    }

    fn ledger(&self) -> Arc<Ledger> {
        let clock = Arc::new(|| Capita::now().secs());
        let node = Arc::new(Node {
            cut_off: self.cut_off.clone(),
            asked: self.asked.clone(),
            far: self.far.clone(),
        });
        Arc::new(Ledger::new(node, clock, 0, 600))
    }

    fn opens_host(&mut self, key: [u8; 32]) {
        let dir = self.dir.join(format!("{}", key[0]));
        let keep = Arc::new(FolderKeep::open(dir.join("market")).unwrap());
        let host = Host::new(keep, rules(true), Keys::audience(), self.ledger(), 1_000);
        let host = Arc::new(host);
        let files = Arc::new(FolderFiles::open(dir.join("files"), 1 << 32).unwrap());
        let gate = FileGate::new(files.clone(), Some(host.clone()), BTreeSet::new());
        let gate = Arc::new(gate);
        let t = self.net.transport(key);
        let (h, f, g) = (host.clone(), files.clone(), gate.clone());
        self.tokio.block_on(async {
            tokio::spawn(serve(t.clone(), h));
            if key == LIAR {
                tokio::spawn(serve_files(t, Arc::new(Liar(f)), g, Limits::default()));
            } else {
                tokio::spawn(serve_files(t, f, g, Limits::default()));
            }
        });
        self.hosts.push((host, files, gate));
    }

    /// The false host stands first on every list, the silent one on some.
    fn phone(&self, n: u8, keep: &Arc<Pocket>) -> P {
        let mut hosts = vec![Hop::key(LIAR), Hop::key(HONEST[0]), Hop::key(HONEST[1])];
        if n.is_multiple_of(4) {
            hosts.insert(0, Hop::key(SILENT));
        }
        let t = self.net.transport([n; 32]);
        Phone::new(
            t,
            hosts,
            keep.clone(),
            rules(true),
            Keys::audience(),
            self.ledger(),
        )
    }

    /// The app is closed and opened again.
    fn restart(&mut self, who: usize) {
        let (n, keep) = (self.people[who].n, self.people[who].keep.clone());
        self.people[who].phone = self.phone(n, &keep);
        self.count("app closed and opened");
    }

    fn count(&mut self, what: &str) {
        *self.seen.entry(what.into()).or_default() += 1;
    }

    // ------------------------------------------------------------ the ledger

    fn next_block(&mut self, secs: u64) {
        end_block();
        self.block += 1;
        self.secs += secs;
        start_block(self.block, self.secs);
    }

    /// Time goes by, a block a day at least.
    fn pass(&mut self, secs: u64) {
        let mut left = secs;
        while left > 0 {
            let step = left.min(DAY);
            self.next_block(step);
            left -= step;
            // Here a day has one block, on the chain about 14 000: as many
            // as it takes to settle what is due.
            while settles_something() {
                self.next_block(6);
            }
        }
        self.note_ends();
    }

    /// An action of a member; a block that is full makes way for the next.
    fn says(&mut self, who: usize, call: impl Into<RuntimeCall>) -> sp_runtime::DispatchResult {
        if System::block_weight().total().ref_time() > 200_000_000_000 {
            self.next_block(6);
        }
        act(self.people[who].n, call)
    }

    fn payday(&mut self) {
        for who in 0..self.people.len() {
            let before = self.on_ledger(who);
            assert_ok!(self.says(who, pallet_capita::Call::claim {}));
            self.people[who].cents += self.on_ledger(who) - before;
        }
    }

    fn on_ledger(&self, who: usize) -> i64 {
        super::market::cents_of(self.people[who].n)
    }

    fn can_spend(&self, who: usize) -> u64 {
        super::market::spendable(self.people[who].n)
            .try_into()
            .unwrap()
    }

    /// Sales that ended since: before the ledger forgets them, and against
    /// what was to become of them.
    fn note_ends(&mut self) {
        for s in self.sales.iter_mut().filter(|s| s.end.is_none()) {
            let stage = pallet_capita_market::Purchases::<Runtime>::get(s.number)
                .expect("an open sale is not forgotten")
                .stage;
            if !matches!(stage, Stage::Paid | Stage::Refunded) {
                continue;
            }
            let good = &self.goods[s.good];
            // Taken down while the earnings still waited: back to the buyer.
            let want = if good.taken_down && stage == Stage::Refunded {
                Stage::Refunded
            } else {
                s.fate.end()
            };
            assert_eq!(stage, want, "sale {} ({:?})", s.number, s.fate);
            s.end = Some(stage);
            if stage == Stage::Paid {
                let cents = i64::try_from(s.pay.amount).unwrap();
                // A finder first, out of the sales from before (rule 28).
                let mut part = 0;
                if let Some(owed) = &mut self.owed {
                    if owed.seller == good.seller && s.number < owed.before {
                        part = cents.min(owed.left);
                        owed.left -= part;
                        self.people[owed.finder].cents += part;
                    }
                }
                self.people[s.buyer].cents -= cents;
                self.people[good.seller].cents += cents - part;
            }
        }
    }

    // --------------------------------------------------------------- selling

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 8);
        while out.len() < len {
            out.extend(self.dice.throw().to_le_bytes());
        }
        out.truncate(len);
        out
    }

    /// Hands a work in, and the checking service finds nothing against it.
    fn registers(&mut self, seller: usize, item: [u8; 32]) {
        let hash = ContentHash(item);
        assert_ok!(self.says(seller, Shop::offer { item: hash }));
        let first = Capita::id(device(self.people[seller].n).2);
        let check = Check {
            service: 0,
            case: pallet_capita_works::CaseOf::<Runtime>::get(first, hash).unwrap(),
            item: hash,
            prints: item,
            finding: Finding::New,
        };
        let signature = service().sign(&check.bytes(&crate::Works::audience())).0;
        assert_ok!(crate::Works::found(RuntimeOrigin::none(), check, signature));
    }

    /// One change of the own shelf, at all honest hosts that are there.
    fn publishes(&mut self, seller: usize, put: Vec<Offer>, end: &[[u8; 32]]) -> Result<(), Fault> {
        let Human { n, phone, .. } = &self.people[seller];
        let (me, key) = (raw(*n), device(*n).1);
        let (shelf, offers) = phone.draft(me, key, put, end)?;
        let proof = sign(*n, &shelf.challenge(&Keys::audience())?);
        let done = self
            .tokio
            .block_on(phone.publish(shelf, &offers, &[], proof))?;
        assert!(done.iter().any(|(_, r)| r.is_ok()), "{done:?}");
        Ok(())
    }

    /// A work of so many bytes: registered, locked, on the shelf, at the
    /// hosts – with a break in the middle of the way there.
    fn sells_work(&mut self, seller: usize, len: usize, price: u64) -> usize {
        self.songs += 1;
        let title = format!("Work {}", self.songs);
        let work = Arc::new(self.bytes(len));
        let item = sha256(&work);
        self.registers(seller, item);
        let taste = (len > 1_000).then(|| work[..500].to_vec());
        let own = self.people[seller]
            .phone
            .lock_work(&item, &work, taste.as_deref())
            .unwrap();
        let offer = Offer {
            id: item,
            title,
            price,
            work: Some(own.file),
            sample: own.sample,
            ..song()
        };
        self.publishes(seller, vec![offer], &[]).unwrap();
        let polls = self.dice.below(60);
        let phone = &self.people[seller].phone;
        let given = self
            .tokio
            .block_on(cut(phone.give_work(&item, &work, taste.as_deref()), polls));
        if given.is_none() {
            self.count("upload broken off and taken up again");
            self.restart(seller);
        }
        let phone = &self.people[seller].phone;
        let done = self
            .tokio
            .block_on(phone.give_work(&item, &work, taste.as_deref()))
            .unwrap();
        for (host, r) in &done {
            // Nobody counts on a host that only says it has the file.
            assert_eq!(HONEST.contains(host), r.is_ok(), "{host:?} {r:?}");
        }
        self.goods.push(Good {
            seller,
            id: item,
            price,
            delivery: Delivery::Digital,
            works: vec![(item, work)],
            taken_down: false,
        });
        self.goods.len() - 1
    }

    fn sells_thing(&mut self, seller: usize, price: u64, delivery: Delivery) {
        let id = sha256(&self.dice.throw().to_le_bytes());
        let offer = Offer {
            id,
            title: format!("Thing {}", self.goods.len()),
            price,
            ..super::market::bike()
        };
        self.publishes(seller, vec![offer], &[]).unwrap();
        self.goods.push(Good {
            seller,
            id,
            price,
            delivery,
            works: vec![],
            taken_down: false,
        });
    }

    fn sells_package(&mut self, seller: usize, of: &[usize], price: u64) {
        let works: Vec<_> = of
            .iter()
            .flat_map(|g| self.goods[*g].works.clone())
            .collect();
        let mut ids: Vec<_> = works.iter().map(|w| ContentHash(w.0)).collect();
        ids.sort_unstable();
        assert_ok!(self.says(
            seller,
            Shop::pack {
                works: ids.clone().try_into().unwrap()
            }
        ));
        let first = Capita::id(device(self.people[seller].n).2);
        let offer = Offer {
            id: crate::Works::package_name(&first, &ids),
            title: format!("Package {}", self.goods.len()),
            price,
            parts: works.iter().map(|w| w.0).collect(),
            ..song()
        };
        let id = offer.id;
        self.publishes(seller, vec![offer], &[]).unwrap();
        self.goods.push(Good {
            seller,
            id,
            price,
            delivery: Delivery::Digital,
            works,
            taken_down: false,
        });
    }

    /// Every third person has a shop: a thing to be sent, one to be fetched,
    /// works around the borders of a piece, a package.
    fn shops_open(&mut self) {
        for seller in (0..self.people.len()).step_by(3) {
            self.sells_thing(seller, 40, Delivery::Shipping);
            self.sells_thing(seller, 55, Delivery::PickUp);
            let sizes = [1, OPEN_PIECE, OPEN_PIECE + 1, 3 * PIECE + 5];
            let size = sizes[usize::from(self.people[seller].n / 3) % 4];
            let a = self.sells_work(seller, size, 7);
            let b = self.sells_work(seller, 20_000, 1);
            self.sells_package(seller, &[a, b], 6);
        }
    }

    // ---------------------------------------------------------------- buying

    fn choice(&self, buyer: usize, delivery: Delivery) -> Choice {
        Choice {
            delivery,
            country: (delivery == Delivery::Shipping).then_some(*b"DE"),
            address: match delivery {
                Delivery::Shipping => "Erika Muster, Weg 1".into(),
                _ => String::new(),
            },
            note: String::new(),
            buyer: raw(self.people[buyer].n),
            ticket: None,
        }
    }

    fn orders(&self, buyer: usize, good: usize) -> Result<Payment, Fault> {
        let good = &self.goods[good];
        let phone = &self.people[buyer].phone;
        self.tokio.block_on(async {
            phone.sync().await;
            let all = phone.find(&Query::default());
            let one = all
                .iter()
                .find(|f| f.offer.id == good.id)
                .ok_or(Fault::Gone)?;
            let choice = self.choice(buyer, good.delivery);
            phone.order(&one.seller, &one.hash, choice).await
        })
    }

    /// Pays on the ledger; then the letter goes to the hosts.
    fn pays(&mut self, buyer: usize, good: usize, pay: Payment, fate: Fate) -> usize {
        assert_eq!(self.says(buyer, buy(&pay)), Ok(()));
        // An impatient finger, or an app that did not see the answer.
        if self.dice.one_in_thousand(200) {
            assert!(self.says(buyer, buy(&pay)).is_err(), "paid twice");
            self.restart(buyer);
            self.count("paid once although sent twice");
        }
        let phone = &self.people[buyer].phone;
        let (number, _) = self.tokio.block_on(phone.stands(&pay.order)).unwrap();
        let there = self.tokio.block_on(phone.deliver(&pay.order)).unwrap();
        assert!(there.iter().any(|(_, r)| r.is_ok()), "{there:?}");
        self.sales.push(Sale {
            number,
            buyer,
            good,
            pay,
            fate,
            day: self.secs / DAY,
            end: None,
        });
        self.count(&format!("sale: {fate:?}"));
        self.sales.len() - 1
    }

    /// Somebody buys something, or cannot.
    fn shops(&mut self) {
        let buyer = self.pick(self.people.len());
        let good = self.pick(self.goods.len());
        let g = self.goods[good].clone();
        if g.seller == buyer {
            return;
        }
        if self.dice.one_in_thousand(50) {
            // The node is away: nothing is prepared that nobody can check.
            self.cut_off.store(true, Ordering::SeqCst);
            assert!(self.orders(buyer, good).is_err());
            self.cut_off.store(false, Ordering::SeqCst);
            self.count("node away, nothing ordered");
        }
        let ordered = self.orders(buyer, good);
        if g.taken_down {
            assert!(ordered.is_err(), "sold although taken down");
            self.count("taken down: no longer sold");
            return;
        }
        let pay = ordered.unwrap_or_else(|e| panic!("good {good} of {}: {e:?}", g.seller));
        let fee = if g.delivery == Delivery::Shipping {
            300
        } else {
            0
        };
        assert_eq!(pay.amount, g.price + fee);
        if self.can_spend(buyer) < pay.amount {
            assert!(self.says(buyer, buy(&pay)).is_err());
            let phone = &self.people[buyer].phone;
            let told = self.tokio.block_on(phone.deliver(&pay.order));
            assert_eq!(told.unwrap_err(), Fault::NotBought);
            phone.forget(&pay.order);
            self.count("not enough Capita: nothing sent to anybody");
            return;
        }
        let fate = match self.dice.below(10) {
            0..=2 => Fate::Fine,
            n => Fate::ALL[usize::try_from(n).unwrap() - 2],
        };
        // Handed over: the buyer has it and says so, or there was no meeting.
        let fate = match (g.delivery, fate) {
            (Delivery::PickUp, f) if f.is_sent() && f != Fate::Fine => Fate::Late,
            (_, f) => f,
        };
        let sale = self.pays(buyer, good, pay, fate);
        self.goes_on(sale);
    }

    fn pick(&mut self, end: usize) -> usize {
        usize::try_from(self.dice.below(u32::try_from(end).unwrap())).unwrap()
    }

    /// The seller answers, the buyer looks and says something – or not.
    fn goes_on(&mut self, sale: usize) {
        let Sale {
            number,
            buyer,
            good,
            pay,
            fate,
            ..
        } = self.sales[sale];
        let good = self.goods[good].clone();
        let seller = good.seller;
        let me = raw(self.people[seller].n);
        if fate == Fate::GivenBack {
            assert_ok!(self.says(seller, Trade::give_back { number }));
        }
        if !fate.is_sent() {
            self.has_nothing(buyer, &good, &pay);
            return;
        }
        let phone = &self.people[seller].phone;
        let got = self.tokio.block_on(phone.ordered(&me, &pay.order)).unwrap();
        assert_eq!((got.number, got.fits), (number, Ok(())));
        if good.delivery == Delivery::PickUp {
            assert!(self.says(seller, Trade::sent { number }).is_err());
        } else if good.works.is_empty() {
            let gone = Reply {
                about: About::Sent,
                at: Capita::now().secs(),
                text: "RR 123".into(),
            };
            self.tokio
                .block_on(phone.answer(&me, &pay.order, &gone))
                .unwrap();
            assert_ok!(self.says(seller, Trade::sent { number }));
            let phone = &self.people[buyer].phone;
            let said = self.tokio.block_on(phone.answers(&pay.order)).unwrap();
            assert_eq!(said, vec![gone]);
        } else {
            // No key before the ledger has the sale as sent.
            let early = self.tokio.block_on(phone.send_key(&me, &pay.order));
            assert_eq!(early.unwrap_err(), Fault::OtherPurchase("stage"));
            assert_ok!(self.says(seller, Trade::sent { number }));
            if self.dice.one_in_thousand(200) {
                self.restart(seller);
            }
            let phone = &self.people[seller].phone;
            let sent = self.tokio.block_on(phone.send_key(&me, &pay.order));
            let sent = sent.unwrap();
            assert!(sent.iter().any(|(_, r)| r.is_ok()), "{sent:?}");
            self.opens(buyer, &good, &pay);
        }
        match fate {
            Fate::Fine => {
                assert_ok!(self.says(buyer, Trade::confirm { number }));
            }
            Fate::Refund | Fate::Release | Fate::Undecided => {
                let reason = [3; 32];
                assert_ok!(self.says(buyer, Trade::complain { number, reason }));
                let verdict = match fate {
                    Fate::Refund => Verdict::Refund,
                    Fate::Release => Verdict::Release,
                    _ => return,
                };
                self.decided(number, verdict);
            }
            _ => {}
        }
    }

    /// The board of three decides a complaint, two against one (ADR 0191).
    fn decided(&mut self, number: u64, verdict: Verdict) {
        let subject = pallet_capita_deciders::Subject::Sale(number);
        let board = [Alice, Bob, Eve].map(|who| who.to_account_id());
        let by = |who: &AccountId| RuntimeOrigin::signed(who.clone());
        assert_ok!(crate::Deciders::open(
            by(&board[0]),
            subject.clone(),
            [3; 32],
            Default::default()
        ));
        let (said, other) = match verdict {
            Verdict::Release => (0, 1),
            Verdict::Refund => (1, 0),
        };
        for (who, answer) in board.iter().zip([other, said, said]) {
            assert_ok!(crate::Deciders::answer(
                by(who),
                subject.clone(),
                Some(answer)
            ));
        }
    }

    /// Paid, and nothing sent: nothing opens.
    fn has_nothing(&self, buyer: usize, good: &Good, pay: &Payment) {
        let phone = &self.people[buyer].phone;
        for (item, _) in &good.works {
            let no = self.tokio.block_on(phone.open_bought(&pay.order, item));
            // Given back, the order is free again: nothing was bought.
            let back = self.tokio.block_on(phone.stands(&pay.order)).is_err();
            let why = if back { "not-bought" } else { "ticket" };
            assert_eq!(no.unwrap_err().code(), why);
        }
    }

    /// Every work of the purchase opens and is what was sold, through
    /// broken lines, a host that goes away, and an app that is closed.
    fn opens(&mut self, buyer: usize, good: &Good, pay: &Payment) {
        for (item, work) in &good.works {
            let away = HONEST[self.pick(2)];
            if self.dice.one_in_thousand(300) {
                self.net.set_online(&away, false);
                self.count("a host away while a file is fetched");
            }
            if self.dice.one_in_thousand(300) {
                let polls = self.dice.below(40);
                let phone = &self.people[buyer].phone;
                let got = self
                    .tokio
                    .block_on(cut(phone.open_bought(&pay.order, item), polls));
                if got.is_none() {
                    self.count("download broken off and taken up again");
                    if self.dice.one_in_thousand(500) {
                        self.restart(buyer);
                    }
                }
            }
            let phone = &self.people[buyer].phone;
            let got = self.tokio.block_on(phone.open_bought(&pay.order, item));
            assert!(got.unwrap() == **work, "another work than the one sold");
            self.net.set_online(&away, true);
            self.count("work opened, byte for byte");
        }
    }

    // ------------------------------------------------------------ hard cases

    /// A purchase of a single work, up to where `fate` leads.
    fn buys(&mut self, buyer: usize, good: usize, fate: Fate) -> usize {
        let pay = self.orders(buyer, good).unwrap();
        let sale = self.pays(buyer, good, pay, fate);
        self.goes_on(sale);
        sale
    }

    fn a_shop(&self) -> (usize, usize, usize) {
        let open = |g: &&Good| g.works.len() == 1 && !g.taken_down;
        let good = self.goods.iter().find(open).unwrap();
        let good = self.goods.iter().position(|g| g.id == good.id).unwrap();
        let seller = self.goods[good].seller;
        let buyer = (0..self.people.len()).find(|b| *b != seller).unwrap();
        (seller, buyer, good)
    }

    /// No room on the phone: nothing is paid that it could not keep; a key
    /// that finds no room waits at the hosts.
    fn a_phone_is_full(&mut self) {
        let (seller, buyer, good) = self.a_shop();
        self.people[buyer].keep.fills(true);
        assert_eq!(self.orders(buyer, good).unwrap_err(), Fault::NotNow);
        self.people[buyer].keep.fills(false);
        let pay = self.orders(buyer, good).unwrap();
        let sale = self.pays(buyer, good, pay, Fate::Fine);
        let (number, me) = (self.sales[sale].number, raw(self.people[seller].n));
        assert_ok!(self.says(seller, Trade::sent { number }));
        self.tokio
            .block_on(self.people[seller].phone.send_key(&me, &pay.order))
            .unwrap();
        self.people[buyer].keep.fills(true);
        let (phone, item) = (&self.people[buyer].phone, self.goods[good].id);
        let shut = self.tokio.block_on(phone.open_bought(&pay.order, &item));
        assert_eq!(shut.unwrap_err().code(), "not-now");
        self.people[buyer].keep.fills(false);
        let good = self.goods[good].clone();
        self.opens(buyer, &good, &pay);
        assert_ok!(self.says(buyer, Trade::confirm { number }));
        self.count("phone full: nothing lost");
    }

    /// Given back, bought again, opened; and the first order opens nothing.
    fn bought_again(&mut self) {
        let (_, buyer, good) = self.a_shop();
        let first = self.buys(buyer, good, Fate::GivenBack);
        let again = self.buys(buyer, good, Fate::Fine);
        let (first, again) = (self.sales[first].pay, self.sales[again].pay);
        assert_ne!(first.order, again.order);
        let one = self.goods[good].clone();
        self.has_nothing(buyer, &one, &first);
        self.count("given back and bought again");
    }

    /// The key came by itself, and nobody opened the work for months: by
    /// then the ledger has forgotten the sale, and the hosts their letters.
    fn unopened_for_months(&mut self) -> impl FnOnce(&mut Self) {
        let (seller, buyer, good) = self.a_shop();
        let pay = self.orders(buyer, good).unwrap();
        let sale = self.pays(buyer, good, pay, Fate::Silent);
        let (number, me) = (self.sales[sale].number, raw(self.people[seller].n));
        assert_ok!(self.says(seller, Trade::sent { number }));
        self.tokio
            .block_on(self.people[seller].phone.send_key(&me, &pay.order))
            .unwrap();
        let phone = &self.people[buyer].phone;
        let keys = self.tokio.block_on(phone.take_keys(&pay.order)).unwrap();
        assert_eq!(keys, vec![self.goods[good].id]);
        move |w| {
            let gone = pallet_capita_market::Purchases::<Runtime>::get(number);
            assert!(gone.is_none(), "the ledger still knows the sale");
            w.restart(buyer);
            let good = w.goods[good].clone();
            w.opens(buyer, &good, &pay);
            w.count("opened for the first time after the ledger forgot the sale");
        }
    }

    /// The buyer's phone is gone. Two new ones ask for the purchase while
    /// the seller is away for weeks; each gets it, one after the other.
    fn the_seller_is_away(&mut self) {
        let (seller, buyer, good) = self.a_shop();
        let sale = self.buys(buyer, good, Fate::Fine);
        let (order, item) = (self.sales[sale].pay.order, self.goods[good].id);
        let (n, shop) = (self.people[buyer].n, raw(self.people[seller].n));
        let me = raw(n);
        let new = [0, 1].map(|_| self.phone(n, &Arc::new(Pocket::default())));
        let ask = |w: &Self, phone: &P| {
            w.tokio.block_on(async {
                phone.sync().await;
                let (secret, word) = phone.ask_again(&me, device(n).1).unwrap();
                let proof = sign(n, &word.challenge(&Keys::audience()).unwrap());
                phone.asked_again(&me, &secret, word, proof).await.unwrap();
                let put = phone.put_again(&me, &shop, &order).await.unwrap();
                assert!(put.iter().any(|(_, r)| r.is_ok()), "{put:?}");
            });
        };
        let gets = |w: &Self, phone: &P| {
            let got = w.tokio.block_on(phone.take_again(&me, &shop, &order));
            got.unwrap().is_some()
        };
        for phone in &new {
            ask(self, phone);
            self.next_block(60);
        }
        self.pass(25 * DAY);
        assert!(!gets(self, &new[0]) && !gets(self, &new[1]));
        let answers = |w: &Self| {
            let phone = &w.people[seller].phone;
            w.tokio.block_on(phone.answer_again(&shop)).unwrap()
        };
        assert_eq!(answers(self), 1);
        // The newest question is the one that counts; the other asks anew.
        assert!(!gets(self, &new[0]) && gets(self, &new[1]));
        ask(self, &new[0]);
        assert_eq!(answers(self), 1);
        assert!(gets(self, &new[0]));
        for phone in &new {
            let got = self.tokio.block_on(phone.open_bought(&order, &item));
            assert!(got.unwrap() == *self.goods[good].works[0].1);
        }
        // Its line is the one of the newest device with this key.
        self.restart(buyer);
        self.count("two new phones asked a seller who was away");
    }

    /// A whole library goes to a new phone by hand, in as many bags as it
    /// takes, with the new phone closed in between.
    fn a_library_moves(&mut self, many: usize) {
        const NAME: &str = "rehearsal";
        let buyer = 1;
        let works = |g: &&Good| g.works.len() == 1 && !g.taken_down && g.seller != buyer;
        let goods: Vec<Good> = self.goods.iter().filter(works).cloned().collect();
        let mut orders = vec![];
        let begun = std::time::Instant::now();
        for i in 0..many {
            // A person does a hundred things a day on the ledger
            // (`spam.person_per_day`), and a claim is one of them.
            if i % 80 == 79 {
                self.pass(DAY);
            }
            // Lists run out (`market.offers.days`): their sellers look in.
            if i % 800 == 799 {
                for seller in goods.iter().map(|g| g.seller).collect::<BTreeSet<_>>() {
                    self.publishes(seller, vec![], &[]).unwrap();
                }
            }
            let good = &goods[i % goods.len()];
            let at = self.goods.iter().position(|g| g.id == good.id).unwrap();
            if self.can_spend(buyer) < good.price {
                self.payday();
            }
            let pay = self.orders(buyer, at).unwrap();
            let sale = self.pays(buyer, at, pay, Fate::Silent);
            let (number, seller) = (self.sales[sale].number, good.seller);
            let me = raw(self.people[seller].n);
            assert_ok!(self.says(seller, Trade::sent { number }));
            let (gives, takes) = (&self.people[seller].phone, &self.people[buyer].phone);
            self.tokio.block_on(async {
                gives.send_key(&me, &pay.order).await.unwrap();
                assert_eq!(takes.take_keys(&pay.order).await.unwrap(), vec![good.id]);
            });
            orders.push((pay.order, good.clone()));
        }
        let bought = begun.elapsed();
        let (n, key) = (self.people[buyer].n, device(self.people[buyer].n).1);
        let (me, audience) = (raw(n), Keys::audience());
        let keep = Arc::new(Pocket::default());
        let all = self.people[buyer].phone.bought().into_iter();
        let mut left: Vec<_> = all.map(|b| b.payment.order).collect();
        let (mut bags, mut bytes) = (0, 0);
        let begun = std::time::Instant::now();
        while !left.is_empty() {
            let new = self.phone(n, &keep);
            let mut bring = new.bring(&me, key, NAME).unwrap();
            bring.word.proof = Some(sign(n, &bring.word.challenge(&audience).unwrap()));
            let old = &self.people[buyer].phone;
            let bag = old.give(&me, key, NAME, &bring.word, &left, b"{}");
            let mut bag = self.tokio.block_on(bag).unwrap();
            bag.word.proof = Some(sign(n, &bag.word.challenge(&audience).unwrap()));
            let came = new.take_bag(&me, NAME, &bring, &bag.word, &bag.sealed);
            let (came, _) = self.tokio.block_on(came).unwrap();
            assert_eq!(came.len(), bag.count);
            left.retain(|o| !came.iter().any(|c| c.order == *o));
            assert_eq!(left.len(), bag.left);
            (bags, bytes) = (bags + 1, bytes + bag.sealed.len());
        }
        let moved = begun.elapsed();
        let new = self.phone(n, &keep);
        assert_eq!(new.bought().len(), self.people[buyer].phone.bought().len());
        for (order, good) in orders.iter().step_by(many.div_ceil(20)) {
            let got = self.tokio.block_on(new.open_bought(order, &good.id));
            assert!(got.unwrap() == *good.works[0].1);
        }
        self.people[buyer].keep = keep;
        self.restart(buyer);
        println!("library of {many}: bought in {bought:.1?}, moved in {moved:.1?}, {bags} bags, {bytes} bytes");
        self.count("a library moved to a new phone");
    }

    /// The 1-cent corner, and an hour of listening whose price comes off the
    /// song that is kept (rule 37).
    fn cents_and_tickets(&mut self) {
        let (seller, buyer, _) = self.a_shop();
        let first = Capita::id(device(self.people[seller].n).2);
        let good = self.sells_work(seller, 3_000, 9);
        let item = ContentHash(self.goods[good].id);
        let works = vec![item].try_into().unwrap();
        assert_ok!(self.says(seller, Shop::enter { works }));
        let place = pallet_capita_works::Places::<Runtime>::get(first, item).unwrap();
        let copy = self.bytes(PIECE + 9);
        let mut offer = self.own_offer(seller, &item.0);
        (offer.corner, offer.price) = (Some(place), place.into());
        let heard = sha256(&copy);
        let own = self.people[seller].phone.lock_work(&heard, &copy, None);
        offer.listen = Some(own.unwrap().file);
        let hour = Offer {
            id: [200; 32],
            title: "An hour".into(),
            price: 1,
            ticket: Some(60),
            ..song()
        };
        // Dearer than its place allows: not taken.
        let dear = Offer {
            price: offer.price + 1,
            ..offer.clone()
        };
        let no = self.publishes(seller, vec![dear], &[]);
        assert_eq!(no, Err(Fault::Field("price")));
        self.publishes(seller, vec![offer], &[]).unwrap();
        self.publishes(seller, vec![hour], &[]).unwrap();
        self.goods[good].price = place.into();
        self.goods.push(Good {
            seller,
            id: [200; 32],
            price: 1,
            delivery: Delivery::Digital,
            works: vec![],
            taken_down: false,
        });
        let hour = self.goods.len() - 1;
        let me = raw(self.people[seller].n);
        let phone = &self.people[seller].phone;
        self.tokio.block_on(async {
            phone.give_work(&heard, &copy, None).await.unwrap();
            phone.give_rings(&me).await.unwrap();
        });
        // New works cannot be heard before their hold is over (rule 28).
        assert_eq!(
            self.orders(buyer, hour).unwrap_err(),
            Fault::Ticket("nothing")
        );
        self.pass((HOLD_DAYS + 1) * DAY);

        let pay = self.orders(buyer, hour).unwrap();
        let sale = self.pays(buyer, hour, pay, Fate::Fine);
        let number = self.sales[sale].number;
        assert_ok!(self.says(seller, Trade::sent { number }));
        let (sells, buys) = (&self.people[seller].phone, &self.people[buyer].phone);
        self.tokio.block_on(async {
            sells.send_key(&me, &pay.order).await.unwrap();
            let there = buys.listening(&pay.order).await.unwrap();
            assert_eq!((there.left, there.songs.len()), (3_600, 1));
            let song = buys.hear(&pay.order, &item.0, 0, 9).await.unwrap();
            assert!(song == copy, "another song");
        });
        assert_ok!(self.says(buyer, Trade::confirm { number }));

        // „Keep this song": the ticket's cent comes off.
        let kept = self.tokio.block_on(async {
            let buys = &self.people[buyer].phone;
            let all = buys.find(&Query::default());
            let one = all.iter().find(|f| f.offer.id == item.0).unwrap();
            let mut choice = self.choice(buyer, Delivery::Digital);
            choice.ticket = Some(pay.order);
            buys.order(&one.seller, &one.hash, choice).await
        });
        // Something always stays to pay: nothing is sold for nothing.
        let kept = kept.unwrap();
        assert_eq!(kept.amount, u64::from(place).saturating_sub(1).max(1));
        let sale = self.pays(buyer, good, kept, Fate::Fine);
        self.goes_on(sale);
        self.count("an hour of listening, a song from the 1-cent corner");
    }

    /// A film as large as the rules allow, on a line that breaks: what it
    /// costs in time and memory. By hand only.
    fn a_film(&mut self, megabytes: usize) {
        let (seller, buyer, _) = self.a_shop();
        let good = self.sells_work(seller, megabytes * 1_000_000, 3);
        let pay = self.orders(buyer, good).unwrap();
        let sale = self.pays(buyer, good, pay, Fate::Fine);
        let (number, me) = (self.sales[sale].number, raw(self.people[seller].n));
        assert_ok!(self.says(seller, Trade::sent { number }));
        self.tokio
            .block_on(self.people[seller].phone.send_key(&me, &pay.order))
            .unwrap();
        let item = self.goods[good].id;
        let phone = &self.people[buyer].phone;
        let half = cut(phone.open_bought(&pay.order, &item), 8);
        assert!(self.tokio.block_on(half).is_none());
        println!(
            "film: {:?} pieces there",
            phone.on_its_way(&pay.order, &item)
        );
        let (before, begun) = (memory(true), std::time::Instant::now());
        let got = self.tokio.block_on(phone.open_bought(&pay.order, &item));
        assert!(got.unwrap() == *self.goods[good].works[0].1);
        let more = memory(false) - before;
        println!(
            "film of {megabytes} MB opened in {:.1?}, {more} MB of memory more",
            begun.elapsed()
        );
        assert_ok!(self.says(buyer, Trade::confirm { number }));
    }

    fn own_offer(&self, seller: usize, id: &[u8; 32]) -> Offer {
        let Human { n, phone, .. } = &self.people[seller];
        let own = phone.catalog().own(&raw(*n));
        own.iter().find(|o| o.id == *id).unwrap().as_ref().clone()
    }

    // ------------------------------------------------------------- the weeks

    /// Everybody wants the same song in the same minute.
    fn rush(&mut self) {
        let good = self.goods.iter().position(|g| g.works.len() == 1).unwrap();
        let Good { seller, id, .. } = self.goods[good];
        let buyers: Vec<usize> = (0..self.people.len()).filter(|b| *b != seller).collect();
        let pays: Vec<Payment> = self.tokio.block_on(async {
            let mut all = vec![];
            for b in &buyers {
                let (phone, choice) = (&self.people[*b].phone, self.choice(*b, Delivery::Digital));
                all.push(async move {
                    phone.sync().await;
                    let found = phone.find(&Query::default());
                    let one = found.iter().find(|f| f.offer.id == id).unwrap();
                    phone.order(&one.seller, &one.hash, choice).await.unwrap()
                });
            }
            together(all).await
        });
        let first = self.sales.len();
        for (b, pay) in buyers.iter().zip(pays) {
            self.pays(*b, good, pay, Fate::Fine);
        }
        let sales = first..self.sales.len();
        let me = raw(self.people[seller].n);
        for s in sales.clone() {
            let number = self.sales[s].number;
            assert_ok!(self.says(seller, Trade::sent { number }));
        }
        // The seller answers one after the other, as the app does; then
        // everybody fetches at once.
        let work = self.goods[good].works[0].1.clone();
        self.tokio.block_on(async {
            let phone = &self.people[seller].phone;
            for s in sales.clone() {
                phone.send_key(&me, &self.sales[s].pay.order).await.unwrap();
            }
            let files = sales.clone().map(|s| {
                let s = &self.sales[s];
                let phone = &self.people[s.buyer].phone;
                async move { phone.open_bought(&s.pay.order, &id).await.unwrap() }
            });
            for got in together(files.collect()).await {
                assert!(got == *work);
            }
        });
        for s in sales {
            let Sale { number, buyer, .. } = self.sales[s];
            assert_ok!(self.says(buyer, Trade::confirm { number }));
            self.count("the rush: one song, everybody at once");
        }
    }

    /// Somebody else's work: off every shelf, and unpaid sales go back.
    fn takes_down(&mut self) {
        let hot = |s: &&Sale| s.end.is_none() && s.fate.is_sent();
        let good = self
            .sales
            .iter()
            .filter(hot)
            .map(|s| s.good)
            .find(|g| self.goods[*g].works.len() == 1);
        let Some(good) = good else { return };
        let item = self.goods[good].id;
        let board = RuntimeOrigin::root();
        assert_ok!(crate::Works::take_down(
            board,
            ContentHash(item),
            false,
            [0; 32]
        ));
        // The packages with it, too.
        for g in &mut self.goods {
            g.taken_down |= g.works.iter().any(|w| w.0 == item);
        }
        self.count("work taken down");
    }

    /// A member finds a stolen work, the seller says nothing, the board agrees:
    /// the buyers have theirs back, and the finder one times the price out of
    /// what is held for the thief from other sales (ADR 0192).
    fn a_finder(&mut self) {
        let goods = &self.goods;
        let hot = |s: &&Sale| s.end.is_none() && s.fate.is_sent() && goods[s.good].works.len() == 1;
        // Of a seller of whom another sale is still held.
        let other = |s: &Sale| {
            self.sales.iter().any(|o| {
                let (this, that) = (&goods[s.good], &goods[o.good]);
                o.end.is_none()
                    && o.fate.end() == Stage::Paid
                    && that.seller == this.seller
                    && !that.works.iter().any(|w| w.0 == this.id)
            })
        };
        let found = self.sales.iter().filter(hot).find(|s| other(s));
        let sale = found.expect("somebody sold two things lately");
        let (item, price) = (goods[sale.good].id, sale.pay.amount);
        let price = i64::try_from(price).unwrap();
        let seller = goods[sale.good].seller;
        let finder = (0..self.people.len()).find(|p| *p != seller).unwrap();
        let number = pallet_capita_works::NextCase::<Runtime>::get();
        crate::configs::GoodsRules::set(&capita_goods::GoodsParams {
            reports: true,
            ..crate::configs::GoodsRules::get()
        });
        assert_ok!(self.says(
            finder,
            pallet_capita_works::Call::report {
                item: ContentHash(item),
                within: None,
                reason: [4; 32],
            }
        ));
        let before = pallet_capita_market::NextNumber::<Runtime>::get();
        // The board does not wait for the seller here: their time runs longer
        // than the money is held.
        assert_ok!(crate::Works::decide(
            RuntimeOrigin::root(),
            number,
            capita_goods::case::Verdict::Stolen,
            [0; 32]
        ));
        for g in &mut self.goods {
            g.taken_down |= g.works.iter().any(|w| w.0 == item);
        }
        let shop = CoreId(raw(self.people[seller].n));
        let owed = &pallet_capita_market::Rewards::<Runtime>::get(shop)[0];
        self.owed = Some(Owed {
            seller,
            finder,
            left: i64::try_from(owed.left.cents()).unwrap(),
            before,
        });
        assert_eq!(self.owed.as_ref().unwrap().left, price);
        self.count("finder of a stolen work");
    }

    fn late_ones_cancel(&mut self) {
        let today = self.secs / DAY;
        for s in 0..self.sales.len() {
            let Sale {
                number,
                buyer,
                fate,
                day,
                end,
                ..
            } = self.sales[s];
            if fate == Fate::Late && end.is_none() && today >= day + 8 {
                assert_ok!(self.says(buyer, Trade::cancel { number }));
            }
        }
    }

    fn hosts_tidy(&self) {
        for (host, _, gate) in &self.hosts {
            self.tokio.block_on(host.tend());
            gate.tidy();
        }
    }

    /// What things weigh, for the table of costs (`tools/market-costs`).
    fn weighs(&mut self) {
        let market = self.dir.join(format!("{}", HONEST[0][0])).join("market");
        let mut kinds: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for file in std::fs::read_dir(market).unwrap().flatten() {
            let kind = file.file_name().to_string_lossy()[..1].to_string();
            let sum = kinds.entry(kind).or_default();
            *sum = (sum.0 + 1, sum.1 + file.metadata().unwrap().len());
        }
        for (kind, name) in [
            ("s", "a seller's signed list"),
            ("o", "an offer"),
            ("l", "an order letter"),
            ("a", "an answer"),
        ] {
            if let Some((n, bytes)) = kinds.get(kind) {
                println!("weighs {:>6} bytes  {name} (of {n})", bytes / n);
            }
        }
        let (_, buyer, good) = self.a_shop();
        let before = ledger_bytes();
        let pay = self.orders(buyer, good).unwrap();
        let call = buy(&pay);
        let sent = device_acts(self.people[buyer].n, call.into()).encoded_size();
        println!("weighs {sent:>6} bytes  a purchase on its way to the ledger");
        let sale = self.pays(buyer, good, pay, Fate::Fine);
        println!(
            "weighs {:>6} bytes  an open sale on the ledger",
            ledger_bytes() - before
        );
        self.goes_on(sale);
        let step = Trade::sent { number: 1 };
        let step = device_acts(self.people[buyer].n, step.into()).encoded_size();
        println!("weighs {step:>6} bytes  a step of a sale on its way to the ledger");

        let new = self.phone(self.people[buyer].n, &Arc::new(Pocket::default()));
        let asked = self.asked.load(Ordering::SeqCst);
        self.far.store(100, Ordering::SeqCst);
        let took = self.tokio.block_on(async {
            let begun = tokio::time::Instant::now();
            new.sync().await;
            begun.elapsed()
        });
        self.far.store(0, Ordering::SeqCst);
        let asked = self.asked.load(Ordering::SeqCst) - asked;
        let shelves = new.catalog().sellers().len();
        let offers = new.find(&Query::default()).len();
        println!(
            "a new phone asks the ledger {asked} times for {offers} offers of {shelves} sellers: \
             {took:.1?} if an answer takes 0.1 s"
        );
        // Several at once (`SHELVES_AT_ONCE`), not one after the other.
        let turns = u32::try_from(shelves.div_ceil(8)).unwrap();
        assert!(took <= Duration::from_millis(2_000) * turns, "{took:?}");
    }

    /// The books: every cent, every sale, every sum.
    fn adds_up(&self) {
        let mut all = 0;
        for (who, h) in self.people.iter().enumerate() {
            assert_eq!(self.on_ledger(who), h.cents, "the Capita of {}", h.n);
            let free = i64::try_from(self.can_spend(who)).unwrap();
            assert_eq!(free, h.cents, "something is still held for {}", h.n);
            all += h.cents;
        }
        let paid = |d: Delivery| {
            let mine = |s: &&Sale| s.end == Some(Stage::Paid) && s.pay.delivery == d;
            self.sales.iter().filter(mine).count() as u64
        };
        assert_eq!(
            pallet_capita_market::PaidBy::<Runtime>::get(),
            [Delivery::Digital, Delivery::PickUp, Delivery::Shipping].map(paid)
        );
        assert!(all > 0 && self.sales.iter().all(|s| s.end.is_some()));
        crate::Market::do_try_state().unwrap();
        crate::Works::do_try_state().unwrap();
        crate::Deciders::do_try_state().unwrap();
    }
}

/// The most memory this process has had, in MB; `anew`: from now on.
fn memory(anew: bool) -> u64 {
    if anew {
        let _ = std::fs::write("/proc/self/clear_refs", "5");
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let most = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    let most = most.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    most.unwrap_or(0) / 1_000
}

/// Whether sales wait to be settled whose day has begun and hour has come.
fn settles_something() -> bool {
    use pallet_capita_market::{DueFrom, DueOn, Purchases};
    let now = Capita::now();
    let today = u32::try_from(now.secs() / DAY).unwrap();
    let from = DueFrom::<Runtime>::get().unwrap_or(today);
    (from..=today)
        .flat_map(DueOn::<Runtime>::iter_key_prefix)
        .filter_map(Purchases::<Runtime>::get)
        .any(|p| p.due <= now)
}

/// What the market keeps on the ledger, names and values.
fn ledger_bytes() -> usize {
    let pallet = sp_io::hashing::twox_128(b"Market").to_vec();
    let (mut at, mut sum) = (pallet.clone(), 0);
    while let Some(next) = sp_io::storage::next_key(&at).filter(|k| k.starts_with(&pallet)) {
        sum += next.len() + get_raw(&next).map_or(0, |v| v.len());
        at = next;
    }
    sum
}

/// All of them at the same time.
async fn together<F: Future>(all: Vec<F>) -> Vec<F::Output> {
    let mut all: Vec<_> = all.into_iter().map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        let mut open = false;
        for (f, done) in all.iter_mut().filter(|(_, d)| d.is_none()) {
            match f.as_mut().poll(cx) {
                Poll::Ready(r) => *done = Some(r),
                Poll::Pending => open = true,
            }
        }
        if open {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    all.into_iter().filter_map(|(_, r)| r).collect()
}

fn number(name: &str, or: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

#[test]
fn every_cent_and_every_file_is_where_it_belongs() {
    let people = u8::try_from(number("CAPITA_REHEARSAL_PEOPLE", 7)).unwrap();
    assert!((4..=200).contains(&people));
    let days = number("CAPITA_REHEARSAL_DAYS", 12);
    for seed in 0..number("CAPITA_REHEARSAL_SEEDS", 1) {
        dev().execute_with(|| {
            let mut w = World::new(seed, people);
            w.shops_open();
            for day in 0..days {
                for _ in 0..people.div_ceil(2).max(4) {
                    w.shops();
                }
                if day == days / 3 {
                    w.rush();
                }
                if day == days / 2 {
                    w.takes_down();
                }
                w.pass(DAY);
                w.late_ones_cancel();
                w.hosts_tidy();
                if day % 5 == 4 {
                    w.payday();
                }
            }
            w.weighs();
            w.a_phone_is_full();
            w.bought_again();
            let later = w.unopened_for_months();
            w.the_seller_is_away();
            w.a_library_moves(number("CAPITA_REHEARSAL_LIBRARY", 12) as usize);
            w.cents_and_tickets();
            if let Ok(film @ 1..) = usize::try_from(number("CAPITA_REHEARSAL_FILM", 0)) {
                w.a_film(film);
            }
            w.a_finder();
            for _ in 0..QUIET_DAYS + HOLD_DAYS {
                w.pass(DAY);
                w.late_ones_cancel();
            }
            later(&mut w);
            w.hosts_tidy();
            w.adds_up();
            assert_eq!(w.owed.as_ref().unwrap().left, 0, "the finder has it all");
            let sales = w.sales.len();
            println!("seed {seed}: {people} people, {days} days, {sales} sales");
            for (what, n) in &w.seen {
                println!("  {n:>5}  {what}");
            }
            end_block();
        });
    }
}
