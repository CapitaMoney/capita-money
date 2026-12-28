// SPDX-License-Identifier: AGPL-3.0-only
//! Listening tickets on the phone (ADR 0154): the seller's ring of keys,
//! the listener's time and the pieces that play, and the ticket's price that
//! comes off one purchase.

use core::future::Future;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, PoisonError};

use capita_chat_net::content::hex;
use capita_chat_net::files::fetch::{fetch, Asking as FilesOf, Wish};
use capita_chat_net::files::locked::{lock, lock_again, locked_size, FileKey};
use capita_chat_net::files::store::{good_piece, FileStore as _, MemoryFiles, Whole};
use capita_chat_net::files::{FileId, PIECE};
use capita_chat_net::Transport;
use capita_core::escrow::{Delivery, Purchase, Stage};
use n0_future::time::Instant;

use super::{Bought, Choice, Payment, Phone, DAY, REMEMBER_DAYS};
use crate::bytes::{u64_of, Reader};
use crate::catalog::{Found, Keep};
use crate::chain::Seller;
use crate::net::MarketError;
use crate::offer::{FileRef, Kind, Offer};
use crate::order::{kept_order, keys_of, About, OrderLetter, Slip, WorkKey};
use crate::phone::{shows, PerHost};
use crate::ticket::{Copy, Ear, Ring, MAX_RING};
use crate::{Account, Fault, Hash};

/// Pieces of a song in one answer at most: 4 MB.
const RUN: u32 = 16;
/// How long the ledger's word that a song may be heard counts, in seconds.
const FRESH: u64 = 600;
/// A prepared purchase nobody sees on the ledger after so many seconds never
/// came there.
const LOST: u64 = 3_600;

/// A song a ticket is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    /// Its offer, as it stands today: „keep this song" buys it.
    pub found: Found,
    /// How many pieces its copy has.
    pub pieces: u32,
}

/// A ticket and what it is good for just now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
    /// Seconds left.
    pub left: u32,
    /// Whether the time runs: from the first song on.
    pub begun: bool,
    /// What can be heard: on the seller's shelf today.
    pub songs: Vec<Song>,
}

fn ring_name(file: &FileId) -> String {
    format!("r-{}", hex(file))
}
fn ear_name(order: &[u8; 32]) -> String {
    format!("e-{}", hex(order))
}

/// A ring as the phone of its seller keeps it: whole, so that it can be given
/// to a host at any time, whatever became of the songs since.
struct Hung {
    made: u64,
    key: FileKey,
    ring: Vec<u8>,
}

impl Hung {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let (made, key) = (u64_of(&mut r, "made").ok()?, r.array("key").ok()?);
        Some(Self {
            made,
            key: FileKey(key),
            ring: bytes.get(8 + 32..)?.to_vec(),
        })
    }

    /// The locked file, the same each time.
    fn file(&self) -> Result<Whole, Fault> {
        let mut out = Vec::new();
        lock_again(&self.key, &self.ring[..], &mut out).map_err(|_| Fault::NotNow)?;
        Whole::new(out).map_err(|_| Fault::NotNow)
    }
}

fn ref_of(id: FileId, ring: &[u8]) -> Result<FileRef, Fault> {
    let size = locked_size(u64::try_from(ring.len()).unwrap_or(u64::MAX));
    let bytes = u32::try_from(size).map_err(|_| Fault::TooMuch)?;
    if usize::try_from(size).is_ok_and(|n| n <= MAX_RING) {
        Ok(FileRef { id, bytes })
    } else {
        Err(Fault::TooMuch)
    }
}

fn settled(sale: &Purchase) -> bool {
    matches!(sale.stage, Stage::Accepted | Stage::Paid)
}

impl<T: Transport, K: Keep> Phone<T, K> {
    // -------------------------------------------------------- the seller

    fn hung(&self, file: &FileId) -> Option<Hung> {
        Hung::read(&self.keep.get(&ring_name(file))?)
    }

    /// The key of an own ring.
    pub(super) fn ring_key(&self, file: &FileId) -> Option<FileKey> {
        Some(self.hung(file)?.key)
    }

    /// The keys of the copies of these offers. `None`: another phone has
    /// one of them.
    fn copies(&self, songs: &[&Offer]) -> Option<Vec<Copy>> {
        let names = self.keep.names();
        let own = names.iter().filter(|n| n.starts_with("w-"));
        let keys: BTreeMap<FileRef, FileKey> = own
            .filter_map(|n| {
                let kept = self.keep.get(n)?;
                let key = WorkKey::read(core::str::from_utf8(&kept).ok()?).ok()?;
                Some((key.file, key.key))
            })
            .collect();
        let copy = |song: &&Offer| {
            let file = song.listen?;
            let key = keys.get(&file)?.clone();
            Some(Copy {
                item: song.id,
                key: WorkKey { file, key },
            })
        };
        songs.iter().map(copy).collect()
    }

    /// The file of a ring: the one this phone has made for the same ticket
    /// and songs, or a new one with a new key.
    fn hang(&self, ring: &Ring) -> Result<FileRef, Fault> {
        let bytes = ring.to_bytes();
        for name in self.keep.names().iter().filter(|n| n.starts_with("r-")) {
            let kept = self.keep.get(name).and_then(|b| Hung::read(&b));
            if let Some(kept) = kept.filter(|k| k.ring == bytes) {
                return ref_of(kept.file()?.id(), &bytes);
            }
        }
        let key = lock(&bytes[..], &mut std::io::sink()).map_err(|_| Fault::NotNow)?;
        let hung = Hung {
            made: self.ledger.now(),
            key,
            ring: bytes,
        };
        let file = ref_of(hung.file()?.id(), &hung.ring)?;
        let kept = [&hung.made.to_le_bytes()[..], &hung.key.0, &hung.ring].concat();
        self.keep
            .put(&ring_name(&file.id), &kept)
            .map_err(|_| Fault::NotNow)?;
        Ok(file)
    }

    /// Gives every ticket of a new list the ring that fits its songs, and
    /// marks it for no younger people than they are. With the same songs the
    /// ring stays. A phone that lacks a key leaves the rings as they are:
    /// then the tickets do not have the newest songs until the phone that has
    /// all keys publishes. Tickets end with the last song.
    pub(super) fn hang_rings(
        &self,
        me: &Account,
        offers: &mut BTreeMap<[u8; 32], Offer>,
    ) -> Result<(), Fault> {
        if !offers.values().any(Offer::is_ticket) {
            return Ok(());
        }
        let listed: Vec<&Offer> = offers.values().filter(|o| o.listen.is_some()).collect();
        let marks: Vec<Option<u8>> = listed.iter().map(|o| o.age).collect();
        let songs = listed.into_iter();
        let songs: Vec<&Offer> = songs
            .filter(|o| self.catalog.down(me, o).is_none())
            .collect();
        if songs.is_empty() {
            offers.retain(|_, o| !o.is_ticket());
            return Ok(());
        }
        let copies = self.copies(&songs);
        let mut ages = self.catalog.rules().ages.clone();
        ages.sort_unstable();
        for ticket in offers.values_mut().filter(|o| o.is_ticket()) {
            match &copies {
                Some(copies) => {
                    ticket.work = Some(self.hang(&Ring::new(ticket.id, copies.clone()))?);
                }
                None if ticket.work.is_none() => return Err(Fault::Ticket("no-key")),
                None => {}
            }
            let fits = |o: &Offer| marks.iter().all(|m| o.fits_age(*m, &ages));
            if !fits(ticket) {
                let mut tried = ticket.clone();
                let mark = ages.iter().copied().map(Some).find(|age| {
                    tried.age = *age;
                    fits(&tried)
                });
                ticket.age = mark.flatten();
            }
        }
        Ok(())
    }

    /// Forgets the rings that hang nowhere any more, once no order can name
    /// them.
    pub(super) fn drop_rings(&self, own: &[Arc<Offer>], now: u64) {
        let versions = self.keep.names();
        let versions = versions.iter().filter(|n| n.starts_with("v-"));
        let versions = versions
            .filter_map(|n| super::version_of(&self.keep.get(n)?))
            .filter_map(|(_, b)| Offer::from_bytes(&b).ok());
        let own = own.iter().map(|o| o.as_ref().clone());
        let named = versions.chain(own).filter(Offer::is_ticket);
        let named: Vec<String> = named.filter_map(|o| Some(ring_name(&o.work?.id))).collect();
        let long = REMEMBER_DAYS.saturating_mul(DAY);
        for name in self.keep.names().iter().filter(|n| n.starts_with("r-")) {
            let made = self.keep.get(name).and_then(|b| Hung::read(&b));
            let old = made.is_none_or(|h| h.made.saturating_add(long) < now);
            if old && !named.contains(name) {
                self.keep.remove(name);
            }
        }
    }

    /// Brings the rings of the own tickets to every host. To be done after
    /// each [`Phone::publish`] that has a ticket on the list; what a host has
    /// already it does not get again. Rings another phone made are left to
    /// it.
    ///
    /// # Errors
    /// [`Fault::Gone`]: no ticket is on sale; [`Fault::Ticket`] („no-key"):
    /// another phone made all rings.
    pub async fn give_rings(&self, me: &Account) -> Result<PerHost<()>, Fault> {
        let own = self.catalog.own(me);
        let on_sale = |o: &&Arc<Offer>| o.is_ticket() && self.catalog.down(me, o).is_none();
        let hung: Vec<FileRef> = own.iter().filter(on_sale).filter_map(|o| o.work).collect();
        if hung.is_empty() {
            return Err(Fault::Gone);
        }
        let ready = hung.iter().filter_map(|f| self.hung(&f.id));
        let ready = ready.map(|h| h.file().map(Arc::new));
        let ready = ready.collect::<Result<Vec<_>, _>>()?;
        if ready.is_empty() {
            return Err(Fault::Ticket("no-key"));
        }
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = FilesOf::from(&self.transport, host).await?;
                let mut done = Ok(());
                for file in &ready {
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

    /// Whether this phone can send what an order paid for, asked before the
    /// ledger gets the sale as sent.
    ///
    /// # Errors
    /// As [`Phone::ordered`]; [`Fault::Ticket`] („no-ring"): the key would
    /// be of a file no host has.
    pub async fn can_send(&self, me: &Account, order: &[u8; 32]) -> Result<bool, Fault> {
        let Some(offer) = self.ordered(me, order).await?.offer else {
            return Ok(false);
        };
        if self.keys_for(me, &offer).is_err() {
            return Ok(false);
        }
        if offer.is_ticket() {
            self.at_a_host(&offer).await?;
        }
        Ok(true)
    }

    /// A host has the ring of this ticket.
    async fn at_a_host(&self, ticket: &Offer) -> Result<(), Fault> {
        let file = ticket.work.ok_or(Fault::Ticket("no-ring"))?;
        let mut no = Fault::NotNow;
        for host in &self.hosts {
            let Ok(from) = FilesOf::from(&self.transport, host).await else {
                continue;
            };
            let there = from.list(&file.id).await;
            from.close();
            match there {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => no = Fault::Ticket("no-ring"),
                Err(_) => {}
            }
        }
        Err(no)
    }

    /// An own work that is on sale, fetched from the hosts and opened: to
    /// make its copy for listening without asking the seller for the file.
    ///
    /// # Errors
    /// [`Fault::Gone`]: this phone does not have its key; no host has it.
    pub async fn own_file(&self, item: &[u8; 32]) -> Result<Vec<u8>, MarketError> {
        let own = self.own_work(item).ok_or(Fault::Gone)?;
        let (file, key) = (own.file, own.key);
        let bytes = u64::from(file.bytes);
        let here = Arc::new(MemoryFiles::new(bytes));
        let wish = Wish::whole(file.id, bytes, self.hosts.clone());
        fetch(&self.transport, &wish, &here).await?;
        let mut out = Vec::with_capacity(usize::try_from(bytes).unwrap_or(0));
        WorkKey { file, key }.open_work(item, &*here, &mut out)?;
        Ok(out)
    }

    /// The free sample of an offer, fetched from the hosts: open bytes, as
    /// its name says ([`good_piece`]). What they are is not looked at here.
    ///
    /// # Errors
    /// [`Fault::Gone`]: no such offer, or none with a sample; no host has it.
    pub async fn sample(&self, seller: &Account, offer: &Hash) -> Result<Vec<u8>, MarketError> {
        let found = self.catalog.offer(seller, offer, self.ledger.now());
        let file = found.and_then(|f| f.offer.sample).ok_or(Fault::Gone)?;
        let bytes = u64::from(file.bytes);
        let here = Arc::new(MemoryFiles::new(bytes));
        fetch(
            &self.transport,
            &Wish::whole(file.id, bytes, self.hosts.clone()),
            &here,
        )
        .await?;
        let missing = || Fault::Malformed("a piece is missing");
        let list = here.list(&file.id).ok_or_else(missing)?;
        let mut out = Vec::new();
        for index in 0..list.count() {
            out.extend(good_piece(&*here, &file.id, &list, index).ok_or_else(missing)?);
        }
        Ok(out)
    }

    // -------------------------------------------------------- the listener

    fn ear(&self, order: &[u8; 32]) -> Option<Ear> {
        Ear::from_bytes(&self.keep.get(&ear_name(order))?).ok()
    }

    pub(super) fn drop_ear(&self, order: &[u8; 32]) {
        self.keep.remove(&ear_name(order));
    }

    /// Asks something of the ledger unless the answer was yes a short while
    /// ago.
    async fn fresh<F>(&self, about: (Account, [u8; 32]), ask: F) -> Result<(), Fault>
    where
        F: Future<Output = Result<(), Fault>>,
    {
        let now = self.ledger.now();
        let known = || self.sure.lock().unwrap_or_else(PoisonError::into_inner);
        let yes = known().get(&about).copied();
        if yes.is_some_and(|at| at <= now && now.saturating_sub(at) < FRESH) {
            return Ok(());
        }
        ask.await?;
        known().insert(about, now);
        Ok(())
    }

    /// The ticket stands on the ledger and was not given back. The ledger
    /// forgets a sale some time after its end, and one that was given back
    /// at once. So one it does not know was given back, if it could not have
    /// forgotten it yet; later the listener has the benefit of the doubt:
    /// time that was paid for does not run out by waiting.
    pub(super) async fn holds(&self, b: &Bought, opened: bool) -> Result<(), Fault> {
        let within = self.catalog.rules().keep_ended;
        match self.paid(b).await {
            Ok((_, sale)) if sale.stage != Stage::Refunded => Ok(()),
            Err(no @ (Fault::NotBought | Fault::OtherPurchase(_))) if !opened => Err(no),
            // Another purchase under the number: it was free before.
            Ok(_) | Err(Fault::NotBought | Fault::OtherPurchase(_)) => {
                if self.ledger.now() < b.at.saturating_add(within) {
                    Err(Fault::Ticket("refunded"))
                } else {
                    Ok(())
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Seconds since a song played last with this ticket, while the app was
    /// running.
    fn ran(&self, order: &[u8; 32]) -> u64 {
        let ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.get(order).map_or(0, |at| at.elapsed().as_secs())
    }

    /// The key of the ring, from the seller's answers, and the ring from a
    /// host.
    async fn open_ring(&self, b: &Bought) -> Result<Ear, MarketError> {
        let offer = &b.offer;
        let minutes = offer.ticket.ok_or(Fault::Ticket("none"))?;
        let mut last = Fault::Ticket("waiting").into();
        for reply in self.answers(&b.payment.order).await? {
            // Every one is tried: a bad one does not take a good one away.
            if reply.about != About::Key {
                continue;
            }
            let opened = async {
                let keys = keys_of(offer, &reply.text)?;
                let (_, key) = keys.into_iter().next().ok_or(Fault::Gone)?;
                if offer.work != Some(key.file) {
                    return Err(Fault::Field("work").into());
                }
                let bytes = u64::from(key.file.bytes);
                let here = Arc::new(MemoryFiles::new(bytes));
                let wish = Wish::whole(key.file.id, bytes, self.hosts.clone());
                fetch(&self.transport, &wish, &here).await?;
                let ring = Ring::from_bytes(&key.pieces(&here, 0..1)?)?;
                if ring.ticket() != &offer.id {
                    return Err(Fault::Malformed("ring").into());
                }
                Ok::<_, MarketError>(ring)
            };
            match opened.await {
                Ok(ring) => return Ok(Ear::new(ring, minutes)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The songs of the seller that this ring opens, as they stand on the
    /// shelf today: not ended, not taken down, with this very copy. Without
    /// what the law bans where the listener lives.
    fn songs(&self, seller: &Account, ring: &Ring) -> Vec<Song> {
        let all = self.catalog.all(self.ledger.now()).into_iter();
        all.filter(|f| f.seller == *seller && self.within_reach(f, None))
            .filter_map(|found| {
                let copy = found.offer.listen?;
                let pieces = usize::try_from(copy.bytes).ok()?.div_ceil(PIECE);
                let pieces = u32::try_from(pieces).ok()?;
                let opens = ring.copy(&found.offer.id)?.file == copy;
                opens.then_some(Song { found, pieces })
            })
            .collect()
    }

    /// A bought ticket: the time left and what can be heard. The first time
    /// it fetches the ring; the time does not run yet.
    ///
    /// # Errors
    /// [`Fault::Ticket`]: „waiting" (the seller's phone has not sent the
    /// key), „refunded", „none" (no ticket); not bought here; no host.
    pub async fn listening(&self, order: &[u8; 32]) -> Result<Listening, MarketError> {
        let bought = self.one_bought(order)?;
        let ear = match self.ear(order) {
            Some(ear) => {
                let still = self.holds(&bought, true);
                let still = self.fresh((bought.payment.seller, *order), still).await;
                if let Err(no @ Fault::Ticket(_)) = still {
                    return Err(no.into());
                }
                ear
            }
            None => {
                self.holds(&bought, false).await?;
                let ear = self.open_ring(&bought).await?;
                // Asked twice at once: the other one may be playing already.
                if let Some(ear) = self.ear(order) {
                    return Ok(self.is_heard(order, &bought, &ear));
                }
                self.keep
                    .put(&ear_name(order), &ear.to_bytes()?)
                    .map_err(|_| Fault::NotNow)?;
                ear
            }
        };
        Ok(self.is_heard(order, &bought, &ear))
    }

    fn is_heard(&self, order: &[u8; 32], bought: &Bought, ear: &Ear) -> Listening {
        Listening {
            left: ear.left(self.ledger.now(), self.ran(order)),
            begun: ear.begun(),
            songs: self.songs(&bought.payment.seller, &ear.ring),
        }
    }

    /// Pieces of a song, opened, for the player: from `from` on, at most
    /// `count`; as few as it needs next. The first piece that arrives begins
    /// the ticket's time.
    ///
    /// # Errors
    /// [`Fault::Ticket`]: „over", „refunded", „closed" ([`Phone::listening`]
    /// comes first), „new" (too short in the registry); [`Fault::Gone`]: not
    /// on the shelf any more; [`Fault::NotRegistered`]: something is open
    /// about it; no host has it.
    pub async fn hear(
        &self,
        order: &[u8; 32],
        item: &[u8; 32],
        from: u32,
        count: u32,
    ) -> Result<Vec<u8>, MarketError> {
        let bought = self.one_bought(order)?;
        let seller = bought.payment.seller;
        let closed = || Fault::Ticket("closed");
        let ear = self.ear(order).ok_or_else(closed)?;
        ear.may_play(item, from, self.ledger.now(), self.ran(order))?;
        let song = self.songs(&seller, &ear.ring);
        let song = song.into_iter().find(|s| s.found.offer.id == *item);
        let song = song.ok_or(Fault::Gone)?;
        let key = ear.ring.copy(item).ok_or(Fault::Gone)?;
        self.fresh((seller, *order), self.holds(&bought, true))
            .await?;
        self.fresh((seller, *item), async {
            let rules = self.catalog.rules();
            let who = self.ledger.seller(&seller, rules).await?;
            let hold = rules.tickets.hold;
            self.ledger.heard(&song.found.offer, &who, hold).await
        })
        .await?;
        let to = from.saturating_add(count.clamp(1, RUN)).min(song.pieces);
        if from >= to {
            return Err(Fault::Field("piece").into());
        }
        let (id, bytes) = (key.file.id, u64::from(key.file.bytes));
        self.make_room(&id, bytes);
        let wish = Wish {
            id,
            bytes,
            pieces: from..to,
            hosts: self.hosts.clone(),
            devices: self.sharers(&id).await,
        };
        fetch(&self.transport, &wish, &self.heard).await?;
        let out = key.pieces(&self.heard, from..to)?;
        // Another piece may have come meanwhile: what is kept now counts.
        let mut ear = self.ear(order).ok_or_else(closed)?;
        ear.plays(item, self.ledger.now(), self.ran(order));
        self.keep
            .put(&ear_name(order), &ear.to_bytes()?)
            .map_err(|_| Fault::NotNow)?;
        let mut ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.insert(*order, Instant::now());
        Ok(out)
    }

    /// Whether a ticket is worth its price: at least one song can be heard,
    /// and a host has the ring.
    pub(super) async fn something_to_hear(
        &self,
        seller: &Account,
        ticket: &Offer,
        who: &Seller,
        shelf: &[Arc<Offer>],
    ) -> Result<(), Fault> {
        let hold = self.catalog.rules().tickets.hold;
        let banned = |o: &Offer| {
            let may = self.may_buy(seller, o, Delivery::Digital, None);
            matches!(may, Err(Fault::NotInCountry(_)))
        };
        let songs = shelf.iter().filter(|o| o.listen.is_some() && !banned(o));
        for offer in songs.filter(|o| self.catalog.down(seller, o).is_none()) {
            match self.ledger.heard(offer, who, hold).await {
                Ok(()) => return self.at_a_host(ticket).await,
                Err(Fault::NotNow) => return Err(Fault::NotNow),
                Err(_) => {}
            }
        }
        Err(Fault::Ticket("nothing"))
    }

    /// The copies heard lately, locked: what this phone may pass on to
    /// other listeners ([`capita_chat_net::files::share::pass_on`]).
    #[must_use]
    pub fn heard(&self) -> Arc<MemoryFiles> {
        self.heard.clone()
    }

    /// Whether to ask other devices for the pieces, too. Only where this
    /// device can open direct ways (never in a browser).
    pub fn ask_devices(&self, on: bool) {
        self.devices.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    async fn sharers(&self, id: &FileId) -> Vec<capita_chat::reach::Hop> {
        if !self.devices.load(std::sync::atomic::Ordering::Relaxed) {
            return Vec::new();
        }
        for host in &self.hosts {
            let Ok(from) = FilesOf::from(&self.transport, host).await else {
                continue;
            };
            let there = from.sharers(id).await;
            from.close();
            if let Ok(there) = there {
                return there;
            }
        }
        Vec::new()
    }

    /// Lets go of the songs heard longest ago until this one has room.
    fn make_room(&self, id: &FileId, bytes: u64) {
        let mut order = self.played.lock().unwrap_or_else(PoisonError::into_inner);
        order.retain(|i| i != id);
        order.push(*id);
        let size = |i: &FileId| self.heard.list(i).map_or(0, |l| l.bytes());
        let all = |order: &Vec<FileId>| {
            let others = order.iter().filter(|i| *i != id).map(size);
            others.fold(bytes, u64::saturating_add)
        };
        while all(&order) > u64::from(self.catalog.rules().file_bytes) && order.len() > 1 {
            let old = order.remove(0);
            self.heard.remove(&old);
        }
    }

    // -------------------------------------------------------- off the price

    /// For a purchase that takes a ticket's price off: the ticket, and how
    /// much comes off. `early`: it need not be settled yet.
    pub(super) async fn takes_off(
        &self,
        seller: &Account,
        found: &Offer,
        choice: &Choice,
        ticket: &[u8; 32],
        early: bool,
    ) -> Result<(Bought, u64), Fault> {
        let b = self.one_bought(ticket)?;
        if !b.offer.is_ticket() || !comes_off(found, choice.delivery) {
            return Err(Fault::Ticket("none"));
        }
        // With a new key a seller cannot read the ticket's letter any more.
        let theirs = b.payment.seller == *seller;
        if !theirs || !self.same_person(&b.buyer, &choice.buyer).await? {
            return Err(Fault::Ticket("another"));
        }
        let (_, sale) = self.paid(&b).await?;
        let settled = settled(&sale) || (early && sale.stage == Stage::Sent);
        self.may_come_off(&sale, settled, self.ledger.now())?;
        let order = kept_order(self.catalog.audience(), &b.secret.kept().public());
        if let Some((_, there)) = self.ledger.purchase(seller, &order).await? {
            // Who saw it on its way to the ledger could be quicker.
            let own = self.same_person(&there.buyer.0, &b.buyer).await?;
            return Err(Fault::Ticket(if own { "used" } else { "taken" }));
        }
        Ok((b, sale.amount.cents()))
    }

    /// Only a ticket the seller has the money of for good, and only for a
    /// while ([`crate::rules::TicketRules::off_within`]).
    fn may_come_off(&self, ticket: &Purchase, settled: bool, at: u64) -> Result<(), Fault> {
        if !settled {
            return Err(Fault::Ticket("open"));
        }
        let bought = ticket.bought.secs();
        let until = bought.saturating_add(self.catalog.rules().tickets.off_within);
        if (bought..=until).contains(&at) {
            Ok(())
        } else {
            Err(Fault::Ticket("late"))
        }
    }

    async fn same_person(&self, a: &Account, b: &Account) -> Result<bool, Fault> {
        Ok(a == b || self.ledger.first(a).await? == self.ledger.first(b).await?)
    }

    /// Whether another purchase with the same number may still be on its way
    /// to the ledger: preparing this one would forget it.
    pub(super) fn may_prepare(&self, payment: &Payment) -> bool {
        let Ok(before) = self.one_bought(&payment.order) else {
            return true;
        };
        before.payment == *payment || before.at.saturating_add(LOST) < self.ledger.now()
    }

    /// The seller's look at a purchase that takes a ticket's price off: how
    /// much may be missing, or why nothing may. That it is the only one, the
    /// ledger has seen to: they all have the same number ([`kept_order`]).
    /// The rest is read from the ledger and the ticket's own letter, nothing
    /// from this phone's memory: so each phone of the seller finds the same.
    ///
    /// # Errors
    /// Neither yes nor no: the ledger or the ticket's letter cannot be read
    /// just now; [`Fault::Ticket`] („forgotten"): the ledger does not know
    /// the ticket (any more).
    pub(super) async fn came_off(
        &self,
        me: &Account,
        letter: &OrderLetter,
        slip: &Slip,
        sale: &Purchase,
    ) -> Result<Result<u64, Fault>, Fault> {
        let no = |why| Ok(Err(Fault::Ticket(why)));
        let ticket = match (&slip.ticket, letter.kept) {
            (None, None) => return Ok(Ok(0)),
            (Some(ticket), Some(_)) => ticket,
            // One without the other is no purchase the app makes.
            _ => return no("none"),
        };
        let paid = self.ledger.purchase(me, ticket).await?;
        let (_, paid) = paid.ok_or(Fault::Ticket("forgotten"))?;
        let (first, wanted) = self.letter_of(me, ticket, paid.bought.secs()).await?;
        // The ticket names the one key that may take it off.
        let named = first.kept.is_none() && wanted.keep == letter.key;
        if !named || !self.same_person(&paid.buyer.0, &sale.buyer.0).await? {
            return no("another");
        }
        // The seller's other phone may know this version.
        let Some((_, version)) = self.own_version(&wanted.offer) else {
            return Ok(Err(Fault::Gone));
        };
        let bought = self.own_version(&slip.offer).map(|(_, o)| o);
        let bought = bought.is_none_or(|o| comes_off(&o, sale.delivery));
        if !version.is_ticket() || !bought {
            return no("none");
        }
        let rules = self.catalog.rules();
        if wanted.check(&paid, Some(&version), rules, 0).is_err() {
            return no("unpaid");
        }
        let may = self.may_come_off(&paid, settled(&paid), sale.bought.secs());
        Ok(may.map(|()| paid.amount.cents()))
    }
}

/// A ticket's price comes off works and packages, sent as files: not off
/// another ticket, nor off a thing that needs an address.
fn comes_off(offer: &Offer, delivery: Delivery) -> bool {
    offer.kind == Kind::Work && !offer.is_ticket() && delivery == Delivery::Digital
}

impl WorkKey {
    /// These pieces of the file, opened, one behind the other.
    ///
    /// # Errors
    /// One is missing, or the key does not open it.
    fn pieces(&self, store: &MemoryFiles, pieces: Range<u32>) -> Result<Vec<u8>, Fault> {
        let missing = || Fault::Malformed("a piece is missing");
        let list = store.list(&self.file.id).ok_or_else(missing)?;
        let mut out = Vec::new();
        for index in pieces {
            let piece = good_piece(store, &self.file.id, &list, index).ok_or_else(missing)?;
            let open = self.key.open(index, &piece);
            out.extend(open.map_err(|_| Fault::Malformed("work key"))?);
        }
        Ok(out)
    }
}
