// SPDX-License-Identifier: AGPL-3.0-only
//! [`Phone`] with text in and out, as the app's module of WebAssembly
//! passes it on (`crates/capita-chat-wasm`): keys and hashes as hex, the
//! rest as JSON. Here, and not there, so that it is tested without a
//! browser.

use std::sync::{Arc, Mutex, PoisonError};

use capita_chat::reach::Hop;
use capita_chat_net::content::hex;
use capita_chat_net::Transport;
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{DecodeAll as _, Encode as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::banned::Pattern;
use crate::bytes::{put_short, Reader};
use crate::catalog::{Found, Keep};
use crate::chain::Ledger;
use crate::countries::Line;
use crate::hearing::Subject;
use crate::net::MarketError;
use crate::notice::Down;
use crate::offer::{
    Category, FileRef, Kind, Offer, Photo, Postage, Ways, Zone, CATEGORIES, LABELS,
};
use crate::order::{amount, less, only_way, About, Reply, Secret};
use crate::phone::{Bag, Bring, Choice, Draft, PerHost, Phone};
use crate::report::{self, Cause, ReportRules};
use crate::rules::{CornerRules, TicketRules};
use crate::search::{tiers, Query, Sort};
use crate::shelf::Shelf;
use crate::word::{Says, Word};
use crate::{Account, Fault, MarketRules};

/// What went wrong, for the app's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// [`Fault::code`], or „net", or „app" for a call the app got wrong.
    pub code: String,
    /// What it is about.
    pub about: String,
}

impl From<Fault> for Problem {
    fn from(f: Fault) -> Self {
        Self {
            code: f.code().to_owned(),
            about: f.about(),
        }
    }
}
impl From<MarketError> for Problem {
    fn from(e: MarketError) -> Self {
        Self {
            code: e.code().to_owned(),
            about: e.about(),
        }
    }
}
impl From<serde_json::Error> for Problem {
    fn from(e: serde_json::Error) -> Self {
        app(&e.to_string())
    }
}

fn app(about: &str) -> Problem {
    Problem {
        code: "app".into(),
        about: about.into(),
    }
}

fn bytes<const N: usize>(text: &str) -> Result<[u8; N], Problem> {
    let text = text.trim_start_matches("0x");
    let bad = || app("not a key");
    if text.len() != N.saturating_mul(2) || !text.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        let at = i.saturating_mul(2);
        let pair = text.get(at..at.saturating_add(2)).ok_or_else(bad)?;
        *o = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
    }
    Ok(out)
}

fn letters<const N: usize>(text: &str, what: &'static str) -> Result<[u8; N], Problem> {
    <[u8; N]>::try_from(text.as_bytes()).map_err(|_| Fault::Field(what).into())
}

fn word(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `features/market/rules.js` `RULES`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesText {
    keep_ended_days: u32,
    open: bool,
    days: u32,
    most: usize,
    title_chars: usize,
    text_chars: usize,
    photos: usize,
    photo_bytes: usize,
    seller_bytes: usize,
    file_bytes: u32,
    sample_bytes: u32,
    seller_file_bytes: u64,
    changes_per_day: u32,
    guards: Vec<String>,
    banned_words: Vec<String>,
    countries: Vec<String>,
    ages: Vec<u8>,
    effort_fee: u64,
    corner: CornerText,
    tickets: TicketsText,
    earnings_hold_days: u32,
    reports: ReportsText,
    chain_fresh_secs: u32,
    chain_stale_secs: u32,
}

/// `safety.report*`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportsText {
    chars: usize,
    per_day: usize,
    waiting: usize,
    days: u64,
}

/// `market.corner.*`; the app has more of it for its screens.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CornerText {
    without_id: bool,
    most: u16,
    step: u64,
    seller_file_bytes: u64,
}

/// `market.tickets.*`; the app has more of it for its screens.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketsText {
    longest_minutes: u16,
    off_within_days: u32,
}

/// The rules from the app's text, and how long a look at the ledger counts
/// (seconds: fresh, at most).
///
/// # Errors
/// Not the text of rules.
pub fn rules(text: &str) -> Result<(MarketRules, u32, u32), Problem> {
    let r: RulesText = serde_json::from_str(text)?;
    let line = |w: &String| Pattern::read(w).ok_or_else(|| app(w));
    let law = |l: &String| Line::read(l).ok_or_else(|| app(l));
    let rules = MarketRules {
        keep_ended: u64::from(r.keep_ended_days).saturating_mul(86_400),
        open: r.open,
        days: r.days,
        most: r.most,
        title_chars: r.title_chars,
        text_chars: r.text_chars,
        photos: r.photos,
        photo_bytes: r.photo_bytes,
        seller_bytes: r.seller_bytes,
        file_bytes: r.file_bytes,
        sample_bytes: r.sample_bytes,
        seller_file_bytes: r.seller_file_bytes,
        changes_per_day: r.changes_per_day,
        banned: r.banned_words.iter().map(line).collect::<Result<_, _>>()?,
        countries: r.countries.iter().map(law).collect::<Result<_, _>>()?,
        guards: r
            .guards
            .iter()
            .map(|g| bytes(g))
            .collect::<Result<_, _>>()?,
        ages: r.ages,
        reports: ReportRules {
            chars: r.reports.chars,
            per_day: r.reports.per_day,
            waiting: r.reports.waiting,
            days: r.reports.days,
        },
        effort_fee: r.effort_fee,
        corner: CornerRules {
            without_id: r.corner.without_id,
            most: r.corner.most,
            step: r.corner.step,
            seller_file_bytes: r.corner.seller_file_bytes,
        },
        tickets: TicketRules {
            longest: r.tickets.longest_minutes,
            off_within: u64::from(r.tickets.off_within_days).saturating_mul(86_400),
            hold: u64::from(r.earnings_hold_days).saturating_mul(86_400),
        },
    };
    Ok((rules, r.chain_fresh_secs, r.chain_stale_secs))
}

/// The hosts from the app's text: `[{ key, relays }]`.
///
/// # Errors
/// Not the text of hosts.
pub fn hosts(text: &str) -> Result<Vec<Hop>, Problem> {
    #[derive(Deserialize)]
    struct Host {
        key: String,
        relays: Vec<String>,
    }
    let list: Vec<Host> = serde_json::from_str(text)?;
    list.into_iter()
        .map(|h| {
            let hop = Hop {
                key: bytes(&h.key)?,
                relays: h.relays,
                direct: Vec::new(),
            };
            hop.valid().map_err(|e| app(&e.to_string()))?;
            Ok(hop)
        })
        .collect()
}

/// The categories, for the app's list: `[{ code, name, kind }]`.
#[must_use]
pub fn categories() -> String {
    let one = |c: &Category| json!({ "code": c.code, "name": c.name, "kind": kind(c.kind) });
    CATEGORIES.iter().map(one).collect::<Value>().to_string()
}

/// The labels of digital works, for the app's list: `[{ code, name }]`.
#[must_use]
pub fn labels() -> String {
    let one = |(code, name): &(u8, &str)| json!({ "code": code, "name": name });
    LABELS.iter().map(one).collect::<Value>().to_string()
}

fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Work => "work",
        Kind::Thing => "thing",
        Kind::Service => "service",
    }
}

fn kind_of(name: &str) -> Result<Kind, Problem> {
    match name {
        "work" => Ok(Kind::Work),
        "thing" => Ok(Kind::Thing),
        "service" => Ok(Kind::Service),
        _ => Err(app("kind")),
    }
}

fn delivery(d: Delivery) -> &'static str {
    match d {
        Delivery::Digital => "digital",
        Delivery::PickUp => "pick-up",
        Delivery::Shipping => "shipping",
    }
}

fn delivery_of(name: &str) -> Result<Delivery, Problem> {
    match name {
        "digital" => Ok(Delivery::Digital),
        "pick-up" => Ok(Delivery::PickUp),
        "shipping" => Ok(Delivery::Shipping),
        _ => Err(app("delivery")),
    }
}

/// An offer as the app writes it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OfferText {
    id: String,
    kind: String,
    category: u8,
    title: String,
    #[serde(default)]
    text: String,
    lang: String,
    price: u64,
    #[serde(default)]
    photos: Vec<PhotoText>,
    #[serde(default)]
    work: Option<FileText>,
    #[serde(default)]
    sample: Option<FileText>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    place: String,
    #[serde(default)]
    pick_up: bool,
    #[serde(default)]
    post: Vec<PostText>,
    #[serde(default)]
    since: u32,
    declared: bool,
    #[serde(default)]
    age: Option<u8>,
    #[serde(default)]
    label: Option<u8>,
    #[serde(default)]
    parts: Vec<String>,
    /// In the 1-cent corner: how many steps it costs at most.
    #[serde(default)]
    corner: Option<u16>,
    /// The locked copy for listening tickets.
    #[serde(default)]
    listen: Option<FileText>,
    /// A listening ticket: its minutes.
    #[serde(default)]
    ticket: Option<u16>,
    /// Given away; `price` is what the giver would like in thanks.
    #[serde(default)]
    gift: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoText {
    sha256: String,
    bytes: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileText {
    id: String,
    bytes: u32,
}

impl FileText {
    fn of(f: &FileRef) -> Self {
        Self {
            id: hex(&f.id),
            bytes: f.bytes,
        }
    }

    fn file(&self) -> Result<FileRef, Problem> {
        Ok(FileRef {
            id: bytes(&self.id)?,
            bytes: self.bytes,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PostText {
    /// Two letters, or nothing for everywhere else.
    to: Option<String>,
    /// Hundredths of the currency.
    cash: u32,
    currency: String,
}

impl OfferText {
    fn of(o: &Offer) -> Self {
        Self {
            id: hex(&o.id),
            kind: kind(o.kind).into(),
            category: o.category,
            title: o.title.clone(),
            text: o.text.clone(),
            lang: o.lang.clone(),
            price: o.price,
            photos: o
                .photos
                .iter()
                .map(|p| PhotoText {
                    sha256: hex(&p.sha256),
                    bytes: p.bytes,
                })
                .collect(),
            work: o.work.as_ref().map(FileText::of),
            sample: o.sample.as_ref().map(FileText::of),
            country: o.country.map(|c| word(&c)),
            place: o.place.clone(),
            pick_up: o.ways.pick_up,
            post: o
                .ways
                .post
                .iter()
                .map(|p| PostText {
                    to: match p.zone {
                        Zone::Country(c) => Some(word(&c)),
                        Zone::World => None,
                    },
                    cash: p.cash,
                    currency: word(&p.currency),
                })
                .collect(),
            since: o.since,
            declared: o.declared,
            age: o.age,
            label: o.label,
            parts: o.parts.iter().map(|p| hex(p)).collect(),
            corner: o.corner,
            listen: o.listen.as_ref().map(FileText::of),
            ticket: o.ticket,
            gift: o.gift,
        }
    }

    fn offer(self) -> Result<Offer, Problem> {
        let kind = kind_of(&self.kind)?;
        let country = |c: &String| letters(c, "country");
        Ok(Offer {
            id: bytes(&self.id)?,
            kind,
            category: self.category,
            title: self.title,
            text: self.text,
            lang: self.lang,
            price: self.price,
            photos: self
                .photos
                .iter()
                .map(|p| {
                    Ok(Photo {
                        sha256: bytes(&p.sha256)?,
                        bytes: p.bytes,
                    })
                })
                .collect::<Result<_, Problem>>()?,
            work: self.work.as_ref().map(FileText::file).transpose()?,
            sample: self.sample.as_ref().map(FileText::file).transpose()?,
            country: self.country.as_ref().map(country).transpose()?,
            place: self.place,
            ways: Ways {
                online: kind != Kind::Thing,
                pick_up: self.pick_up,
                post: self
                    .post
                    .iter()
                    .map(|p| {
                        Ok(Postage {
                            zone: match &p.to {
                                Some(c) => Zone::Country(letters(c, "postage")?),
                                None => Zone::World,
                            },
                            cash: p.cash,
                            currency: letters(&p.currency, "postage")?,
                        })
                    })
                    .collect::<Result<_, Problem>>()?,
            },
            since: self.since,
            declared: self.declared,
            age: self.age,
            label: self.label,
            parts: self
                .parts
                .iter()
                .map(|p| bytes(p))
                .collect::<Result<_, _>>()?,
            corner: self.corner,
            listen: self.listen.as_ref().map(FileText::file).transpose()?,
            ticket: self.ticket,
            gift: self.gift,
        })
    }
}

fn offer(o: &Offer) -> Value {
    serde_json::to_value(OfferText::of(o)).unwrap_or(Value::Null)
}

fn found(f: &Found) -> Value {
    json!({
        "seller": hex(&f.seller),
        "hash": hex(&f.hash),
        "offer": offer(&f.offer),
        "way": only_way(&f.offer).map(delivery),
    })
}

/// What somebody looks for, as the app writes it.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct QueryText {
    words: String,
    kind: Option<String>,
    categories: Vec<u8>,
    labels: Vec<u8>,
    corner: bool,
    tickets: bool,
    gifts: bool,
    lang: Option<String>,
    country: Option<String>,
    near: Option<String>,
    min: Option<u64>,
    max: Option<u64>,
    seller: Option<String>,
    hidden: Vec<String>,
    sort: Option<String>,
    /// Draws a new order among equals.
    shuffle: u32,
    /// How many to give, after how many.
    count: Option<usize>,
    from: usize,
    /// Prices up to this many cents are counted (`tiers`).
    tiers: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeText {
    #[serde(default)]
    put: Vec<OfferText>,
    #[serde(default)]
    end: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrderText {
    buyer: String,
    seller: String,
    hash: String,
    delivery: String,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    address: String,
    #[serde(default)]
    note: String,
    /// The order of the ticket whose price is to come off.
    #[serde(default)]
    ticket: Option<String>,
}

fn wanted(order: &str) -> Result<(Account, crate::Hash, Choice), Problem> {
    let o: OrderText = serde_json::from_str(order)?;
    let choice = Choice {
        delivery: delivery_of(&o.delivery)?,
        country: o.country.map(|c| letters(&c, "country")).transpose()?,
        address: o.address,
        note: o.note,
        buyer: bytes(&o.buyer)?,
        ticket: o.ticket.map(|t| bytes(&t)).transpose()?,
    };
    Ok((bytes(&o.seller)?, bytes(&o.hash)?, choice))
}

/// How each host took it: `[{ host, code?, about? }]`; a number too where
/// something was counted.
fn per_host<R>(done: PerHost<R>, count: impl Fn(R) -> Option<usize>) -> String {
    let one = |(host, r): ([u8; 32], Result<R, MarketError>)| match r {
        Ok(r) => json!({ "host": hex(&host), "changed": count(r) }),
        Err(e) => json!({ "host": hex(&host), "code": e.code(), "about": e.about() }),
    };
    done.into_iter().map(one).collect::<Value>().to_string()
}

fn sale(number: u64, s: &Purchase) -> Value {
    json!({
        "number": number,
        "buyer": hex(&s.buyer.0),
        "seller": hex(&s.seller.0),
        "item": hex(&s.item),
        "order": hex(&s.order),
        "amount": s.amount.cents(),
        "delivery": delivery(s.delivery),
        "stage": match s.stage {
            Stage::Waiting => "waiting",
            Stage::Sent => "sent",
            Stage::Complained => "complained",
            Stage::Accepted => "accepted",
            Stage::Paid => "paid",
            Stage::Refunded => "refunded",
        },
        "blamed": s.blame != Blame::None,
        "bought": s.bought.secs(),
        "due": s.due.secs(),
    })
}

fn about(a: About) -> &'static str {
    match a {
        About::Note => "note",
        About::Sent => "sent",
        About::Download => "download",
        About::Key => "key",
        About::Offer => "offer",
    }
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn money_key(raw: &[u8]) -> Result<DeviceKey, Problem> {
    DeviceKey::decode_all(&mut &raw[..]).map_err(|_| app("not a money key"))
}

fn proof(raw: &[u8]) -> Result<Proof, Problem> {
    Proof::decode_all(&mut &raw[..]).map_err(|_| app("not a proof"))
}

/// The phone's market, text in and out.
pub struct Door<T, K> {
    phone: Phone<T, K>,
    ledger: Arc<Ledger>,
    draft: Mutex<Option<(Shelf, Vec<Offer>)>>,
    /// The hand-over this phone waits for, and its name.
    bringing: Mutex<Option<Arc<(String, Bring)>>>,
    /// The bag that waits for a signature.
    giving: Mutex<Option<Bag>>,
    /// The question to sellers that waits for one.
    asking: Mutex<Option<(Secret, Word)>>,
}

impl<T, K> core::fmt::Debug for Door<T, K> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Door").finish_non_exhaustive()
    }
}

impl<T: Transport, K: Keep> Door<T, K> {
    /// A door to a phone's market.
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
            phone: Phone::new(transport, hosts, keep, rules, audience, ledger.clone()),
            ledger,
            draft: Mutex::new(None),
            bringing: Mutex::new(None),
            giving: Mutex::new(None),
            asking: Mutex::new(None),
        }
    }

    /// The phone itself.
    #[must_use]
    pub fn phone(&self) -> &Phone<T, K> {
        &self.phone
    }

    /// Takes what is new from the hosts.
    pub async fn sync(&self) -> String {
        per_host(self.phone.sync().await, Some)
    }

    /// Looks through the offers on the phone: `{ total, found: [{ seller,
    /// hash, offer, way }], tiers: [[cents, how many], …] }`.
    ///
    /// # Errors
    /// Not the text of a question.
    pub fn find(&self, query: &str) -> Result<String, Problem> {
        let q: QueryText = serde_json::from_str(query)?;
        let all = self.phone.find(&Query {
            words: q.words,
            kind: q.kind.as_deref().map(kind_of).transpose()?,
            categories: q.categories,
            labels: q.labels,
            corner: q.corner,
            tickets: q.tickets,
            gifts: q.gifts,
            lang: q.lang,
            country: q.country.map(|c| letters(&c, "country")).transpose()?,
            near: q.near,
            min: q.min,
            max: q.max,
            seller: q.seller.map(|s| bytes(&s)).transpose()?,
            hidden: q
                .hidden
                .iter()
                .map(|h| bytes(h))
                .collect::<Result<_, _>>()?,
            sort: match q.sort.as_deref() {
                None | Some("best") => Sort::Best,
                Some("newest") => Sort::Newest,
                Some("cheapest") => Sort::Cheapest,
                Some("dearest") => Sort::Dearest,
                Some(_) => return Err(app("sort")),
            },
            shuffle: u64::from(q.shuffle),
        });
        let tiers: Vec<_> = tiers(&all, q.tiers).into_iter().collect();
        let page = all.iter().skip(q.from).take(q.count.unwrap_or(50));
        Ok(json!({
            "total": all.len(),
            "found": page.map(found).collect::<Value>(),
            "tiers": tiers,
        })
        .to_string())
    }

    /// A photo's bytes.
    ///
    /// # Errors
    /// No host has it.
    pub async fn photo(&self, hash: &str) -> Result<Vec<u8>, Problem> {
        Ok(self.phone.photo(&bytes(hash)?).await?)
    }

    /// The free sample of an offer: open bytes a seller chose. Whoever shows
    /// them looks at them first (`capita-safe`, ADR 0161).
    ///
    /// # Errors
    /// There is none; no host has it.
    pub async fn sample(&self, seller: &str, hash: &str) -> Result<Vec<u8>, Problem> {
        let (seller, hash) = (bytes(seller)?, bytes(hash)?);
        Ok(self.phone.sample(&seller, &hash).await?)
    }

    /// Whether an offer could stand like this: nothing, or `{ reason, words
    /// }` the seller should look at once more.
    ///
    /// # Errors
    /// What is wrong with it.
    pub fn look_over(&self, offer: &str) -> Result<Option<String>, Problem> {
        let offer = serde_json::from_str::<OfferText>(offer)?.offer()?;
        let doubt = self.phone.look_over(&offer)?;
        Ok(doubt.map(|d| json!({ "reason": d.reason.name(), "words": d.words }).to_string()))
    }

    /// Where this person lives (two capital letters; empty: not said).
    ///
    /// # Errors
    /// No country.
    pub fn live_in(&self, country: &str) -> Result<(), Problem> {
        let said = (!country.is_empty()).then(|| letters(country, "home"));
        self.phone.live_in(said.transpose()?);
        Ok(())
    }

    /// The own offers, also the ones that ran out or were taken down:
    /// `[{ hash, offer, removed: reason | null }]`.
    ///
    /// # Errors
    /// Not an account.
    pub fn own(&self, me: &str) -> Result<String, Problem> {
        let me: Account = bytes(me)?;
        let one = |o: &Arc<Offer>| {
            let removed = self.phone.catalog().down(&me, o);
            json!({
                "hash": o.hash().map(|h| hex(&h)).ok(),
                "offer": offer(o),
                "removed": removed.map(Down::name),
            })
        };
        let own = self.phone.catalog().own(&me);
        Ok(own.iter().map(one).collect::<Value>().to_string())
    }

    /// The last day (since 1970-01-01) the own offers are shown.
    ///
    /// # Errors
    /// Not an account.
    pub fn until(&self, me: &str) -> Result<Option<u32>, Problem> {
        let shelf = self.phone.catalog().shelf(&bytes(me)?, self.ledger.now());
        Ok(shelf.map(|s| s.shelf.until_day))
    }

    /// Prepares a change of the own offers: `{ put: [offer], end: [id] }`.
    /// Answers the 32 bytes the money key `signer` (`keys.js` `keyBytes`)
    /// is to sign.
    ///
    /// # Errors
    /// An offer that does not hold.
    pub async fn draft(&self, me: &str, signer: &[u8], change: &str) -> Result<[u8; 32], Problem> {
        let me: Account = bytes(me)?;
        let signer = money_key(signer)?;
        let change: ChangeText = serde_json::from_str(change)?;
        let put = change
            .put
            .into_iter()
            .map(OfferText::offer)
            .collect::<Result<Vec<_>, _>>()?;
        let end = change
            .end
            .iter()
            .map(|id| bytes(id))
            .collect::<Result<Vec<_>, _>>()?;
        self.phone.sync_own(&me).await;
        let draft = self.phone.draft(me, signer, put, &end)?;
        let challenge = draft.0.challenge(self.phone.catalog().audience())?;
        *held(&self.draft) = Some(draft);
        Ok(challenge)
    }

    /// Publishes the draft with the proof (`keys.js` `proofBytes`) and the
    /// photos of new offers. Answers how each host took it.
    ///
    /// # Errors
    /// It does not hold; nobody has seen it then.
    pub async fn publish(&self, proof: &[u8], photos: &[Vec<u8>]) -> Result<String, Problem> {
        let proof = self::proof(proof)?;
        let draft = held(&self.draft).take();
        let (shelf, offers) = draft.ok_or_else(|| app("nothing to sign"))?;
        let done = self.phone.publish(shelf, &offers, photos, proof).await?;
        Ok(per_host(done, |()| None))
    }

    /// Gives the hosts the own offers again, with what they lack.
    ///
    /// # Errors
    /// Not an account.
    pub async fn push(&self, me: &str) -> Result<String, Problem> {
        Ok(per_host(self.phone.push(&bytes(me)?).await, |()| None))
    }

    /// What an offer costs delivered this way, in cents of a Capita; with
    /// the order of a `ticket`, after its price came off (whether it does,
    /// says [`Door::order`]).
    ///
    /// # Errors
    /// It is gone, or not delivered this way; the ticket was not bought here.
    pub fn cost(
        &self,
        seller: &str,
        hash: &str,
        way: &str,
        country: Option<&str>,
        ticket: Option<&str>,
    ) -> Result<u64, Problem> {
        let now = self.ledger.now();
        let found = self
            .phone
            .catalog()
            .offer(&bytes(seller)?, &bytes(hash)?, now)
            .ok_or(Fault::Gone)?;
        let to = country.map(|c| letters(c, "country")).transpose()?;
        self.phone
            .may_buy(&found.seller, &found.offer, delivery_of(way)?, to)?;
        let price = amount(&found.offer, delivery_of(way)?, self.phone.rules())?;
        let Some(ticket) = ticket.map(bytes).transpose()? else {
            return Ok(price);
        };
        let all = self.phone.bought();
        let ticket = all.iter().find(|b| b.payment.order == ticket);
        let ticket = ticket.ok_or(Fault::Gone)?;
        Ok(less(price, ticket.payment.amount))
    }

    /// Prepares a purchase: the words of the ledger's call, `{ seller, item,
    /// order, amount, delivery }`.
    ///
    /// # Errors
    /// What is in the way of buying.
    pub async fn order(&self, order: &str) -> Result<String, Problem> {
        let (seller, offer, choice) = wanted(order)?;
        let p = self.phone.order(&seller, &offer, choice).await?;
        Ok(json!({
            "seller": hex(&p.seller),
            "item": hex(&p.item),
            "order": hex(&p.order),
            "amount": p.amount,
            "delivery": delivery(p.delivery),
        })
        .to_string())
    }

    /// What [`Door::order`] would cost now, in cents; nothing is kept. All
    /// that can be in the way is said here: to be asked before a ticket is
    /// confirmed for „keep this song".
    ///
    /// # Errors
    /// As [`Phone::try_order`].
    pub async fn try_order(&self, order: &str) -> Result<u64, Problem> {
        let (seller, offer, choice) = wanted(order)?;
        Ok(self.phone.try_order(&seller, &offer, choice).await?)
    }

    /// The purchases prepared on this phone, the newest first.
    #[must_use]
    pub fn bought(&self) -> String {
        let one = |b: crate::phone::Bought| {
            json!({
                "order": hex(&b.payment.order),
                "seller": hex(&b.payment.seller),
                "amount": b.payment.amount,
                "delivery": delivery(b.payment.delivery),
                "at": b.at,
                "offer": offer(&b.offer),
            })
        };
        let all = self.phone.bought().into_iter().map(one);
        all.collect::<Value>().to_string()
    }

    /// Where a purchase stands on the ledger.
    ///
    /// # Errors
    /// `not-bought`, `other-purchase`, `not-now`.
    pub async fn stands(&self, order: &str) -> Result<String, Problem> {
        let (number, s) = self.phone.stands(&bytes(order)?).await?;
        Ok(sale(number, &s).to_string())
    }

    /// Gives the letter of a paid purchase to the hosts.
    ///
    /// # Errors
    /// `not-bought`: not on the ledger yet.
    pub async fn deliver(&self, order: &str) -> Result<String, Problem> {
        let done = self.phone.deliver(&bytes(order)?).await?;
        Ok(per_host(done, |()| None))
    }

    /// Forgets a purchase that was never paid, or is long over.
    ///
    /// # Errors
    /// Not an order.
    pub fn forget(&self, order: &str) -> Result<(), Problem> {
        self.phone.forget(&bytes(order)?);
        Ok(())
    }

    /// The seller's answers: `[{ about, at, text }]`.
    ///
    /// # Errors
    /// Not ordered here.
    pub async fn answers(&self, order: &str) -> Result<String, Problem> {
        let all = self.phone.answers(&bytes(order)?).await?;
        let one = |r: Reply| json!({ "about": about(r.about), "at": r.at, "text": r.text });
        Ok(all.into_iter().map(one).collect::<Value>().to_string())
    }

    /// An order paid at this seller: `{ sale, address, note, delivery,
    /// offer, fits: true | what differs }`.
    ///
    /// # Errors
    /// `not-bought`; `gone`: no letter yet.
    pub async fn ordered(&self, me: &str, order: &str) -> Result<String, Problem> {
        let o = self.phone.ordered(&bytes(me)?, &bytes(order)?).await?;
        Ok(json!({
            "sale": sale(o.number, &o.sale),
            "address": o.slip.address,
            "note": o.slip.note,
            "delivery": delivery(o.slip.delivery),
            "offer": o.offer.as_ref().map(offer),
            "fits": match &o.fits {
                Ok(()) => Value::Bool(true),
                Err(Fault::Gone) => "offer".into(),
                Err(Fault::Ticket(why)) => format!("ticket/{why}").into(),
                Err(e) => e.about().into(),
            },
        })
        .to_string())
    }

    /// Locks a work under its own key, which is kept from now on: `{ work,
    /// sample }` for its offer. The same again after a break.
    ///
    /// # Errors
    /// `malformed`: not the work `item` names; `field`: too large, or a
    /// sample that is the work itself.
    pub fn lock(&self, item: &str, work: &[u8], sample: Option<&[u8]>) -> Result<String, Problem> {
        let own = self.phone.lock_work(&bytes(item)?, work, sample)?;
        Ok(json!({
            "work": FileText::of(&own.file),
            "sample": own.sample.as_ref().map(FileText::of),
        })
        .to_string())
    }

    /// Brings the locked work and its sample to every host, once an offer
    /// names them. What is there already is not sent again.
    ///
    /// # Errors
    /// As [`Door::lock`].
    pub async fn give(
        &self,
        item: &str,
        work: &[u8],
        sample: Option<&[u8]>,
    ) -> Result<String, Problem> {
        let done = self.phone.give_work(&bytes(item)?, work, sample).await?;
        Ok(per_host(done, |()| None))
    }

    /// Brings the rings of the own listening tickets to every host, after a
    /// list with a ticket was published.
    ///
    /// # Errors
    /// As [`Phone::give_rings`].
    pub async fn give_rings(&self, me: &str) -> Result<String, Problem> {
        let done = self.phone.give_rings(&bytes(me)?).await?;
        Ok(per_host(done, |()| None))
    }

    /// An own work that is on sale, opened.
    ///
    /// # Errors
    /// As [`Phone::own_file`].
    pub async fn own_file(&self, item: &str) -> Result<Vec<u8>, Problem> {
        Ok(self.phone.own_file(&bytes(item)?).await?)
    }

    /// Takes the keys a seller sent for a purchase and keeps them; `{ item:
    /// size of the locked file }` for each work that has one.
    ///
    /// # Errors
    /// As [`Phone::take_keys`].
    pub async fn take_keys(&self, order: &str) -> Result<String, Problem> {
        self.phone.take_keys(&bytes(order)?).await?;
        self.keys_of(order)
    }

    /// As [`Door::take_keys`], from what is kept alone.
    ///
    /// # Errors
    /// Not ordered on this phone.
    pub fn keys_of(&self, order: &str) -> Result<String, Problem> {
        let order = bytes(order)?;
        let mut out = serde_json::Map::new();
        for item in self.phone.has_keys_of(&order)? {
            out.insert(hex(&item), self.phone.size_of(&order, &item)?.into());
        }
        Ok(Value::from(out).to_string())
    }

    /// A bought work, opened.
    ///
    /// # Errors
    /// As [`Phone::open_bought`].
    pub async fn open_bought(&self, order: &str, item: &str) -> Result<Vec<u8>, Problem> {
        Ok(self
            .phone
            .open_bought(&bytes(order)?, &bytes(item)?)
            .await?)
    }

    // ------------------------------------------- another phone of the buyer

    /// Begins to fetch the purchases of another phone of this person, over
    /// the hand-over `name`: what is to be signed.
    ///
    /// # Errors
    /// As [`Phone::bring`].
    pub fn bring(&self, me: &str, signer: &[u8], name: &str) -> Result<[u8; 32], Problem> {
        let bring = self.phone.bring(&bytes(me)?, money_key(signer)?, name)?;
        let challenge = bring.word.challenge(self.phone.catalog().audience())?;
        *held(&self.bringing) = Some(Arc::new((name.to_owned(), bring)));
        Ok(challenge)
    }

    /// The signed question, for the other phone.
    ///
    /// # Errors
    /// Nothing was begun; not a proof.
    pub fn brought(&self, signature: &[u8]) -> Result<Vec<u8>, Problem> {
        let now = held(&self.bringing).clone();
        let now = now.ok_or_else(|| app("nothing to sign"))?;
        let mut word = now.1.word.clone();
        word.proof = Some(proof(signature)?);
        Ok(word.to_bytes()?)
    }

    /// Packs purchases for the phone that asked, and what the app adds:
    /// `{ challenge, count, left }`.
    ///
    /// # Errors
    /// As [`Phone::give`].
    pub async fn give_bag(
        &self,
        me: &str,
        signer: &[u8],
        name: &str,
        asked: &[u8],
        orders: &str,
        beside: &str,
    ) -> Result<String, Problem> {
        let orders: Vec<String> = serde_json::from_str(orders)?;
        let orders: Result<Vec<[u8; 32]>, _> = orders.iter().map(|o| bytes(o)).collect();
        let asked = Word::from_bytes(asked, Says::Bring)?;
        let (me, signer) = (bytes(me)?, money_key(signer)?);
        let bag = self
            .phone
            .give(&me, signer, name, &asked, &orders?, beside.as_bytes())
            .await?;
        let challenge = bag.word.challenge(self.phone.catalog().audience())?;
        let out = json!({ "challenge": hex(&challenge), "count": bag.count, "left": bag.left });
        *held(&self.giving) = Some(bag);
        Ok(out.to_string())
    }

    /// The signed bag, as [`Door::take_bag`] reads it.
    ///
    /// # Errors
    /// Nothing was packed; not a proof.
    pub fn given(&self, signature: &[u8]) -> Result<Vec<u8>, Problem> {
        let bag = held(&self.giving).take();
        let mut bag = bag.ok_or_else(|| app("nothing to sign"))?;
        bag.word.proof = Some(proof(signature)?);
        let mut out = Vec::new();
        put_short(&mut out, &bag.word.to_bytes()?, "word").map_err(Fault::from)?;
        out.extend_from_slice(&bag.sealed);
        Ok(out)
    }

    /// Takes in what the other phone gave: `{ came: [{ order, at, new }],
    /// beside }`.
    ///
    /// # Errors
    /// As [`Phone::take_bag`].
    pub async fn take_bag(&self, me: &str, bag: &[u8]) -> Result<String, Problem> {
        let now = held(&self.bringing).clone();
        let now = now.ok_or_else(|| app("nothing was asked for"))?;
        let mut r = Reader::new(bag);
        let word = r.short("word").map_err(Fault::from)?;
        let word = Word::from_bytes(word, Says::Give)?;
        let used = bag.len().saturating_sub(r.remaining());
        let sealed = bag.get(used..).unwrap_or_default();
        let (name, bring) = &*now;
        let me = bytes(me)?;
        let (came, beside) = self.phone.take_bag(&me, name, bring, &word, sealed).await?;
        let one =
            |c: crate::phone::Came| json!({ "order": hex(&c.order), "at": c.at, "new": c.new });
        let came: Value = came.into_iter().map(one).collect();
        let beside = String::from_utf8(beside).unwrap_or_default();
        Ok(json!({ "came": came, "beside": beside }).to_string())
    }

    /// Begins to ask the sellers again: what is to be signed, once for all.
    ///
    /// # Errors
    /// As [`Phone::ask_again`].
    pub fn ask_again(&self, me: &str, signer: &[u8]) -> Result<[u8; 32], Problem> {
        let asking = self.phone.ask_again(&bytes(me)?, money_key(signer)?)?;
        let challenge = asking.1.challenge(self.phone.catalog().audience())?;
        *held(&self.asking) = Some(asking);
        Ok(challenge)
    }

    /// Keeps the signed question.
    ///
    /// # Errors
    /// As [`Phone::asked_again`].
    pub async fn asked_again(&self, me: &str, signature: &[u8]) -> Result<(), Problem> {
        let asking = held(&self.asking).take();
        let (secret, word) = asking.ok_or_else(|| app("nothing to sign"))?;
        let (me, proof) = (bytes(me)?, proof(signature)?);
        Ok(self.phone.asked_again(&me, &secret, word, proof).await?)
    }

    /// Gives the question about one purchase to the hosts.
    ///
    /// # Errors
    /// As [`Phone::put_again`].
    pub async fn put_again(&self, me: &str, seller: &str, order: &str) -> Result<String, Problem> {
        let (me, seller, order) = (bytes(me)?, bytes(seller)?, bytes(order)?);
        let done = self.phone.put_again(&me, &seller, &order).await?;
        Ok(per_host(done, |()| None))
    }

    /// Looks for the answer to it: when the purchase was made, or null.
    ///
    /// # Errors
    /// As [`Phone::take_again`].
    pub async fn take_again(&self, me: &str, seller: &str, order: &str) -> Result<String, Problem> {
        let (me, seller, order) = (bytes(me)?, bytes(seller)?, bytes(order)?);
        let at = self.phone.take_again(&me, &seller, &order).await?;
        Ok(json!(at).to_string())
    }

    /// The seller's side: answers those who ask again; how many.
    ///
    /// # Errors
    /// As [`Phone::answer_again`].
    pub async fn answer_again(&self, me: &str) -> Result<String, Problem> {
        Ok(json!(self.phone.answer_again(&bytes(me)?).await?).to_string())
    }

    /// How much of a bought work that is being fetched is here: `[pieces,
    /// all]`, or null.
    ///
    /// # Errors
    /// No such name.
    pub fn on_its_way(&self, order: &str, item: &str) -> Result<String, Problem> {
        Ok(json!(self.phone.on_its_way(&bytes(order)?, &bytes(item)?)).to_string())
    }
    /// A bought listening ticket: `{ left, begun, songs: [{ seller, hash,
    /// offer, way, pieces }] }`, `left` in seconds.
    ///
    /// # Errors
    /// As [`Phone::listening`].
    pub async fn listening(&self, order: &str) -> Result<String, Problem> {
        let l = self.phone.listening(&bytes(order)?).await?;
        let song = |s: &crate::phone::Song| {
            let mut one = found(&s.found);
            if let Some(one) = one.as_object_mut() {
                one.insert("pieces".into(), s.pieces.into());
            }
            one
        };
        Ok(json!({
            "left": l.left,
            "begun": l.begun,
            "songs": l.songs.iter().map(song).collect::<Value>(),
        })
        .to_string())
    }

    /// Pieces of a song for the player, opened.
    ///
    /// # Errors
    /// As [`Phone::hear`].
    pub async fn hear(
        &self,
        order: &str,
        item: &str,
        from: u32,
        count: u32,
    ) -> Result<Vec<u8>, Problem> {
        let (order, item) = (bytes(order)?, bytes(item)?);
        Ok(self.phone.hear(&order, &item, from, count).await?)
    }

    /// Whether this phone can send the keys of what an own offer sells: of
    /// the work, or of all works of a package, and of the very files the
    /// offers name. `item`: the id of an own offer.
    ///
    /// # Errors
    /// Not an id.
    pub fn has_keys(&self, me: &str, item: &str) -> Result<bool, Problem> {
        let (me, item) = (bytes(me)?, bytes(item)?);
        let own = self.phone.catalog().own(&me);
        let offer = own.iter().find(|o| o.id == item);
        Ok(offer.is_some_and(|o| self.phone.keys_for(&me, o).is_ok()))
    }

    /// The same for what an order paid for, which may name an older version
    /// of the offer. To be asked before the sale counts as sent.
    ///
    /// # Errors
    /// As [`Phone::can_send`].
    pub async fn can_send(&self, me: &str, order: &str) -> Result<bool, Problem> {
        Ok(self.phone.can_send(&bytes(me)?, &bytes(order)?).await?)
    }

    /// Sends the buyer the key of the work an order paid for, or the keys of
    /// a package.
    ///
    /// # Errors
    /// `other-purchase`: not paid as offered; `gone`: the key is not on
    /// this phone.
    pub async fn send_key(&self, me: &str, order: &str) -> Result<String, Problem> {
        let done = self.phone.send_key(&bytes(me)?, &bytes(order)?).await?;
        Ok(per_host(done, |()| None))
    }

    /// Answers an order; `kind`: „note", „sent", „download" or „key"
    /// ([`crate::order::keys_text`]).
    ///
    /// # Errors
    /// No letter to answer.
    pub async fn answer(
        &self,
        me: &str,
        order: &str,
        kind: &str,
        text: &str,
    ) -> Result<String, Problem> {
        let reply = Reply {
            about: match kind {
                "note" => About::Note,
                "sent" => About::Sent,
                "download" => About::Download,
                "key" => About::Key,
                _ => return Err(app("about")),
            },
            at: self.ledger.now(),
            text: text.to_owned(),
        };
        let (me, order) = (bytes(me)?, bytes(order)?);
        let done = self.phone.answer(&me, &order, &reply).await?;
        Ok(per_host(done, |()| None))
    }

    /// This phone's desk for quarrels: `{ box, sign, there }`; `there`: the
    /// ledger has it. If not, the app puts it there (`Deciders::set_desk`).
    ///
    /// # Errors
    /// As [`Phone::hearing_desk`].
    pub async fn hearing_desk(&self, me: &str) -> Result<String, Problem> {
        let (desk, there) = self.phone.hearing_desk(&bytes(me)?).await?;
        let (open, sign) = (hex(&desk.box_key), hex(&desk.sign_key));
        Ok(json!({ "box": open, "sign": sign, "there": there }).to_string())
    }

    /// Keeps what somebody writes about a quarrel: `{ case: { kind, id },
    /// text, order | { seller, item } }`, the offer it is about goes with it if this phone has it.
    /// Answers the hash for the ledger.
    ///
    /// # Errors
    /// As [`Phone::write_words`].
    pub async fn write_words(&self, me: &str, words: &str) -> Result<String, Problem> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct WordsText {
            case: Value,
            text: String,
            #[serde(default)]
            order: Option<String>,
            #[serde(default)]
            seller: Option<String>,
            #[serde(default)]
            item: Option<String>,
        }
        let me: Account = bytes(me)?;
        let w: WordsText = serde_json::from_str(words)?;
        let subject = subject_of(&w.case)?;
        let about = match (w.order, w.seller, w.item) {
            (Some(order), _, _) => self.phone.offer_of_order(&me, &bytes(&order)?).await,
            (None, Some(seller), Some(item)) => {
                let (seller, item) = (bytes(&seller)?, bytes(&item)?);
                let catalog = self.phone.catalog();
                let shown = catalog.by_id(&seller, &item, self.ledger.now());
                let own = || catalog.own(&me).into_iter().find(|o| o.id == item);
                let offer = shown.map(|f| f.offer).or_else(own);
                offer.map(Arc::unwrap_or_clone)
            }
            _ => None,
        };
        Ok(hex(&self
            .phone
            .write_words(&me, &subject, &w.text, about)
            .await?))
    }

    /// Looks at an open case, fetches what this person may read of it and
    /// hands on what is here: `{ jury, decides, party, said: [{ by, mine,
    /// words: { text, at, offer } | null }], deciders, noDesk, reached }`;
    /// „null" when it is over. `subject`: `{ kind: "sale" | "work" | "late" |
    /// "move" | "offer", id }`, a number or 32 bytes as hex.
    ///
    /// # Errors
    /// No such kind; no ledger.
    pub async fn hearing(&self, me: &str, subject: &str) -> Result<String, Problem> {
        let me: Account = bytes(me)?;
        let subject = subject_of(&serde_json::from_str(subject)?)?;
        let Some(h) = self.phone.hearing(&me, &subject).await? else {
            return Ok(Value::Null.to_string());
        };
        // Without the photos: nothing is loaded from elsewhere because one
        // side named it.
        let shown = |o: &Offer| {
            let mut o = o.clone();
            o.photos.clear();
            offer(&o)
        };
        let one = |(by, hash): &(Account, [u8; 32])| {
            let words = h.words.iter().find(|(name, w)| name == hash && w.by == *by);
            json!({
                "by": hex(by),
                "mine": *by == h.me,
                "words": words.map(|(_, w)| json!({
                    "text": w.text,
                    "at": w.at,
                    "offer": w.about.as_ref().map(shown),
                })),
            })
        };
        Ok(json!({
            "jury": h.hearing.jury,
            "decides": h.hearing.readers.contains(&h.me),
            "party": h.hearing.parties.contains(&h.me),
            "parties": h.hearing.parties.iter().map(|p| hex(p)).collect::<Value>(),
            "said": h.hearing.said.iter().map(one).collect::<Value>(),
            "deciders": h.hearing.readers.len(),
            "noDesk": h.no_desk,
            "reached": h.reached,
        })
        .to_string())
    }

    /// Writes a report: `{ about: { kind: "offer", seller, id, seen } |
    /// { kind: "person", account, phone } | { kind: "room", room, title } |
    /// { kind: "message", phone, account, id, text }, cause, words }`, where
    /// what is not known stays away. `signer`: the key of the account as the
    /// ledger writes it. Answers `{ draft, challenge }`; the app lets the key
    /// sign the challenge, and keeps the draft and the proof.
    ///
    /// # Errors
    /// No such kind or cause.
    pub fn write_report(&self, me: &str, text: &str, signer: &str) -> Result<String, Problem> {
        #[derive(Deserialize)]
        struct ReportText {
            about: AboutText,
            cause: String,
            words: String,
        }
        let r: ReportText = serde_json::from_str(text)?;
        let cause = Cause::named(&r.cause).ok_or_else(|| app("cause"))?;
        let signer = DeviceKey::decode_all(&mut hex_of(signer)?.as_slice());
        let signer = signer.map_err(|_| app("signer"))?;
        let about = r.about.subject()?;
        let me = bytes(me)?;
        let draft = self
            .phone
            .write_report(&me, about, cause, &r.words, signer)?;
        let audience = self.phone.catalog().audience();
        let challenge = draft.slip(audience).challenge(audience)?;
        Ok(json!({ "draft": hex(&draft.encode()), "challenge": hex(&challenge) }).to_string())
    }

    /// Gives a report to the hosts for the board: `{ board, noDesk, reached }`,
    /// so many members there are, without a desk, and reached. May be
    /// repeated. `proof`: as the ledger writes it.
    ///
    /// # Errors
    /// As [`Phone::tell_report`].
    pub async fn tell_report(&self, draft: &str, proof: &str) -> Result<String, Problem> {
        let mut draft = Draft::from_bytes(&hex_of(draft)?)?;
        let proof = Proof::decode_all(&mut hex_of(proof)?.as_slice());
        draft.proof = Some(proof.map_err(|_| app("proof"))?);
        let r = self.phone.tell_report(&draft).await?;
        let all = json!({ "board": r.board, "noDesk": r.no_desk, "reached": r.reached });
        Ok(all.to_string())
    }

    /// What was reported, for a member of the board, the most pressing first:
    /// `[{ about, since, offer: found | null, reports: [{ name, by, cause,
    /// words, at, verified }] }]`, `about` as in [`Door::write_report`] and
    /// as the last one says. The offer: as it is for sale now.
    ///
    /// # Errors
    /// As [`Phone::reports`].
    pub async fn reports(&self, me: &str) -> Result<String, Problem> {
        let now = self.ledger.now();
        let shown = |about: &report::Subject| match about {
            report::Subject::Offer { seller, id, .. } => {
                let f = self.phone.catalog().by_id(seller, id, now);
                f.map_or(Value::Null, |f| found(&f))
            }
            _ => Value::Null,
        };
        let case = |(_, case): (report::Name, report::Case)| {
            let last = case.reports.values().max_by_key(|r| r.slip.at)?;
            let one = |r: &report::Report| {
                json!({
                    "name": hex(&r.slip.name()),
                    "by": hex(&r.slip.by),
                    "cause": r.content.cause.name(),
                    "words": r.content.words,
                    "at": r.slip.at,
                    "verified": r.verified,
                })
            };
            Some(json!({
                "about": about_text(&last.content.about),
                "since": case.since(),
                "offer": shown(&last.content.about),
                "reports": case.reports.values().map(one).collect::<Value>(),
            }))
        };
        let all = self.phone.reports(&bytes(me)?).await?;
        Ok(all
            .into_iter()
            .filter_map(case)
            .collect::<Value>()
            .to_string())
    }

    /// The cases this phone has words about, to look after: `[subject]`.
    #[must_use]
    pub fn hearings(&self) -> String {
        let all = self.phone.hearings();
        all.iter().map(subject_text).collect::<Value>().to_string()
    }
}

/// What a report is about, as the app writes it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AboutText {
    kind: String,
    seller: String,
    id: String,
    seen: String,
    account: String,
    phone: String,
    room: String,
    title: String,
    text: String,
}

impl AboutText {
    fn subject(self) -> Result<report::Subject, Problem> {
        let known = |text: &str| match text {
            "" => Ok([0; 32]),
            text => bytes(text),
        };
        Ok(match self.kind.as_str() {
            "offer" => report::Subject::Offer {
                seller: bytes(&self.seller)?,
                id: bytes(&self.id)?,
                seen: known(&self.seen)?,
            },
            "person" => report::Subject::Person {
                account: known(&self.account)?,
                phone: known(&self.phone)?,
            },
            "room" => report::Subject::Room {
                id: bytes(&self.room)?,
                title: self.title,
            },
            "message" => report::Subject::Message {
                phone: known(&self.phone)?,
                account: known(&self.account)?,
                id: bytes(&self.id)?,
                text: self.text,
            },
            _ => return Err(app("kind")),
        })
    }
}

fn about_text(about: &report::Subject) -> Value {
    use report::Subject::{Message, Offer, Person, Room};
    match about {
        Offer { seller, id, seen } => json!({
            "kind": "offer", "seller": hex(seller), "id": hex(id), "seen": hex(seen),
        }),
        Person { account, phone } => json!({
            "kind": "person", "account": hex(account), "phone": hex(phone),
        }),
        Room { id, title } => json!({ "kind": "room", "room": hex(id), "title": title }),
        Message {
            phone,
            account,
            id,
            text,
        } => json!({
            "kind": "message", "phone": hex(phone), "account": hex(account),
            "id": hex(id), "text": text,
        }),
    }
}

fn hex_of(text: &str) -> Result<Vec<u8>, Problem> {
    let bad = || app("not bytes");
    let text = text.trim_start_matches("0x");
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return Err(bad());
    }
    let digits = text.as_bytes().chunks_exact(2);
    digits
        .map(|two| {
            let two = core::str::from_utf8(two).map_err(|_| bad())?;
            u8::from_str_radix(two, 16).map_err(|_| bad())
        })
        .collect()
}

/// `{ kind, id }` as the app names a case.
fn subject_of(v: &Value) -> Result<Subject, Problem> {
    let id = v.get("id");
    let number = || id.and_then(Value::as_u64).ok_or_else(|| app("id"));
    let key = || bytes(id.and_then(Value::as_str).unwrap_or_default());
    Ok(match v.get("kind").and_then(Value::as_str) {
        Some("sale") => Subject::Sale(number()?),
        Some("work") => Subject::Work(number()?),
        Some("late") => Subject::Late(number()?),
        Some("move") => Subject::Move(key()?),
        Some("offer") => Subject::Offer(key()?),
        _ => return Err(app("kind")),
    })
}

fn subject_text(subject: &Subject) -> Value {
    match subject {
        Subject::Sale(n) => json!({ "kind": "sale", "id": n }),
        Subject::Work(n) => json!({ "kind": "work", "id": n }),
        Subject::Late(n) => json!({ "kind": "late", "id": n }),
        Subject::Move(key) => json!({ "kind": "move", "id": hex(key) }),
        Subject::Offer(key) => json!({ "kind": "offer", "id": hex(key) }),
    }
}
