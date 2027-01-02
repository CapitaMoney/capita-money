// SPDX-License-Identifier: AGPL-3.0-only
//! The values of the rules file the market's offers follow
//! (`market.offers.*`, `market.postage.*`). Read by hosts from
//! `rules/alpha.toml`, by the app from `features/market/rules.js`.

use crate::banned::Pattern;
use crate::countries::Line;
use crate::report::ReportRules;

/// The values of the 1-cent corner (`market.corner.*`, ADR 0153).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerRules {
    /// `without_id`: whether somebody without an ID may sell there.
    pub without_id: bool,
    /// `most`: places of one seller.
    pub most: u16,
    /// `step`: cents one place higher adds to the highest price.
    pub step: u64,
    /// `seller_file_bytes`: all works and samples of a seller without an ID.
    pub seller_file_bytes: u64,
}

impl CornerRules {
    /// The most steps an offer of so many works may name; none is a work.
    #[must_use]
    pub fn most_steps(&self, parts: usize) -> u16 {
        let parts = u16::try_from(parts.max(1)).unwrap_or(u16::MAX);
        self.most.saturating_mul(parts)
    }
}

/// The values of listening tickets (`market.tickets.*`, ADR 0154).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketRules {
    /// `longest`: minutes of a ticket at most.
    pub longest: u16,
    /// `off_within`: seconds after its purchase in which a ticket's price
    /// comes off another purchase.
    pub off_within: u64,
    /// `goods.earnings_hold` in seconds: so old has a work to be in the
    /// registry to be heard with a ticket. The earnings of a new work wait
    /// so long for somebody to object; those of a ticket do not.
    pub hold: u64,
}

/// See the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketRules {
    /// `market.open`: closed, nothing is taken, given or bought.
    pub open: bool,
    /// `market.offers.days`: how long a signed shelf holds.
    pub days: u32,
    /// `market.offers.most`: offers of one seller.
    pub most: usize,
    /// `market.offers.title_chars`.
    pub title_chars: usize,
    /// `market.offers.text_chars`.
    pub text_chars: usize,
    /// `market.offers.photos`: photos of one offer.
    pub photos: usize,
    /// `market.offers.photo_bytes`: the largest photo.
    pub photo_bytes: usize,
    /// `market.offers.seller_bytes`: all photos of one seller together.
    pub seller_bytes: usize,
    /// `market.offers.file_bytes`: the largest work, locked.
    pub file_bytes: u32,
    /// `market.offers.sample_bytes`: the largest free sample.
    pub sample_bytes: u32,
    /// `market.offers.seller_file_bytes`: all works and samples of one
    /// seller together.
    pub seller_file_bytes: u64,
    /// `market.offers.changes_per_day`: new versions of one shelf a host
    /// takes a day.
    pub changes_per_day: u32,
    /// `market.offers.banned_words`.
    pub banned: Vec<Pattern>,
    /// `market.offers.countries`.
    pub countries: Vec<Line>,
    /// `market.offers.guards`: keys whose word takes an offer down.
    pub guards: Vec<[u8; 32]>,
    /// `safety.ages`: the age marks there are.
    pub ages: Vec<u8>,
    /// `market.postage.effort_fee`: what a seller gets on top for packing
    /// and posting, in Capita cents (rule 7).
    pub effort_fee: u64,
    /// `market.corner.*`.
    pub corner: CornerRules,
    /// `market.tickets.*`.
    pub tickets: TicketRules,
    /// `safety.report*`.
    pub reports: ReportRules,
    /// `market.escrow.keep_ended`: so many seconds after its end the ledger
    /// forgets a sale, but for one that was given back: that one at once.
    pub keep_ended: u64,
}

#[cfg(feature = "rulefile")]
impl MarketRules {
    /// The values of a rules file.
    ///
    /// # Errors
    /// A guard's key or a line of the banned words that cannot be read.
    pub fn read(set: &capita_rulefile::RuleSet) -> Result<Self, String> {
        fn key(hex: &str) -> Option<[u8; 32]> {
            let mut out = [0u8; 32];
            for (i, o) in out.iter_mut().enumerate() {
                let at = i.checked_mul(2)?;
                *o = u8::from_str_radix(hex.get(at..at.checked_add(2)?)?, 16).ok()?;
            }
            Some(out)
        }
        let size = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
        let (m, o) = (&set.market, &set.market.offers);
        let t = &m.tickets;
        let longest = t.longest.value.0.secs().checked_div(60).unwrap_or(0);
        Ok(Self {
            open: m.open.value,
            days: o.days.value,
            most: size(o.most.value),
            title_chars: size(o.title_chars.value),
            text_chars: size(o.text_chars.value),
            photos: size(o.photos.value),
            photo_bytes: size(o.photo_bytes.value),
            seller_bytes: size(o.seller_bytes.value),
            file_bytes: o.file_bytes.value,
            sample_bytes: o.sample_bytes.value,
            seller_file_bytes: u64::from(o.seller_file_bytes.value),
            changes_per_day: o.changes_per_day.value,
            banned: o
                .banned_words
                .value
                .iter()
                .map(|w| Pattern::read(w).ok_or(format!("market.offers.banned_words: {w}")))
                .collect::<Result<_, _>>()?,
            countries: o
                .countries
                .value
                .iter()
                .map(|l| Line::read(l).ok_or(format!("market.offers.countries: {l}")))
                .collect::<Result<_, _>>()?,
            guards: o
                .guards
                .value
                .iter()
                .map(|k| key(k).ok_or(format!("market.offers.guards: {k}")))
                .collect::<Result<_, _>>()?,
            ages: set.safety.ages.value.clone(),
            effort_fee: m.postage.effort_fee.value.0.cents(),
            corner: CornerRules {
                without_id: m.corner.without_id.value,
                most: m.corner.most.value,
                step: m.corner.step.value.0.cents(),
                seller_file_bytes: u64::from(m.corner.seller_file_bytes.value),
            },
            reports: ReportRules::read(set),
            keep_ended: m.escrow.keep_ended.value.0.secs(),
            tickets: TicketRules {
                longest: u16::try_from(longest).map_err(|e| e.to_string())?,
                off_within: t.off_within.value.0.secs(),
                hold: set.goods.earnings_hold.value.0.secs(),
            },
        })
    }
}
