// SPDX-License-Identifier: AGPL-3.0-only
//! Offers and order letters from device to device, over the network of the
//! chat ([`capita_chat_net::transport::Public::Market`]).
//!
//! - **No central server.** Any member can run a host; hosts copy from each
//!   other ([`copy_from`]), a seller publishes to several, a buyer asks
//!   several. A host can withhold, never forge: everybody checks
//!   everything again.
//! - **Nobody shows who they are.** What is given is public or sealed; what
//!   is taken is signed, or paid for on the ledger.
//! - **Hosts are not asked what somebody looks for.** They give whole
//!   shelves; the search runs on the phone ([`crate::search`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use capita_chat::reach::Hop;
use capita_chat_net::content::hex;
use capita_chat_net::transport::{finish, read_frame, write_frame, Connection, Public, Transport};
use capita_chat_net::{NetError, NetKey};
use capita_core::escrow::Stage;
use codec::{DecodeAll as _, Encode as _};
use n0_future::time::timeout;
use tokio::sync::Semaphore;

use crate::bytes::{put_long, u64_of, Reader};
use crate::catalog::{Catalog, Keep};
use crate::chain::{Ledger, Seller};
use crate::hearing::{Passed, Subject, MAX_PASSED, MOST_PASSED};
use crate::notice::{Notice, NOTICE_BYTES};
use crate::offer::{Offer, Photo, MAX_OFFER};
use crate::order::{Answer, OrderLetter, MAX_ANSWER_BYTES, MAX_LETTER};
use crate::report::{Sent, MAX_SENT};
use crate::rules::MarketRules;
use crate::shelf::{Head, SignedShelf};
use crate::word::{Again, MAX_AGAIN};
use crate::{Account, Fault, Hash};

/// Connections served at the same time; more are sent away.
const MAX_ASKERS: usize = 64;
/// Questions answered per connection.
const MAX_ASKS: usize = 4096;
/// Large bodies (a shelf, a photo) read at the same time.
const MAX_BODIES: usize = 32;
/// Whole shelves, the largest bodies, a host takes at once: whoever holds
/// these places keeps nobody's letter out.
const MAX_SHELVES: usize = 8;
/// Connections of one device at once.
const MAX_OF_ONE: usize = 4;
/// How long an asker may take for one question, and be silent between two.
const ASK_TIME: Duration = Duration::from_secs(60);
/// How long the body of a question may take, but for a whole shelf.
const BODY_TIME: Duration = Duration::from_secs(20);
/// How long one copy from a host takes at most; the next one goes on.
const COPY_SECS: u64 = 600;
/// How long a device waits for an answer.
const ANSWER_TIME: Duration = Duration::from_secs(60);
/// How long it waits for a connection.
const DIAL_TIME: Duration = Duration::from_secs(15);
/// Longest question without its body.
const MAX_ASK: usize = 4096;
/// Heads, and notices, in one answer.
const PAGE: usize = 500;
/// Offers asked for at once.
const OFFERS: usize = 64;
/// Shelves a device fetches and checks at the same time, and offers it asks
/// the ledger about: each is several questions one after the other, and a
/// phone that is new asks about every one there is (ADR 0190).
const SHELVES_AT_ONCE: usize = 8;
const CHECKS_AT_ONCE: usize = 32;
/// Questions to one host on their way at once. It answers one after the
/// other: with more, a slow line would run out of time over the ones before.
const QUESTIONS_AT_ONCE: usize = 2;
/// Offers in one answer: about this many bytes, then the rest is asked for
/// again.
const OFFERS_BYTES: usize = 1024 * 1024;
/// The most a seller sends at once: shelf and new offers.
const MAX_PUBLISH: usize = 8 * 1024 * 1024;
/// Answers of a seller to one order a host keeps.
const MAX_ANSWERS: usize = 20;
/// Questions for a key again in one answer.
const AGAINS: usize = 200;
/// Questions a seller's phone takes from one host at once.
const MOST_AGAIN: usize = 1000;
/// How far ahead the clock of a phone may be (seconds).
const AHEAD_SECS: u64 = 600;
/// Days a shelf that ran out is kept, so that no older one comes back.
const GRACE_DAYS: u32 = 30;

const ASK_HEADS: u8 = 1;
const ASK_SHELF: u8 = 2;
const ASK_OFFERS: u8 = 3;
const ASK_PHOTO: u8 = 4;
const ASK_NOTICES: u8 = 5;
const ASK_MISSING: u8 = 6;
const PUT_SHELF: u8 = 7;
const ASK_NO_PHOTO: u8 = 8;
const PUT_PHOTO: u8 = 9;
const PUT_NOTICE: u8 = 10;
const PUT_LETTER: u8 = 11;
const ASK_LETTER: u8 = 12;
const PUT_ANSWER: u8 = 13;
const ASK_ANSWERS: u8 = 14;
const PUT_AGAIN: u8 = 15;
const ASK_AGAIN: u8 = 16;
const PUT_PASSED: u8 = 17;
const ASK_PASSED: u8 = 18;
const PUT_REPORT: u8 = 19;
const ASK_REPORTS: u8 = 20;
const ASK_STRUCK: u8 = 21;
/// Reports in one answer.
const REPORTS: usize = 50;

const HAVE_NOT: u8 = 0;
const HAVE: u8 = 1;
const REFUSED: u8 = 2;

/// Why something did not work with a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarketError {
    /// The network.
    Net(NetError),
    /// What came does not hold, found here.
    Fault(Fault),
    /// The host refused: [`Fault::code`] and [`Fault::about`].
    Refused {
        /// The short name.
        code: String,
        /// What it is about.
        about: String,
    },
}

impl core::fmt::Display for MarketError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for MarketError {}
impl From<NetError> for MarketError {
    fn from(e: NetError) -> Self {
        Self::Net(e)
    }
}
impl From<Fault> for MarketError {
    fn from(e: Fault) -> Self {
        Self::Fault(e)
    }
}
impl From<capita_chat::ChatError> for MarketError {
    fn from(e: capita_chat::ChatError) -> Self {
        Self::Fault(e.into())
    }
}

impl MarketError {
    /// The short name for the app: of the fault, or „net".
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::Net(_) => "net",
            Self::Fault(f) => f.code(),
            Self::Refused { code, .. } => code,
        }
    }

    /// What it is about.
    #[must_use]
    pub fn about(&self) -> String {
        match self {
            Self::Net(e) => e.to_string(),
            Self::Fault(f) => f.about(),
            Self::Refused { about, .. } => about.clone(),
        }
    }
}

fn list<'a>(items: impl IntoIterator<Item = &'a [u8]>) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::new();
    for i in items {
        put_long(&mut out, i, "list")?;
    }
    Ok(out)
}

fn items(bytes: &[u8]) -> Result<Vec<Vec<u8>>, Fault> {
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        out.push(r.long("list")?.to_vec());
    }
    Ok(out)
}

fn hashes(bytes: &[u8]) -> Result<Vec<Hash>, Fault> {
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        out.push(r.array("hash")?);
    }
    Ok(out)
}

/// The largest body a question may bring.
fn body_max(kind: u8, rules: &MarketRules) -> Option<usize> {
    match kind {
        ASK_MISSING => Some(SignedShelf::max_bytes(rules)),
        PUT_SHELF => Some(MAX_PUBLISH),
        PUT_PHOTO => Some(rules.photo_bytes),
        PUT_LETTER => Some(MAX_LETTER),
        PUT_ANSWER => Some(MAX_ANSWER_BYTES),
        PUT_AGAIN => Some(MAX_AGAIN),
        PUT_PASSED => Some(MAX_PASSED),
        PUT_REPORT => Some(MAX_SENT),
        PUT_NOTICE => Some(NOTICE_BYTES),
        _ => None,
    }
}

// ------------------------------------------------------------ the host

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// By the case and for whom: which words, from whom.
type PassedOn = BTreeMap<(Subject, Account), BTreeSet<(Hash, Account)>>;

/// An always-on device that keeps shelves, photos and order letters.
pub struct Host<K> {
    catalog: Catalog<K>,
    ledger: Arc<Ledger>,
    keep: Arc<K>,
    max_sellers: usize,
    /// New versions taken today, per seller.
    changes: Mutex<BTreeMap<Account, (u64, u32)>>,
    /// Orders with a letter: the seller, and the answers so far.
    letters: Mutex<BTreeMap<[u8; 32], Kept>>,
    /// Sealed words by the case and for whom: which words, from whom.
    passed: Mutex<PassedOn>,
    /// Reports for the board, by [`crate::report::Slip::name`].
    reports: Mutex<BTreeMap<Hash, Told>>,
}

/// A report a host keeps.
#[derive(Clone, Debug)]
struct Told {
    by: Account,
    day: u64,
    /// A verified person stands behind it.
    verified: bool,
    /// For whom it is here.
    to: BTreeSet<Account>,
}

#[derive(Clone, Debug, Default)]
struct Kept {
    seller: Option<Account>,
    answers: usize,
    /// A phone of the buyer asked for the key again.
    again: bool,
}

impl<K> core::fmt::Debug for Host<K> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Host").finish_non_exhaustive()
    }
}

fn letter_name(order: &[u8; 32]) -> String {
    format!("l-{}", hex(order))
}
fn again_name(order: &[u8; 32]) -> String {
    format!("q-{}", hex(order))
}
fn passed_name(subject: &Subject, to: &Account, words: &Hash, from: &Account) -> String {
    let all = [&subject.encode()[..], to, words, from].concat();
    format!("c-{}", hex(&capita_keys::encoding::blake2_256(&all)))
}
fn report_name(slip: &Hash, to: &Account) -> String {
    format!(
        "j-{}",
        hex(&capita_keys::encoding::blake2_256(&[*slip, *to].concat()))
    )
}
fn answer_name(order: &[u8; 32], n: usize) -> String {
    format!("a-{}{n:02x}", hex(order))
}

impl Told {
    fn of(sent: &Sent, verified: bool) -> Self {
        Self {
            by: sent.slip.by,
            day: sent.slip.day(),
            verified,
            to: BTreeSet::new(),
        }
    }
}

/// A report as a host keeps it: whether a verified person stands behind it,
/// and the letter.
fn report_kept(bytes: &[u8]) -> Option<(Sent, bool)> {
    let (verified, sent) = bytes.split_first()?;
    Some((Sent::from_bytes(sent).ok()?, *verified == 1))
}

impl<K: Keep> Host<K> {
    /// A host with what `keep` holds, for at most `max_sellers` sellers.
    #[must_use]
    pub fn new(
        keep: Arc<K>,
        rules: MarketRules,
        audience: capita_keys::types::Audience,
        ledger: Arc<Ledger>,
        max_sellers: usize,
    ) -> Self {
        let mut letters: BTreeMap<[u8; 32], Kept> = BTreeMap::new();
        let mut passed = PassedOn::new();
        let mut reports: BTreeMap<Hash, Told> = BTreeMap::new();
        for name in keep.names() {
            let Some(bytes) = keep.get(&name) else {
                continue;
            };
            if name.starts_with("l-") {
                if let Ok(l) = OrderLetter::from_bytes(&bytes, &audience) {
                    letters.entry(l.order(&audience)).or_default().seller = Some(l.seller);
                }
            } else if name.starts_with("a-") {
                if let Ok(a) = Answer::from_bytes(&bytes, &audience) {
                    let kept = letters.entry(a.order).or_default();
                    kept.seller = Some(a.seller);
                    kept.answers = kept.answers.saturating_add(1);
                }
            } else if name.starts_with("c-") {
                if let Ok(p) = Passed::from_bytes(&bytes) {
                    let to = passed.entry((p.subject, p.to)).or_default();
                    to.insert((p.words, p.from));
                }
            } else if name.starts_with("j-") {
                if let Some((sent, verified)) = report_kept(&bytes) {
                    reports
                        .entry(sent.slip.name())
                        .or_insert_with(|| Told::of(&sent, verified))
                        .to
                        .insert(sent.to);
                }
            } else if name.starts_with("q-") {
                if let Ok(a) = Again::from_bytes(&bytes) {
                    let kept = letters.entry(a.order).or_default();
                    kept.seller = Some(a.seller);
                    kept.again = true;
                }
            }
        }
        Self {
            catalog: Catalog::open(keep.clone(), rules, audience),
            ledger,
            keep,
            max_sellers,
            changes: Mutex::default(),
            letters: Mutex::new(letters),
            passed: Mutex::new(passed),
            reports: Mutex::new(reports),
        }
    }

    /// Its shelves.
    #[must_use]
    pub fn catalog(&self) -> &Catalog<K> {
        &self.catalog
    }

    /// Answers one question.
    async fn answer(&self, ask: &[u8], body: &[u8]) -> Result<Option<Vec<u8>>, Fault> {
        let now = self.ledger.now();
        let mut r = Reader::new(ask);
        let kind = r.u8("question")?;
        Ok(match kind {
            ASK_HEADS => {
                let after = (r.remaining() > 0).then(|| r.array("after")).transpose()?;
                let mut out = Vec::new();
                for (account, head) in self.catalog.heads(after, PAGE, now) {
                    out.extend_from_slice(&account);
                    out.extend_from_slice(&head.version.to_le_bytes());
                    out.extend_from_slice(&head.digest);
                }
                Some(out)
            }
            ASK_SHELF => {
                let shelf = self.catalog.shelf(&r.array("seller")?, now);
                shelf.map(|s| s.to_bytes()).transpose()?
            }
            ASK_OFFERS => {
                let seller = r.array("seller")?;
                let mut out = Vec::new();
                while r.remaining() > 0 && out.len() < OFFERS_BYTES {
                    let hash = r.array("offer")?;
                    if let Some(bytes) = self.catalog.offer_bytes(&seller, &hash, now) {
                        put_long(&mut out, &bytes, "offer")?;
                    }
                }
                Some(out)
            }
            ASK_PHOTO => self.catalog.photo(&r.array("photo")?),
            ASK_NOTICES => {
                let after = (r.remaining() > 0)
                    .then(|| Ok::<_, Fault>((r.array("after")?, r.array("after")?)))
                    .transpose()?;
                let notices = self.catalog.notices(after, PAGE);
                Some(notices.iter().flat_map(Notice::to_bytes).collect())
            }
            ASK_STRUCK => {
                let after = (r.remaining() > 0)
                    .then(|| Ok::<_, Fault>((r.array("after")?, r.array("after")?)))
                    .transpose()?;
                let struck = self.catalog.struck(after, PAGE);
                Some(struck.iter().flat_map(|(s, h)| [*s, *h].concat()).collect())
            }
            ASK_MISSING => {
                let signed = SignedShelf::from_bytes(body)?;
                self.may_come(&signed, now)?;
                Some(self.catalog.missing(&signed).concat())
            }
            PUT_SHELF => {
                self.publish(body, now).await?;
                Some(Vec::new())
            }
            ASK_NO_PHOTO => {
                let missing = self.catalog.missing_photos(&r.array("seller")?);
                let all: Vec<Hash> = missing.iter().map(|p| p.sha256).collect();
                Some(all.concat())
            }
            PUT_PHOTO => {
                self.catalog.put_photo(&r.array("photo")?, body)?;
                Some(Vec::new())
            }
            PUT_NOTICE => {
                self.catalog.note(Notice::from_bytes(body)?, now)?;
                self.catalog.clear_removed();
                Some(Vec::new())
            }
            PUT_LETTER => {
                self.put_letter(body).await?;
                Some(Vec::new())
            }
            ASK_LETTER => self.keep.get(&letter_name(&r.array("order")?)),
            PUT_ANSWER => {
                self.put_answer(body).await?;
                Some(Vec::new())
            }
            ASK_ANSWERS => {
                let order = r.array("order")?;
                let n = lock(&self.letters).get(&order).map_or(0, |k| k.answers);
                let all: Vec<Vec<u8>> = (0..n)
                    .filter_map(|n| self.keep.get(&answer_name(&order, n)))
                    .collect();
                Some(list(all.iter().map(Vec::as_slice))?)
            }
            PUT_AGAIN => {
                self.put_again(body).await?;
                Some(Vec::new())
            }
            ASK_AGAIN => {
                let seller: Account = r.array("seller")?;
                let after: Option<[u8; 32]> =
                    (r.remaining() > 0).then(|| r.array("after")).transpose()?;
                let mine = |(order, k): (&[u8; 32], &Kept)| {
                    let its = k.again && k.seller == Some(seller) && Some(*order) > after;
                    its.then_some(*order)
                };
                let orders: Vec<[u8; 32]> = lock(&self.letters).iter().filter_map(mine).collect();
                let all: Vec<Vec<u8>> = orders
                    .iter()
                    .take(AGAINS)
                    .filter_map(|order| self.keep.get(&again_name(order)))
                    .collect();
                Some(list(all.iter().map(Vec::as_slice))?)
            }
            PUT_PASSED => {
                self.put_passed(body).await?;
                Some(Vec::new())
            }
            ASK_PASSED => {
                let to: Account = r.array("to")?;
                let mut subject = r.take(r.remaining(), "subject")?;
                let subject =
                    Subject::decode_all(&mut subject).map_err(|_| Fault::Malformed("subject"))?;
                Some(self.passed(&subject, &to)?)
            }
            PUT_REPORT => {
                self.put_report(body, now).await?;
                Some(Vec::new())
            }
            ASK_REPORTS => {
                let to: Account = r.array("to")?;
                let after = (r.remaining() > 0).then(|| r.array("after")).transpose()?;
                Some(self.reports(&to, after)?)
            }
            _ => return Err(Fault::Malformed("question")),
        })
    }

    /// What can be said about a new shelf before the ledger is asked.
    fn may_come(&self, signed: &SignedShelf, now: u64) -> Result<(), Fault> {
        let rules = self.catalog.rules();
        if !rules.open {
            return Err(Fault::Closed);
        }
        signed.shelf.check(rules, now)?;
        match self.catalog.head(&signed.shelf.account) {
            Some(held) if held == signed.head()? => Ok(()),
            Some(held) if held > signed.head()? => Err(Fault::Outdated),
            // Something the seller's phone did not know when it wrote this.
            // (A list that ran out is given to nobody, so it cannot know.)
            Some(held)
                if held > signed.shelf.after
                    && self.catalog.shelf(&signed.shelf.account, now).is_some() =>
            {
                Err(Fault::Outdated)
            }
            _ if !self.catalog.holds(&signed.shelf.account)
                && self.catalog.sellers().len() >= self.max_sellers =>
            {
                Err(Fault::Full)
            }
            _ => Ok(()),
        }
    }

    async fn publish(&self, body: &[u8], now: u64) -> Result<(), Fault> {
        let mut parts = items(body)?.into_iter();
        let signed = parts.next().ok_or(Fault::Malformed("shelf"))?;
        let signed = SignedShelf::from_bytes(&signed)?;
        self.may_come(&signed, now)?;
        let missing = self.catalog.missing(&signed);
        let known = self.catalog.head(&signed.shelf.account) == Some(signed.head()?)
            && self.catalog.holds(&signed.shelf.account);
        if known && missing.is_empty() {
            return Ok(());
        }
        let (rules, audience) = (self.catalog.rules(), self.catalog.audience());
        let seller = self.ledger.shelf(&signed, rules, audience).await?;
        let account = signed.shelf.account;
        if !known {
            self.count_change(account, now)?;
        }
        // Whatever else came along is not looked at.
        let mut offers = by_hash(parts);
        offers.retain(|h, _| missing.contains(h));
        for bytes in offers.values() {
            let offer = Offer::from_bytes(bytes)?;
            // First what costs nothing.
            offer.check(self.catalog.rules())?;
            self.ledger.work(&offer, &seller).await?;
        }
        self.catalog.put(signed, &offers, true, &seller, now)?;
        obey(&self.catalog, &self.ledger, Some(&account)).await;
        Ok(())
    }

    fn count_change(&self, account: Account, now: u64) -> Result<(), Fault> {
        let today = now.checked_div(86_400).unwrap_or(0);
        let mut changes = lock(&self.changes);
        changes.retain(|_, (day, _)| *day == today);
        let (_, n) = changes.entry(account).or_insert((today, 0));
        if *n >= self.catalog.rules().changes_per_day {
            return Err(Fault::TooMuch);
        }
        *n = n.saturating_add(1);
        Ok(())
    }

    /// A buyer's letter: kept if its order is on the ledger.
    async fn put_letter(&self, body: &[u8]) -> Result<(), Fault> {
        let audience = self.catalog.audience();
        let letter = OrderLetter::from_bytes(body, audience)?;
        let order = letter.order(audience);
        let sale = self.ledger.purchase(&letter.seller, &order).await?;
        let (_, sale) = sale.ok_or(Fault::NotBought)?;
        // The number was used before and given back: anybody can bring the
        // old letter again.
        if !letter.is_of(sale.bought.secs()) {
            return Err(Fault::Outdated);
        }
        let mut letters = lock(&self.letters);
        let name = letter_name(&order);
        let there = self.keep.get(&name);
        if there.as_deref() != Some(body) {
            let there = there.and_then(|b| OrderLetter::from_bytes(&b, audience).ok());
            if there.is_some_and(|l| l.kept != letter.kept) {
                // So were the answers to it.
                let old = letters.entry(order).or_default();
                for n in 0..core::mem::take(&mut old.answers) {
                    self.keep.remove(&answer_name(&order, n));
                }
            }
            self.keep.put(&name, body).map_err(|_| Fault::NotNow)?;
        }
        letters.entry(order).or_default().seller = Some(letter.seller);
        Ok(())
    }

    /// A seller's answer: kept if a desk of the seller wrote it and the
    /// order is on the ledger.
    async fn put_answer(&self, body: &[u8]) -> Result<(), Fault> {
        let answer = Answer::from_bytes(body, self.catalog.audience())?;
        if !answer.is_from(&self.catalog.desks(&answer.seller)) {
            return Err(Fault::KeyNotOnAccount);
        }
        let sale = self.ledger.purchase(&answer.seller, &answer.order).await?;
        if sale.is_none() {
            return Err(Fault::NotBought);
        }
        let mut letters = lock(&self.letters);
        let kept = letters.entry(answer.order).or_default();
        let name = |n| answer_name(&answer.order, n);
        if (0..kept.answers).any(|n| self.keep.get(&name(n)).as_deref() == Some(body)) {
            return Ok(());
        }
        if kept.answers >= MAX_ANSWERS {
            return Err(Fault::Full);
        }
        self.keep
            .put(&name(kept.answers), body)
            .map_err(|_| Fault::NotNow)?;
        kept.seller = Some(answer.seller);
        kept.answers = kept.answers.saturating_add(1);
        Ok(())
    }

    /// A buyer's question for a key again: kept if the order is on the
    /// ledger and its buyer, on whichever phone, asks. One per order, the
    /// newest.
    async fn put_again(&self, body: &[u8]) -> Result<(), Fault> {
        let again = Again::from_bytes(body)?;
        if again.word.at > self.ledger.now().saturating_add(AHEAD_SECS) {
            return Err(Fault::Malformed("at"));
        }
        let name = again_name(&again.order);
        let newer = || match self.keep.get(&name) {
            Some(there) if there == body => Ok(false),
            Some(there) => match Again::from_bytes(&there) {
                Ok(a) if a.word.at >= again.word.at => Err(Fault::Outdated),
                _ => Ok(true),
            },
            None => Ok(true),
        };
        if !newer()? {
            return Ok(());
        }
        let sale = self.ledger.purchase(&again.seller, &again.order).await?;
        let (_, sale) = sale.ok_or(Fault::NotBought)?;
        if sale.stage == Stage::Refunded {
            return Err(Fault::OtherPurchase("stage"));
        }
        let audience = self.catalog.audience();
        self.ledger
            .says(&again.word, &sale.buyer.0, audience)
            .await?;
        let mut letters = lock(&self.letters);
        // Another one may have come while the ledger was asked.
        if !newer()? {
            return Ok(());
        }
        self.keep.put(&name, body).map_err(|_| Fault::NotNow)?;
        let kept = letters.entry(again.order).or_default();
        kept.seller = Some(again.seller);
        kept.again = true;
        Ok(())
    }

    /// Sealed words for somebody who decides: kept if the ledger says that
    /// whoever hands them on may, and that they are sealed to the desk of who
    /// they are for. One of each person who hands them on, the newest.
    async fn put_passed(&self, body: &[u8]) -> Result<(), Fault> {
        let passed = Passed::from_bytes(body)?;
        let Passed {
            subject,
            words,
            to,
            from,
            ..
        } = &passed;
        let name = passed_name(subject, to, words, from);
        if self.keep.get(&name).as_deref() == Some(body) {
            return Ok(());
        }
        let hearing = self.ledger.hearing(subject).await?.ok_or(Fault::Gone)?;
        if !hearing.may_pass(words, from, to) {
            return Err(Fault::KeyNotOnAccount);
        }
        let desk = self.ledger.desk(from).await?.ok_or(Fault::BadSignature)?;
        passed.is_from(&desk, self.catalog.audience())?;
        let desk = self.ledger.desk(to).await?;
        if desk.is_none_or(|d| d.box_key != passed.box_key) {
            return Err(Fault::Outdated);
        }
        let mut all = lock(&self.passed);
        self.keep.put(&name, body).map_err(|_| Fault::NotNow)?;
        all.entry((*subject, *to))
            .or_default()
            .insert((*words, *from));
        Ok(())
    }

    /// The sealed words about a case for somebody.
    fn passed(&self, subject: &Subject, to: &Account) -> Result<Vec<u8>, Fault> {
        let names = lock(&self.passed).get(&(*subject, *to)).cloned();
        let all: Vec<Vec<u8>> = names
            .unwrap_or_default()
            .iter()
            .filter_map(|(words, from)| self.keep.get(&passed_name(subject, to, words, from)))
            .collect();
        list(all.iter().map(Vec::as_slice))
    }

    /// A report for a member of the board. What it says nobody here can read;
    /// who sent it has to be a person of the ledger, and not too often.
    async fn put_report(&self, body: &[u8], now: u64) -> Result<(), Fault> {
        let sent = Sent::from_bytes(body)?;
        let (rules, audience) = (&self.catalog.rules().reports, self.catalog.audience());
        let (slip, name) = (&sent.slip, sent.slip.name());
        let file = report_name(&name, &sent.to);
        if self
            .keep
            .get(&file)
            .is_some_and(|b| b.get(1..) == Some(body))
        {
            return Ok(());
        }
        slip.in_time(rules, now)?;
        sent.is_sent(audience)?;
        if !self.ledger.board().await?.contains(&sent.to) {
            return Err(Fault::Gone);
        }
        let desk = self.ledger.desk(&sent.to).await?;
        if desk.is_none_or(|d| d.box_key != sent.box_key) {
            return Err(Fault::Outdated);
        }
        let held = lock(&self.reports).get(&name).map(|told| told.verified);
        let verified = match held {
            Some(verified) => verified,
            None => {
                let (in_use, verified) = self.ledger.reporter(slip, audience).await?;
                if !in_use {
                    return Err(Fault::KeyNotOnAccount);
                }
                verified
            }
        };
        let mut all = lock(&self.reports);
        if !all.contains_key(&name) {
            let told = all.values();
            let (today, others) = told.fold((0_usize, 0_usize), |(today, others), t| {
                (
                    today.saturating_add(usize::from(t.by == slip.by && t.day == slip.day())),
                    others.saturating_add(usize::from(!t.verified)),
                )
            });
            if today >= rules.per_day {
                return Err(Fault::TooMuch);
            }
            // People without an ID never keep a verified person's away.
            let half = rules.waiting.checked_div(2).unwrap_or(0);
            if all.len() >= rules.waiting || (!verified && others >= half) {
                return Err(Fault::Full);
            }
        }
        let bytes = [&[u8::from(verified)], body].concat();
        self.keep.put(&file, &bytes).map_err(|_| Fault::NotNow)?;
        all.entry(name)
            .or_insert_with(|| Told::of(&sent, verified))
            .to
            .insert(sent.to);
        Ok(())
    }

    /// The reports for a member of the board, sealed, some at a time in the
    /// order of their names.
    fn reports(&self, to: &Account, after: Option<Hash>) -> Result<Vec<u8>, Fault> {
        let names: Vec<Hash> = lock(&self.reports)
            .iter()
            .filter(|(name, told)| Some(**name) > after && told.to.contains(to))
            .map(|(name, _)| *name)
            .take(REPORTS)
            .collect();
        let sealed = names.iter().filter_map(|name| {
            let (sent, _) = report_kept(&self.keep.get(&report_name(name, to))?)?;
            Some([name.as_slice(), &sent.sealed].concat())
        });
        let sealed: Vec<Vec<u8>> = sealed.collect();
        list(sealed.iter().map(Vec::as_slice))
    }

    /// Reports nobody can read any more: too old, or for somebody who left
    /// the board or has another desk now.
    async fn tend_reports(&self, now: u64) {
        let Ok(board) = self.ledger.board().await else {
            return;
        };
        let mut desks = BTreeMap::new();
        for who in &board {
            let Ok(desk) = self.ledger.desk(who).await else {
                return;
            };
            desks.insert(*who, desk.map(|d| d.box_key));
        }
        let rules = self.catalog.rules().reports;
        lock(&self.reports).retain(|name, told| {
            told.to.retain(|to| {
                let file = report_name(name, to);
                let kept = self.keep.get(&file).and_then(|b| report_kept(&b));
                let stays = kept.is_some_and(|(sent, _)| {
                    sent.slip.in_time(&rules, now).is_ok()
                        && desks.get(to) == Some(&Some(sent.box_key))
                });
                if !stays {
                    self.keep.remove(&file);
                }
                stays
            });
            !told.to.is_empty()
        });
    }

    /// Words nobody waits for any more: the case is over, or somebody else
    /// decides now.
    async fn tend_passed(&self) {
        let cases: BTreeSet<Subject> = lock(&self.passed).keys().map(|(s, _)| *s).collect();
        for subject in cases {
            let Ok(hearing) = self.ledger.hearing(&subject).await else {
                continue;
            };
            let waits = |to: &Account, (words, from): &(Hash, Account)| {
                hearing
                    .as_ref()
                    .is_some_and(|h| h.may_pass(words, from, to))
            };
            lock(&self.passed).retain(|(of, to), held| {
                if *of == subject {
                    held.retain(|one| {
                        let stays = waits(to, one);
                        if !stays {
                            self.keep.remove(&passed_name(of, to, &one.0, &one.1));
                        }
                        stays
                    });
                }
                !held.is_empty()
            });
        }
    }

    /// The housekeeping, once in a while: shelves that ran out, sellers who
    /// may not sell any more, letters of sales the ledger has forgotten.
    /// What cannot be asked just now stays.
    pub async fn tend(&self) {
        let now = self.ledger.now();
        self.catalog.expire(now, GRACE_DAYS, |_| false);
        obey(&self.catalog, &self.ledger, None).await;
        self.catalog.clear_removed();
        for account in self.catalog.sellers() {
            let Some(signed) = self.catalog.shelf(&account, now) else {
                continue;
            };
            let (rules, audience) = (self.catalog.rules(), self.catalog.audience());
            let holds = self.ledger.shelf(&signed, rules, audience).await;
            // Who is not verified any more keeps what stands in the corner.
            let holds = holds.and_then(|seller| self.catalog.fits(&account, &seller));
            match holds {
                Ok(()) | Err(Fault::NotNow) => {}
                Err(e) => {
                    tracing::info!("shelf of {} dropped: {e}", hex(&account));
                    self.catalog.drop_shelf(&account);
                }
            }
        }
        self.tend_passed().await;
        self.tend_reports(now).await;
        let kept: Vec<_> = lock(&self.letters)
            .iter()
            .map(|(order, k)| (*order, k.clone()))
            .collect();
        for (order, k) in kept {
            let Some(seller) = k.seller else { continue };
            if matches!(self.ledger.purchase(&seller, &order).await, Ok(None)) {
                let k = lock(&self.letters).remove(&order).unwrap_or_default();
                self.keep.remove(&letter_name(&order));
                self.keep.remove(&again_name(&order));
                for n in 0..k.answers {
                    self.keep.remove(&answer_name(&order, n));
                }
            }
        }
    }

    /// Copies from another host what is newer there.
    ///
    /// # Errors
    /// The other host is not there, or the ledger is not.
    pub async fn copy_from<T: Transport>(
        &self,
        transport: &T,
        peer: &Hop,
    ) -> Result<usize, MarketError> {
        let from = Asking::from(transport, peer).await?;
        let room = Some(self.max_sellers);
        let done = copy_all(&from, &self.catalog, &self.ledger, true, room, |_| false).await;
        from.close();
        self.catalog.clear_removed();
        done
    }
}

/// Offers by the hash of their bytes.
fn by_hash(offers: impl Iterator<Item = Vec<u8>>) -> BTreeMap<Hash, Vec<u8>> {
    offers
        .map(|b| (capita_keys::encoding::sha256(&b), b))
        .collect()
}

/// Answers questions until the network is shut down.
pub async fn serve<T: Transport, K: Keep>(transport: T, host: Arc<Host<K>>) {
    let askers = Arc::new(Semaphore::new(MAX_ASKERS));
    let rooms = Arc::new(Rooms {
        bodies: Semaphore::new(MAX_BODIES),
        shelves: Semaphore::new(MAX_SHELVES),
    });
    let here: Arc<Mutex<BTreeMap<NetKey, usize>>> = Arc::default();
    while let Some(conn) = transport.incoming_public(Public::Market).await {
        let Ok(place) = askers.clone().try_acquire_owned() else {
            conn.close();
            continue;
        };
        let who = conn.remote();
        {
            let mut here = lock(&here);
            let n = here.entry(who).or_insert(0);
            if *n >= MAX_OF_ONE {
                conn.close();
                continue;
            }
            *n = n.saturating_add(1);
        }
        let (host, rooms, here) = (host.clone(), rooms.clone(), here.clone());
        n0_future::task::spawn(async move {
            for _ in 0..MAX_ASKS {
                let one = serve_one(&conn, &host, &rooms);
                if !matches!(timeout(ASK_TIME, one).await, Ok(Ok(()))) {
                    break;
                }
            }
            conn.close();
            let mut here = lock(&here);
            let left = here.get(&who).map_or(0, |n| n.saturating_sub(1));
            if left == 0 {
                here.remove(&who);
            } else {
                here.insert(who, left);
            }
            drop(place);
        });
    }
}

/// Places for bodies, so that nobody fills the memory.
struct Rooms {
    bodies: Semaphore,
    shelves: Semaphore,
}

async fn serve_one<C: Connection, K: Keep>(
    conn: &C,
    host: &Host<K>,
    rooms: &Rooms,
) -> Result<(), NetError> {
    let (mut w, mut r) = conn.accept().await?;
    let ask = read_frame(&mut r, MAX_ASK).await?;
    let max = ask.first().and_then(|k| body_max(*k, host.catalog.rules()));
    let answer = match max {
        None => host.answer(&ask, &[]).await,
        Some(max) => {
            let (room, time) = match ask.first() {
                Some(&PUT_SHELF) => (&rooms.shelves, ASK_TIME),
                _ => (&rooms.bodies, BODY_TIME),
            };
            let _room = room.acquire().await.map_err(|_| NetError::Closed)?;
            let body = timeout(time, read_frame(&mut r, max))
                .await
                .map_err(|_| NetError::Timeout)??;
            host.answer(&ask, &body).await
        }
    };
    let out = match answer {
        Ok(None) => vec![HAVE_NOT],
        Ok(Some(bytes)) => [&[HAVE], bytes.as_slice()].concat(),
        Err(fault) => {
            let text = format!("{}\n{}", fault.code(), fault.about());
            [&[REFUSED], text.as_bytes()].concat()
        }
    };
    write_frame(&mut w, &out).await?;
    finish(&mut w).await;
    Ok(())
}

// ------------------------------------------------------------ asking a host

/// A host that is being asked.
#[derive(Debug)]
pub struct Asking<C> {
    conn: C,
    turns: Semaphore,
}

impl<C: Connection> Asking<C> {
    /// Reaches `peer` for its market.
    ///
    /// # Errors
    /// It is not there, or keeps none.
    pub async fn from<T: Transport<Conn = C>>(
        transport: &T,
        peer: &Hop,
    ) -> Result<Self, MarketError> {
        let conn = timeout(DIAL_TIME, transport.dial_public(peer, Public::Market))
            .await
            .map_err(|_| NetError::Timeout)??;
        let turns = Semaphore::new(QUESTIONS_AT_ONCE);
        Ok(Self { conn, turns })
    }

    /// Ends the connection.
    pub fn close(&self) {
        self.conn.close();
    }

    async fn ask(
        &self,
        ask: &[u8],
        body: Option<&[u8]>,
        max: usize,
    ) -> Result<Option<Vec<u8>>, MarketError> {
        let one = async {
            let (mut w, mut r) = self.conn.open().await?;
            write_frame(&mut w, ask).await?;
            if let Some(body) = body {
                write_frame(&mut w, body).await?;
            }
            finish(&mut w).await;
            read_frame(&mut r, max.max(512).saturating_add(1)).await
        };
        // The time runs from its turn on.
        let _turn = self.turns.acquire().await;
        let answer = timeout(ANSWER_TIME, one)
            .await
            .map_err(|_| NetError::Timeout)??;
        match answer.split_first() {
            Some((&HAVE, bytes)) => Ok(Some(bytes.to_vec())),
            Some((&HAVE_NOT, _)) => Ok(None),
            Some((&REFUSED, text)) => {
                let text = String::from_utf8_lossy(text);
                let (code, about) = text.split_once('\n').unwrap_or((&text, ""));
                Err(MarketError::Refused {
                    code: code.to_owned(),
                    about: about.to_owned(),
                })
            }
            _ => Err(NetError::Malformed("answer").into()),
        }
    }

    async fn put(&self, ask: &[u8], body: &[u8]) -> Result<(), MarketError> {
        self.ask(ask, Some(body), 0).await.map(|_| ())
    }

    /// Which shelves it has, after `after`: at most [`PAGE`].
    async fn heads(&self, after: Option<Account>) -> Result<Vec<(Account, Head)>, MarketError> {
        let mut ask = vec![ASK_HEADS];
        ask.extend_from_slice(after.as_ref().map_or(&[], |a| a.as_slice()));
        let bytes = self.ask(&ask, None, PAGE.saturating_mul(72)).await?;
        let bytes = bytes.unwrap_or_default();
        let mut r = Reader::new(&bytes);
        let mut out = Vec::new();
        while r.remaining() > 0 {
            let account = r.array("seller")?;
            let version = u64_of(&mut r, "version")?;
            let digest = r.array("digest")?;
            out.push((account, Head { version, digest }));
        }
        Ok(out)
    }

    /// A seller's shelf, unchecked.
    pub(crate) async fn shelf(
        &self,
        account: &Account,
        rules: &MarketRules,
    ) -> Result<Option<SignedShelf>, MarketError> {
        let ask = [&[ASK_SHELF], account.as_slice()].concat();
        let Some(bytes) = self.ask(&ask, None, SignedShelf::max_bytes(rules)).await? else {
            return Ok(None);
        };
        let signed = SignedShelf::from_bytes(&bytes)?;
        if signed.shelf.account != *account {
            return Err(Fault::Malformed("another shelf").into());
        }
        Ok(Some(signed))
    }

    /// These offers of a seller, as far as it has them.
    async fn offers(
        &self,
        account: &Account,
        wanted: &[Hash],
    ) -> Result<BTreeMap<Hash, Vec<u8>>, MarketError> {
        let mut got: BTreeMap<Hash, Vec<u8>> = BTreeMap::new();
        let mut left: Vec<Hash> = wanted.to_vec();
        while !left.is_empty() {
            let now: Vec<Hash> = left.iter().take(OFFERS).copied().collect();
            let ask = [&[ASK_OFFERS], account.as_slice(), &now.concat()].concat();
            let max = OFFERS_BYTES.saturating_add(MAX_OFFER).saturating_add(1024);
            let bytes = self.ask(&ask, None, max).await?.unwrap_or_default();
            let mut came = by_hash(items(&bytes)?.into_iter());
            // What is longer is no offer, and need not be kept to find out.
            came.retain(|h, b| now.contains(h) && b.len() <= MAX_OFFER);
            if came.is_empty() {
                // It has none of these; the next ones, perhaps.
                left.drain(..now.len());
            } else {
                left.retain(|h| !came.contains_key(h));
                got.append(&mut came);
            }
        }
        Ok(got)
    }

    /// A photo, checked.
    ///
    /// # Errors
    /// It stopped answering, or sent something else.
    pub async fn photo(
        &self,
        hash: &Hash,
        rules: &MarketRules,
    ) -> Result<Option<Vec<u8>>, MarketError> {
        let ask = [&[ASK_PHOTO], hash.as_slice()].concat();
        let Some(bytes) = self.ask(&ask, None, rules.photo_bytes).await? else {
            return Ok(None);
        };
        if capita_keys::encoding::sha256(&bytes) != *hash {
            return Err(Fault::Malformed("another photo").into());
        }
        crate::photo::check(&bytes)?;
        Ok(Some(bytes))
    }

    /// The offers (seller, hash) the host says were taken down by those who
    /// decide, after `after`: at most [`PAGE`], unchecked.
    async fn struck(
        &self,
        after: Option<(Account, Hash)>,
    ) -> Result<Vec<(Account, Hash)>, MarketError> {
        let mut ask = vec![ASK_STRUCK];
        if let Some((seller, offer)) = &after {
            ask.extend_from_slice(seller);
            ask.extend_from_slice(offer);
        }
        let bytes = self.ask(&ask, None, PAGE.saturating_mul(64)).await?;
        let bytes = bytes.unwrap_or_default();
        let mut r = Reader::new(&bytes);
        let mut page = Vec::new();
        let mut last = after;
        while r.remaining() > 0 {
            let at = Some((r.array("seller")?, r.array("offer")?));
            // In order, or it could go on for ever.
            if at <= last {
                return Err(Fault::Malformed("struck").into());
            }
            page.extend(at);
            last = at;
        }
        Ok(page)
    }

    /// The guards' notes after `after`: at most [`PAGE`], unchecked.
    async fn notices(
        &self,
        after: Option<(Account, [u8; 32])>,
    ) -> Result<Vec<Notice>, MarketError> {
        let mut ask = vec![ASK_NOTICES];
        if let Some((account, offer)) = &after {
            ask.extend_from_slice(account);
            ask.extend_from_slice(offer);
        }
        let max = PAGE.saturating_mul(NOTICE_BYTES);
        let bytes = self.ask(&ask, None, max).await?.unwrap_or_default();
        let page = bytes
            .chunks(NOTICE_BYTES)
            .map(Notice::from_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        // In order, or it could go on for ever.
        let mut last = after;
        for n in &page {
            let at = Some((n.account, n.offer));
            if at <= last {
                return Err(Fault::Malformed("notices").into());
            }
            last = at;
        }
        Ok(page)
    }

    /// Gives it a guard's note.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn put_notice(&self, notice: &Notice) -> Result<(), MarketError> {
        self.put(&[PUT_NOTICE], &notice.to_bytes()).await
    }

    /// Publishes a seller's own shelf: the offers and photos it has not,
    /// then nothing is missing there.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn publish<K: Keep>(
        &self,
        signed: &SignedShelf,
        catalog: &Catalog<K>,
    ) -> Result<(), MarketError> {
        let shelf = signed.to_bytes()?;
        let account = signed.shelf.account;
        let missing = self
            .ask(
                &[ASK_MISSING],
                Some(&shelf),
                signed.shelf.offers.len().saturating_mul(32),
            )
            .await?;
        let mut parts = vec![shelf];
        for hash in hashes(&missing.unwrap_or_default())? {
            // Only what is on the shelf is given away; all of it, or the
            // host would refuse the list for one offer a guard took down.
            parts.extend(catalog.own_bytes(&account, &hash));
        }
        let body = list(parts.iter().map(Vec::as_slice))?;
        if body.len() > MAX_PUBLISH {
            return Err(Fault::TooMuch.into());
        }
        self.put(&[PUT_SHELF], &body).await?;
        let ask = [&[ASK_NO_PHOTO], account.as_slice()].concat();
        let missing = self.ask(&ask, None, 1024 * 1024).await?;
        for hash in hashes(&missing.unwrap_or_default())? {
            if let Some(bytes) = catalog.photo(&hash) {
                let ask = [&[PUT_PHOTO], hash.as_slice()].concat();
                self.put(&ask, &bytes).await?;
            }
        }
        Ok(())
    }

    /// Gives it a buyer's letter.
    ///
    /// # Errors
    /// It is not there, or refused ([`Fault::NotBought`]: the ledger there
    /// does not show the purchase yet).
    pub async fn put_letter(&self, letter: &[u8]) -> Result<(), MarketError> {
        self.put(&[PUT_LETTER], letter).await
    }

    /// The letter of an order.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn letter(&self, order: &[u8; 32]) -> Result<Option<Vec<u8>>, MarketError> {
        let ask = [&[ASK_LETTER], order.as_slice()].concat();
        self.ask(&ask, None, MAX_LETTER).await
    }

    /// Gives it a seller's answer.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn put_answer(&self, answer: &[u8]) -> Result<(), MarketError> {
        self.put(&[PUT_ANSWER], answer).await
    }

    /// The seller's answers to an order.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn answers(&self, order: &[u8; 32]) -> Result<Vec<Vec<u8>>, MarketError> {
        let ask = [&[ASK_ANSWERS], order.as_slice()].concat();
        let max = MAX_ANSWER_BYTES
            .saturating_add(4)
            .saturating_mul(MAX_ANSWERS);
        Ok(items(
            &self.ask(&ask, None, max).await?.unwrap_or_default(),
        )?)
    }

    /// Gives it sealed words for somebody who decides.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn put_passed(&self, passed: &[u8]) -> Result<(), MarketError> {
        self.put(&[PUT_PASSED], passed).await
    }

    /// The sealed words about a case for somebody, unchecked.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn passed(
        &self,
        subject: &Subject,
        to: &Account,
    ) -> Result<Vec<Passed>, MarketError> {
        let ask = [&[ASK_PASSED], to.as_slice(), &subject.encode()].concat();
        let max = MAX_PASSED.saturating_add(4).saturating_mul(MOST_PASSED);
        let all = items(&self.ask(&ask, None, max).await?.unwrap_or_default())?;
        let mut all: Vec<Passed> = all
            .iter()
            .filter_map(|bytes| Passed::from_bytes(bytes).ok())
            .collect();
        all.retain(|p| p.subject == *subject && p.to == *to);
        Ok(all)
    }

    /// Gives it a report for a member of the board.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn put_report(&self, sent: &[u8]) -> Result<(), MarketError> {
        self.put(&[PUT_REPORT], sent).await
    }

    /// The sealed reports for a member of the board, by their names, unchecked
    /// ([`crate::report::open`]), at most `most`.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn reports(
        &self,
        to: &Account,
        most: usize,
    ) -> Result<Vec<(Hash, Vec<u8>)>, MarketError> {
        let max = MAX_SENT.saturating_add(4).saturating_mul(REPORTS);
        let (mut out, mut after) = (Vec::new(), None::<Hash>);
        while out.len() < most {
            let mut ask = [&[ASK_REPORTS], to.as_slice()].concat();
            ask.extend(after.iter().flatten());
            let page = items(&self.ask(&ask, None, max).await?.unwrap_or_default())?;
            let was = after;
            for bytes in &page {
                let Some((name, sealed)) = bytes.split_first_chunk::<32>() else {
                    continue;
                };
                if Some(*name) > after {
                    after = Some(*name);
                    out.push((*name, sealed.to_vec()));
                }
            }
            if page.len() < REPORTS || after == was {
                break;
            }
        }
        Ok(out)
    }

    /// Gives it a question for a key again.
    ///
    /// # Errors
    /// It is not there, or refused.
    pub async fn put_again(&self, again: &[u8]) -> Result<(), MarketError> {
        self.put(&[PUT_AGAIN], again).await
    }

    /// The questions for keys again to a seller, unchecked: at most
    /// [`MOST_AGAIN`], from the order after `from` on and round to it. With
    /// another beginning each time none waits for ever behind the others.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn agains(
        &self,
        seller: &Account,
        from: [u8; 32],
    ) -> Result<Vec<Again>, MarketError> {
        let max = MAX_AGAIN.saturating_add(4).saturating_mul(AGAINS);
        let mut out: Vec<Again> = Vec::new();
        let (mut after, mut round) = (Some(from), false);
        loop {
            let mut ask = [&[ASK_AGAIN], seller.as_slice()].concat();
            ask.extend(after.iter().flatten());
            let page = items(&self.ask(&ask, None, max).await?.unwrap_or_default())?;
            let (n, was) = (page.len(), after);
            for bytes in page {
                // One that does not fit costs itself alone.
                let one = Again::from_bytes(&bytes).ok();
                let one = one.filter(|a| a.seller == *seller && Some(a.order) > after);
                let Some(one) = one else { continue };
                if round && one.order > from {
                    return Ok(out);
                }
                after = Some(one.order);
                out.push(one);
            }
            if out.len() >= MOST_AGAIN {
                return Ok(out);
            }
            if n < AGAINS || after == was {
                if round {
                    return Ok(out);
                }
                (after, round) = (None, true);
            }
        }
    }
}

// ------------------------------------------------------------ copying

/// Brings a catalog up to date with a host: the guards' notes first, then
/// every shelf that is newer there. Each one is checked against the ledger
/// here; what does not hold is left out. Answers how many shelves changed.
///
/// # Errors
/// The host stopped answering, or the ledger cannot be asked. What was
/// taken before stays, so the next copy goes on from there.
///
/// `skip`: sellers to leave out (the phone's own person, whose list is not
/// simply replaced: [`crate::phone::Phone::sync_own`]).
pub async fn copy_all<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    ledger: &Ledger,
    photos: bool,
    max_sellers: Option<usize>,
    skip: impl Fn(&Account) -> bool,
) -> Result<usize, MarketError> {
    if !catalog.rules().open {
        return Err(Fault::Closed.into());
    }
    let end = ledger.now().saturating_add(COPY_SECS);
    copy_notices(from, catalog, ledger, end).await?;
    copy_struck(from, catalog, ledger, end).await?;
    let mut changed: usize = 0;
    let mut after: Option<Account> = None;
    loop {
        let page = from.heads(after).await?;
        if page.windows(2).any(|w| matches!(w, [a, b] if a.0 >= b.0))
            || page.first().is_some_and(|(a, _)| Some(*a) <= after)
        {
            return Err(Fault::Malformed("heads").into());
        }
        let mut rest = page.as_slice();
        while !rest.is_empty() {
            if ledger.now() > end {
                return Ok(changed);
            }
            let (mut theirs, mut wanted) = (Vec::new(), Vec::new());
            let mut sellers = catalog.sellers().len();
            // Not more than there is room for: a shelf that turns out bad
            // takes no good one's place.
            let room = max_sellers.map_or(SHELVES_AT_ONCE, |m| m.saturating_sub(sellers));
            let many = room.clamp(1, SHELVES_AT_ONCE).min(rest.len());
            let (some, more) = rest.split_at(many);
            rest = more;
            for (account, head) in some.iter().filter(|(a, _)| !skip(a)) {
                let held = catalog.head(account);
                let holds = catalog.holds(account);
                if !holds && max_sellers.is_some_and(|m| sellers >= m) {
                    continue;
                }
                theirs.push(account);
                if held.is_none_or(|h| h < *head || (h == *head && !holds)) {
                    wanted.push(account);
                    sellers = sellers.saturating_add(usize::from(!holds));
                }
            }
            let copies = wanted.iter().map(|a| copy_shelf(from, catalog, ledger, a));
            let copied = n0_future::join_all(copies).await;
            let mut broken = None;
            for (account, copy) in wanted.iter().zip(copied) {
                match copy {
                    Ok(()) => changed = changed.saturating_add(1),
                    Err(e @ (MarketError::Fault(Fault::NotNow) | MarketError::Net(_))) => {
                        broken = broken.or(Some(e));
                    }
                    // One bad shelf does not keep the others away.
                    Err(e) => tracing::debug!("shelf of {} left: {e}", hex(*account)),
                }
            }
            if let Some(e) = broken {
                return Err(e);
            }
            if photos {
                for account in theirs {
                    copy_photos(from, catalog, account).await?;
                }
            }
        }
        after = page.last().map(|(a, _)| *a);
        if page.len() < PAGE {
            return Ok(changed);
        }
    }
}

/// Takes one seller's shelf from a host, if it holds and is not older.
///
/// # Errors
/// The host has none, or it does not hold.
pub async fn copy_shelf<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    ledger: &Ledger,
    account: &Account,
) -> Result<(), MarketError> {
    let rules = catalog.rules();
    if !rules.open {
        return Err(Fault::Closed.into());
    }
    let signed = from.shelf(account, rules).await?.ok_or(Fault::Gone)?;
    if catalog.head(account) > Some(signed.head()?) {
        return Err(Fault::Outdated.into());
    }
    let (offers, seller) = checked_offers(from, catalog, ledger, &signed).await?;
    let new = !offers.is_empty();
    catalog.put(signed, &offers, false, &seller, ledger.now())?;
    if new {
        obey(catalog, ledger, Some(account)).await;
    }
    Ok(())
}

/// Checks a shelf that came from a host against clock, rules and ledger, and
/// fetches the offers on it that are not held; those the registry refuses
/// are left out. Answers who sells, too.
pub(crate) async fn checked_offers<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    ledger: &Ledger,
    signed: &SignedShelf,
) -> Result<(BTreeMap<Hash, Vec<u8>>, Seller), MarketError> {
    let account = &signed.shelf.account;
    signed.shelf.check(catalog.rules(), ledger.now())?;
    let seller = ledger
        .shelf(signed, catalog.rules(), catalog.audience())
        .await?;
    let mut offers = from.offers(account, &catalog.missing(signed)).await?;
    // A digital work that is not in the registry is left out; a thing that
    // carries the id of one too.
    let (mut refused, mut read) = (Vec::new(), Vec::new());
    for (hash, bytes) in &offers {
        match Offer::from_bytes(bytes) {
            Ok(offer) => read.push((*hash, offer)),
            Err(_) => refused.push(*hash),
        }
    }
    for some in read.chunks(CHECKS_AT_ONCE) {
        let asked = some.iter().map(|(_, offer)| ledger.work(offer, &seller));
        for ((hash, _), said) in some.iter().zip(n0_future::join_all(asked).await) {
            match said {
                Ok(()) => {}
                // Something outside the corner without an ID: no part of the list.
                Err(e @ (Fault::NotNow | Fault::MayNotSell)) => return Err(e.into()),
                Err(_) => refused.push(*hash),
            }
        }
    }
    offers.retain(|h, _| !refused.contains(h));
    Ok((offers, seller))
}

/// Takes the guards' notes from a host, page by page. A host that sends a
/// whole page without one that counts is not asked for more.
async fn copy_notices<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    ledger: &Ledger,
    end: u64,
) -> Result<(), MarketError> {
    let mut after = None;
    loop {
        let page = from.notices(after).await?;
        let mut counts = false;
        for notice in &page {
            // A guard of another version of the rules is none of ours.
            counts |= catalog.note(*notice, ledger.now()).is_ok();
        }
        after = page.last().map(|n| (n.account, n.offer));
        if page.len() < PAGE || !counts || ledger.now() > end {
            return Ok(());
        }
    }
}

/// Asks the ledger which offers held here those who decide took down, of one
/// seller or of all. What cannot be asked just now is asked the next time.
pub(crate) async fn obey<K: Keep>(catalog: &Catalog<K>, ledger: &Ledger, seller: Option<&Account>) {
    strike(catalog, ledger, &catalog.standing(seller)).await;
}

async fn strike<K: Keep>(catalog: &Catalog<K>, ledger: &Ledger, offers: &[(Account, Hash)]) {
    for some in offers.chunks(CHECKS_AT_ONCE) {
        let asked = some.iter().map(|(_, hash)| ledger.struck(hash));
        for ((seller, hash), said) in some.iter().zip(n0_future::join_all(asked).await) {
            if said == Ok(true) {
                if let Err(e) = catalog.strike(seller, hash) {
                    tracing::warn!("a decision about an offer was not noted: {e}");
                }
            }
        }
    }
}

/// Hears from a host which offers were taken down since they were copied,
/// and asks the ledger about those held here: the host's word alone takes
/// nothing down.
async fn copy_struck<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    ledger: &Ledger,
    end: u64,
) -> Result<(), MarketError> {
    let held: BTreeSet<_> = catalog.standing(None).into_iter().collect();
    let mut after = None;
    while !held.is_empty() && ledger.now() <= end {
        let page = match from.struck(after).await {
            // A host that does not know the question yet.
            Err(MarketError::Fault(_)) => return Ok(()),
            page => page?,
        };
        let mine: Vec<_> = page.iter().filter(|o| held.contains(*o)).copied().collect();
        strike(catalog, ledger, &mine).await;
        after = page.last().copied();
        if page.len() < PAGE {
            break;
        }
    }
    Ok(())
}

async fn copy_photos<C: Connection, K: Keep>(
    from: &Asking<C>,
    catalog: &Catalog<K>,
    account: &Account,
) -> Result<(), MarketError> {
    for Photo { sha256, .. } in catalog.missing_photos(account) {
        match from.photo(&sha256, catalog.rules()).await {
            Ok(Some(bytes)) => {
                if let Err(e) = catalog.put_photo(&sha256, &bytes) {
                    tracing::warn!("a photo was not kept: {e}");
                }
            }
            Ok(None) | Err(MarketError::Fault(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
