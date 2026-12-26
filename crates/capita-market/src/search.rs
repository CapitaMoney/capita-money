// SPDX-License-Identifier: AGPL-3.0-only
//! Looking through the offers, on the phone itself. Hosts are never asked
//! „who sells X": the phone holds the shelves and looks alone, so nobody
//! learns what a person looks for.

use std::collections::{BTreeMap, BTreeSet};

use capita_keys::encoding::blake2_256;

use crate::banned::fold;
use crate::catalog::Found;
use crate::offer::Kind;
use crate::Account;

/// In which order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// What fits the words best, then the newest.
    #[default]
    Best,
    /// The newest first.
    Newest,
    /// The cheapest first.
    Cheapest,
    /// The dearest first.
    Dearest,
}

/// What somebody looks for. Empty fields ask for nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Words; every one of them has to begin a word of the offer.
    pub words: String,
    /// Only these kinds.
    pub kind: Option<Kind>,
    /// Only these categories.
    pub categories: Vec<u8>,
    /// Only works with one of these labels ([`crate::offer::LABELS`]).
    pub labels: Vec<u8>,
    /// Only the 1-cent corner.
    pub corner: bool,
    /// Only listening tickets.
    pub tickets: bool,
    /// Only what is given away.
    pub gifts: bool,
    /// Only texts in this language.
    pub lang: Option<String>,
    /// Where the buyer is: things not sent there and not in this country
    /// are left out.
    pub country: Option<[u8; 2]>,
    /// Only what can be picked up, at a place that begins so (a town, or
    /// the first digits of its code).
    pub near: Option<String>,
    /// Not cheaper (cents).
    pub min: Option<u64>,
    /// Not dearer (cents).
    pub max: Option<u64>,
    /// Only this seller.
    pub seller: Option<Account>,
    /// Sellers this person has hidden.
    pub hidden: BTreeSet<Account>,
    /// The order.
    pub sort: Sort,
    /// Mixes what is equal otherwise: the phone draws a number, so that no
    /// seller can work out how to stand first (rule 37: slots are by public
    /// rule, never bought).
    pub shuffle: u64,
}

/// Whether every word begins a word of the title (counts double) or of the
/// rest; how well it fits.
fn fits(words: &[&str], f: &Found) -> Option<u32> {
    let title = fold(&f.offer.title);
    let rest = fold(&format!("{} {}", f.offer.text, f.offer.place));
    let begins = |text: &str, w: &str| text.split(' ').any(|t| t.starts_with(w));
    words.iter().try_fold(0u32, |sum, w| {
        let points = if title.split(' ').any(|t| t == *w) {
            3
        } else if begins(&title, w) {
            2
        } else if begins(&rest, w) {
            1
        } else {
            return None;
        };
        Some(sum.saturating_add(points))
    })
}

impl Query {
    fn takes(&self, f: &Found) -> bool {
        let o = &f.offer;
        let near = self.near.as_deref().map(fold).filter(|n| !n.is_empty());
        self.kind.is_none_or(|k| k == o.kind)
            && (self.categories.is_empty() || self.categories.contains(&o.category))
            && (self.labels.is_empty() || o.label.is_some_and(|l| self.labels.contains(&l)))
            && (!self.corner || o.corner.is_some())
            && (!self.tickets || o.is_ticket())
            && (!self.gifts || o.gift)
            && self.lang.as_ref().is_none_or(|l| *l == o.lang)
            && self.seller.is_none_or(|s| s == f.seller)
            && !self.hidden.contains(&f.seller)
            && self.min.is_none_or(|m| o.asks() >= m)
            && self.max.is_none_or(|m| o.asks() <= m)
            && self.country.is_none_or(|c| {
                o.kind != Kind::Thing
                    || o.postage_to(c).is_some()
                    || (o.ways.pick_up && o.country == Some(c))
            })
            && near.is_none_or(|n| {
                o.ways.pick_up && {
                    let place = fold(&o.place);
                    place.starts_with(&n) || place.contains(&format!(" {n}"))
                }
            })
    }

    fn place(&self, f: &Found) -> [u8; 32] {
        blake2_256(&[&self.shuffle.to_le_bytes()[..], &f.hash, &f.seller].concat())
    }

    /// The offers that fit, in order.
    #[must_use]
    pub fn run(&self, offers: Vec<Found>) -> Vec<Found> {
        let folded = fold(&self.words);
        let words: Vec<&str> = folded.split(' ').filter(|w| !w.is_empty()).collect();
        let mut found: Vec<(u32, Found)> = offers
            .into_iter()
            .filter(|f| self.takes(f))
            .filter_map(|f| fits(&words, &f).map(|p| (p, f)))
            .collect();
        found.sort_by(|(pa, a), (pb, b)| {
            let newer = b.offer.since.cmp(&a.offer.since);
            let first = match self.sort {
                Sort::Best => pb.cmp(pa).then(newer),
                Sort::Newest => newer,
                Sort::Cheapest => a.offer.asks().cmp(&b.offer.asks()),
                Sort::Dearest => b.offer.asks().cmp(&a.offer.asks()),
            };
            first.then_with(|| self.place(a).cmp(&self.place(b)))
        });
        found.into_iter().map(|(_, f)| f).collect()
    }
}

/// How many offers there are at each price (rule 37: „1 given articles:
/// 230 · 2 given articles: 32"): every price up to `whole` cents that some
/// offer has.
#[must_use]
pub fn tiers(offers: &[Found], whole: u64) -> BTreeMap<u64, usize> {
    let mut out = BTreeMap::new();
    for f in offers
        .iter()
        .filter(|f| !f.offer.gift && f.offer.price <= whole)
    {
        let n: &mut usize = out.entry(f.offer.price).or_default();
        *n = n.saturating_add(1);
    }
    out
}
