// SPDX-License-Identifier: AGPL-3.0-only
//! What buyer and seller tell each other about one purchase.
//!
//! The ledger shows who paid whom, how much, and 32 bytes of the item and
//! of the order – never what was bought or where it goes. That is in the
//! [`Slip`], which travels sealed to the seller.
//!
//! The two are bound: the 32 bytes of the order **are** the digest of the
//! slip (with a salt), of a key made for this one purchase, and of the
//! seller. So the seller knows that this letter belongs to this payment,
//! nobody else can write one, and a host that keeps letters can ask the
//! ledger whether the order was paid without learning what is in it – no
//! payment, no letter, no spam.
//!
//! One secret of 32 bytes makes all of it; the phone keeps it **before** it
//! pays.

use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat_net::content::{hex, unhex};
use capita_chat_net::files::locked::FileKey;
use capita_chat_net::files::store::{good_piece, FileStore};
use capita_core::escrow::{Delivery, Purchase};
use capita_keys::encoding::blake2_256;
use capita_keys::types::Audience;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::bytes::{flag, put_long, put_text, text_of, u64_of, Reader};
use crate::offer::{FileRef, Kind, Offer, Ways, MAX_PARTS};
use crate::rules::MarketRules;
use crate::shelf::{Desk, MAX_DESKS};
use crate::{Account, Fault, Hash};

/// The order of a purchase that takes a ticket's price off: apart from
/// [`ORDER_TAG`], so that neither can be passed for the other.
const KEPT_TAG: &[u8] = b"capita/market-order/kept/v1";
const ORDER_TAG: &[u8] = b"capita/market-order/v1";
const COMMIT_TAG: &[u8] = b"capita/market-slip/v1";
const LETTER_TAG: &[u8] = b"capita/market-order-letter/v1";
const ANSWER_TAG: &[u8] = b"capita/market-answer/v1";
const VERSION: u8 = 1;
/// Of slips and order letters; 2 since tickets.
const ORDER_VERSION: u8 = 2;
/// The longest address and the longest note (characters).
pub const MAX_NOTE: usize = 1_000;
/// The longest answer of a seller (characters).
pub const MAX_ANSWER: usize = 2_000;
/// The longest text of keys: name, size (ten digits) and key of a full
/// package, a line each.
const MAX_KEYS: usize = MAX_PARTS * (64 + 1 + 10 + 1 + 64 + 1);
/// The largest sealed letter to one desk.
const MAX_SEALED: usize = 12 * 1024;
/// The largest order letter as bytes.
pub const MAX_LETTER: usize = 256 + MAX_DESKS * (MAX_SEALED + 4);
/// The largest answer as bytes.
pub const MAX_ANSWER_BYTES: usize = 256 + MAX_SEALED;
/// The kinds of a sealed letter ([`LetterKind`]) the market uses.
const SLIP_LETTER: u8 = 64;
const ANSWER_LETTER: u8 = 65;

fn tagged(tag: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = tag.to_vec();
    for p in parts {
        m.extend_from_slice(p);
    }
    blake2_256(&m)
}

/// What the buyer orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slip {
    /// The version of the offer the buyer saw.
    pub offer: Hash,
    /// [`Offer::id`]: the item on the ledger.
    pub item: [u8; 32],
    /// The account that pays.
    pub buyer: Account,
    /// What is paid, in cents: price, and the effort fee if it is sent.
    pub amount: u64,
    /// How it is delivered.
    pub delivery: Delivery,
    /// Where to; empty unless it is sent.
    pub address: String,
    /// Anything else the seller should know.
    pub note: String,
    /// The seller's answers are sealed to this key.
    pub answer_box: [u8; 32],
    /// The key of the one purchase that may take this one's price off, if
    /// this one buys a listening ticket ([`Secret::kept`]).
    pub keep: [u8; 32],
    /// The order of the ticket whose price is taken off here.
    pub ticket: Option<[u8; 32]>,
}

/// What is left to pay after a ticket's price came off: at least one cent,
/// the ledger takes no purchase for nothing.
#[must_use]
pub fn less(amount: u64, off: u64) -> u64 {
    amount.saturating_sub(off).max(1)
}

/// What a purchase costs in Capita (rule 7: posting it is paid on top).
///
/// # Errors
/// The offer is not delivered this way; it is given away, not sold.
pub fn amount(offer: &Offer, delivery: Delivery, rules: &MarketRules) -> Result<u64, Fault> {
    if offer.gift {
        return Err(Fault::Field("gift"));
    }
    let Ways {
        online,
        pick_up,
        post,
    } = &offer.ways;
    let (there, fee) = match delivery {
        Delivery::Digital => (*online, 0),
        Delivery::PickUp => (*pick_up, 0),
        Delivery::Shipping => (!post.is_empty(), rules.effort_fee),
    };
    if !there {
        return Err(Fault::Field("delivery"));
    }
    offer.price.checked_add(fee).ok_or(Fault::Field("price"))
}

impl Slip {
    fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let long = |s: &str| s.chars().count() > MAX_NOTE;
        if long(&self.address) || long(&self.note) {
            return Err(Fault::Field("note"));
        }
        if (self.delivery == Delivery::Shipping) == self.address.trim().is_empty() {
            return Err(Fault::Field("address"));
        }
        let mut out = vec![ORDER_VERSION];
        out.extend_from_slice(&self.offer);
        out.extend_from_slice(&self.item);
        out.extend_from_slice(&self.buyer);
        out.extend_from_slice(&self.amount.to_le_bytes());
        out.push(match self.delivery {
            Delivery::Digital => 0,
            Delivery::PickUp => 1,
            Delivery::Shipping => 2,
        });
        put_text(&mut out, &self.address, "address")?;
        put_text(&mut out, &self.note, "note")?;
        out.extend_from_slice(&self.answer_box);
        out.extend_from_slice(&self.keep);
        out.push(u8::from(self.ticket.is_some()));
        out.extend_from_slice(self.ticket.as_ref().map_or(&[], |t| t.as_slice()));
        Ok(out)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        if r.u8("slip version")? != ORDER_VERSION {
            return Err(Fault::Malformed("slip version"));
        }
        let slip = Self {
            offer: r.array("offer")?,
            item: r.array("item")?,
            buyer: r.array("buyer")?,
            amount: u64_of(&mut r, "amount")?,
            delivery: match r.u8("delivery")? {
                0 => Delivery::Digital,
                1 => Delivery::PickUp,
                2 => Delivery::Shipping,
                _ => return Err(Fault::Malformed("delivery")),
            },
            address: text_of(&mut r, "address")?,
            note: text_of(&mut r, "note")?,
            answer_box: r.array("answer box")?,
            keep: r.array("keep")?,
            ticket: match flag(&mut r, "ticket")? {
                true => Some(r.array("ticket")?),
                false => None,
            },
        };
        r.end("slip")?;
        Ok(slip)
    }

    /// Whether the purchase on the ledger is the one this slip describes,
    /// and the slip fits the offer it names. The seller's phone asks before
    /// anything is sent: the ledger knows no prices, so whoever pays one
    /// cent for a bicycle has a purchase, but not this order.
    ///
    /// `off`: what a listening ticket takes off the price, which the caller
    /// has made sure of ([`crate::phone::Phone::ordered`]).
    ///
    /// # Errors
    /// [`Fault::OtherPurchase`] with what differs.
    pub fn check(
        &self,
        sale: &Purchase,
        offer: Option<&Offer>,
        rules: &MarketRules,
        off: u64,
    ) -> Result<(), Fault> {
        let same = |ok: bool, what| {
            if ok {
                Ok(())
            } else {
                Err(Fault::OtherPurchase(what))
            }
        };
        // Somebody else paid under this order number: the buyer did not.
        same(sale.buyer.0 == self.buyer, "buyer")?;
        same(sale.item == self.item, "item")?;
        same(
            u128::from(self.amount) == sale.amount.cents().into(),
            "price",
        )?;
        same(sale.delivery == self.delivery, "delivery")?;
        let Some(offer) = offer else {
            return Err(Fault::Gone);
        };
        same(offer.id == self.item, "item")?;
        // Of a file not more either: what it was delivered for counts as its
        // price on the ledger (`Works.sent`), and no buyer sets that.
        same(
            amount(offer, self.delivery, rules).is_ok_and(|a| {
                let due = less(a, off);
                self.amount == due || (self.delivery != Delivery::Digital && self.amount > due)
            }),
            "price",
        )
    }
}

/// The buyer's secret of one purchase: 32 random bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub [u8; 32]);

impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Secret")
    }
}

impl Secret {
    /// Fresh random bytes.
    ///
    /// # Errors
    /// The random source failed.
    pub fn new() -> Result<Self, Fault> {
        Ok(Self(capita_chat::seal::seed()?))
    }

    fn key(&self) -> SigningKey {
        SigningKey::from_bytes(&tagged(b"capita/market-secret/key/v1", &[&self.0]))
    }

    fn salt(&self) -> [u8; 32] {
        tagged(b"capita/market-secret/salt/v1", &[&self.0])
    }

    /// The secret of the one purchase that takes the price of this one, a
    /// ticket, off. Made of the ticket's, so there is only one, and its key
    /// is bound to the ticket by the slip ([`Slip::keep`]).
    #[must_use]
    pub fn kept(&self) -> Self {
        Self(tagged(b"capita/market-secret/kept/v1", &[&self.0]))
    }

    /// What the answers to a kept purchase are sealed to ([`Kept`]). Its key
    /// is always the same; if it is given back and another one made, the old
    /// answers must not open for the new one. `bought`: when the ledger took
    /// it.
    #[must_use]
    pub fn at(&self, bought: u64) -> Self {
        let bought = bought.to_le_bytes();
        Self(tagged(b"capita/market-secret/at/v1", &[&self.0, &bought]))
    }

    /// The key of the letter ([`OrderLetter::key`]).
    #[must_use]
    pub fn public(&self) -> [u8; 32] {
        self.key().verifying_key().to_bytes()
    }

    /// The box the seller's answers arrive in.
    ///
    /// # Errors
    /// The key could not be derived.
    pub fn answers(&self) -> Result<BoxKey, Fault> {
        let seed = tagged(b"capita/market-secret/box/v1", &[&self.0]);
        Ok(BoxKey::from_seed(seed)?)
    }
}

/// The number of the purchase that takes a ticket's price off. It depends
/// on nothing but the key the ticket names, so the ledger, which takes no
/// number of one seller twice, takes no second one: whichever phone of the
/// seller looks, and whatever the buyer's does. A purchase that was given
/// back frees its number, and the ticket counts again.
#[must_use]
pub fn kept_order(audience: &Audience, key: &[u8; 32]) -> [u8; 32] {
    tagged(KEPT_TAG, &[&audience.0, key])
}

/// To which purchase a letter under a [`kept_order`] belongs. Such a number is
/// used again after a refund, and says nothing about the slip: so the letter
/// says, signed, when the ledger took its purchase. No clock of a phone is
/// asked, and an old letter brought again is seen to be one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// When the ledger took the purchase (seconds since 1970-01-01); 0 until
    /// it did.
    pub bought: u64,
    /// The box the answers to this one arrive in ([`Secret::at`]), instead of
    /// the slip's.
    pub answer_box: [u8; 32],
}

/// The buyer's letter, as hosts keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderLetter {
    /// To whom.
    pub seller: Account,
    /// The key made for this purchase.
    pub key: [u8; 32],
    /// The digest of salt and slip.
    pub commit: [u8; 32],
    /// Of a purchase that takes a ticket's price off.
    pub kept: Option<Kept>,
    /// The slip, sealed to each desk of the seller.
    pub sealed: Vec<Vec<u8>>,
    /// The signature of `key` over everything.
    pub signature: [u8; 64],
}

impl OrderLetter {
    /// Writes the letter for a slip. The slip's `answer_box` has to be the
    /// secret's.
    ///
    /// # Errors
    /// A slip that does not hold, a seller without a desk.
    pub fn write(
        secret: &Secret,
        audience: &Audience,
        seller: Account,
        desks: &[Desk],
        slip: &Slip,
        kept: bool,
    ) -> Result<Self, Fault> {
        if desks.is_empty() || desks.len() > MAX_DESKS {
            return Err(Fault::Field("desks"));
        }
        let mut plain = secret.salt().to_vec();
        plain.extend_from_slice(&slip.to_bytes()?);
        let commit = tagged(COMMIT_TAG, &[&plain]);
        let letter = Letter::new(LetterKind::Other(SLIP_LETTER), plain);
        let sealed = desks
            .iter()
            .map(|d| letter.seal(&d.box_key))
            .collect::<Result<Vec<_>, _>>()?;
        let key = secret.key();
        let mut out = Self {
            seller,
            key: key.verifying_key().to_bytes(),
            commit,
            kept: kept.then(Kept::default),
            sealed,
            signature: [0; 64],
        };
        out.signature = key.sign(&out.signed(audience)?).to_bytes();
        Ok(out)
    }

    /// The letter of a kept purchase the ledger took at `bought`: signed
    /// anew. Any other letter stays as it is.
    ///
    /// # Errors
    /// The key of the answers could not be derived.
    pub fn taken(
        mut self,
        secret: &Secret,
        audience: &Audience,
        bought: u64,
    ) -> Result<Self, Fault> {
        if self.kept.is_some() {
            let answer_box = secret.at(bought).answers()?.public();
            self.kept = Some(Kept { bought, answer_box });
            self.signature = secret.key().sign(&self.signed(audience)?).to_bytes();
        }
        Ok(self)
    }

    /// Whether it is the letter of the purchase the ledger took at `bought`.
    #[must_use]
    pub fn is_of(&self, bought: u64) -> bool {
        self.kept.is_none_or(|k| k.bought == bought)
    }

    /// The 32 bytes the purchase carries on the ledger.
    #[must_use]
    pub fn order(&self, audience: &Audience) -> [u8; 32] {
        if self.kept.is_some() {
            return kept_order(audience, &self.key);
        }
        tagged(
            ORDER_TAG,
            &[&audience.0, &self.seller, &self.key, &self.commit],
        )
    }

    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![ORDER_VERSION];
        out.extend_from_slice(&self.seller);
        out.extend_from_slice(&self.key);
        out.extend_from_slice(&self.commit);
        out.push(u8::from(self.kept.is_some()));
        if let Some(k) = &self.kept {
            out.extend_from_slice(&k.bought.to_le_bytes());
            out.extend_from_slice(&k.answer_box);
        }
        out.push(u8::try_from(self.sealed.len()).map_err(|_| Fault::Field("desks"))?);
        for s in &self.sealed {
            put_long(&mut out, s, "sealed slip")?;
        }
        Ok(out)
    }

    fn signed(&self, audience: &Audience) -> Result<Vec<u8>, Fault> {
        let mut m = LETTER_TAG.to_vec();
        m.extend_from_slice(&audience.0);
        m.extend_from_slice(&self.body()?);
        Ok(m)
    }

    /// The letter as bytes.
    ///
    /// # Errors
    /// Too many desks.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads a letter and checks its signature.
    ///
    /// # Errors
    /// Bytes that are no letter, or were changed.
    pub fn from_bytes(bytes: &[u8], audience: &Audience) -> Result<Self, Fault> {
        if bytes.len() > MAX_LETTER {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("letter version")? != ORDER_VERSION {
            return Err(Fault::Malformed("letter version"));
        }
        let (seller, key, commit) = (r.array("seller")?, r.array("key")?, r.array("commit")?);
        let kept = match flag(&mut r, "kept")? {
            true => Some(Kept {
                bought: u64_of(&mut r, "kept")?,
                answer_box: r.array("answer box")?,
            }),
            false => None,
        };
        let count = r.u8("desks")?;
        if usize::from(count) > MAX_DESKS {
            return Err(Fault::Field("desks"));
        }
        let mut sealed = Vec::new();
        for _ in 0..count {
            sealed.push(r.long("sealed slip")?.to_vec());
        }
        let out = Self {
            seller,
            key,
            commit,
            kept,
            sealed,
            signature: r.array("signature")?,
        };
        r.end("letter")?;
        holds(&out.key, &out.signed(audience)?, &out.signature)?;
        Ok(out)
    }

    /// The slip, opened at one of the seller's desks.
    ///
    /// # Errors
    /// Not sealed to this desk, or not the slip that was paid for.
    pub fn open(&self, desk: &BoxKey) -> Result<Slip, Fault> {
        let plain = self
            .sealed
            .iter()
            .find_map(|s| desk.open(s).ok())
            .filter(|l| l.kind == LetterKind::Other(SLIP_LETTER))
            .ok_or(Fault::Malformed("sealed slip"))?
            .body;
        if tagged(COMMIT_TAG, &[&plain]) != self.commit {
            return Err(Fault::OtherPurchase("slip"));
        }
        Slip::from_bytes(plain.get(32..).unwrap_or_default())
    }
}

fn holds(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<(), Fault> {
    VerifyingKey::from_bytes(key)
        .and_then(|k| k.verify_strict(message, &Signature::from_bytes(signature)))
        .map_err(|_| Fault::BadSignature)
}

/// What a seller's answer is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// Words.
    Note,
    /// It is on its way: the number to follow it.
    Sent,
    /// Where the download is.
    Download,
    /// The key of the work that hosts keep locked: a [`WorkKey`]; for a
    /// package one of each work in it ([`keys_text`]).
    Key,
    /// What was bought, in short ([`offer_text`]), for a phone of the buyer
    /// that does not know it (ADR 0188). Written by the app, not by people.
    Offer,
}

/// What opens a bought work: the locked file and its key. The hosts of the
/// file never see it, so they cannot know who bought what, nor whether
/// somebody did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkKey {
    /// The locked file.
    pub file: FileRef,
    /// Its key.
    pub key: FileKey,
}

impl WorkKey {
    /// As it stands in a [`Reply`]: name, size and key.
    #[must_use]
    pub fn text(&self) -> String {
        let FileRef { id, bytes } = &self.file;
        format!("{} {bytes} {}", hex(id), hex(&self.key.0))
    }

    /// Opens the work this buyer paid for: a file of `store`, fetched
    /// whole, written to `out`. It counts only if this says so: then it is
    /// the very work the registry names.
    ///
    /// # Errors
    /// The key is of another file than the offer's, does not open it, or
    /// what comes out is another work; or a piece is missing.
    pub fn open<S: FileStore>(
        &self,
        offer: &Offer,
        store: &S,
        out: &mut impl std::io::Write,
    ) -> Result<(), Fault> {
        if offer.work != Some(self.file) {
            return Err(Fault::Field("work"));
        }
        self.open_work(&offer.id, store, out)
    }

    /// The same for the work `item`, also for one out of a package
    /// ([`keys_of`]).
    ///
    /// # Errors
    /// As [`WorkKey::open`].
    pub fn open_work<S: FileStore>(
        &self,
        item: &[u8; 32],
        store: &S,
        out: &mut impl std::io::Write,
    ) -> Result<(), Fault> {
        let missing = || Fault::Malformed("a piece is missing");
        let list = store.list(&self.file.id).ok_or_else(missing)?;
        let mut hash = Sha256::new();
        for index in 0..list.count() {
            let piece = good_piece(store, &self.file.id, &list, index).ok_or_else(missing)?;
            let open = self.key.open(index, &piece);
            let open = open.map_err(|_| Fault::Malformed("work key"))?;
            hash.update(&open);
            out.write_all(&open).map_err(|_| Fault::NotNow)?;
        }
        if <[u8; 32]>::from(hash.finalize()) != *item {
            return Err(Fault::Malformed("another work"));
        }
        Ok(())
    }

    /// Reads [`WorkKey::text`].
    ///
    /// # Errors
    /// Another text.
    pub fn read(text: &str) -> Result<Self, Fault> {
        let parts: Vec<&str> = text.split(' ').collect();
        let read = || {
            let [id, bytes, key] = parts.as_slice() else {
                return None;
            };
            Some(Self {
                file: FileRef {
                    id: unhex(id)?,
                    bytes: bytes.parse().ok()?,
                },
                key: FileKey(unhex(key)?),
            })
        };
        read()
            .filter(|k| k.text() == text)
            .ok_or(Fault::Malformed("work key"))
    }
}

/// The keys of one purchase as they stand in a [`Reply`], a line each.
#[must_use]
pub fn keys_text(keys: &[WorkKey]) -> String {
    let lines: Vec<String> = keys.iter().map(WorkKey::text).collect();
    lines.join("\n")
}

/// Reads [`keys_text`].
fn read_keys(text: &str) -> Result<Vec<WorkKey>, Fault> {
    if text.len() > MAX_KEYS {
        return Err(Fault::Field("text"));
    }
    text.split('\n').map(WorkKey::read).collect()
}

/// The keys a seller answered, each with the work it is for: a package has
/// them in the order of its parts.
///
/// # Errors
/// No keys, or not as many as works were bought.
pub fn keys_of(offer: &Offer, text: &str) -> Result<Vec<([u8; 32], WorkKey)>, Fault> {
    let (works, keys) = (offer.works(), read_keys(text)?);
    if works.len() != keys.len() {
        return Err(Fault::Malformed("work key"));
    }
    Ok(works.into_iter().zip(keys).collect())
}

/// The largest offer in an answer.
const MAX_BRIEF: usize = 5_000;
/// How much of its description comes along (characters).
const BRIEF_TEXT: usize = 200;

/// An offer in short, as it stands in a [`Reply`]: enough to know what was
/// bought and to open it.
///
/// # Errors
/// Longer than an answer may be.
pub fn offer_text(offer: &Offer) -> Result<String, Fault> {
    let mut brief = offer.clone();
    brief.text = brief.text.chars().take(BRIEF_TEXT).collect();
    brief.photos.truncate(1);
    let bytes = brief.to_bytes()?;
    if bytes.len() > MAX_BRIEF {
        return Err(Fault::TooMuch);
    }
    Ok(hex(&bytes))
}

/// Reads [`offer_text`].
///
/// # Errors
/// Another text.
pub fn offer_of(text: &str) -> Result<Offer, Fault> {
    let bad = || Fault::Malformed("offer");
    if text.len() > MAX_BRIEF.saturating_mul(2) || !text.is_ascii() {
        return Err(bad());
    }
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return Err(bad());
    };
    let one = |p: &[u8; 2]| unhex::<1>(core::str::from_utf8(p).ok()?).map(|[b]| b);
    let bytes: Option<Vec<u8>> = pairs.iter().map(one).collect();
    Offer::from_bytes(&bytes.ok_or_else(bad)?)
}

/// What a seller answers to an order.
#[derive(Clone, PartialEq, Eq)]
pub struct Reply {
    /// About what.
    pub about: About,
    /// When (seconds since 1970-01-01).
    pub at: u64,
    /// The words, the number or the address.
    pub text: String,
}

// The text may be a key.
impl core::fmt::Debug for Reply {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Reply")
            .field("about", &self.about)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// An answer, as hosts keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The seller.
    pub seller: Account,
    /// The order it answers.
    pub order: [u8; 32],
    /// [`Desk::answer_key`] of the desk that answers.
    pub key: [u8; 32],
    /// The reply, sealed to the buyer.
    pub sealed: Vec<u8>,
    /// The signature of `key` over everything.
    pub signature: [u8; 64],
}

impl Answer {
    /// Writes an answer to the buyer whose slip named `answer_box`.
    ///
    /// # Errors
    /// Too long.
    pub fn write(
        key: &SigningKey,
        audience: &Audience,
        seller: Account,
        order: [u8; 32],
        answer_box: &[u8; 32],
        reply: &Reply,
    ) -> Result<Self, Fault> {
        if reply.about == About::Key {
            read_keys(&reply.text)?;
        } else if reply.about == About::Offer {
            offer_of(&reply.text)?;
        } else if reply.text.chars().count() > MAX_ANSWER || reply.text.trim().is_empty() {
            return Err(Fault::Field("text"));
        }
        // The order inside too: no answer can be passed on to another one.
        let mut plain = order.to_vec();
        plain.push(match reply.about {
            About::Note => 0,
            About::Sent => 1,
            About::Download => 2,
            About::Key => 3,
            About::Offer => 4,
        });
        plain.extend_from_slice(&reply.at.to_le_bytes());
        put_text(&mut plain, &reply.text, "text")?;
        let mut out = Self {
            seller,
            order,
            key: key.verifying_key().to_bytes(),
            sealed: Letter::new(LetterKind::Other(ANSWER_LETTER), plain).seal(answer_box)?,
            signature: [0; 64],
        };
        out.signature = key.sign(&out.signed(audience)?).to_bytes();
        Ok(out)
    }

    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.seller);
        out.extend_from_slice(&self.order);
        out.extend_from_slice(&self.key);
        put_long(&mut out, &self.sealed, "sealed answer")?;
        Ok(out)
    }

    fn signed(&self, audience: &Audience) -> Result<Vec<u8>, Fault> {
        let mut m = ANSWER_TAG.to_vec();
        m.extend_from_slice(&audience.0);
        m.extend_from_slice(&self.body()?);
        Ok(m)
    }

    /// The answer as bytes.
    ///
    /// # Errors
    /// Longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads an answer and checks its signature. Whether the key is one of
    /// the seller's desks is asked with [`Answer::is_from`].
    ///
    /// # Errors
    /// Bytes that are no answer, or were changed.
    pub fn from_bytes(bytes: &[u8], audience: &Audience) -> Result<Self, Fault> {
        if bytes.len() > MAX_ANSWER_BYTES {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("answer version")? != VERSION {
            return Err(Fault::Malformed("answer version"));
        }
        let out = Self {
            seller: r.array("seller")?,
            order: r.array("order")?,
            key: r.array("key")?,
            sealed: r.long("sealed answer")?.to_vec(),
            signature: r.array("signature")?,
        };
        r.end("answer")?;
        holds(&out.key, &out.signed(audience)?, &out.signature)?;
        Ok(out)
    }

    /// Whether one of these desks wrote it.
    #[must_use]
    pub fn is_from(&self, desks: &[Desk]) -> bool {
        desks.iter().any(|d| d.answer_key == self.key)
    }

    /// The reply, opened by the buyer.
    ///
    /// # Errors
    /// Not sealed to this purchase, or about another one.
    pub fn open(&self, secret: &Secret) -> Result<Reply, Fault> {
        let letter = secret.answers()?.open(&self.sealed)?;
        if letter.kind != LetterKind::Other(ANSWER_LETTER) {
            return Err(Fault::Malformed("sealed answer"));
        }
        let mut r = Reader::new(&letter.body);
        if r.array::<32>("order")? != self.order {
            return Err(Fault::OtherPurchase("order"));
        }
        let about = match r.u8("about")? {
            0 => About::Note,
            1 => About::Sent,
            2 => About::Download,
            3 => About::Key,
            4 => About::Offer,
            _ => return Err(Fault::Malformed("about")),
        };
        let reply = Reply {
            about,
            at: u64_of(&mut r, "at")?,
            text: text_of(&mut r, "text")?,
        };
        r.end("answer")?;
        Ok(reply)
    }
}

/// The way an offer of this kind is delivered when there is no choice.
#[must_use]
pub fn only_way(offer: &Offer) -> Option<Delivery> {
    match (offer.kind, offer.ways.pick_up, offer.ways.post.is_empty()) {
        (Kind::Work | Kind::Service, ..) => Some(Delivery::Digital),
        (Kind::Thing, true, true) => Some(Delivery::PickUp),
        (Kind::Thing, false, false) => Some(Delivery::Shipping),
        (Kind::Thing, ..) => None,
    }
}
