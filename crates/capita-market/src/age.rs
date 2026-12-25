// SPDX-License-Identifier: AGPL-3.0-only
//! From what age an offer is fit to be seen, and what minors see
//! (`docs/adr/0161-safety-of-files.md`).
//!
//! The seller marks the offer; the phone of whoever looks decides, so
//! nobody learns how old somebody is. A wrong mark is a reason to report
//! the offer. What is for adults only by its nature (pornography) is not
//! sold at all (rule 13); the mark is for the rest: a violent story, a film
//! about war.

use crate::offer::Offer;

/// `safety.*`: how marks are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgeRules {
    /// `safety.ages`: the marks there are, in years; 0 = for everybody.
    pub ages: Vec<u8>,
    /// `chat.adult_age`: from this age on everything is shown.
    pub adult: u8,
    /// `safety.unmarked_hidden`: minors do not see an offer without a mark.
    pub unmarked_hidden: bool,
    /// `safety.unknown_is_minor`: whose age is not known sees what minors
    /// of the lowest age see.
    pub unknown_is_minor: bool,
}

impl AgeRules {
    /// Whether an offer with this mark is shown to somebody of this age.
    /// `None`: no mark; age not known.
    #[must_use]
    pub fn shows(&self, mark: Option<u8>, age: Option<u8>) -> bool {
        let age = match age {
            Some(age) => age,
            None if self.unknown_is_minor => 0,
            None => return true,
        };
        age >= self.adult || mark.map_or(!self.unmarked_hidden, |from| from <= age)
    }

    /// The offers of a list that are shown.
    pub fn shown<'a>(
        &'a self,
        offers: impl IntoIterator<Item = &'a Offer> + 'a,
        age: Option<u8>,
    ) -> impl Iterator<Item = &'a Offer> + 'a {
        offers.into_iter().filter(move |o| self.shows(o.age, age))
    }

    /// The values of a rules file.
    #[cfg(feature = "rulefile")]
    #[must_use]
    pub fn read(set: &capita_rulefile::RuleSet) -> Self {
        let s = &set.safety;
        Self {
            ages: s.ages.value.clone(),
            adult: set.chat.adult_age.value,
            unmarked_hidden: s.unmarked_hidden.value,
            unknown_is_minor: s.unknown_is_minor.value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minors_see_what_is_marked_for_them() {
        let careful = AgeRules {
            ages: vec![0, 6, 12, 16, 18],
            adult: 18,
            unmarked_hidden: true,
            unknown_is_minor: true,
        };
        for (mark, age, shown) in [
            (Some(0), Some(3), true),
            (Some(12), Some(11), false),
            (Some(12), Some(12), true),
            (Some(18), Some(17), false),
            (Some(18), Some(18), true),
            (None, Some(17), false),
            (None, Some(18), true),
            (None, None, false),
            (Some(0), None, true),
            (Some(6), None, false),
        ] {
            assert_eq!(careful.shows(mark, age), shown, "{mark:?} {age:?}");
        }
        let open = AgeRules {
            unmarked_hidden: false,
            unknown_is_minor: false,
            ..careful
        };
        assert!(open.shows(None, Some(3)) && open.shows(Some(18), None));
        assert!(!open.shows(Some(18), Some(3)));
    }
}
