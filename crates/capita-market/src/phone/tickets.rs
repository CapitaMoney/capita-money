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
use capita_chat_net::files::locked::{lock, lock_again, FileKey};
use capita_chat_net::files::store::{good_piece, FileStore as _, MemoryFiles, Whole};
use capita_chat_net::files::{FileId, PIECE};
use capita_chat_net::Transport;
use capita_core::escrow::{Purchase, Stage};

use super::{Bought, Payment, Phone, DAY, REMEMBER_DAYS};
use crate::bytes::{u64_of, Reader};
use crate::catalog::{Found, Keep};
use crate::chain::Seller;
use crate::net::MarketError;
use crate::offer::{FileRef, Offer};
use crate::order::{kept_order, keys_of, About, OrderLetter, Slip, WorkKey};
use crate::phone::{shows, PerHost};
use crate::ticket::{Copy, Ear, Ring, MAX_RING};
use crate::{Account, Fault};

/// Pieces of a song in one answer at most: 4 MB.
const RUN: u32 = 16;
/// How long the ledger's word that a song may be heard counts, in seconds.
const FRESH: u64 = 600;
/// Purchases with one ticket's price taken off that may be given back; then
/// it is not taken off any more.
const TRIES: u8 = 8;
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

/// Locks a ring; one that is locked again has to give the file it was.
fn whole(bytes: &[u8], key: Option<&FileKey>) -> Result<(Whole, FileRef, FileKey), Fault> {
    let mut out = Vec::new();
    let key = match key {
        Some(key) => {
            lock_again(key, bytes, &mut out).map_err(|_| Fault::NotNow)?;
            key.clone()
        }
        None => lock(bytes, &mut out).map_err(|_| Fault::NotNow)?,
    };
    if out.len() > MAX_RING {
        return Err(Fault::TooMuch);
    }
    let size = u32::try_from(out.len()).map_err(|_| Fault::TooMuch)?;
    let file = Whole::new(out).map_err(|_| Fault::NotNow)?;
    let named = FileRef {
        id: file.id(),
        bytes: size,
    };
    Ok((file, named, key))
}

fn settled(sale: &Purchase) -> bool {
    matches!(sale.stage, Stage::Accepted | Stage::Paid)
}

impl<T: Transport, K: Keep> Phone<T, K> {
    // -------------------------------------------------------- the seller

    /// The key of an own ring.
    pub(super) fn ring_key(&self, file: &FileId) -> Option<FileKey> {
        let kept = self.keep.get(&ring_name(file))?;
        let mut r = Reader::new(&kept);
        let _made = u64_of(&mut r, "made").ok()?;
        Some(FileKey(r.array("key").ok()?))
    }

    /// The ring for these own offers: a key for each song with a copy for
    /// listening that was not taken down. `None`: another phone has one of
    /// the keys.
    fn ring<'a>(&self, me: &Account, offers: impl Iterator<Item = &'a Offer>) -> Option<Ring> {
        let names = self.keep.names();
        let own = names.iter().filter(|n| n.starts_with("w-"));
        let keys: BTreeMap<FileRef, FileKey> = own
            .filter_map(|n| {
                let kept = self.keep.get(n)?;
                let key = WorkKey::read(core::str::from_utf8(&kept).ok()?).ok()?;
                Some((key.file, key.key))
            })
            .collect();
        let mut copies = Vec::new();
        for offer in offers.filter(|o| self.catalog.down(me, o).is_none()) {
            let Some(file) = offer.listen else { continue };
            copies.push(Copy {
                item: offer.id,
                key: WorkKey {
                    file,
                    key: keys.get(&file)?.clone(),
                },
            });
        }
        Some(Ring::new(copies))
    }

    /// Gives every ticket of a new list the ring that fits its songs. With
    /// the same songs the ring stays. A phone that lacks a key leaves the
    /// ring as it is: then the ticket does not have the newest songs until
    /// the phone that has all keys publishes again. Tickets end with the last
    /// song.
    pub(super) fn hang_ring(
        &self,
        me: &Account,
        offers: &mut BTreeMap<[u8; 32], Offer>,
    ) -> Result<(), Fault> {
        if !offers.values().any(Offer::is_ticket) {
            return Ok(());
        }
        let ring = self.ring(me, offers.values());
        let Some(ring) = ring else {
            // A new ticket hangs on the ring the others have.
            let there = offers.values().filter(|o| o.is_ticket());
            let there = there.filter_map(|o| o.work).next();
            let there = there.ok_or(Fault::Ticket("no-key"))?;
            for ticket in offers.values_mut().filter(|o| o.is_ticket()) {
                ticket.work.get_or_insert(there);
            }
            return Ok(());
        };
        if ring.is_empty() {
            offers.retain(|_, o| !o.is_ticket());
            return Ok(());
        }
        let bytes = ring.to_bytes();
        let same = |file: &FileRef| {
            let key = self.ring_key(&file.id)?;
            let (_, again, _) = whole(&bytes, Some(&key)).ok()?;
            (again == *file).then_some(again)
        };
        let mut hung = offers.values().filter(|o| o.is_ticket());
        let file = match hung.find_map(|o| same(&o.work?)) {
            Some(file) => file,
            None => {
                let (_, file, key) = whole(&bytes, None)?;
                let kept = [&self.ledger.now().to_le_bytes()[..], &key.0].concat();
                self.keep
                    .put(&ring_name(&file.id), &kept)
                    .map_err(|_| Fault::NotNow)?;
                file
            }
        };
        for ticket in offers.values_mut().filter(|o| o.is_ticket()) {
            ticket.work = Some(file);
        }
        Ok(())
    }

    /// Forgets the keys of rings that hang nowhere any more, once no order
    /// can name them.
    pub(super) fn drop_rings(&self, own: &[Arc<Offer>], now: u64) {
        let hung = |name: &str| {
            let mut files = own.iter().filter(|o| o.is_ticket()).filter_map(|o| o.work);
            files.any(|f| ring_name(&f.id) == name)
        };
        let long = REMEMBER_DAYS.saturating_mul(DAY).saturating_mul(2);
        for name in self.keep.names().iter().filter(|n| n.starts_with("r-")) {
            let made = self.keep.get(name);
            let made = made.and_then(|b| b.first_chunk().map(|b| u64::from_le_bytes(*b)));
            let named = || {
                let versions = self.keep.names();
                let kept = versions.iter().filter(|n| n.starts_with("v-"));
                kept.filter_map(|n| super::version_of(&self.keep.get(n)?))
                    .filter_map(|(_, b)| Offer::from_bytes(&b).ok())
                    .filter(Offer::is_ticket)
                    .any(|o| o.work.is_some_and(|f| ring_name(&f.id) == *name))
            };
            let old = made.is_none_or(|at| at.saturating_add(long) < now);
            if old && !hung(name) && !named() {
                self.keep.remove(name);
            }
        }
    }

    /// Brings the ring of the own tickets to every host. To be done after
    /// each [`Phone::publish`] that has a ticket on the list; what a host has
    /// already it does not get again.
    ///
    /// # Errors
    /// [`Fault::Gone`]: no ticket is on sale; [`Fault::Ticket`] („no-key"):
    /// another phone made the ring.
    pub async fn give_ring(&self, me: &Account) -> Result<PerHost<()>, Fault> {
        let own = self.catalog.own(me);
        let mut tickets = own.iter().filter(|o| o.is_ticket());
        let file = tickets.find_map(|o| o.work).ok_or(Fault::Gone)?;
        let other = || Fault::Ticket("no-key");
        let key = self.ring_key(&file.id).ok_or_else(other)?;
        let ring = self.ring(me, own.iter().map(AsRef::as_ref));
        let bytes = ring.ok_or_else(other)?.to_bytes();
        let (ready, again, _) = whole(&bytes, Some(&key))?;
        if again != file {
            // A song was taken down since: the next list has another ring.
            return Err(Fault::Outdated);
        }
        let ready = Arc::new(ready);
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = FilesOf::from(&self.transport, host).await?;
                let done = match to.give(&ready, &file.id).await {
                    Ok(()) => shows(&to, &ready).await,
                    no => no,
                };
                to.close();
                Ok(done?)
            };
            out.push((host.key, done.await));
        }
        Ok(out)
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
        let mut out = Vec::new();
        WorkKey { file, key }.open_work(item, &*here, &mut out)?;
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

    /// The ticket stands on the ledger and was not given back.
    async fn holds(&self, b: &Bought) -> Result<(), Fault> {
        let (_, sale) = self.paid(b).await?;
        if sale.stage == Stage::Refunded {
            return Err(Fault::Ticket("refunded"));
        }
        Ok(())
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
                Ok::<_, MarketError>(Ring::from_bytes(&key.pieces(&*here, 0..1)?)?)
            };
            match opened.await {
                Ok(ring) => return Ok(Ear::new(ring, minutes)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The songs of the seller that this ring opens, as they stand on the
    /// shelf today: not ended, not taken down, with this very copy.
    fn songs(&self, seller: &Account, ring: &Ring) -> Vec<Song> {
        let all = self.catalog.all(self.ledger.now()).into_iter();
        all.filter(|f| f.seller == *seller)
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
                let still = self.holds(&bought);
                let still = self.fresh((bought.payment.seller, *order), still).await;
                if let Err(no @ Fault::Ticket(_)) = still {
                    return Err(no.into());
                }
                ear
            }
            None => {
                self.holds(&bought).await?;
                let ear = self.open_ring(&bought).await?;
                self.keep
                    .put(&ear_name(order), &ear.to_bytes()?)
                    .map_err(|_| Fault::NotNow)?;
                ear
            }
        };
        Ok(Listening {
            left: ear.left(self.ledger.now()),
            begun: ear.begun(),
            songs: self.songs(&bought.payment.seller, &ear.ring),
        })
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
        ear.may_play(item, from, self.ledger.now())?;
        let song = self.songs(&seller, &ear.ring);
        let song = song.into_iter().find(|s| s.found.offer.id == *item);
        let song = song.ok_or(Fault::Gone)?;
        let key = ear.ring.copy(item).ok_or(Fault::Gone)?;
        self.fresh((seller, *order), self.holds(&bought)).await?;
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
        let out = key.pieces(&*self.heard, from..to)?;
        // Another piece may have come meanwhile: what is kept now counts.
        let mut ear = self.ear(order).ok_or_else(closed)?;
        ear.plays(item, self.ledger.now());
        self.keep
            .put(&ear_name(order), &ear.to_bytes()?)
            .map_err(|_| Fault::NotNow)?;
        Ok(out)
    }

    /// Whether a ticket is worth its price: at least one song can be heard.
    pub(super) async fn something_to_hear(
        &self,
        seller: &Seller,
        shelf: &[Arc<Offer>],
    ) -> Result<(), Fault> {
        let hold = self.catalog.rules().tickets.hold;
        for offer in shelf.iter().filter(|o| o.listen.is_some()) {
            match self.ledger.heard(offer, seller, hold).await {
                Ok(()) => return Ok(()),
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

    /// For a purchase that takes a ticket's price off: the number of such a
    /// purchase, and how much comes off.
    pub(super) async fn takes_off(
        &self,
        seller: &Account,
        found: &Offer,
        buyer: &Account,
        ticket: &[u8; 32],
    ) -> Result<(Bought, u8, u64), Fault> {
        let b = self.one_bought(ticket)?;
        if !b.offer.is_ticket() || found.is_ticket() {
            return Err(Fault::Ticket("none"));
        }
        if !self.same_person(&b.payment.seller, seller).await?
            || !self.same_person(&b.buyer, buyer).await?
        {
            return Err(Fault::Ticket("another"));
        }
        let (_, sale) = self.paid(&b).await?;
        self.may_come_off(&sale, self.ledger.now())?;
        let key = b.secret.kept().public();
        let again = self.free_number(seller, &key, &sale).await?;
        Ok((b, again, sale.amount.cents()))
    }

    /// Only a ticket the seller has the money of for good, and only for a
    /// while ([`crate::rules::TicketRules::off_within`]).
    fn may_come_off(&self, ticket: &Purchase, at: u64) -> Result<(), Fault> {
        if !settled(ticket) {
            return Err(Fault::Ticket(if ticket.stage == Stage::Refunded {
                "refunded"
            } else {
                "open"
            }));
        }
        let bought = ticket.bought.secs();
        let until = bought.saturating_add(self.catalog.rules().tickets.off_within);
        if (bought..=until).contains(&at) {
            Ok(())
        } else {
            Err(Fault::Ticket("late"))
        }
    }

    /// The first number no purchase has: each before was given back, or is a
    /// stranger's, who saw it in a letter.
    async fn free_number(
        &self,
        seller: &Account,
        key: &[u8; 32],
        ticket: &Purchase,
    ) -> Result<u8, Fault> {
        for again in 0..TRIES {
            let order = kept_order(self.catalog.audience(), key, again);
            let there = self.ledger.purchase(seller, &order).await?;
            match there {
                None => return Ok(again),
                Some((_, sale)) if self.is_over(&sale, ticket).await? => {}
                Some(_) => return Err(Fault::Ticket("used")),
            }
        }
        Err(Fault::Ticket("used"))
    }

    async fn is_over(&self, sale: &Purchase, ticket: &Purchase) -> Result<bool, Fault> {
        Ok(sale.stage == Stage::Refunded
            || !self.same_person(&sale.buyer.0, &ticket.buyer.0).await?)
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
    /// much may be missing, or why nothing may. All is read from the ledger
    /// and the ticket's own letter, nothing from this phone's memory: so each
    /// phone of the seller finds the same.
    ///
    /// # Errors
    /// Neither yes nor no: the ledger or the ticket's letter cannot be read
    /// just now.
    pub(super) async fn came_off(
        &self,
        me: &Account,
        letter: &OrderLetter,
        slip: &Slip,
        sale: &Purchase,
    ) -> Result<Result<u64, Fault>, Fault> {
        let no = |why| Ok(Err(Fault::Ticket(why)));
        let (ticket, again) = match (&slip.ticket, letter.kept) {
            (None, None) => return Ok(Ok(0)),
            (Some(ticket), Some(again)) => (ticket, again),
            // One without the other is no purchase the app makes.
            _ => return no("none"),
        };
        let Some((_, paid)) = self.ledger.purchase(me, ticket).await? else {
            return no("unknown");
        };
        let (first, wanted) = self.letter_of(me, ticket).await?;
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
        if !version.is_ticket() || bought.is_some_and(|o| o.is_ticket()) {
            return no("none");
        }
        let rules = self.catalog.rules();
        if wanted.check(&paid, Some(&version), rules, 0).is_err() {
            return no("unpaid");
        }
        if let Err(why) = self.may_come_off(&paid, sale.bought.secs()) {
            return Ok(Err(why));
        }
        if again >= TRIES {
            return no("used");
        }
        for before in 0..again {
            let order = kept_order(self.catalog.audience(), &letter.key, before);
            // One the ledger does not know (any more) may have been paid.
            let Some((_, there)) = self.ledger.purchase(me, &order).await? else {
                return no("used");
            };
            if !self.is_over(&there, &paid).await? {
                return no("used");
            }
        }
        Ok(Ok(paid.amount.cents()))
    }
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
