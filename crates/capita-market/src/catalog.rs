// SPDX-License-Identifier: AGPL-3.0-only
//! The shelves a host or a phone holds: of every seller the newest one,
//! with its offers, the guards' notes, and the photos.
//!
//! What is put in has been checked against the ledger ([`crate::chain`]).
//! What the clock and the rules say is asked again whenever something is
//! taken out, so an expired shelf or a removed offer is never shown.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use capita_chat_net::content::hex;
use capita_keys::encoding::sha256;
use capita_keys::types::Audience;

use crate::bytes::{u64_of, Reader};
use crate::chain::Seller;
use crate::notice::{Down, Notice};
use crate::offer::Offer;
use crate::rules::MarketRules;
use crate::shelf::{Desk, Head, SignedShelf};
use crate::{Account, Fault, Hash};

/// Where the bytes are kept: files of a folder, or a database in the
/// browser. Names are `kind-hex`, nothing else.
pub trait Keep: Send + Sync + 'static {
    /// All names.
    fn names(&self) -> Vec<String>;
    /// The bytes of a name.
    fn get(&self, name: &str) -> Option<Vec<u8>>;
    /// Whether there are any.
    fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    /// Keeps bytes under a name.
    ///
    /// # Errors
    /// They cannot be written.
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Forgets a name.
    fn remove(&self, name: &str);
}

/// One change of a [`MemoryKeep`]: the name, and its bytes or nothing.
pub type Change = (String, Option<Vec<u8>>);

/// Bytes in memory, for a phone and for tests. The phone writes the changes
/// to its own database ([`MemoryKeep::changes`]).
#[derive(Debug, Default)]
pub struct MemoryKeep {
    held: Mutex<BTreeMap<String, Vec<u8>>>,
    changed: Mutex<BTreeSet<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryKeep {
    /// With what was kept before.
    #[must_use]
    pub fn with(held: BTreeMap<String, Vec<u8>>) -> Self {
        Self {
            held: Mutex::new(held),
            changed: Mutex::default(),
        }
    }

    /// These changes were not written after all: they are handed out again.
    pub fn again(&self, names: impl IntoIterator<Item = String>) {
        lock(&self.changed).extend(names);
    }

    /// What changed since the last call.
    #[must_use]
    pub fn changes(&self) -> Vec<Change> {
        let names = core::mem::take(&mut *lock(&self.changed));
        let held = lock(&self.held);
        names
            .into_iter()
            .map(|n| {
                let bytes = held.get(&n).cloned();
                (n, bytes)
            })
            .collect()
    }
}

impl Keep for MemoryKeep {
    fn names(&self) -> Vec<String> {
        lock(&self.held).keys().cloned().collect()
    }
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        lock(&self.held).get(name).cloned()
    }
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        lock(&self.held).insert(name.to_owned(), bytes.to_vec());
        lock(&self.changed).insert(name.to_owned());
        Ok(())
    }
    fn remove(&self, name: &str) {
        if lock(&self.held).remove(name).is_some() {
            lock(&self.changed).insert(name.to_owned());
        }
    }
}

/// Bytes as files of a folder (hosts).
#[cfg(all(feature = "fs", not(target_family = "wasm")))]
#[derive(Clone, Debug)]
pub struct FolderKeep(std::path::PathBuf);

#[cfg(all(feature = "fs", not(target_family = "wasm")))]
impl FolderKeep {
    /// The folder `dir`, made if it is missing.
    ///
    /// # Errors
    /// It cannot be made.
    pub fn open(dir: std::path::PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

/// `kind-hex`: a small letter, a dash, hex digits. No other file is ever
/// touched.
#[cfg(all(feature = "fs", not(target_family = "wasm")))]
fn is_name(name: &str) -> bool {
    name.split_once('-').is_some_and(|(kind, hex)| {
        kind.len() == 1
            && kind.bytes().all(|b| b.is_ascii_lowercase())
            && (1..=192).contains(&hex.len())
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

#[cfg(all(feature = "fs", not(target_family = "wasm")))]
impl Keep for FolderKeep {
    fn names(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(&self.0) else {
            return Vec::new();
        };
        dir.filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| is_name(n))
            .collect()
    }
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        is_name(name)
            .then(|| std::fs::read(self.0.join(name)).ok())
            .flatten()
    }
    fn has(&self, name: &str) -> bool {
        is_name(name) && self.0.join(name).is_file()
    }
    /// Written beside, then moved into place: a reader never sees half a
    /// file, nor does a host that was cut off from its power.
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if !is_name(name) {
            return Err(format!("no name: {name}"));
        }
        let beside = self.0.join(format!("{name}.new"));
        std::fs::write(&beside, bytes)
            .and_then(|()| std::fs::rename(&beside, self.0.join(name)))
            .map_err(|e| format!("{}: {e}", beside.display()))
    }
    fn remove(&self, name: &str) {
        if is_name(name) {
            let _ = std::fs::remove_file(self.0.join(name));
        }
    }
}

fn shelf_name(account: &Account) -> String {
    format!("s-{}", hex(account))
}
fn offer_name(offer: &Hash) -> String {
    format!("o-{}", hex(offer))
}
fn photo_name(photo: &Hash) -> String {
    format!("p-{}", hex(photo))
}
/// The last list of a seller that was dropped: nothing older comes back.
fn floor_name(account: &Account) -> String {
    format!("f-{}", hex(account))
}
fn struck_name(seller: &Account, offer: &[u8; 32]) -> String {
    format!("i-{}{}", hex(seller), hex(offer))
}
fn notice_name(account: &Account, offer: &[u8; 32]) -> String {
    format!("n-{}{}", hex(account), hex(offer))
}

#[derive(Clone, Debug)]
struct Stand {
    signed: SignedShelf,
    head: Head,
    /// By hash; what is missing here was not received or does not hold.
    offers: BTreeMap<Hash, Arc<Offer>>,
}

/// Offers that name something, by seller and id.
type Naming = BTreeMap<(Account, [u8; 32]), Arc<Offer>>;

#[derive(Default)]
struct State {
    stands: BTreeMap<Account, Stand>,
    notices: BTreeMap<(Account, [u8; 32]), Notice>,
    /// Offers on the shelves (seller, id) those who decide took down, and
    /// the version they mean. A changed offer is another one.
    struck: BTreeMap<(Account, [u8; 32]), Hash>,
    /// Which offers name a photo (seller, id); without any it is dropped.
    photos: BTreeMap<Hash, Naming>,
    /// Which offers name a large file (seller, id), and how large they say
    /// it is.
    files: BTreeMap<Hash, BTreeMap<(Account, [u8; 32]), u32>>,
    /// Heads of dropped shelves.
    floors: BTreeMap<Account, Head>,
}

/// An offer as it is found: whose, and which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The seller.
    pub seller: Account,
    /// The hash of this version of the offer.
    pub hash: Hash,
    /// The offer.
    pub offer: Arc<Offer>,
}

/// See the module.
pub struct Catalog<K> {
    keep: Arc<K>,
    rules: MarketRules,
    audience: Audience,
    state: Mutex<State>,
}

impl<K> core::fmt::Debug for Catalog<K> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Catalog").finish_non_exhaustive()
    }
}

impl<K: Keep> Catalog<K> {
    /// What `keep` held when it was last closed. What does not read any
    /// more is dropped.
    #[must_use]
    pub fn open(keep: Arc<K>, rules: MarketRules, audience: Audience) -> Self {
        let mut state = State::default();
        let names = keep.names();
        for name in names.iter().filter(|n| n.starts_with("s-")) {
            let read = |bytes: Vec<u8>| {
                let signed = SignedShelf::from_bytes(&bytes).ok()?;
                (shelf_name(&signed.shelf.account) == *name)
                    .then(|| signed.head().ok().map(|head| (signed, head)))?
            };
            let Some((signed, head)) = keep.get(name).and_then(read) else {
                keep.remove(name);
                continue;
            };
            let mut offers = signed
                .shelf
                .offers
                .iter()
                .filter_map(|l| {
                    let bytes = keep.get(&offer_name(&l.offer))?;
                    let offer = Offer::from_bytes(&bytes).ok()?;
                    // The rules may have changed since.
                    offer.check(&rules).ok()?;
                    (sha256(&bytes) == l.offer).then_some((l.offer, Arc::new(offer)))
                })
                .collect();
            let _ = together(&mut offers, &rules);
            let stand = Stand {
                signed,
                head,
                offers,
            };
            state.count(&stand, true);
            state.stands.insert(stand.signed.shelf.account, stand);
        }
        for name in names.iter().filter(|n| n.starts_with("f-")) {
            let read = |bytes: Vec<u8>| {
                let mut r = Reader::new(&bytes);
                let account: Account = r.array("account").ok()?;
                let version = u64_of(&mut r, "version").ok()?;
                let digest = r.array("digest").ok()?;
                Some((account, Head { version, digest }))
            };
            if let Some((account, head)) = keep.get(name).and_then(read) {
                state.floors.insert(account, head);
            }
        }
        for name in names.iter().filter(|n| n.starts_with("n-")) {
            if let Some(n) = keep.get(name).and_then(|b| Notice::from_bytes(&b).ok()) {
                state.notices.insert((n.account, n.offer), n);
            }
        }
        for name in names.iter().filter(|n| n.starts_with("i-")) {
            let read = |bytes: Vec<u8>| {
                let mut r = Reader::new(&bytes);
                let (seller, hash): (Account, Hash) =
                    (r.array("seller").ok()?, r.array("offer").ok()?);
                let id = state.stands.get(&seller)?.offers.get(&hash)?.id;
                (struck_name(&seller, &id) == *name).then_some(((seller, id), hash))
            };
            match keep.get(name).and_then(read) {
                Some((at, hash)) => {
                    state.struck.insert(at, hash);
                }
                None => keep.remove(name),
            }
        }
        let wanted: BTreeSet<String> = state
            .stands
            .values()
            .flat_map(|s| s.offers.keys().map(offer_name))
            .chain(state.photos.keys().map(photo_name))
            .collect();
        for name in &names {
            let loose = name.starts_with("o-") || name.starts_with("p-");
            if loose && !wanted.contains(name) {
                keep.remove(name);
            }
        }
        Self {
            keep,
            rules,
            audience,
            state: Mutex::new(state),
        }
    }

    /// The rules it follows.
    #[must_use]
    pub fn rules(&self) -> &MarketRules {
        &self.rules
    }

    /// The chain it is for.
    #[must_use]
    pub fn audience(&self) -> &Audience {
        &self.audience
    }

    /// Which shelves it holds that are valid at `now`, in the order of the
    /// accounts, after `after`.
    #[must_use]
    pub fn heads(&self, after: Option<Account>, most: usize, now: u64) -> Vec<(Account, Head)> {
        use core::ops::Bound::{Excluded, Unbounded};
        lock(&self.state)
            .stands
            .range((after.map_or(Unbounded, Excluded), Unbounded))
            .filter(|(_, s)| s.signed.shelf.check(&self.rules, now).is_ok())
            .take(most)
            .map(|(a, s)| (*a, s.head))
            .collect()
    }

    /// The head of a seller's newest shelf, valid, dropped or neither:
    /// nothing older comes in.
    #[must_use]
    pub fn head(&self, account: &Account) -> Option<Head> {
        lock(&self.state).newest(account)
    }

    /// The lists the one held here was built on, itself the last.
    #[must_use]
    pub fn trail(&self, account: &Account) -> Vec<[u8; 8]> {
        let state = lock(&self.state);
        let Some(s) = state.stands.get(account) else {
            return Vec::new();
        };
        let mut trail = s.signed.shelf.trail.clone();
        trail.push(s.head.mark());
        trail
    }

    /// Whether it holds a shelf of this seller.
    #[must_use]
    pub fn holds(&self, account: &Account) -> bool {
        lock(&self.state).stands.contains_key(account)
    }

    /// The last day of a seller's shelf, also when it is over.
    #[must_use]
    pub fn until_day(&self, account: &Account) -> Option<u32> {
        let state = lock(&self.state);
        state.stands.get(account).map(|s| s.signed.shelf.until_day)
    }

    /// A seller's shelf, if it is valid at `now`.
    #[must_use]
    pub fn shelf(&self, account: &Account, now: u64) -> Option<SignedShelf> {
        lock(&self.state)
            .stands
            .get(account)
            .filter(|s| s.signed.shelf.check(&self.rules, now).is_ok())
            .map(|s| s.signed.clone())
    }

    /// The desks of a seller, also when the shelf has run out: running
    /// orders are still answered.
    #[must_use]
    pub fn desks(&self, account: &Account) -> Vec<Desk> {
        lock(&self.state)
            .stands
            .get(account)
            .map(|s| s.signed.shelf.desks.clone())
            .unwrap_or_default()
    }

    /// All offers of one seller as they stand on the shelf, also the ones a
    /// guard has taken down and also when the shelf has run out: for the
    /// seller's own phone.
    #[must_use]
    pub fn own(&self, account: &Account) -> Vec<Arc<Offer>> {
        lock(&self.state)
            .stands
            .get(account)
            .map(|s| s.offers.values().cloned().collect())
            .unwrap_or_default()
    }

    /// All sellers it holds a shelf of.
    #[must_use]
    pub fn sellers(&self) -> Vec<Account> {
        lock(&self.state).stands.keys().copied().collect()
    }

    /// Drops a seller's shelf (they may not sell any more, or the key that
    /// signed was taken from the account). An older one that has not run out
    /// does not come back in its place.
    pub fn drop_shelf(&self, account: &Account) {
        let mut state = lock(&self.state);
        if let Some(head) = state.stands.get(account).map(|s| s.head) {
            let kept = [
                account.as_slice(),
                &head.version.to_le_bytes(),
                &head.digest,
            ]
            .concat();
            if let Err(e) = self.keep.put(&floor_name(account), &kept) {
                tracing::warn!("a dropped shelf was not noted: {e}");
            }
            state.floors.insert(*account, head);
        }
        self.take_out(&mut state, account);
    }

    fn take_out(&self, state: &mut State, account: &Account) {
        if let Some(old) = state.stands.remove(account) {
            state.count(&old, false);
            self.keep.remove(&shelf_name(account));
            self.forget_struck(state, account);
            self.sweep(state, &old);
        }
    }

    /// The offers a shelf names that are not held.
    #[must_use]
    pub fn missing(&self, signed: &SignedShelf) -> Vec<Hash> {
        let state = lock(&self.state);
        let held = state.stands.get(&signed.shelf.account);
        signed
            .shelf
            .offers
            .iter()
            .map(|l| l.offer)
            .filter(|h| held.is_none_or(|s| !s.offers.contains_key(h)))
            .collect()
    }

    /// Puts a shelf in the place of the seller's older one. `offers` are the
    /// ones [`Catalog::missing`] named, as bytes. The caller has asked the
    /// ledger about signature and seller; `seller` is its answer.
    ///
    /// `strict`: from the seller, everything has to hold, or nothing is
    /// taken and the seller learns why. Otherwise (from another host) an
    /// offer that does not hold is left out and the others are shown.
    ///
    /// # Errors
    /// Older than the one held, not valid, or what does not hold.
    pub fn put(
        &self,
        signed: SignedShelf,
        offers: &BTreeMap<Hash, Vec<u8>>,
        strict: bool,
        seller: &Seller,
        now: u64,
    ) -> Result<(), Fault> {
        signed.shelf.check(&self.rules, now)?;
        let head = signed.head()?;
        let account = signed.shelf.account;
        let mut state = lock(&self.state);
        let old = state.stands.get(&account).cloned();
        if state.newest(&account).is_some_and(|newest| newest > head) {
            return Err(Fault::Outdated);
        }
        let (mut held, mut ids, mut photos) = (BTreeMap::new(), BTreeSet::new(), BTreeMap::new());
        let mut bytes: usize = 0;
        for listed in &signed.shelf.offers {
            let known = old.as_ref().and_then(|s| s.offers.get(&listed.offer));
            let found = match known {
                Some(offer) => Ok(offer.clone()),
                None => self.read(&listed.offer, offers, now).map(Arc::new),
            };
            // Also what stood here while its seller was verified. All or
            // nothing: a part of the list would pass for the whole of it.
            if seller.without_id && found.as_ref().is_ok_and(|o| o.corner.is_none()) {
                return Err(Fault::MayNotSell);
            }
            let found = found.and_then(|offer| {
                if offer.category != listed.category {
                    return Err(Fault::Field("category"));
                }
                // One offer once: the id is the item on the ledger.
                if !ids.insert(offer.id) {
                    return Err(Fault::Field("id"));
                }
                Ok(offer)
            });
            let offer = match found {
                Ok(offer) => offer,
                Err(e) if strict => return Err(e),
                Err(_) => continue,
            };
            for p in &offer.photos {
                let size = usize::try_from(p.bytes).unwrap_or(usize::MAX);
                // The same photo at two offers counts once.
                if photos.insert(p.sha256, size).is_none() {
                    bytes = bytes.saturating_add(size);
                }
            }
            if bytes > self.rules.seller_bytes {
                return Err(Fault::TooMuch);
            }
            held.insert(listed.offer, offer);
        }
        // What belongs together stands on one shelf. A package without one of
        // its works goes the way of an offer that does not hold.
        let whole = together(&mut held, &self.rules);
        if strict {
            whole?;
        }
        // An account without a person costs nothing, a work in the registry
        // does: empty lists would take every place a host has.
        if seller.without_id && held.is_empty() && old.is_none() {
            return Err(Fault::MayNotSell);
        }
        if file_bytes(held.values()) > self.most_file_bytes(seller) {
            return Err(Fault::TooMuch);
        }
        // Written before it counts, the shelf last: whoever is cut off in
        // between has the old one.
        let keep = |name: String, bytes: &[u8]| {
            self.keep.put(&name, bytes).map_err(|e| {
                tracing::warn!("the market was not written: {e}");
                Fault::NotNow
            })
        };
        for (hash, bytes) in offers.iter().filter(|(h, _)| held.contains_key(*h)) {
            keep(offer_name(hash), bytes)?;
        }
        keep(shelf_name(&account), &signed.to_bytes()?)?;
        let stand = Stand {
            signed,
            head,
            offers: held,
        };
        if let Some(old) = &old {
            state.count(old, false);
        }
        state.count(&stand, true);
        state.stands.insert(account, stand);
        self.forget_struck(&mut state, &account);
        if let Some(old) = old {
            self.sweep(&mut state, &old);
        }
        Ok(())
    }

    /// Whether what is held of `account` is what `seller`, as the ledger
    /// sees them today, may have here.
    ///
    /// # Errors
    /// [`Fault::MayNotSell`], [`Fault::TooMuch`].
    pub fn fits(&self, account: &Account, seller: &Seller) -> Result<(), Fault> {
        let state = lock(&self.state);
        let Some(stand) = state.stands.get(account) else {
            return Ok(());
        };
        if seller.without_id && stand.offers.values().any(|o| o.corner.is_none()) {
            return Err(Fault::MayNotSell);
        }
        if file_bytes(stand.offers.values()) > self.most_file_bytes(seller) {
            return Err(Fault::TooMuch);
        }
        Ok(())
    }

    fn most_file_bytes(&self, seller: &Seller) -> u64 {
        if seller.without_id {
            self.rules.corner.seller_file_bytes
        } else {
            self.rules.seller_file_bytes
        }
    }

    /// An offer among the bytes that came along.
    fn read(
        &self,
        hash: &Hash,
        offers: &BTreeMap<Hash, Vec<u8>>,
        now: u64,
    ) -> Result<Offer, Fault> {
        let bytes = offers.get(hash).ok_or(Fault::Malformed("missing offer"))?;
        if sha256(bytes) != *hash {
            return Err(Fault::Malformed("another offer"));
        }
        let offer = Offer::from_bytes(bytes)?;
        offer.check(&self.rules)?;
        // Of tomorrow at most (a phone east of here): „newest first" is not
        // for sale.
        let tomorrow = now.checked_div(86_400).unwrap_or(0).saturating_add(1);
        if u64::from(offer.since) > tomorrow {
            return Err(Fault::Field("since"));
        }
        Ok(offer)
    }

    /// Drops the bytes nobody names any more.
    fn sweep(&self, state: &mut State, old: &Stand) {
        for (hash, offer) in &old.offers {
            // Another seller may have copied the very bytes of an offer.
            if !state.stands.values().any(|s| s.offers.contains_key(hash)) {
                self.keep.remove(&offer_name(hash));
            }
            for p in &offer.photos {
                if state.photos.get(&p.sha256).is_some_and(BTreeMap::is_empty) {
                    state.photos.remove(&p.sha256);
                    self.keep.remove(&photo_name(&p.sha256));
                }
            }
        }
    }

    /// Drops shelves whose time ended more than `grace` days ago. (Kept a
    /// while: the version of an expired shelf keeps older ones out.) `spare`
    /// names shelves to keep: a seller's phone does not forget what its
    /// person sold.
    pub fn expire(&self, now: u64, grace: u32, spare: impl Fn(&Account) -> bool) {
        let today = now.checked_div(86_400).unwrap_or(0);
        let mut state = lock(&self.state);
        let gone: Vec<Account> = state
            .stands
            .iter()
            .filter(|(a, s)| {
                let last = u64::from(s.signed.shelf.until_day);
                last.saturating_add(u64::from(grace)) < today && !spare(a)
            })
            .map(|(a, _)| *a)
            .collect();
        for account in gone {
            self.take_out(&mut state, &account);
        }
        // Whatever is older than a dropped shelf has run out by then.
        let longest = u64::from(self.rules.days.saturating_add(grace));
        let over = |h: &Head| {
            let day = h.version.checked_div(86_400).unwrap_or(0);
            day.saturating_add(longest) < today
        };
        state.floors.retain(|account, head| {
            let stays = !over(head);
            if !stays {
                self.keep.remove(&floor_name(account));
            }
            stays
        });
    }

    /// Takes a guard's note; answers whether it is news.
    ///
    /// # Errors
    /// It does not count.
    pub fn note(&self, notice: Notice, now: u64) -> Result<bool, Fault> {
        notice.verify(&self.rules, &self.audience, now)?;
        let mut state = lock(&self.state);
        let at = (notice.account, notice.offer);
        if state.notices.get(&at).is_some_and(|n| !notice.beats(n)) {
            return Ok(false);
        }
        self.keep
            .put(&notice_name(&at.0, &at.1), &notice.to_bytes())
            .map_err(|_| Fault::NotNow)?;
        state.notices.insert(at, notice);
        Ok(true)
    }

    /// Those who decide took this version of an offer down: nobody is shown
    /// it any more. The caller has asked the ledger. Answers whether it is
    /// news.
    ///
    /// # Errors
    /// [`Fault::NotNow`]: it could not be written.
    pub fn strike(&self, seller: &Account, hash: &Hash) -> Result<bool, Fault> {
        let mut state = lock(&self.state);
        let stand = state.stands.get(seller);
        let Some(id) = stand.and_then(|s| s.offers.get(hash)).map(|o| o.id) else {
            return Ok(false);
        };
        if state.struck.get(&(*seller, id)) == Some(hash) {
            return Ok(false);
        }
        self.keep
            .put(
                &struck_name(seller, &id),
                &[seller.as_slice(), hash].concat(),
            )
            .map_err(|_| Fault::NotNow)?;
        state.struck.insert((*seller, id), *hash);
        Ok(true)
    }

    /// What was struck of a seller and does not stand there any more: gone,
    /// or changed.
    fn forget_struck(&self, state: &mut State, seller: &Account) {
        let State { stands, struck, .. } = state;
        let stand = stands.get(seller);
        struck.retain(|(who, id), hash| {
            let stays = who != seller || stand.is_some_and(|s| s.offers.contains_key(hash));
            if !stays {
                self.keep.remove(&struck_name(who, id));
            }
            stays
        });
    }

    /// The offers that were struck (seller, hash), after `after` in this
    /// order.
    #[must_use]
    pub fn struck(&self, after: Option<(Account, Hash)>, most: usize) -> Vec<(Account, Hash)> {
        let state = lock(&self.state);
        let all: BTreeSet<_> = state.struck.iter().map(|((s, _), h)| (*s, *h)).collect();
        all.into_iter()
            .filter(|at| Some(*at) > after)
            .take(most)
            .collect()
    }

    /// The offers on the shelves that were not struck, of one seller or of
    /// all: (seller, hash).
    #[must_use]
    pub fn standing(&self, seller: Option<&Account>) -> Vec<(Account, Hash)> {
        let state = lock(&self.state);
        state
            .stands
            .iter()
            .filter(|(who, _)| seller.is_none_or(|s| s == *who))
            .flat_map(|(who, s)| s.offers.iter().map(move |(h, o)| (*who, *h, o.id)))
            .filter(|(who, h, id)| state.struck.get(&(*who, *id)) != Some(h))
            .map(|(who, h, _)| (who, h))
            .collect()
    }

    /// Deletes the photos that only offers taken down name. For hosts: what
    /// was taken down is not kept. (The seller's phone keeps its own: a note
    /// can be taken back.)
    pub fn clear_removed(&self) {
        let state = lock(&self.state);
        for hash in state.photos.keys().filter(|h| !state.shows(h)) {
            self.keep.remove(&photo_name(hash));
        }
    }

    /// The guards' notes, after `after` in the order of seller and offer.
    #[must_use]
    pub fn notices(&self, after: Option<(Account, [u8; 32])>, most: usize) -> Vec<Notice> {
        use core::ops::Bound::{Excluded, Unbounded};
        lock(&self.state)
            .notices
            .range((after.map_or(Unbounded, Excluded), Unbounded))
            .take(most)
            .map(|(_, n)| *n)
            .collect()
    }

    /// Who took an offer down, or for a package one of the works in it.
    #[must_use]
    pub fn down(&self, seller: &Account, offer: &Offer) -> Option<Down> {
        lock(&self.state).down(seller, offer)
    }

    /// Who took the offer with this id down, if anybody did.
    #[must_use]
    pub fn removed(&self, seller: &Account, offer: &[u8; 32]) -> Option<Down> {
        lock(&self.state).removed(seller, offer)
    }

    /// The bytes of an offer on a shelf, also of one that was taken down:
    /// for its seller, whose whole list a host wants.
    #[must_use]
    pub fn own_bytes(&self, seller: &Account, hash: &Hash) -> Option<Vec<u8>> {
        let state = lock(&self.state);
        state.stands.get(seller)?.offers.get(hash)?.to_bytes().ok()
    }

    /// The bytes of an offer that is shown at `now`.
    #[must_use]
    pub fn offer_bytes(&self, seller: &Account, hash: &Hash, now: u64) -> Option<Vec<u8>> {
        self.offer(seller, hash, now)?.offer.to_bytes().ok()
    }

    /// One offer of a seller, if it is shown at `now`.
    #[must_use]
    pub fn offer(&self, seller: &Account, hash: &Hash, now: u64) -> Option<Found> {
        let state = lock(&self.state);
        let stand = state.stands.get(seller)?;
        stand.signed.shelf.check(&self.rules, now).ok()?;
        let offer = stand.offers.get(hash)?;
        (state.down(seller, offer).is_none()).then(|| Found {
            seller: *seller,
            hash: *hash,
            offer: offer.clone(),
        })
    }

    /// An offer by its id, whatever its version now.
    #[must_use]
    pub fn by_id(&self, seller: &Account, id: &[u8; 32], now: u64) -> Option<Found> {
        self.all(now)
            .into_iter()
            .find(|f| f.seller == *seller && f.offer.id == *id)
    }

    /// Every offer shown at `now`.
    #[must_use]
    pub fn all(&self, now: u64) -> Vec<Found> {
        let state = lock(&self.state);
        state
            .stands
            .iter()
            .filter(|(_, s)| s.signed.shelf.check(&self.rules, now).is_ok())
            .flat_map(|(seller, s)| s.offers.iter().map(move |(h, o)| (seller, h, o)))
            .filter(|(seller, _, o)| state.down(seller, o).is_none())
            .map(|(seller, hash, offer)| Found {
                seller: *seller,
                hash: *hash,
                offer: offer.clone(),
            })
            .collect()
    }

    /// The photos the shelf of a seller names that are not held.
    #[must_use]
    pub fn missing_photos(&self, account: &Account) -> Vec<crate::offer::Photo> {
        let state = lock(&self.state);
        let mut seen = BTreeSet::new();
        state
            .stands
            .get(account)
            .into_iter()
            .flat_map(|s| s.offers.values())
            .flat_map(|o| o.photos.iter().copied())
            .filter(|p| {
                seen.insert(p.sha256)
                    && state.shows(&p.sha256)
                    && !self.keep.has(&photo_name(&p.sha256))
            })
            .collect()
    }

    /// Which offers (seller, id) name a large file, and how large they say
    /// it is; also those a guard took down ([`Catalog::removed`]).
    #[must_use]
    pub fn naming(&self, file: &Hash) -> BTreeMap<(Account, [u8; 32]), u32> {
        let state = lock(&self.state);
        state.files.get(file).cloned().unwrap_or_default()
    }

    /// The large files offers name.
    #[must_use]
    pub fn files(&self) -> Vec<Hash> {
        lock(&self.state).files.keys().copied().collect()
    }

    /// The large files of one seller, and their sizes.
    #[must_use]
    pub fn files_of(&self, seller: &Account) -> BTreeMap<Hash, u32> {
        let state = lock(&self.state);
        let stand = state.stands.get(seller);
        let offers = stand.into_iter().flat_map(|s| s.offers.values());
        sizes(offers.map(Arc::as_ref))
    }

    /// A photo a shown offer names.
    #[must_use]
    pub fn photo(&self, hash: &Hash) -> Option<Vec<u8>> {
        if !lock(&self.state).shows(hash) {
            return None;
        }
        self.keep.get(&photo_name(hash))
    }

    /// Keeps a photo some shelf names.
    ///
    /// # Errors
    /// Nobody names it, it is too large, no photo, or tells where it was
    /// taken.
    pub fn put_photo(&self, hash: &Hash, bytes: &[u8]) -> Result<(), Fault> {
        if bytes.len() > self.rules.photo_bytes {
            return Err(Fault::Field("photos"));
        }
        if sha256(bytes) != *hash {
            return Err(Fault::Malformed("another photo"));
        }
        crate::photo::check(bytes)?;
        let state = lock(&self.state);
        if !state.shows(hash) {
            return Err(Fault::Gone);
        }
        // As large as an offer says, or a seller's share of the space would
        // count for nothing.
        let as_said = state
            .stands
            .values()
            .flat_map(|s| s.offers.values())
            .flat_map(|o| &o.photos)
            .any(|p| p.sha256 == *hash && usize::try_from(p.bytes) == Ok(bytes.len()));
        if !as_said {
            return Err(Fault::Field("photos"));
        }
        self.keep
            .put(&photo_name(hash), bytes)
            .map_err(|_| Fault::NotNow)
    }
}

/// Leaves out the packages and tickets that do not fit the other offers of their shelf,
/// and says why the first of them does not.
fn together(offers: &mut BTreeMap<Hash, Arc<Offer>>, rules: &MarketRules) -> Result<(), Fault> {
    let alone: BTreeMap<_, _> = offers.values().map(|o| (o.id, o.clone())).collect();
    let songs = offers.values().filter(|o| o.listen.is_some());
    let heard: Vec<_> = songs.map(|o| o.age).collect();
    let mut whole = Ok(());
    offers.retain(|_, o| {
        let fits = o.goes_with(&rules.ages, |id| alone.get(id).map(Arc::as_ref), &heard);
        let stays = fits.is_ok();
        if whole.is_ok() {
            whole = fits;
        }
        stays
    });
    whole
}

/// The bytes of all large files of some offers.
fn file_bytes<'a>(offers: impl Iterator<Item = &'a Arc<Offer>>) -> u64 {
    let files = sizes(offers.map(Arc::as_ref));
    let large = files.values().map(|b| u64::from(*b));
    large.fold(0, u64::saturating_add)
}

/// The large files of some offers; one that several name counts once, with
/// the largest size.
fn sizes<'a>(offers: impl Iterator<Item = &'a Offer>) -> BTreeMap<Hash, u32> {
    let mut out = BTreeMap::new();
    for f in offers.flat_map(Offer::files) {
        let size = out.entry(f.id).or_default();
        *size = f.bytes.max(*size);
    }
    out
}

impl State {
    fn removed(&self, seller: &Account, offer: &[u8; 32]) -> Option<Down> {
        let at = (*seller, *offer);
        match self.notices.get(&at).filter(|n| n.removed) {
            Some(n) => Some(Down::Guard(n.reason)),
            None => self.struck.contains_key(&at).then_some(Down::Board),
        }
    }

    /// A package goes with any of its works: nobody gets around a note by
    /// selling the same work in a package.
    fn down(&self, seller: &Account, offer: &Offer) -> Option<Down> {
        let ids = core::iter::once(&offer.id).chain(&offer.parts);
        ids.into_iter().find_map(|id| self.removed(seller, id))
    }

    /// The newest shelf there ever was here.
    fn newest(&self, account: &Account) -> Option<Head> {
        let held = self.stands.get(account).map(|s| s.head);
        held.max(self.floors.get(account).copied())
    }

    /// Whether an offer that was not taken down names this photo.
    fn shows(&self, photo: &Hash) -> bool {
        let named = self.photos.get(photo);
        named.is_some_and(|n| n.iter().any(|((who, _), o)| self.down(who, o).is_none()))
    }

    /// Notes the photos and files of a stand, or strikes them out again.
    fn count(&mut self, stand: &Stand, add: bool) {
        let account = stand.signed.shelf.account;
        for offer in stand.offers.values() {
            for p in &offer.photos {
                let named = self.photos.entry(p.sha256).or_default();
                if add {
                    named.insert((account, offer.id), offer.clone());
                } else {
                    named.remove(&(account, offer.id));
                }
            }
            for f in offer.files() {
                let named = self.files.entry(f.id).or_default();
                if add {
                    named.insert((account, offer.id), f.bytes);
                } else {
                    named.remove(&(account, offer.id));
                }
                if named.is_empty() {
                    self.files.remove(&f.id);
                }
            }
        }
    }
}
