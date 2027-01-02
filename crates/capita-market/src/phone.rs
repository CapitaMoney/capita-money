// SPDX-License-Identifier: AGPL-3.0-only
//! One phone's market: what the screens call. Looking, selling, ordering,
//! and answering orders; everything a person sees has been checked here.
//!
//! Paying is not here: [`Phone::order`] gives the words of the ledger's
//! call (`Market::buy`) and has already kept the secret of the purchase.
//! The app writes [`crate::catalog::MemoryKeep::changes`] to its database
//! **before** it signs, or a purchase could lose its letter.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use capita_chat::reach::Hop;
use capita_chat::seal::BoxKey;
use capita_chat_net::content::hex;
use capita_chat_net::files::fetch::Asking as FilesOf;
use capita_chat_net::files::locked::{lock, lock_again, locked_size, FileKey};
use capita_chat_net::files::store::{FileStore as _, MemoryFiles, Whole};
use capita_chat_net::files::FileId;
use capita_chat_net::{Connection, NetError, Transport};
use capita_core::escrow::{Delivery, Purchase, Stage};
use capita_keys::encoding::{blake2_256, sha256};
use capita_keys::types::{Audience, DeviceKey, Proof};
use ed25519_dalek::SigningKey;
use n0_future::time::Instant;

use crate::banned::{self, Doubt};
use crate::bytes::{put_long, u64_of, Reader};
use crate::catalog::{Catalog, Found, Keep};
use crate::chain::Ledger;
use crate::countries::{self, Act, Country};
use crate::net::{checked_offers, copy_all, copy_shelf, Asking, MarketError};
use crate::offer::{FileRef, Kind, Offer};
use crate::order::{
    amount, keys_text, less, About, Answer, OrderLetter, Reply, Secret, Slip, WorkKey,
};
use crate::rules::MarketRules;
use crate::search::Query;
use crate::shelf::{Desk, Head, Listed, Shelf, SignedShelf, MAX_DESKS, MAX_TRAIL};
use crate::{Account, Fault, Hash};

mod hearing;
mod library;
mod moving;
mod reports;
mod tickets;
pub use hearing::Heard;
pub use moving::{Bag, Bring, Came, MAX_BAG};
pub use reports::{Draft, Reached};
pub use tickets::{Listening, Song};

/// Days a version of an own offer is remembered after it was changed or
/// ended, to compare running orders with: longer than a sale runs.
const REMEMBER_DAYS: u64 = 91;
/// How long after its end a version may still be bought: the buyer's phone
/// looked shortly before, and hosts copy from each other every few minutes.
const LATE_SECS: u64 = 3600;
const DAY: u64 = 86_400;

/// See the module.
pub struct Phone<T, K> {
    transport: T,
    hosts: Vec<Hop>,
    keep: Arc<K>,
    catalog: Catalog<K>,
    ledger: Arc<Ledger>,
    /// Lists of the own account at a host that this phone's own changes were
    /// not built on: the next draft brings both together.
    branches: Mutex<BTreeMap<Account, Branch>>,
    /// Copies of songs heard with a ticket, locked, and which of them was
    /// heard longest ago.
    heard: Arc<MemoryFiles>,
    played: Mutex<Vec<FileId>>,
    /// Bought files that are on their way.
    coming: Mutex<Vec<library::Coming>>,
    /// Where this person lives, if they said so.
    home: Mutex<Option<Country>>,
    /// Purchases and songs the ledger said yes to, and when.
    sure: Mutex<BTreeMap<(Account, [u8; 32]), u64>>,
    /// When a song played last with each ticket, by a clock nobody can set.
    ran: Mutex<BTreeMap<[u8; 32], Instant>>,
    /// Whether other devices are asked for songs.
    devices: AtomicBool,
    /// Words about a quarrel this phone has given to a host since it was
    /// opened, and when.
    handed: Mutex<BTreeMap<Handed, u64>>,
    /// Reports this phone has given to a host since it was opened.
    told: Mutex<BTreeSet<Told>>,
}

/// Which words went where: host, case, words, for whom, and the box they are
/// sealed to.
type Handed = ([u8; 32], crate::hearing::Subject, Hash, Account, [u8; 32]);

/// Which report went where: host, report, for whom, and the box it is sealed
/// to.
type Told = ([u8; 32], Hash, Account, [u8; 32]);

fn lock_it<V>(m: &Mutex<V>) -> std::sync::MutexGuard<'_, V> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The offers of a list: the hash by id.
type Ids = BTreeMap<[u8; 32], Hash>;

/// The own list as a host is known to have had it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Known {
    head: Head,
    /// What it was built on, itself the last ([`Shelf::trail`]).
    trail: Vec<[u8; 8]>,
    offers: Ids,
}

/// What another phone of the same person made meanwhile.
#[derive(Clone, Debug)]
struct Branch {
    head: Head,
    trail: Vec<[u8; 8]>,
    offers: BTreeMap<[u8; 32], Offer>,
    desks: Vec<Desk>,
    /// What both began with.
    base: Ids,
}

impl Branch {
    /// Their list with what was changed here since both began.
    fn with(&self, mine: &BTreeMap<[u8; 32], Offer>) -> Result<BTreeMap<[u8; 32], Offer>, Fault> {
        let mut out = self.offers.clone();
        for (id, offer) in mine {
            if self.base.get(id) != Some(&offer.hash()?) {
                out.insert(*id, offer.clone());
            }
        }
        // Ended here.
        out.retain(|id, _| mine.contains_key(id) || !self.base.contains_key(id));
        Ok(out)
    }
}

fn ids<'a>(offers: impl IntoIterator<Item = &'a Offer>) -> Result<Ids, Fault> {
    offers.into_iter().map(|o| Ok((o.id, o.hash()?))).collect()
}

impl Known {
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.head.version.to_le_bytes().to_vec();
        out.extend_from_slice(&self.head.digest);
        // Never more than MAX_TRAIL and one.
        out.push(u8::try_from(self.trail.len()).unwrap_or(0));
        for mark in &self.trail {
            out.extend_from_slice(mark);
        }
        for (id, hash) in &self.offers {
            out.extend_from_slice(id);
            out.extend_from_slice(hash);
        }
        out
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        let head = Head {
            version: u64_of(&mut r, "version")?,
            digest: r.array("digest")?,
        };
        let mut trail = Vec::new();
        for _ in 0..r.u8("trail")? {
            trail.push(r.array("trail")?);
        }
        let mut offers = Ids::new();
        while r.remaining() > 0 {
            offers.insert(r.array("id")?, r.array("hash")?);
        }
        Ok(Self {
            head,
            trail,
            offers,
        })
    }
}

impl<T, K> core::fmt::Debug for Phone<T, K> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Phone").finish_non_exhaustive()
    }
}

/// How it went with each host, by its key.
pub type PerHost<R> = Vec<([u8; 32], Result<R, MarketError>)>;

/// The words of the ledger's `Market::buy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Payment {
    /// Whom.
    pub seller: Account,
    /// What ([`Offer::id`]).
    pub item: [u8; 32],
    /// The 32 bytes of the order.
    pub order: [u8; 32],
    /// How much, in cents.
    pub amount: u64,
    /// How it is delivered.
    pub delivery: Delivery,
}

/// What a buyer chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// How it is delivered.
    pub delivery: Delivery,
    /// The country it goes to, if it is sent.
    pub country: Option<[u8; 2]>,
    /// Where to, if it is sent.
    pub address: String,
    /// A word to the seller.
    pub note: String,
    /// The account that will pay.
    pub buyer: Account,
    /// The order of a listening ticket of the same seller whose price is
    /// to come off („keep this song").
    pub ticket: Option<[u8; 32]>,
}

/// A purchase as the buyer's phone keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bought {
    /// The secret everything is made of.
    pub secret: Secret,
    /// The account that pays.
    pub buyer: Account,
    /// What is paid.
    pub payment: Payment,
    /// When it was ordered (seconds since 1970-01-01).
    pub at: u64,
    /// The offer as it was then.
    pub offer: Offer,
    /// The seller's desks then.
    pub desks: Vec<Desk>,
    /// The letter for the hosts.
    pub letter: Vec<u8>,
}

/// An order as the seller's phone shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ordered {
    /// The number of the sale on the ledger.
    pub number: u64,
    /// The sale.
    pub sale: Purchase,
    /// What the buyer wrote.
    pub slip: Slip,
    /// The offer it is about, if this phone knows it.
    pub offer: Option<Offer>,
    /// Whether it is paid as offered. If not: send nothing, give it back.
    pub fits: Result<(), Fault>,
}

/// An own work as this phone locked it: what its offer names, and the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnWork {
    /// The locked file.
    pub file: FileRef,
    /// The free sample, if there is one.
    pub sample: Option<FileRef>,
    /// The key buyers get.
    pub key: FileKey,
}

/// An own work ready to be given to hosts.
struct Ready {
    own: OwnWork,
    files: Vec<Whole>,
}

/// Whether a host gives back a piece, drawn by lot, of a file it says it has.
async fn shows<C: Connection>(host: &FilesOf<C>, file: &Whole) -> Result<(), NetError> {
    let id = file.id();
    let list = file.list(&id).ok_or(NetError::Malformed("list"))?;
    let lot = Secret::new().map_err(|_| NetError::Transport("no lot".into()))?;
    let [a, b, c, d, ..] = lot.0;
    let index = u32::from_le_bytes([a, b, c, d])
        .checked_rem(list.count())
        .unwrap_or(0);
    let took = |_, _| async { Ok(()) };
    match host.pieces(&id, &list, index, 1, took).await? {
        1 => Ok(()),
        _ => Err(NetError::Malformed("a piece it said it has")),
    }
}

fn work_name(item: &[u8; 32]) -> String {
    format!("w-{}", hex(item))
}
fn bought_name(order: &[u8; 32]) -> String {
    format!("b-{}", hex(order))
}
fn version_name(offer: &Hash) -> String {
    format!("v-{}", hex(offer))
}
fn known_name(account: &Account) -> String {
    format!("k-{}", hex(account))
}
fn desk_name(account: &Account) -> String {
    format!("d-{}", hex(account))
}

/// A kept version: when it ended (0: it stands), and the offer's bytes.
fn version_of(kept: &[u8]) -> Option<(Option<u64>, Vec<u8>)> {
    let (over, bytes) = kept.split_first_chunk::<8>()?;
    let over = u64::from_le_bytes(*over);
    Some(((over > 0).then_some(over), bytes.to_vec()))
}

fn delivery_byte(d: Delivery) -> u8 {
    match d {
        Delivery::Digital => 0,
        Delivery::PickUp => 1,
        Delivery::Shipping => 2,
    }
}

impl Bought {
    fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let p = &self.payment;
        let mut out = vec![1];
        out.extend_from_slice(&self.secret.0);
        for part in [&self.buyer, &p.seller, &p.item, &p.order] {
            out.extend_from_slice(part);
        }
        out.extend_from_slice(&p.amount.to_le_bytes());
        out.push(delivery_byte(p.delivery));
        out.extend_from_slice(&self.at.to_le_bytes());
        put_long(&mut out, &self.offer.to_bytes()?, "offer")?;
        put_long(&mut out, &self.letter, "letter")?;
        for d in &self.desks {
            out.extend_from_slice(&d.box_key);
            out.extend_from_slice(&d.answer_key);
        }
        Ok(out)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        if r.u8("version")? != 1 {
            return Err(Fault::Malformed("version"));
        }
        let secret = Secret(r.array("secret")?);
        let buyer = r.array("buyer")?;
        let (seller, item, order) = (r.array("seller")?, r.array("item")?, r.array("order")?);
        let amount = u64_of(&mut r, "amount")?;
        let delivery = match r.u8("delivery")? {
            0 => Delivery::Digital,
            1 => Delivery::PickUp,
            2 => Delivery::Shipping,
            _ => return Err(Fault::Malformed("delivery")),
        };
        let at = u64_of(&mut r, "at")?;
        let offer = Offer::from_bytes(r.long("offer")?)?;
        let letter = r.long("letter")?.to_vec();
        let mut desks = Vec::new();
        while r.remaining() > 0 {
            desks.push(Desk {
                box_key: r.array("desk")?,
                answer_key: r.array("desk")?,
            });
        }
        Ok(Self {
            secret,
            buyer,
            payment: Payment {
                seller,
                item,
                order,
                amount,
                delivery,
            },
            at,
            offer,
            desks,
            letter,
        })
    }
}

/// The keys of one desk, from the 32 bytes the phone keeps.
struct DeskKeys {
    open: BoxKey,
    answer: SigningKey,
}

impl DeskKeys {
    fn of(seed: &[u8; 32]) -> Result<Self, Fault> {
        let part = |tag: &[u8]| blake2_256(&[tag, seed].concat());
        Ok(Self {
            open: BoxKey::from_seed(part(b"capita/market-desk/box/v1"))?,
            answer: SigningKey::from_bytes(&part(b"capita/market-desk/answer/v1")),
        })
    }

    fn public(&self) -> Desk {
        Desk {
            box_key: self.open.public(),
            answer_key: self.answer.verifying_key().to_bytes(),
        }
    }
}

impl<T: Transport, K: Keep> Phone<T, K> {
    /// A phone's market with what `keep` holds. It opens its own view of the
    /// ledger and asks these hosts.
    #[must_use]
    pub fn new(
        transport: T,
        hosts: Vec<Hop>,
        keep: Arc<K>,
        rules: MarketRules,
        audience: Audience,
        ledger: Arc<Ledger>,
    ) -> Self {
        Self {
            heard: Arc::new(MemoryFiles::new(rules.file_bytes.into())),
            played: Mutex::default(),
            sure: Mutex::default(),
            ran: Mutex::default(),
            devices: AtomicBool::new(false),
            handed: Mutex::default(),
            told: Mutex::default(),
            transport,
            hosts,
            catalog: Catalog::open(keep.clone(), rules, audience),
            keep,
            ledger,
            branches: Mutex::default(),
            coming: Mutex::default(),
            home: Mutex::default(),
        }
    }

    /// Where this person lives, as they said it. It stays in this phone:
    /// only what the law there bans is compared with it.
    pub fn live_in(&self, country: Option<Country>) {
        *self.home.lock().unwrap_or_else(PoisonError::into_inner) = country;
    }

    fn home(&self) -> Option<Country> {
        *self.home.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the law where this person buys has nothing against it, nor
    /// against a work of it, if it is a package: where a parcel goes (`to`),
    /// where a thing is picked up, else where they live.
    ///
    /// # Errors
    /// [`countries::check`].
    pub fn may_buy(
        &self,
        seller: &Account,
        offer: &Offer,
        delivery: Delivery,
        to: Option<Country>,
    ) -> Result<(), Fault> {
        let lines = &self.catalog.rules().countries;
        if lines.is_empty() {
            return Ok(());
        }
        let place = match delivery {
            Delivery::Shipping => to,
            Delivery::PickUp => offer.country,
            Delivery::Digital => self.home(),
        };
        countries::check(lines, Act::Buy, offer.category, place)?;
        if offer.is_package() {
            let shelf = self.catalog.own(seller);
            for part in shelf.iter().filter(|o| offer.parts.contains(&o.id)) {
                countries::check(lines, Act::Buy, part.category, place)?;
            }
        }
        Ok(())
    }

    /// Whether there is a way to buy it, for somebody who looks for what can
    /// be had in `there`. Where they live matters for work, and for a parcel
    /// if they look for no other country.
    fn within_reach(&self, found: &Found, there: Option<Country>) -> bool {
        let offer = &found.offer;
        let way = |delivery, to| {
            let may = self.may_buy(&found.seller, offer, delivery, to);
            !matches!(may, Err(Fault::NotInCountry(_)))
        };
        if offer.kind != Kind::Thing {
            return way(Delivery::Digital, None);
        }
        let near = there.is_none() || there == offer.country;
        (offer.ways.pick_up && near && way(Delivery::PickUp, None))
            || (!offer.ways.post.is_empty() && way(Delivery::Shipping, there.or(self.home())))
    }

    /// Whether the law where this seller lives has nothing against it. A
    /// thing says itself where it is ([`Offer::check`]).
    fn may_offer(&self, offer: &Offer) -> Result<(), Fault> {
        if offer.country.is_some() {
            return Ok(());
        }
        let lines = &self.catalog.rules().countries;
        countries::check(lines, Act::Sell, offer.category, self.home())
    }

    /// The offers this phone holds.
    #[must_use]
    pub fn catalog(&self) -> &Catalog<K> {
        &self.catalog
    }

    // -------------------------------------------------------- looking

    /// Takes what is new from every host. Answers how many shelves changed.
    pub async fn sync(&self) -> PerHost<usize> {
        let mine = |a: &Account| self.keep.has(&desk_name(a));
        self.catalog.expire(self.ledger.now(), 0, mine);
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let from = Asking::from(&self.transport, host).await?;
                let done = copy_all(&from, &self.catalog, &self.ledger, false, None, mine).await;
                for me in self.catalog.sellers().iter().filter(|a| mine(a)) {
                    let _ = self.pull(&from, me).await;
                }
                from.close();
                done
            };
            out.push((host.key, done.await));
        }
        out
    }

    /// The offers that fit, in order, without what may not be bought where
    /// the buyer is. Nothing leaves the phone.
    #[must_use]
    pub fn find(&self, query: &Query) -> Vec<Found> {
        let mut all = self.catalog.all(self.ledger.now());
        if !self.catalog.rules().countries.is_empty() {
            all.retain(|f| self.within_reach(f, query.country));
        }
        query.run(all)
    }

    /// A photo: this phone's own, or from the first host that has it.
    ///
    /// # Errors
    /// No host has it, or none answers.
    pub async fn photo(&self, hash: &Hash) -> Result<Vec<u8>, MarketError> {
        if let Some(bytes) = self.catalog.photo(hash) {
            return Ok(bytes);
        }
        let mut last = Fault::Gone.into();
        for host in &self.hosts {
            let got = async {
                let from = Asking::from(&self.transport, host).await?;
                let got = from.photo(hash, self.catalog.rules()).await;
                from.close();
                got
            };
            match got.await {
                Ok(Some(bytes)) => return Ok(bytes),
                Ok(None) => {}
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    // -------------------------------------------------------- selling

    fn desk(&self, account: &Account) -> Result<DeskKeys, Fault> {
        let name = desk_name(account);
        let kept = self.keep.get(&name).and_then(|b| b.try_into().ok());
        let seed: [u8; 32] = match kept {
            Some(seed) => seed,
            None => {
                let seed = capita_chat::seal::seed()?;
                self.keep.put(&name, &seed).map_err(|_| Fault::NotNow)?;
                seed
            }
        };
        DeskKeys::of(&seed)
    }

    /// Whether an offer could stand like this, and what the seller should
    /// look at once more ([`banned::check`]).
    ///
    /// # Errors
    /// What is wrong with it.
    pub fn look_over(&self, offer: &Offer) -> Result<Option<Doubt>, Fault> {
        // The ring of a ticket is made with the list.
        let mut offer = offer.clone();
        if offer.is_ticket() && offer.work.is_none() {
            offer.work = Some(FileRef {
                id: [0; 32],
                bytes: 1,
            });
        }
        let offer = &offer;
        offer.check(self.catalog.rules())?;
        self.may_offer(offer)?;
        banned::check(offer, &self.catalog.rules().banned)
    }

    /// Fetches the own shelf from the hosts, in case another phone of the
    /// same person changed it. To be done before [`Phone::draft`].
    pub async fn sync_own(&self, me: &Account) -> PerHost<()> {
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let from = Asking::from(&self.transport, host).await?;
                let done = self.pull(&from, me).await;
                from.close();
                done
            };
            out.push((host.key, done.await));
        }
        out
    }

    /// The own list as a host is known to have had it. Before this phone has
    /// changed anything, the one it holds came from a host.
    fn known(&self, me: &Account) -> Result<Known, Fault> {
        let kept = self.keep.get(&known_name(me));
        if let Some(known) = kept.and_then(|b| Known::from_bytes(&b).ok()) {
            return Ok(known);
        }
        let own = self.catalog.own(me);
        Ok(Known {
            head: self.catalog.head(me).unwrap_or_default(),
            trail: self.catalog.trail(me),
            offers: ids(own.iter().map(AsRef::as_ref))?,
        })
    }

    fn know(&self, me: &Account, known: &Known) -> Result<(), Fault> {
        self.keep
            .put(&known_name(me), &known.to_bytes())
            .map_err(|_| Fault::NotNow)
    }

    fn branches(&self) -> std::sync::MutexGuard<'_, BTreeMap<Account, Branch>> {
        self.branches.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at the own list at one host. One that was built on what this
    /// phone knows takes the place of the one here; if something was changed
    /// here too, or it was built on something else, it is kept beside, for
    /// [`Phone::draft`].
    async fn pull(&self, from: &Asking<T::Conn>, me: &Account) -> Result<(), MarketError> {
        let rules = self.catalog.rules();
        let Some(signed) = from.shelf(me, rules).await? else {
            return Ok(());
        };
        let head = signed.head()?;
        let known = self.known(me)?;
        let seen = self.branches().get(me).map(|b| b.head);
        // The one this phone knows, or a host that lies behind.
        if head <= known.head || Some(head) <= seen {
            return Ok(());
        }
        let mut trail = signed.shelf.trail.clone();
        trail.push(head.mark());
        let here = self.catalog.head(me);
        if here == Some(head) {
            // This phone's own; the host's word for it got lost.
            let own = self.catalog.own(me);
            let offers = ids(own.iter().map(AsRef::as_ref))?;
            let known = Known {
                head,
                trail,
                offers,
            };
            return Ok(self.know(me, &known)?);
        }
        let (bytes, seller) = checked_offers(from, &self.catalog, &self.ledger, &signed).await?;
        let straight = signed.shelf.follows(&known.head);
        let changed = here.is_some_and(|h| h != known.head);
        if straight && !changed {
            let at = signed.shelf.version;
            self.catalog
                .put(signed, &bytes, false, &seller, self.ledger.now())?;
            let own = self.catalog.own(me);
            let offers = ids(own.iter().map(AsRef::as_ref))?;
            let known = Known {
                head,
                trail,
                offers,
            };
            self.know(me, &known)?;
            self.branches().remove(me);
            return Ok(self.remember(me, at)?);
        }
        let mut offers = BTreeMap::new();
        for listed in &signed.shelf.offers {
            let held = self.catalog.own_bytes(me, &listed.offer);
            let Some(bytes) = bytes.get(&listed.offer).cloned().or(held) else {
                continue;
            };
            let offer = Offer::from_bytes(&bytes)?;
            // An order may name it, also once both are brought together.
            let name = version_name(&listed.offer);
            if !self.keep.has(&name) {
                let kept = [&0u64.to_le_bytes(), bytes.as_slice()].concat();
                self.keep.put(&name, &kept).map_err(|_| Fault::NotNow)?;
            }
            offers.insert(offer.id, offer);
        }
        let branch = Branch {
            head,
            trail,
            offers,
            desks: signed.shelf.desks,
            // Built on something this phone never saw: nothing is taken for
            // ended, rather an offer too many than one lost.
            base: if straight { known.offers } else { Ids::new() },
        };
        self.branches().insert(*me, branch);
        Ok(())
    }

    /// The next version of the own shelf: the offers there are, without the
    /// ones to end, with the new and the changed ones (same id). To be
    /// signed with `signer`, a key of the account: the 32 bytes are
    /// [`Shelf::challenge`]. No change at all renews it.
    ///
    /// # Errors
    /// An offer that does not hold, or more than the rules allow; a new
    /// package without the offers of its works ([`Offer::goes_with`]). One
    /// that stood before and has lost a work ends with it.
    pub fn draft(
        &self,
        me: Account,
        signer: DeviceKey,
        put: Vec<Offer>,
        end: &[[u8; 32]],
    ) -> Result<(Shelf, Vec<Offer>), Fault> {
        let rules = self.catalog.rules();
        if !rules.open {
            return Err(Fault::Closed);
        }
        let now = self.ledger.now();
        let today = u32::try_from(now.checked_div(86_400).unwrap_or(0)).unwrap_or(u32::MAX);
        let own = self.catalog.own(&me);
        let mut offers: BTreeMap<[u8; 32], Offer> =
            own.iter().map(|o| (o.id, (**o).clone())).collect();
        let mut desks = self.catalog.desks(&me);
        let known = self.known(&me)?;
        let (mut after, mut trail) = (known.head, known.trail);
        if let Some(branch) = self.branches().get(&me) {
            offers = branch.with(&offers)?;
            desks.extend(
                branch
                    .desks
                    .iter()
                    .filter(|d| !desks.contains(d))
                    .copied()
                    .collect::<Vec<_>>(),
            );
            after = branch.head;
            // Built on both.
            trail.retain(|m| !branch.trail.contains(m));
            trail.extend(&branch.trail);
        }
        let extra = trail.len().saturating_sub(MAX_TRAIL);
        trail.drain(..extra);
        let new: BTreeSet<[u8; 32]> = put.iter().map(|o| o.id).collect();
        for mut offer in put {
            offer.since = offers.get(&offer.id).map_or(today, |old| old.since);
            self.may_offer(&offer)?;
            // A ticket is whole only with its ring.
            if !offer.is_ticket() {
                offer.check(rules)?;
            }
            offers.insert(offer.id, offer);
        }
        offers.retain(|id, _| !end.contains(id));
        self.hang_rings(&me, &mut offers)?;
        for id in &new {
            match offers.get(id) {
                Some(offer) => offer.check(rules)?,
                None if end.contains(id) => {}
                None => return Err(Fault::Ticket("nothing")),
            }
        }
        let mut alone = Vec::new();
        for offer in offers.values().filter(|o| o.is_package()) {
            match offer.goes_with(&rules.ages, |id| offers.get(id), &[]) {
                Err(e) if new.contains(&offer.id) => return Err(e),
                Err(_) => alone.push(offer.id),
                Ok(()) => {}
            }
        }
        offers.retain(|id, _| !alone.contains(id));
        let offers: Vec<Offer> = offers.into_values().collect();
        let listed = offers
            .iter()
            .map(|o| {
                Ok(Listed {
                    category: o.category,
                    offer: o.hash()?,
                })
            })
            .collect::<Result<Vec<_>, Fault>>()?;
        // This phone's desk last: with too many, the one unused longest goes.
        let mine = self.desk(&me)?.public();
        desks.retain(|d| *d != mine);
        desks.push(mine);
        let extra = desks.len().saturating_sub(MAX_DESKS);
        desks.drain(..extra);
        let newest = after.max(self.catalog.head(&me).unwrap_or_default());
        let shelf = Shelf {
            account: me,
            signer,
            version: now.max(newest.version.saturating_add(1)),
            after,
            trail,
            from_day: today.saturating_sub(1),
            until_day: today.saturating_add(rules.days.saturating_sub(1)),
            desks,
            offers: listed,
        };
        shelf.check(rules, now)?;
        Ok((shelf, offers))
    }

    /// Publishes a drafted shelf with its signature: checked here as every
    /// buyer will check it, kept, then given to every host. A host that
    /// could not be reached gets it with the next [`Phone::push`].
    ///
    /// # Errors
    /// It does not hold here; then no host has seen it. [`Fault::Outdated`]:
    /// another phone of the same person was quicker; its changes are here
    /// now, and the draft is to be made again.
    pub async fn publish(
        &self,
        shelf: Shelf,
        offers: &[Offer],
        photos: &[Vec<u8>],
        proof: Proof,
    ) -> Result<PerHost<()>, Fault> {
        let signed = SignedShelf { shelf, proof };
        let me = signed.shelf.account;
        self.sync_own(&me).await;
        let known = self.known(&me)?;
        let branch = self.branches().get(&me).cloned();
        let newest = branch.as_ref().map_or(known.head, |b| b.head);
        if newest > signed.shelf.after {
            return Err(Fault::Outdated);
        }
        let now = self.ledger.now();
        let (rules, audience) = (self.catalog.rules(), self.catalog.audience());
        let seller = self.ledger.shelf(&signed, rules, audience).await?;
        let missing: BTreeSet<Hash> = self.catalog.missing(&signed).into_iter().collect();
        let mut bytes = BTreeMap::new();
        for offer in offers {
            let hash = offer.hash()?;
            if missing.contains(&hash) {
                self.ledger.work(offer, &seller).await?;
            }
            bytes.insert(hash, offer.to_bytes()?);
        }
        for photo in photos {
            crate::photo::check(photo)?;
        }
        let known = match &branch {
            Some(b) => Known {
                head: b.head,
                trail: b.trail.clone(),
                offers: ids(b.offers.values())?,
            },
            None => known,
        };
        self.catalog.put(signed, &bytes, true, &seller, now)?;
        // From here on the list held here is this phone's own.
        self.know(&me, &known)?;
        self.branches().remove(&me);
        for photo in photos {
            match self
                .catalog
                .put_photo(&capita_keys::encoding::sha256(photo), photo)
            {
                // A photo no offer names any more.
                Ok(()) | Err(Fault::Gone) => {}
                Err(e) => return Err(e),
            }
        }
        self.remember(&me, now)?;
        Ok(self.push(&me).await)
    }

    /// Keeps every version of the own offers, as an order names the one the
    /// buyer saw, and since when it is not offered any more (`at`: when the
    /// list came that now stands).
    fn remember(&self, me: &Account, at: u64) -> Result<(), Fault> {
        let keep = |name: &str, over: u64, bytes: &[u8]| {
            let kept = [&over.to_le_bytes(), bytes].concat();
            self.keep.put(name, &kept).map_err(|_| Fault::NotNow)
        };
        let mut now = BTreeMap::new();
        for offer in self.catalog.own(me) {
            now.insert(version_name(&offer.hash()?), offer.to_bytes()?);
        }
        for name in self.keep.names().iter().filter(|n| n.starts_with("v-")) {
            let Some((over, bytes)) = self.keep.get(name).and_then(|b| version_of(&b)) else {
                self.keep.remove(name);
                continue;
            };
            match over {
                None if !now.contains_key(name) => keep(name, at, &bytes)?,
                Some(over) if over.saturating_add(REMEMBER_DAYS.saturating_mul(DAY)) < at => {
                    self.keep.remove(name);
                }
                _ => {}
            }
        }
        for (name, bytes) in now {
            keep(&name, 0, &bytes)?;
        }
        self.drop_rings(&self.catalog.own(me), at);
        Ok(())
    }

    /// A version of an own offer, and when it ended, if it did.
    fn own_version(&self, hash: &Hash) -> Option<(Option<u64>, Offer)> {
        let (over, bytes) = version_of(&self.keep.get(&version_name(hash))?)?;
        Some((over, Offer::from_bytes(&bytes).ok()?))
    }

    // -------------------------------------------------------- own works

    /// An own work this phone locked, without its sample.
    #[must_use]
    pub fn own_work(&self, item: &[u8; 32]) -> Option<OwnWork> {
        let kept = self.keep.get(&work_name(item))?;
        let key = WorkKey::read(core::str::from_utf8(&kept).ok()?).ok()?;
        Some(OwnWork {
            file: key.file,
            sample: None,
            key: key.key,
        })
    }

    fn locked(&self, item: &[u8; 32], work: &[u8], sample: Option<&[u8]>) -> Result<Ready, Fault> {
        let rules = self.catalog.rules();
        // Before a key is touched: it locks this work and no other.
        if sha256(work) != *item {
            return Err(Fault::Malformed("another work"));
        }
        let small = |n: u64, most: u32| (1..=u64::from(most)).contains(&n);
        let size = locked_size(u64::try_from(work.len()).unwrap_or(u64::MAX));
        if work.is_empty() || !small(size, rules.file_bytes) {
            return Err(Fault::Field("work"));
        }
        if let Some(s) = sample {
            // The whole work for nothing is no sample.
            let fits = u64::try_from(s.len()).is_ok_and(|n| small(n, rules.sample_bytes));
            if !fits || sha256(s) == *item {
                return Err(Fault::Field("sample"));
            }
        }
        let named = |f: &Whole, bytes: usize| {
            let bytes = u32::try_from(bytes).map_err(|_| Fault::TooMuch)?;
            Ok::<_, Fault>(FileRef { id: f.id(), bytes })
        };
        let mut out = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        let known = self.own_work(item);
        let key = match &known {
            Some(own) => {
                lock_again(&own.key, work, &mut out).map_err(|_| Fault::NotNow)?;
                own.key.clone()
            }
            None => lock(work, &mut out).map_err(|_| Fault::NotNow)?,
        };
        let bytes = out.len();
        let whole = Whole::new(out).map_err(|_| Fault::Field("work"))?;
        let file = named(&whole, bytes)?;
        if known.is_none() {
            let key = key.clone();
            self.keep
                .put(&work_name(item), WorkKey { file, key }.text().as_bytes())
                .map_err(|_| Fault::NotNow)?;
        }
        let mut files = vec![whole];
        let sample = match sample {
            Some(s) => {
                let open = Whole::new(s.to_vec()).map_err(|_| Fault::Field("sample"))?;
                let named = named(&open, s.len())?;
                files.push(open);
                Some(named)
            }
            None => None,
        };
        let own = OwnWork { file, sample, key };
        Ok(Ready { own, files })
    }

    /// Locks a work with a key made for it alone and keeps the key; after a
    /// break the same work gives the same file again. `item`: the SHA-256
    /// of the work, its place in the registry. The app has its store write
    /// the key down before an offer names the file.
    ///
    /// # Errors
    /// Another work than `item` says; too large; a sample that is the work.
    pub fn lock_work(
        &self,
        item: &[u8; 32],
        work: &[u8],
        sample: Option<&[u8]>,
    ) -> Result<OwnWork, Fault> {
        Ok(self.locked(item, work, sample)?.own)
    }

    /// Brings the locked work and its sample to every host, and has each
    /// show a piece of it: the phone lets go of the file afterwards, so „I
    /// have it" is not enough. A host wants
    /// only what an offer names, so publish first; what it has already it
    /// does not get again, so this goes on after a break.
    ///
    /// # Errors
    /// As [`Phone::lock_work`]; [`Fault::Gone`]: this phone never locked it.
    pub async fn give_work(
        &self,
        item: &[u8; 32],
        work: &[u8],
        sample: Option<&[u8]>,
    ) -> Result<PerHost<()>, Fault> {
        self.own_work(item).ok_or(Fault::Gone)?;
        let files: Vec<Arc<Whole>> = self
            .locked(item, work, sample)?
            .files
            .into_iter()
            .map(Arc::new)
            .collect();
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = FilesOf::from(&self.transport, host).await?;
                let mut done = Ok(());
                for file in &files {
                    done = match to.give(file, &file.id()).await {
                        Ok(()) => shows(&to, file).await,
                        no => no,
                    };
                    if done.is_err() {
                        break;
                    }
                }
                to.close();
                Ok(done?)
            };
            out.push((host.key, done.await));
        }
        Ok(out)
    }

    /// Sends the buyer the key of the work an order paid for; for a package
    /// the keys of all its works, in one answer, or none. Nothing is
    /// sent for a payment that does not fit the offer, and nothing before
    /// the ledger has the sale as sent: until then the buyer can still
    /// cancel, and a key cannot be taken back.
    ///
    /// # Errors
    /// [`Fault::OtherPurchase`] („stage": not sent yet, or given back); [`Fault::Gone`]: this phone does not have
    /// the key of the file the buyer saw on offer, or no letter is there.
    pub async fn send_key(&self, me: &Account, order: &[u8; 32]) -> Result<PerHost<()>, Fault> {
        let ordered = self.ordered(me, order).await?;
        ordered.fits?;
        if matches!(ordered.sale.stage, Stage::Waiting | Stage::Refunded) {
            return Err(Fault::OtherPurchase("stage"));
        }
        let offer = ordered.offer.ok_or(Fault::Gone)?;
        let keys = self.keys_for(me, &offer)?;
        let reply = Reply {
            about: About::Key,
            at: self.ledger.now(),
            text: keys_text(&keys),
        };
        self.answer(me, order, &reply).await
    }

    /// The keys of everything an own offer sells. To be asked before the
    /// ledger gets the sale as sent: from then on the buyer cannot cancel.
    ///
    /// # Errors
    /// [`Fault::Gone`]: this phone lacks one, or has the key of another file
    /// than the one a buyer can fetch.
    pub fn keys_for(&self, me: &Account, offer: &Offer) -> Result<Vec<WorkKey>, Fault> {
        // The file a buyer can fetch: the one the offer names. For a work out
        // of a package that is its own offer as it stands now; ended since,
        // hosts still have the last one.
        let shelf = self.catalog.own(me);
        let named = |item: &[u8; 32]| {
            if offer.is_package() {
                shelf.iter().find(|o| o.id == *item).and_then(|o| o.work)
            } else {
                offer.work
            }
        };
        if let (true, Some(file)) = (offer.is_ticket(), offer.work) {
            let key = self.ring_key(&file.id).ok_or(Fault::Gone)?;
            return Ok(vec![WorkKey { file, key }]);
        }
        let mut keys = Vec::new();
        for item in offer.works() {
            let own = self.own_work(&item).ok_or(Fault::Gone)?;
            if named(&item).is_some_and(|file| file != own.file) {
                return Err(Fault::Gone);
            }
            keys.push(WorkKey {
                file: own.file,
                key: own.key,
            });
        }
        if keys.is_empty() {
            return Err(Fault::Gone);
        }
        Ok(keys)
    }

    /// Gives every host the own shelf as it stands, with what is missing
    /// there.
    pub async fn push(&self, me: &Account) -> PerHost<()> {
        let now = self.ledger.now();
        let Some(signed) = self.catalog.shelf(me, now) else {
            return Vec::new();
        };
        let own = self.catalog.own(me);
        let there = signed.head().and_then(|head| {
            let offers = ids(own.iter().map(AsRef::as_ref))?;
            let trail = self.catalog.trail(me);
            Ok(Known {
                head,
                trail,
                offers,
            })
        });
        let there = match there {
            Ok(there) => there,
            Err(e) => {
                return self
                    .hosts
                    .iter()
                    .map(|h| (h.key, Err(e.clone().into())))
                    .collect()
            }
        };
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = Asking::from(&self.transport, host).await?;
                let done = to.publish(&signed, &self.catalog).await;
                to.close();
                done?;
                Ok(self.know(me, &there)?)
            };
            out.push((host.key, done.await));
        }
        out
    }

    // -------------------------------------------------------- buying

    /// Prepares a purchase: asks the hosts for the seller's newest shelf,
    /// checks shelf, seller, offer and registry on the ledger, writes the
    /// sealed letter and keeps everything. Then the app pays with these
    /// words, and calls [`Phone::deliver`] once the ledger has the purchase.
    ///
    /// # Errors
    /// What is in the way: the offer was changed or ended
    /// ([`Fault::Gone`]), the seller may not sell …; about a ticket whose
    /// price is to come off, [`Fault::Ticket`]: „open" (it is not settled
    /// yet: „received" first), „late", „used", „another" (seller or buyer),
    /// „none" (no ticket, or nothing it comes off), „pending" (another
    /// purchase with it may still be on its way), „taken" (a stranger has its
    /// number, until that is given back); for a ticket itself „nothing" (no
    /// song can be heard) and „no-ring" (no host has its keys).
    pub async fn order(
        &self,
        seller: &Account,
        offer: &Hash,
        choice: Choice,
    ) -> Result<Payment, Fault> {
        let bought = self.prepare(seller, offer, choice, false).await?;
        // A number that was free again after a refund: the keys were for
        // another work.
        let order = &bought.payment.order;
        if self
            .one_bought(order)
            .is_ok_and(|b| b.offer.id != bought.offer.id)
        {
            self.drop_keys(order);
        }
        self.keep
            .put(&bought_name(&bought.payment.order), &bought.to_bytes()?)
            .map_err(|_| Fault::NotNow)?;
        Ok(bought.payment)
    }

    /// All that [`Phone::order`] asks, and nothing is kept: what would be
    /// paid. A ticket that the seller has sent and the buyer has not
    /// confirmed is fine here: to be asked before that is confirmed for
    /// „keep this song", because it cannot be taken back.
    ///
    /// # Errors
    /// As [`Phone::order`].
    pub async fn try_order(
        &self,
        seller: &Account,
        offer: &Hash,
        choice: Choice,
    ) -> Result<u64, Fault> {
        let bought = self.prepare(seller, offer, choice, true).await?;
        Ok(bought.payment.amount)
    }

    async fn prepare(
        &self,
        seller: &Account,
        offer: &Hash,
        choice: Choice,
        early: bool,
    ) -> Result<Bought, Fault> {
        for host in &self.hosts {
            if let Ok(from) = Asking::from(&self.transport, host).await {
                let _ = copy_shelf(&from, &self.catalog, &self.ledger, seller).await;
                from.close();
            }
        }
        let now = self.ledger.now();
        let rules = self.catalog.rules();
        let signed = self.catalog.shelf(seller, now).ok_or(Fault::Gone)?;
        let found = self
            .catalog
            .offer(seller, offer, now)
            .ok_or(Fault::Gone)?
            .offer;
        let who = self
            .ledger
            .ready(&signed, &found, rules, self.catalog.audience())
            .await?;
        // What the ledger would refuse in a package is said before paying.
        let shelf = self.catalog.own(seller);
        let parts = shelf.iter().filter(|o| found.parts.contains(&o.id));
        self.ledger.works(&who, parts.map(AsRef::as_ref)).await?;
        if found.is_ticket() {
            self.something_to_hear(seller, &found, &who, &shelf).await?;
        }
        let off = match &choice.ticket {
            Some(ticket) => {
                let taken = self.takes_off(seller, &found, &choice, ticket, early);
                Some(taken.await?)
            }
            None => None,
        };
        if choice.delivery == Delivery::Shipping
            && choice.country.and_then(|c| found.postage_to(c)).is_none()
        {
            return Err(Fault::Field("country"));
        }
        self.may_buy(seller, &found, choice.delivery, choice.country)?;
        let secret = match &off {
            Some((ticket, _)) => ticket.secret.kept(),
            None => Secret::new()?,
        };
        let price = amount(&found, choice.delivery, rules)?;
        let slip = Slip {
            offer: *offer,
            item: found.id,
            buyer: choice.buyer,
            amount: off.as_ref().map_or(price, |(_, off)| less(price, *off)),
            delivery: choice.delivery,
            address: choice.address,
            note: choice.note,
            answer_box: secret.answers()?.public(),
            keep: secret.kept().public(),
            ticket: choice.ticket,
        };
        let audience = self.catalog.audience();
        let desks = signed.shelf.desks;
        let letter = OrderLetter::write(&secret, audience, *seller, &desks, &slip, off.is_some())?;
        let payment = Payment {
            seller: *seller,
            item: slip.item,
            order: letter.order(audience),
            amount: slip.amount,
            delivery: slip.delivery,
        };
        if !self.may_prepare(&payment) {
            return Err(Fault::Ticket("pending"));
        }
        Ok(Bought {
            secret,
            buyer: choice.buyer,
            payment,
            at: now,
            offer: (*found).clone(),
            desks,
            letter: letter.to_bytes()?,
        })
    }

    /// The purchases this phone prepared, the newest first.
    #[must_use]
    pub fn bought(&self) -> Vec<Bought> {
        let mut all: Vec<Bought> = self
            .keep
            .names()
            .iter()
            .filter(|n| n.starts_with("b-"))
            .filter_map(|n| Bought::from_bytes(&self.keep.get(n)?).ok())
            .collect();
        all.sort_by_key(|b| core::cmp::Reverse(b.at));
        all
    }

    fn one_bought(&self, order: &[u8; 32]) -> Result<Bought, Fault> {
        Bought::from_bytes(&self.keep.get(&bought_name(order)).ok_or(Fault::Gone)?)
    }

    /// Forgets a purchase that was never paid, or is long over.
    pub fn forget(&self, order: &[u8; 32]) {
        self.keep.remove(&bought_name(order));
        self.drop_ear(order);
        self.drop_keys(order);
    }

    /// Gives the letter of a paid purchase to the hosts. May be repeated.
    ///
    /// # Errors
    /// Not ordered on this phone, or not on the ledger (yet).
    pub async fn deliver(&self, order: &[u8; 32]) -> Result<PerHost<()>, Fault> {
        let mut bought = self.one_bought(order)?;
        // Asked for again: the first phone wrote the letter.
        if bought.letter.is_empty() {
            return Err(Fault::Gone);
        }
        let (_, sale) = self.paid(&bought).await?;
        let audience = self.catalog.audience();
        let letter = OrderLetter::from_bytes(&bought.letter, audience)?;
        let letter = letter.taken(&bought.secret, audience, sale.bought.secs())?;
        let letter = letter.to_bytes()?;
        if letter != bought.letter {
            bought.letter = letter;
            self.keep
                .put(&bought_name(order), &bought.to_bytes()?)
                .map_err(|_| Fault::NotNow)?;
        }
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = Asking::from(&self.transport, host).await?;
                let done = to.put_letter(&bought.letter).await;
                to.close();
                done
            };
            out.push((host.key, done.await));
        }
        Ok(out)
    }

    /// The purchase on the ledger, if it is this one: whoever saw the order
    /// before it was in a block could have taken it with a payment of their
    /// own. Then nothing was paid here, and the letter is not given away.
    async fn paid(&self, b: &Bought) -> Result<(u64, Purchase), Fault> {
        let p = &b.payment;
        let (number, sale) = self
            .ledger
            .purchase(&p.seller, &p.order)
            .await?
            .ok_or(Fault::NotBought)?;
        let same = sale.buyer.0 == b.buyer
            && sale.item == p.item
            && sale.amount.cents() == p.amount
            && sale.delivery == p.delivery;
        if same {
            Ok((number, sale))
        } else {
            Err(Fault::OtherPurchase("order"))
        }
    }

    /// Where a purchase stands on the ledger: its number (for „received",
    /// „complain", „cancel") and its state.
    ///
    /// # Errors
    /// Not ordered on this phone, not on the ledger.
    pub async fn stands(&self, order: &[u8; 32]) -> Result<(u64, Purchase), Fault> {
        self.paid(&self.one_bought(order)?).await
    }

    /// What the seller answered, the oldest first, from all hosts.
    ///
    /// # Errors
    /// Not ordered on this phone.
    pub async fn answers(&self, order: &[u8; 32]) -> Result<Vec<Reply>, Fault> {
        let bought = self.one_bought(order)?;
        let secret = &bought.secret;
        let kept = if bought.letter.is_empty() {
            None
        } else {
            OrderLetter::from_bytes(&bought.letter, self.catalog.audience())?.kept
        };
        let secret = kept.map_or_else(|| secret.clone(), |k| secret.at(k.bought));
        let mut desks = bought.desks.clone();
        desks.extend(self.catalog.desks(&bought.payment.seller));
        let seller = &bought.payment.seller;
        let mut all = self.replies(seller, order, &desks, &secret).await;
        // For the phone alone ([`Phone::take_again`]).
        all.retain(|r| r.about != About::Offer);
        Ok(all)
    }

    /// The answers of one of these desks that open with `secret`, the oldest
    /// first.
    async fn replies(
        &self,
        seller: &Account,
        order: &[u8; 32],
        desks: &[Desk],
        secret: &Secret,
    ) -> Vec<Reply> {
        let mut out: Vec<Reply> = Vec::new();
        for bytes in self
            .ask_all(|from| async move { from.answers(order).await })
            .await
        {
            let reply = Answer::from_bytes(&bytes, self.catalog.audience())
                .ok()
                .filter(|a| a.seller == *seller && a.order == *order && a.is_from(desks))
                .and_then(|a| a.open(secret).ok());
            out.extend(reply.filter(|r| !out.contains(r)));
        }
        out.sort_by_key(|r| r.at);
        out
    }

    /// Asks every host; those that do not answer are left out.
    async fn ask_all<F, R>(&self, ask: F) -> Vec<Vec<u8>>
    where
        F: Fn(Arc<Asking<T::Conn>>) -> R,
        R: core::future::Future<Output = Result<Vec<Vec<u8>>, MarketError>>,
    {
        let mut out = Vec::new();
        for host in &self.hosts {
            let Ok(from) = Asking::from(&self.transport, host).await else {
                continue;
            };
            let from = Arc::new(from);
            out.extend(ask(from.clone()).await.unwrap_or_default());
            from.close();
        }
        out
    }

    // -------------------------------------------------------- orders to me

    /// An order somebody paid at this seller: the sale on the ledger, the
    /// buyer's letter from a host, and whether they fit each other.
    ///
    /// # Errors
    /// Not on the ledger; no letter yet ([`Fault::Gone`]); not for this
    /// phone.
    pub async fn ordered(&self, me: &Account, order: &[u8; 32]) -> Result<Ordered, Fault> {
        let (number, sale) = self
            .ledger
            .purchase(me, order)
            .await?
            .ok_or(Fault::NotBought)?;
        let taken = sale.bought.secs();
        let (letter, slip) = self.letter_of(me, order, taken).await?;
        let version = self.own_version(&slip.offer);
        let (over, offer) = version.map_or((None, None), |(o, v)| (o, Some(v)));
        // Still on the list: until that runs out.
        let over = over.or_else(|| {
            let day = self.catalog.until_day(me)?;
            Some(u64::from(day).saturating_add(1).saturating_mul(DAY))
        });
        let rules = self.catalog.rules();
        let mut fits = match self.came_off(me, &letter, &slip, &sale).await? {
            Ok(off) => slip.check(&sale, offer.as_ref(), rules, off),
            Err(no) => Err(no),
        };
        let late = |over: u64| sale.bought.secs() > over.saturating_add(LATE_SECS);
        if fits.is_ok() && over.is_some_and(late) {
            fits = Err(Fault::OtherPurchase("time"));
        }
        Ok(Ordered {
            number,
            sale,
            slip,
            offer,
            fits,
        })
    }

    /// The letter of the order the ledger took at `bought`, to this seller,
    /// and what is in it. That of an earlier one with the same number is
    /// passed over ([`Fault::Gone`]: this one's is still to come).
    async fn letter_of(
        &self,
        me: &Account,
        order: &[u8; 32],
        bought: u64,
    ) -> Result<(OrderLetter, Slip), Fault> {
        let audience = self.catalog.audience();
        let desk = self.desk(me)?;
        let ask = |from: Arc<Asking<T::Conn>>| async move {
            Ok(from.letter(order).await?.into_iter().collect())
        };
        let mut last = Fault::Gone;
        for bytes in self.ask_all(ask).await {
            let slip = OrderLetter::from_bytes(&bytes, audience).and_then(|l| {
                if l.seller != *me || l.order(audience) != *order {
                    return Err(Fault::OtherPurchase("order"));
                }
                if !l.is_of(bought) {
                    return Err(Fault::Gone);
                }
                let slip = l.open(&desk.open)?;
                Ok((l, slip))
            });
            match slip {
                Ok(found) => return Ok(found),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Answers an order: the number of the parcel, where the download is, a
    /// word.
    ///
    /// # Errors
    /// No letter to answer, or the words are too long.
    pub async fn answer(
        &self,
        me: &Account,
        order: &[u8; 32],
        reply: &Reply,
    ) -> Result<PerHost<()>, Fault> {
        let sale = self.ledger.purchase(me, order).await?;
        let (_, sale) = sale.ok_or(Fault::NotBought)?;
        let taken = sale.bought.secs();
        let (letter, slip) = self.letter_of(me, order, taken).await?;
        let answer_box = letter.kept.map_or(slip.answer_box, |k| k.answer_box);
        self.tell(me, order, &answer_box, reply).await
    }

    /// An answer to an order, sealed to this box, for all hosts.
    async fn tell(
        &self,
        me: &Account,
        order: &[u8; 32],
        answer_box: &[u8; 32],
        reply: &Reply,
    ) -> Result<PerHost<()>, Fault> {
        let answer = Answer::write(
            &self.desk(me)?.answer,
            self.catalog.audience(),
            *me,
            *order,
            answer_box,
            reply,
        )?
        .to_bytes()?;
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = Asking::from(&self.transport, host).await?;
                let done = to.put_answer(&answer).await;
                to.close();
                done
            };
            out.push((host.key, done.await));
        }
        Ok(out)
    }

    /// The rules the market follows.
    #[must_use]
    pub fn rules(&self) -> &MarketRules {
        self.catalog.rules()
    }
}
