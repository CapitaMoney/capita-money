// SPDX-License-Identifier: AGPL-3.0-only
//! The values of the rules file the market's offers follow
//! (`market.offers.*`, `market.postage.*`). Read by hosts from
//! `rules/alpha.toml`, by the app from `features/market/rules.js`.

use crate::banned::Pattern;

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
    /// `market.offers.changes_per_day`: new versions of one shelf a host
    /// takes a day.
    pub changes_per_day: u32,
    /// `market.offers.banned_words`.
    pub banned: Vec<Pattern>,
    /// `market.offers.guards`: keys whose word takes an offer down.
    pub guards: Vec<[u8; 32]>,
    /// `market.postage.effort_fee`: what a seller gets on top for packing
    /// and posting, in Capita cents (rule 7).
    pub effort_fee: u64,
}
