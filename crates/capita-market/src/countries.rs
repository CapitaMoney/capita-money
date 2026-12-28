// SPDX-License-Identifier: AGPL-3.0-only
//! What the law of one country bans (rule 13, ADR 0194): a table of lines,
//! `market.offers.countries`, empty to begin with. What is banned almost
//! everywhere is in [`crate::banned`].
//!
//! Who can look at a line is whoever knows the country:
//! - a thing says where it is, so everybody checks that it may be sold
//!   there ([`crate::offer::Offer::check`]);
//! - work done online says nothing of its seller's country, and no purchase
//!   says one of its buyer's. Only their own phones know, and only they
//!   check ([`crate::phone::Phone::live_in`]). Nobody else is told.

use crate::offer::{category_of, Kind, CATEGORIES};
use crate::Fault;

/// Two capital letters (ISO 3166).
pub type Country = [u8; 2];

/// What somebody does with an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Offers it.
    Sell,
    /// Buys it.
    Buy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Everything,
    Kind(Kind),
    Category(u8),
}

/// One line: `country/what`, or `country/what/act`. What: `*`, a kind
/// (`works`, `things`, `services`) or the name of a category. The act:
/// `sell` or `buy`; without one, both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    country: Country,
    what: What,
    act: Option<Act>,
}

impl Line {
    /// Reads a line; `None` if it is none.
    #[must_use]
    pub fn read(line: &str) -> Option<Self> {
        let mut parts = line.split('/');
        let country: Country = parts.next()?.as_bytes().try_into().ok()?;
        let what = match parts.next()? {
            "*" => What::Everything,
            "works" => What::Kind(Kind::Work),
            "things" => What::Kind(Kind::Thing),
            "services" => What::Kind(Kind::Service),
            name => What::Category(CATEGORIES.iter().find(|c| c.name == name)?.code),
        };
        let act = match parts.next() {
            None => None,
            Some("sell") => Some(Act::Sell),
            Some("buy") => Some(Act::Buy),
            Some(_) => return None,
        };
        (parts.next().is_none() && country.iter().all(u8::is_ascii_uppercase)).then_some(Self {
            country,
            what,
            act,
        })
    }

    fn speaks_of(&self, act: Act, category: u8) -> bool {
        self.act.is_none_or(|a| a == act)
            && match self.what {
                What::Everything => true,
                What::Kind(kind) => category_of(category).is_some_and(|c| c.kind == kind),
                What::Category(code) => code == category,
            }
    }
}

/// Whether something of this category may be sold or bought in a country.
/// Whoever has not said where they are is asked only if a line speaks of it.
///
/// # Errors
/// [`Fault::NotInCountry`]; [`Fault::Field`] `home`: the country is unknown
/// and matters.
pub fn check(
    lines: &[Line],
    act: Act,
    category: u8,
    country: Option<Country>,
) -> Result<(), Fault> {
    let mut of_it = lines.iter().filter(|l| l.speaks_of(act, category));
    match country {
        Some(c) if of_it.any(|l| l.country == c) => Err(Fault::NotInCountry(c)),
        None if of_it.next().is_some() => Err(Fault::Field("home")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(lines: &[&str]) -> Vec<Line> {
        lines.iter().filter_map(|l| Line::read(l)).collect()
    }

    #[test]
    fn a_line_bans_what_it_names_and_nothing_else() {
        let t = table(&["DE/media/sell", "FR/works", "US/*/buy"]);
        let asked = |act, category, c: &[u8; 2]| check(&t, act, category, Some(*c));
        let no = |c: &[u8; 2]| Err(Fault::NotInCountry(*c));
        assert_eq!(asked(Act::Sell, 23, b"DE"), no(b"DE"));
        assert_eq!(asked(Act::Buy, 23, b"DE"), Ok(()));
        assert_eq!(asked(Act::Sell, 24, b"DE"), Ok(()));
        assert_eq!(asked(Act::Sell, 1, b"FR"), no(b"FR"));
        assert_eq!(asked(Act::Buy, 7, b"FR"), no(b"FR"));
        assert_eq!(asked(Act::Buy, 40, b"FR"), Ok(()));
        assert_eq!(asked(Act::Buy, 40, b"US"), no(b"US"));
        assert_eq!(asked(Act::Sell, 40, b"US"), Ok(()));
        assert_eq!(asked(Act::Buy, 1, b"AT"), Ok(()));
    }

    #[test]
    fn the_country_is_asked_for_only_where_it_matters() {
        assert_eq!(check(&[], Act::Buy, 1, None), Ok(()));
        let t = table(&["DE/music/buy"]);
        assert_eq!(check(&t, Act::Buy, 1, None), Err(Fault::Field("home")));
        assert_eq!(check(&t, Act::Sell, 1, None), Ok(()));
        assert_eq!(check(&t, Act::Buy, 2, None), Ok(()));
    }

    #[test]
    fn what_is_no_line_is_refused() {
        for line in [
            "",
            "DE",
            "DE/",
            "de/music",
            "DEU/music",
            "DE/musik",
            "DE/music/",
            "DE/music/give",
            "DE/music/buy/x",
            "/music",
            "DE /music",
        ] {
            assert_eq!(Line::read(line), None, "{line}");
        }
    }
}
