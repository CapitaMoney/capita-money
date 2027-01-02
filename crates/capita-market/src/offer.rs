// SPDX-License-Identifier: AGPL-3.0-only
//! One offer: bytes named by their SHA-256. A shelf ([`crate::shelf`]) names
//! the hash, so an offer needs no signature of its own, and a changed offer
//! is another hash under the same [`Offer::id`].

use std::collections::BTreeSet;

use capita_keys::encoding::sha256;

use crate::bytes::{flag, put_text, text_of, u64_of, Reader};
use crate::countries::{self, Act};
use crate::rules::MarketRules;
use crate::ticket::MAX_RING;
use crate::{Fault, Hash};

/// Version byte of the encoding.
const VERSION: u8 = 8;
/// The byte of an offer without an age mark.
const NO_AGE: u8 = u8::MAX;
/// The byte of an offer without a label.
const NO_LABEL: u8 = 0;
/// The number of an offer outside the 1-cent corner.
const NO_CORNER: u16 = 0;
/// The minutes of an offer that is no ticket.
const NO_TICKET: u16 = 0;
/// The highest price: beyond every wallet, below every overflow.
pub const MAX_PRICE: u64 = 100_000_000_000;
/// Most zones a seller names for the cash postage.
pub const MAX_ZONES: usize = 40;
/// Longest place („79098 Freiburg").
pub const MAX_PLACE: usize = 60;
/// Most works in one package (`pallet_capita_works::MOST_IN_PACKAGE`).
pub const MAX_PARTS: usize = 50;
/// The largest offer as bytes, whatever the rules allow.
pub const MAX_OFFER: usize = 64 * 1024;

/// What is offered (rule 7, step 1: digital goods and services, and the
/// flea market).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A digital work: a file of the registry (rules 27 and 28).
    Work,
    /// A tangible thing, new or used.
    Thing,
    /// Work done for the buyer and delivered online.
    Service,
}

/// A category: its byte, its name for the app, what may stand in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Category {
    /// The byte on the wire. Never given to another category.
    pub code: u8,
    /// The name; the app has the words.
    pub name: &'static str,
    /// What stands in it.
    pub kind: Kind,
}

const fn category(code: u8, name: &'static str, kind: Kind) -> Category {
    Category { code, name, kind }
}

/// All categories. A list to begin with (ADR 0090): new ones may be added,
/// a code is never used twice.
pub const CATEGORIES: &[Category] = &[
    category(1, "music", Kind::Work),
    category(2, "books", Kind::Work),
    category(3, "pictures", Kind::Work),
    category(4, "courses", Kind::Work),
    category(5, "software", Kind::Work),
    category(6, "patterns", Kind::Work),
    category(7, "films", Kind::Work),
    category(9, "other-works", Kind::Work),
    category(20, "home", Kind::Thing),
    category(21, "clothing", Kind::Thing),
    category(22, "electronics", Kind::Thing),
    category(23, "media", Kind::Thing),
    category(24, "children", Kind::Thing),
    category(25, "tools", Kind::Thing),
    category(26, "leisure", Kind::Thing),
    category(27, "handmade", Kind::Thing),
    category(39, "other-things", Kind::Thing),
    category(40, "language", Kind::Service),
    category(41, "design", Kind::Service),
    category(42, "lessons", Kind::Service),
    category(43, "computer", Kind::Service),
    category(44, "advice", Kind::Service),
    category(59, "other-services", Kind::Service),
];

/// What the seller says a digital work is beside its category: that it is
/// only a piece of something, or not finished. The code and the name; the
/// app has the words. A list to begin with (ADR 0151): new ones may be
/// added, a code is never used twice.
pub const LABELS: &[(u8, &str)] = &[
    (1, "snippet"),
    (2, "outtake"),
    (3, "demo"),
    (4, "draft"),
    (5, "live"),
    (6, "rehearsal"),
    (7, "extra"),
];

/// The category of a code.
#[must_use]
pub fn category_of(code: u8) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.code == code)
}

/// A photo of an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Photo {
    /// The SHA-256 of its bytes.
    pub sha256: Hash,
    /// How many bytes.
    pub bytes: u32,
}

/// A large file of a digital work, as hosts of files keep it
/// ([`capita_chat_net::files`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileRef {
    /// Its name: the hash of its piece list.
    pub id: Hash,
    /// How many bytes.
    pub bytes: u32,
}

/// Where the cash for the postage goes: a country, or everywhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Zone {
    /// A country, by its two letters (ISO 3166).
    Country([u8; 2]),
    /// Every country not named.
    World,
}

/// What a parcel costs in cash, beside the Capita (rule 7: not fixed, paid
/// straight to the seller; the app only shows it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Postage {
    /// To where.
    pub zone: Zone,
    /// Hundredths of the currency: postage and packaging.
    pub cash: u32,
    /// The currency (ISO 4217).
    pub currency: [u8; 3],
}

/// How the buyer gets it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ways {
    /// Online: a download, or the result of the work.
    pub online: bool,
    /// Picked up at [`Offer::place`].
    pub pick_up: bool,
    /// Sent by post to these zones; empty: not sent.
    pub post: Vec<Postage>,
}

/// One offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// Stays the same through every change: for a digital work the SHA-256
    /// of its file, for a package its name in the registry, else 32 random
    /// bytes. It is the item on the ledger.
    pub id: [u8; 32],
    /// What it is.
    pub kind: Kind,
    /// [`Category::code`].
    pub category: u8,
    /// One line.
    pub title: String,
    /// The description.
    pub text: String,
    /// The language of both (two or three small letters).
    pub lang: String,
    /// In Capita cents, free (rule 2: the app only recommends). Of a gift
    /// ([`Offer::gift`]) what its giver would like in thanks.
    pub price: u64,
    /// Photos, the best first.
    pub photos: Vec<Photo>,
    /// The work itself, **locked** ([`capita_chat_net::files::locked`]):
    /// everybody may have this file, only a buyer gets the key
    /// ([`crate::order::WorkKey`]). Empty: the seller sends it another way.
    pub work: Option<FileRef>,
    /// A piece of it to hear, read or see before buying, open to everybody.
    pub sample: Option<FileRef>,
    /// The country the thing is in (two capital letters), if it is one.
    pub country: Option<[u8; 2]>,
    /// The town, as the seller writes it; public.
    pub place: String,
    /// How the buyer gets it.
    pub ways: Ways,
    /// The day it was first offered (days since 1970-01-01).
    pub since: u32,
    /// „Nothing on the list of what is banned" (rule 13).
    pub declared: bool,
    /// From what age it is fit to be seen, in the seller's word
    /// ([`crate::age`]); `None`: not marked.
    pub age: Option<u8>,
    /// A code of [`LABELS`], for digital works.
    pub label: Option<u8>,
    /// A package (ADR 0152): the works sold here together, by the ids of
    /// their own offers, in the order the seller likes. Empty: no package.
    /// Files and samples stand at those offers.
    pub parts: Vec<[u8; 32]>,
    /// In the 1-cent corner (ADR 0153): how many steps it costs at most. For
    /// a work its place on the ledger, for a package the sum of its works'.
    /// `None`: not there.
    pub corner: Option<u16>,
    /// A copy of the work in lesser quality, locked with a key of its own,
    /// for whoever has a listening ticket of this seller (ADR 0154).
    pub listen: Option<FileRef>,
    /// A listening ticket (ADR 0154): so many minutes all works of this
    /// seller that have such a copy can be heard. Its [`Offer::work`] is the
    /// locked ring with the keys of the copies ([`crate::ticket::Ring`]).
    pub ticket: Option<u16>,
    /// „Free, Capita welcome" (rule 45): a thing given away where it is. It
    /// cannot be bought: who likes sends the giver something in thanks, as a
    /// payment like any other, which is no sale.
    pub gift: bool,
}

fn is_country(c: [u8; 2]) -> bool {
    c.iter().all(u8::is_ascii_uppercase)
}

fn is_lang(s: &str) -> bool {
    (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase())
}

/// Text people read: no control signs but line breaks, and none that turn
/// the writing direction of what stands beside it.
fn is_readable(text: &str, lines: bool) -> bool {
    text.chars().all(|c| {
        (lines && c == '\n')
            || !(c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    })
}

impl Offer {
    /// Whether nothing in its words steers a text. All that
    /// [`Offer::from_bytes`] takes may still be shown to people.
    #[must_use]
    pub fn reads_straight(&self) -> bool {
        is_readable(&self.title, false)
            && is_readable(&self.text, true)
            && is_readable(&self.place, false)
            && is_lang(&self.lang)
    }

    /// The offer as bytes.
    ///
    /// # Errors
    /// A field longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = Vec::with_capacity(self.text.len().saturating_add(256));
        out.push(VERSION);
        out.extend_from_slice(&self.id);
        out.push(match self.kind {
            Kind::Work => 0,
            Kind::Thing => 1,
            Kind::Service => 2,
        });
        out.push(self.category);
        put_text(&mut out, &self.title, "title")?;
        put_text(&mut out, &self.text, "text")?;
        put_text(&mut out, &self.lang, "language")?;
        out.extend_from_slice(&self.price.to_le_bytes());
        out.push(u8::try_from(self.photos.len()).map_err(|_| Fault::Field("photos"))?);
        for p in &self.photos {
            out.extend_from_slice(&p.sha256);
            out.extend_from_slice(&p.bytes.to_le_bytes());
        }
        for f in [&self.work, &self.sample, &self.listen] {
            out.push(u8::from(f.is_some()));
            if let Some(f) = f {
                out.extend_from_slice(&f.id);
                out.extend_from_slice(&f.bytes.to_le_bytes());
            }
        }
        out.extend_from_slice(&self.country.unwrap_or_default());
        put_text(&mut out, &self.place, "place")?;
        out.push(u8::from(self.ways.online));
        out.push(u8::from(self.ways.pick_up));
        out.push(u8::try_from(self.ways.post.len()).map_err(|_| Fault::Field("postage"))?);
        for p in &self.ways.post {
            out.extend_from_slice(&match p.zone {
                Zone::Country(c) => c,
                Zone::World => [0, 0],
            });
            out.extend_from_slice(&p.cash.to_le_bytes());
            out.extend_from_slice(&p.currency);
        }
        out.extend_from_slice(&self.since.to_le_bytes());
        out.push(u8::from(self.declared));
        out.push(self.age.unwrap_or(NO_AGE));
        out.push(self.label.unwrap_or(NO_LABEL));
        out.push(u8::try_from(self.parts.len()).map_err(|_| Fault::Field("parts"))?);
        for part in &self.parts {
            out.extend_from_slice(part);
        }
        out.extend_from_slice(&self.corner.unwrap_or(NO_CORNER).to_le_bytes());
        out.extend_from_slice(&self.ticket.unwrap_or(NO_TICKET).to_le_bytes());
        out.push(u8::from(self.gift));
        Ok(out)
    }

    /// Reads what [`Offer::to_bytes`] wrote. Says nothing about whether the
    /// offer holds ([`Offer::check`]).
    ///
    /// # Errors
    /// Bytes that are no offer.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_OFFER {
            return Err(Fault::Malformed("offer too long"));
        }
        let mut r = Reader::new(bytes);
        if r.u8("offer version")? != VERSION {
            return Err(Fault::Malformed("offer version"));
        }
        let id = r.array("id")?;
        let kind = match r.u8("kind")? {
            0 => Kind::Work,
            1 => Kind::Thing,
            2 => Kind::Service,
            _ => return Err(Fault::Malformed("kind")),
        };
        let category = r.u8("category")?;
        let title = text_of(&mut r, "title")?;
        let text = text_of(&mut r, "text")?;
        let lang = text_of(&mut r, "language")?;
        let price = u64_of(&mut r, "price")?;
        let count = r.u8("photos")?;
        let mut photos = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            photos.push(Photo {
                sha256: r.array("photo")?,
                bytes: r.u32("photo")?,
            });
        }
        let mut file = || {
            Ok::<_, Fault>(match flag(&mut r, "file")? {
                false => None,
                true => Some(FileRef {
                    id: r.array("file")?,
                    bytes: r.u32("file")?,
                }),
            })
        };
        let (work, sample, listen) = (file()?, file()?, file()?);
        let country: [u8; 2] = r.array("country")?;
        let place = text_of(&mut r, "place")?;
        let online = flag(&mut r, "online")?;
        let pick_up = flag(&mut r, "pick-up")?;
        let count = r.u8("postage")?;
        let mut post = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let zone: [u8; 2] = r.array("zone")?;
            post.push(Postage {
                zone: if zone == [0, 0] {
                    Zone::World
                } else {
                    Zone::Country(zone)
                },
                cash: r.u32("postage")?,
                currency: r.array("currency")?,
            });
        }
        let since = r.u32("since")?;
        let declared = flag(&mut r, "declared")?;
        let age = r.u8("age")?;
        let label = r.u8("label")?;
        let count = r.u8("parts")?;
        let mut parts = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            parts.push(r.array("part")?);
        }
        let corner = u16::from_le_bytes(r.array("corner")?);
        let ticket = u16::from_le_bytes(r.array("ticket")?);
        let gift = flag(&mut r, "gift")?;
        r.end("offer")?;
        Ok(Self {
            id,
            kind,
            category,
            title,
            text,
            lang,
            price,
            photos,
            work,
            sample,
            country: (country != [0, 0]).then_some(country),
            place,
            ways: Ways {
                online,
                pick_up,
                post,
            },
            since,
            declared,
            age: (age != NO_AGE).then_some(age),
            label: (label != NO_LABEL).then_some(label),
            parts,
            corner: (corner != NO_CORNER).then_some(corner),
            listen,
            ticket: (ticket != NO_TICKET).then_some(ticket),
            gift,
        })
    }

    /// The hash a shelf names it by.
    ///
    /// # Errors
    /// As [`Offer::to_bytes`].
    pub fn hash(&self) -> Result<Hash, Fault> {
        Ok(sha256(&self.to_bytes()?))
    }

    /// Whether the offer may stand on a shelf: [`Offer::check_form`], and
    /// the law of the country it names has nothing against it.
    ///
    /// # Errors
    /// The first thing wrong with it.
    pub fn check(&self, rules: &MarketRules) -> Result<(), Fault> {
        self.check_form(rules)?;
        match self.country {
            None => Ok(()),
            here => countries::check(&rules.countries, Act::Sell, self.category, here),
        }
    }

    /// Whether the offer is one: every field within the rules, fields that
    /// fit each other, nothing banned by its title. Whose it is, and whether
    /// they may sell it, is asked elsewhere ([`crate::chain`]).
    ///
    /// # Errors
    /// The first thing wrong with it.
    pub fn check_form(&self, rules: &MarketRules) -> Result<(), Fault> {
        let field = |ok: bool, name| if ok { Ok(()) } else { Err(Fault::Field(name)) };
        let title = self.title.chars().count();
        field(
            title <= rules.title_chars
                && !self.title.trim().is_empty()
                && is_readable(&self.title, false),
            "title",
        )?;
        field(
            self.text.chars().count() <= rules.text_chars && is_readable(&self.text, true),
            "text",
        )?;
        field(is_lang(&self.lang), "language")?;
        field((1..=MAX_PRICE).contains(&self.price), "price")?;
        field(
            category_of(self.category).is_some_and(|c| c.kind == self.kind),
            "category",
        )?;
        let largest = u32::try_from(rules.photo_bytes).unwrap_or(u32::MAX);
        field(
            self.photos.len() <= rules.photos
                && self.photos.iter().all(|p| (1..=largest).contains(&p.bytes)),
            "photos",
        )?;
        for (file, most, name) in [
            (&self.work, rules.file_bytes, "work"),
            (&self.sample, rules.sample_bytes, "sample"),
            (&self.listen, rules.file_bytes, "listen"),
        ] {
            let fits = |f: &FileRef| self.kind == Kind::Work && (1..=most).contains(&f.bytes);
            field(file.as_ref().is_none_or(fits), name)?;
        }
        field(
            self.work.is_none() || self.work.map(|f| f.id) != self.sample.map(|f| f.id),
            "sample",
        )?;
        field(
            self.place.chars().count() <= MAX_PLACE && is_readable(&self.place, false),
            "place",
        )?;
        field(self.country.is_none_or(is_country), "country")?;
        field(self.age.is_none_or(|a| rules.ages.contains(&a)), "age")?;
        let labelled = |l: u8| self.kind == Kind::Work && LABELS.iter().any(|(c, _)| *c == l);
        field(self.label.is_none_or(labelled), "label")?;
        self.check_parts()?;
        self.check_listening(rules)?;
        self.check_corner(rules)?;
        self.check_ways()?;
        if !self.declared {
            return Err(Fault::NotDeclared);
        }
        crate::banned::check(self, &rules.banned).map(|_| ())
    }

    /// A package has two works or more, each once, and no file of its own.
    fn check_parts(&self) -> Result<(), Fault> {
        let each: BTreeSet<_> = self.parts.iter().collect();
        let fits = self.kind == Kind::Work
            && self.work.is_none()
            && self.sample.is_none()
            && (2..=MAX_PARTS).contains(&self.parts.len())
            && each.len() == self.parts.len()
            && !each.contains(&self.id);
        if self.parts.is_empty() || fits {
            Ok(())
        } else {
            Err(Fault::Field("parts"))
        }
    }

    /// A copy for listening stands beside the work it is of, and is neither
    /// that nor the free sample. A ticket has the ring of keys and nothing
    /// else a work can have.
    fn check_listening(&self, rules: &MarketRules) -> Result<(), Fault> {
        if let Some(copy) = &self.listen {
            let others = [self.work, self.sample];
            if self.work.is_none() || others.into_iter().flatten().any(|f| f.id == copy.id) {
                return Err(Fault::Field("listen"));
            }
        }
        let Some(minutes) = self.ticket else {
            return Ok(());
        };
        let bare = self.kind == Kind::Work
            && self.sample.is_none()
            && self.listen.is_none()
            && self.parts.is_empty()
            && self.corner.is_none()
            && self.label.is_none();
        let ring = |f: FileRef| usize::try_from(f.bytes).is_ok_and(|n| n <= MAX_RING);
        if bare && self.work.is_some_and(ring) && (1..=rules.tickets.longest).contains(&minutes) {
            Ok(())
        } else {
            Err(Fault::Field("ticket"))
        }
    }

    /// In the corner stand digital works, for no more than their place
    /// allows. That the place is theirs says the ledger
    /// ([`crate::chain::Ledger::work`]).
    fn check_corner(&self, rules: &MarketRules) -> Result<(), Fault> {
        let Some(steps) = self.corner else {
            return Ok(());
        };
        if self.kind != Kind::Work
            || !(1..=rules.corner.most_steps(self.parts.len())).contains(&steps)
        {
            return Err(Fault::Field("corner"));
        }
        if self.price > rules.corner.step.saturating_mul(steps.into()) {
            return Err(Fault::Field("price"));
        }
        Ok(())
    }

    /// What it takes to get it, in cents: nothing for a gift.
    #[must_use]
    pub fn asks(&self) -> u64 {
        if self.gift {
            0
        } else {
            self.price
        }
    }

    /// Whether it is a package.
    #[must_use]
    pub fn is_package(&self) -> bool {
        !self.parts.is_empty()
    }

    /// Whether it is a listening ticket.
    #[must_use]
    pub fn is_ticket(&self) -> bool {
        self.ticket.is_some()
    }

    /// Whether a package fits the other offers of its seller: each of its
    /// works is on sale alone as well, with its file, and the package is
    /// marked for no younger people than any of them. An unmarked work may
    /// be for adults only (`safety.unmarked_hidden`), so a marked package
    /// takes it only with the highest mark; it may also be shown to all, so
    /// an unmarked package takes none that is marked for some. `ages`: the
    /// marks there are. A package stands in the 1-cent corner only with works
    /// that do, for what they may cost together. A ticket stands only where
    /// there is something to hear, and is marked for no younger people than
    /// that (`heard`: the age marks of the offers with a copy for
    /// listening). Every other offer fits.
    ///
    /// # Errors
    /// [`Fault::Field`]: „parts", „age", „corner" or „ticket".
    pub fn goes_with<'a>(
        &self,
        ages: &[u8],
        alone: impl Fn(&[u8; 32]) -> Option<&'a Self>,
        heard: &[Option<u8>],
    ) -> Result<(), Fault> {
        if self.is_ticket() {
            if heard.is_empty() {
                return Err(Fault::Field("ticket"));
            }
            if !heard.iter().all(|song| self.fits_age(*song, ages)) {
                return Err(Fault::Field("age"));
            }
        }
        let mut steps = Some(0_u16);
        for part in &self.parts {
            let sold = |o: &&Self| !o.is_package() && !o.is_ticket() && o.work.is_some();
            let work = alone(part).filter(sold);
            let work = work.ok_or(Fault::Field("parts"))?;
            if !self.fits_age(work.age, ages) {
                return Err(Fault::Field("age"));
            }
            steps = steps.zip(work.corner).and_then(|(a, b)| a.checked_add(b));
        }
        if self.is_package() && self.corner.is_some() && self.corner != steps {
            return Err(Fault::Field("corner"));
        }
        Ok(())
    }

    /// Whether who may see this offer may see something with that mark, too;
    /// what has none may be for adults.
    pub(crate) fn fits_age(&self, of: Option<u8>, ages: &[u8]) -> bool {
        match (self.age, of) {
            (Some(own), Some(of)) => of <= own,
            (own @ Some(_), None) => own == ages.iter().max().copied(),
            (None, of @ Some(_)) => of == ages.iter().min().copied(),
            (None, None) => true,
        }
    }

    /// The works a buyer gets the keys of: the parts of a package, or the
    /// work itself (for a ticket its ring).
    #[must_use]
    pub fn works(&self) -> Vec<[u8; 32]> {
        if self.is_package() {
            self.parts.clone()
        } else {
            self.work.iter().map(|_| self.id).collect()
        }
    }

    fn check_ways(&self) -> Result<(), Fault> {
        let field = |ok: bool, name| if ok { Ok(()) } else { Err(Fault::Field(name)) };
        let w = &self.ways;
        match self.kind {
            // Rule 7: a thing is picked up or sent; it is somewhere.
            Kind::Thing => {
                field(!w.online && (w.pick_up || !w.post.is_empty()), "delivery")?;
                field(self.country.is_some(), "country")?;
                field(!w.pick_up || !self.place.trim().is_empty(), "place")?;
            }
            // Work in person is a later step (rule 7).
            Kind::Work | Kind::Service => {
                field(w.online && !w.pick_up && w.post.is_empty(), "delivery")?;
            }
        }
        // What is given away is fetched: a parcel needs an address, and that
        // travels only with a purchase.
        field(
            !self.gift || (self.kind == Kind::Thing && w.post.is_empty()),
            "gift",
        )?;
        field(w.post.len() <= MAX_ZONES, "postage")?;
        let mut zones: Vec<Zone> = w.post.iter().map(|p| p.zone).collect();
        zones.sort_unstable();
        let named = zones.len();
        zones.dedup();
        field(
            zones.len() == named
                && w.post.iter().all(|p| {
                    p.currency.iter().all(u8::is_ascii_uppercase)
                        && match p.zone {
                            Zone::Country(c) => is_country(c),
                            Zone::World => true,
                        }
                }),
            "postage",
        )
    }

    /// Its large files.
    pub fn files(&self) -> impl Iterator<Item = &FileRef> {
        self.work.iter().chain(&self.sample).chain(&self.listen)
    }

    /// The cash postage to a country, if the seller sends there.
    #[must_use]
    pub fn postage_to(&self, country: [u8; 2]) -> Option<&Postage> {
        let to = |zone| self.ways.post.iter().find(move |p| p.zone == zone);
        to(Zone::Country(country)).or_else(|| to(Zone::World))
    }
}
