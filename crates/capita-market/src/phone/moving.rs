// SPDX-License-Identifier: AGPL-3.0-only
//! Purchases on another phone of the same person (ADR 0188). What opens a
//! purchase, its secret, is only on the phone that bought. Two ways lead
//! from there to another one:
//!
//! - the old phone is at hand: it hands its purchases over ([`Bag`]), sealed
//!   to the new one, after the ledger said that the same person asks;
//! - it is gone: the new phone asks the sellers' phones for the keys again
//!   ([`crate::word::Again`]). A seller's phone answers by itself, with what
//!   that person has paid for and nothing else, as long as the ledger
//!   remembers the sale.
//!
//! Listening tickets stay where they were bought: with two phones their
//! hours would run twice.

use std::collections::BTreeMap;

use capita_chat::seal::{seed, BoxKey, Letter, LetterKind};
use capita_chat_net::content::hex;
use capita_chat_net::Transport;
use capita_core::escrow::Stage;
use capita_keys::encoding::blake2_256;
use capita_keys::types::{DeviceKey, Proof};

use super::library::{answers_name, opened_name, ANSWERS, BETWEEN};
use super::{bought_name, Bought, Payment, PerHost, Phone};
use crate::bytes::{put_long, Reader};
use crate::catalog::Keep;
use crate::net::{Asking, MarketError};
use crate::order::{keys_of, keys_text, offer_of, offer_text, About, Reply, Secret, WorkKey};
use crate::word::{Again, Says, Word};
use crate::{Account, Fault};

/// The kind of the sealed letter a bag is ([`LetterKind`]).
const BAG_LETTER: u8 = 66;
const VERSION: u8 = 1;
/// The largest bag, sealed. It is carried in pieces of a few KiB; a purchase
/// takes two or three.
pub const MAX_BAG: usize = 6 * 1024 * 1024;
/// Questions about one order a seller's phone tries, the newest first: a host
/// may add false ones.
const TRIED: usize = 8;
/// Questions answered in one go: what was answered is only safe once the call
/// is over, for the app writes its store down then.
pub const AT_ONCE: usize = 5;
/// Answered questions a seller's phone remembers.
const REMEMBERED: usize = 5_000;
/// How far ahead of this phone's clock a question may be (seconds).
const AHEAD_SECS: u64 = 600;
/// What the app itself puts in (titles, places where somebody stopped).
const MAX_BESIDE: usize = 1024 * 1024;

/// A hand-over the new phone waits for.
#[derive(Debug)]
pub struct Bring {
    open: BoxKey,
    /// The question, as it was given to the old phone.
    pub word: Word,
}

/// What the old phone gives.
#[derive(Debug)]
pub struct Bag {
    /// The purchases, sealed to the new phone.
    pub sealed: Vec<u8>,
    /// What is to be signed beside it.
    pub word: Word,
    /// Purchases in it.
    pub count: usize,
    /// Purchases that had no room, the oldest ones.
    pub left: usize,
}

/// A purchase that came from the other phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Came {
    /// The order.
    pub order: [u8; 32],
    /// [`Bought::at`].
    pub at: u64,
    /// This phone did not have it.
    pub new: bool,
}

/// The name of a hand-over in a word.
fn named(name: &str) -> [u8; 32] {
    blake2_256(&[b"capita/market-hand-over/v1", name.as_bytes()].concat())
}

/// What the word of a bag is about.
fn bag_mark(name: &str, sealed: &[u8]) -> [u8; 32] {
    blake2_256(&[&named(name)[..], &blake2_256(sealed)].concat())
}

/// This phone's own question to sellers: its secret, then its word.
fn asked_name(me: &Account) -> String {
    format!("x-{}", hex(me))
}
/// The questions this seller's phone has answered.
fn said_name(me: &Account) -> String {
    format!("y-{}", hex(me))
}

impl<T: Transport, K: Keep> Phone<T, K> {
    fn word(&self, says: Says, me: &Account, signer: DeviceKey, box_key: [u8; 32]) -> Word {
        Word {
            says,
            account: *me,
            signer,
            at: self.ledger.now(),
            box_key,
            about: [0; 32],
            proof: None,
        }
    }

    // ------------------------------------------------- the old phone at hand

    /// The new phone's question to the old one, over the hand-over `name`:
    /// to be signed ([`Word::challenge`]) before it is given away.
    ///
    /// # Errors
    /// There is no randomness.
    pub fn bring(&self, me: &Account, signer: DeviceKey, name: &str) -> Result<Bring, Fault> {
        let open = BoxKey::generate()?;
        let mut word = self.word(Says::Bring, me, signer, open.public());
        word.about = named(name);
        Ok(Bring { open, word })
    }

    /// Packs these purchases for the phone that asks, once the ledger says
    /// that it is the same person's: [`Bag::word`] is to be signed and given
    /// beside it. `beside`: what the app adds. The newest go first; tickets
    /// stay.
    ///
    /// # Errors
    /// Another hand-over, another person ([`Fault::OtherPurchase`]
    /// „person"), a word that does not hold; none of these is here
    /// ([`Fault::Gone`]).
    pub async fn give(
        &self,
        me: &Account,
        signer: DeviceKey,
        name: &str,
        asked: &Word,
        orders: &[[u8; 32]],
        beside: &[u8],
    ) -> Result<Bag, Fault> {
        if asked.says != Says::Bring || asked.about != named(name) {
            return Err(Fault::Malformed("word"));
        }
        self.ledger.says(asked, me, self.catalog.audience()).await?;
        if beside.len() > MAX_BESIDE {
            return Err(Fault::TooMuch);
        }
        let mut plain = vec![VERSION];
        put_long(&mut plain, beside, "beside")?;
        let mut all = self.bought();
        all.retain(|b| orders.contains(&b.payment.order) && !b.offer.is_ticket());
        let mut count: usize = 0;
        for b in &all {
            let one = self.packed(b)?;
            if plain.len().saturating_add(one.len()) > MAX_BAG.saturating_sub(1024) {
                break;
            }
            put_long(&mut plain, &one, "purchase")?;
            count = count.saturating_add(1);
        }
        if count == 0 {
            return Err(Fault::Gone);
        }
        let letter = Letter::new(LetterKind::Other(BAG_LETTER), plain);
        let sealed = letter.seal(&asked.box_key)?;
        let mut word = self.word(Says::Give, me, signer, asked.box_key);
        word.about = bag_mark(name, &sealed);
        Ok(Bag {
            sealed,
            word,
            count,
            left: all.len().saturating_sub(count),
        })
    }

    /// A purchase with the keys that came for it.
    fn packed(&self, b: &Bought) -> Result<Vec<u8>, Fault> {
        let order = &b.payment.order;
        let mut out = Vec::new();
        put_long(&mut out, &b.to_bytes()?, "purchase")?;
        let answers = self.keep.get(&answers_name(order)).unwrap_or_default();
        put_long(&mut out, &answers, "keys")?;
        for item in b.offer.works() {
            let key = self.keep.get(&opened_name(order, &item));
            put_long(&mut out, &key.unwrap_or_default(), "key")?;
        }
        Ok(out)
    }

    /// Takes in what the old phone gave to the question `mine`: purchases
    /// of this person, with their keys. What this phone has already it keeps
    /// as it is, and adds the keys. Answers them, and what the old phone's
    /// app put beside.
    ///
    /// # Errors
    /// Not the answer to this question, changed on its way, from somebody
    /// else, the ledger is not there: nothing is kept. Or there is no room;
    /// then it may be taken once more, and what is here already stays.
    pub async fn take_bag(
        &self,
        me: &Account,
        name: &str,
        mine: &Bring,
        word: &Word,
        sealed: &[u8],
    ) -> Result<(Vec<Came>, Vec<u8>), Fault> {
        if sealed.len() > MAX_BAG {
            return Err(Fault::TooMuch);
        }
        if word.says != Says::Give
            || word.box_key != mine.word.box_key
            || word.about != bag_mark(name, sealed)
        {
            return Err(Fault::Malformed("word"));
        }
        self.ledger.says(word, me, self.catalog.audience()).await?;
        let letter = mine.open.open(sealed)?;
        if letter.kind != LetterKind::Other(BAG_LETTER) {
            return Err(Fault::Malformed("bag"));
        }
        let mut r = Reader::new(&letter.body);
        if r.u8("bag version")? != VERSION {
            return Err(Fault::Malformed("bag version"));
        }
        let beside = r.long("beside")?.to_vec();
        let mut all = Vec::new();
        // The accounts these purchases were paid from, and whether each is
        // this person's.
        let mut own: BTreeMap<Account, bool> = BTreeMap::new();
        while r.remaining() > 0 {
            let Ok(one) = Packed::read(r.long("purchase")?) else {
                continue;
            };
            let buyer = one.bought.buyer;
            if let std::collections::btree_map::Entry::Vacant(e) = own.entry(buyer) {
                e.insert(self.ledger.same_person(me, &buyer).await?);
            }
            if own.get(&buyer) == Some(&true) {
                all.push(one);
            }
        }
        // Not before everything is clear.
        let mut came = Vec::new();
        for one in all {
            came.extend(self.unpack(one)?);
        }
        Ok((came, beside))
    }

    /// Keeps one; `None`: this phone has another purchase of that number.
    fn unpack(&self, one: Packed) -> Result<Option<Came>, Fault> {
        let Packed {
            bought,
            answers,
            keys,
        } = one;
        let order = bought.payment.order;
        let (new, at) = match self.one_bought(&order) {
            Ok(here) if here.payment != bought.payment || here.buyer != bought.buyer => {
                return Ok(None)
            }
            // The secret may be another one: this phone may have asked the
            // seller before the old phone turned up. A key more does no harm.
            Ok(here) => (false, here.at),
            Err(_) => (true, bought.at),
        };
        let put = |name: &str, bytes: &[u8]| {
            let kept = self.keep.put(name, bytes);
            kept.map_err(|_| Fault::NotNow)
        };
        if new {
            put(&bought_name(&order), &bought.to_bytes()?)?;
        }
        let mut all = self.kept_answers(&order);
        for text in answers {
            if keys_of(&bought.offer, &text).is_ok() && !all.contains(&text) {
                all.push(text);
            }
        }
        all.truncate(ANSWERS);
        if !all.is_empty() {
            put(&answers_name(&order), all.join(BETWEEN).as_bytes())?;
        }
        for (item, key) in keys {
            let name = opened_name(&order, &item);
            if !self.keep.has(&name) {
                put(&name, key.text().as_bytes())?;
            }
        }
        Ok(Some(Came { order, at, new }))
    }

    // ------------------------------------------------- the old phone is gone

    /// The question to all sellers, to be signed; it stands for every
    /// purchase of this person, so it is signed once.
    ///
    /// # Errors
    /// There is no randomness.
    pub fn ask_again(&self, me: &Account, signer: DeviceKey) -> Result<(Secret, Word), Fault> {
        let secret = Secret(seed()?);
        let word = self.word(Says::Again, me, signer, secret.answers()?.public());
        Ok((secret, word))
    }

    /// Keeps the signed question, until the next one.
    ///
    /// # Errors
    /// It does not hold on the ledger, or cannot be kept.
    pub async fn asked_again(
        &self,
        me: &Account,
        secret: &Secret,
        mut word: Word,
        proof: Proof,
    ) -> Result<(), Fault> {
        word.proof = Some(proof);
        self.ledger.says(&word, me, self.catalog.audience()).await?;
        let kept = [&secret.0[..], &word.to_bytes()?].concat();
        let kept = self.keep.put(&asked_name(me), &kept);
        kept.map_err(|_| Fault::NotNow)
    }

    fn question(&self, me: &Account) -> Option<(Secret, Word)> {
        let kept = self.keep.get(&asked_name(me))?;
        let (secret, word) = kept.split_first_chunk::<32>()?;
        Some((Secret(*secret), Word::from_bytes(word, Says::Again).ok()?))
    }

    /// Gives the question about one purchase to the hosts. May be repeated.
    ///
    /// # Errors
    /// Nothing was signed yet ([`Fault::Gone`]).
    pub async fn put_again(
        &self,
        me: &Account,
        seller: &Account,
        order: &[u8; 32],
    ) -> Result<PerHost<()>, Fault> {
        let (_, word) = self.question(me).ok_or(Fault::Gone)?;
        let again = Again {
            seller: *seller,
            order: *order,
            word,
        };
        let again = again.to_bytes()?;
        let mut out = Vec::new();
        for host in &self.hosts {
            let done = async {
                let to = Asking::from(&self.transport, host).await?;
                let done = to.put_again(&again).await;
                to.close();
                done
            };
            out.push((host.key, done.await));
        }
        Ok(out)
    }

    /// Looks whether the seller's phone has answered the question about a
    /// purchase; if so, the purchase is on this phone from now on, and
    /// [`Phone::take_keys`] finds its keys. Answers when it was bought;
    /// `None`: not answered yet.
    ///
    /// # Errors
    /// Not asked ([`Fault::Gone`]), not on the ledger (any more), given back,
    /// not this person's.
    pub async fn take_again(
        &self,
        me: &Account,
        seller: &Account,
        order: &[u8; 32],
    ) -> Result<Option<u64>, Fault> {
        if let Ok(here) = self.one_bought(order) {
            return Ok(Some(here.at));
        }
        let (secret, _) = self.question(me).ok_or(Fault::Gone)?;
        let sale = self.ledger.purchase(seller, order).await?;
        let (_, sale) = sale.ok_or(Fault::NotBought)?;
        if sale.stage == Stage::Refunded {
            return Err(Fault::OtherPurchase("stage"));
        }
        if !self.ledger.same_person(me, &sale.buyer.0).await? {
            return Err(Fault::OtherPurchase("person"));
        }
        let desks = self.catalog.desks(seller);
        let replies = self.replies(seller, order, &desks, &secret).await;
        for reply in replies.iter().rev().filter(|r| r.about == About::Offer) {
            let Ok(offer) = offer_of(&reply.text) else {
                continue;
            };
            // What the ledger says was bought, whatever the seller writes.
            let fits = offer.id == sale.item
                && !offer.is_ticket()
                && offer.check_form(self.catalog.rules()).is_ok()
                && self.ledger.is_as_registered(&offer).await?;
            if !fits {
                continue;
            }
            let bought = Bought {
                secret,
                buyer: sale.buyer.0,
                payment: Payment {
                    seller: *seller,
                    item: sale.item,
                    order: *order,
                    amount: sale.amount.cents(),
                    delivery: sale.delivery,
                },
                at: sale.bought.secs(),
                offer,
                desks,
                // The first phone's, which gave it to the hosts.
                letter: Vec::new(),
            };
            let kept = self.keep.put(&bought_name(order), &bought.to_bytes()?);
            kept.map_err(|_| Fault::NotNow)?;
            return Ok(Some(bought.at));
        }
        Ok(None)
    }

    /// The seller's side: answers buyers who ask for a key again, each
    /// question once, [`AT_ONCE`] in one go. Answers how many were answered
    /// now; if so many, there may be more. What cannot be
    /// answered yet (not sent, the ledger is not there, the key is on
    /// another phone) is looked at again the next time.
    ///
    /// # Errors
    /// It could not be kept which ones were answered.
    pub async fn answer_again(&self, me: &Account) -> Result<usize, Fault> {
        let mut asked: BTreeMap<[u8; 32], Vec<Again>> = BTreeMap::new();
        let latest = self.ledger.now().saturating_add(AHEAD_SECS);
        let begin = seed()?;
        for host in &self.hosts {
            let Ok(from) = Asking::from(&self.transport, host).await else {
                continue;
            };
            for a in from.agains(me, begin).await.unwrap_or_default() {
                let those = asked.entry(a.order).or_default();
                if a.word.at <= latest && !those.contains(&a) {
                    those.push(a);
                }
            }
            from.close();
        }
        let was = self.keep.get(&said_name(me)).unwrap_or_default();
        let mut said: Vec<[u8; 64]> = was.as_chunks::<64>().0.to_vec();
        let mut done: usize = 0;
        for (order, mut those) in asked {
            // No host has checked them for this phone: the newest that holds.
            if done >= AT_ONCE {
                break;
            }
            those.sort_by_key(|a| core::cmp::Reverse(a.word.at));
            for again in those.into_iter().take(TRIED) {
                let digest = blake2_256(&again.to_bytes()?);
                let mut mark = [0; 64];
                for (m, b) in mark.iter_mut().zip(order.iter().chain(&digest)) {
                    *m = *b;
                }
                if said.contains(&mark) {
                    break;
                }
                if self.answer_one(me, &again).await.is_err() {
                    continue;
                }
                done = done.saturating_add(1);
                // At once: an app may be closed at any moment, and a host
                // keeps only so many answers.
                said.push(mark);
                let old = said.len().saturating_sub(REMEMBERED);
                said.drain(..old);
                let kept = self.keep.put(&said_name(me), &said.concat());
                kept.map_err(|_| Fault::NotNow)?;
                break;
            }
        }
        Ok(done)
    }

    /// Sends what was bought and its keys to a phone of the buyer that has
    /// neither.
    async fn answer_one(&self, me: &Account, again: &Again) -> Result<(), MarketError> {
        let order = &again.order;
        let sale = self.ledger.purchase(me, order).await?;
        let (_, sale) = sale.ok_or(Fault::NotBought)?;
        // As with the first answer: a key cannot be taken back.
        if matches!(sale.stage, Stage::Waiting | Stage::Refunded) {
            return Err(Fault::OtherPurchase("stage").into());
        }
        let audience = self.catalog.audience();
        // No host's word counts for who asks.
        self.ledger
            .says(&again.word, &sale.buyer.0, audience)
            .await?;
        let ordered = self.ordered(me, order).await?;
        ordered.fits?;
        let offer = ordered.offer.ok_or(Fault::Gone)?;
        if offer.is_ticket() {
            return Err(Fault::Ticket("stays").into());
        }
        let keys = self.keys_for(me, &offer)?;
        let at = self.ledger.now();
        for (about, text) in [
            (About::Key, keys_text(&keys)),
            (About::Offer, offer_text(&offer)?),
        ] {
            let reply = Reply { about, at, text };
            let hosts = self.tell(me, order, &again.word.box_key, &reply).await?;
            if let Some(last) = hosts.into_iter().map(|(_, r)| r).reduce(|a, b| a.or(b)) {
                last?;
            }
        }
        Ok(())
    }
}

/// A purchase as it came in a bag.
struct Packed {
    bought: Bought,
    answers: Vec<String>,
    keys: Vec<([u8; 32], WorkKey)>,
}

impl Packed {
    fn read(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        let bought = Bought::from_bytes(r.long("purchase")?)?;
        if bought.offer.id != bought.payment.item || bought.offer.is_ticket() {
            return Err(Fault::OtherPurchase("item"));
        }
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).map_err(|_| Fault::Malformed("keys"));
        let answers = text(r.long("keys")?)?;
        let mut keys = Vec::new();
        for item in bought.offer.works() {
            let key = text(r.long("key")?)?;
            if !key.is_empty() {
                keys.push((item, WorkKey::read(&key)?));
            }
        }
        r.end("purchase")?;
        let answers = answers.split(BETWEEN).filter(|t| !t.is_empty());
        Ok(Self {
            answers: answers.map(str::to_owned).collect(),
            bought,
            keys,
        })
    }
}
