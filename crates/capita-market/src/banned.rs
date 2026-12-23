// SPDX-License-Identifier: AGPL-3.0-only
//! What may not be sold (rule 13): what the law bans almost everywhere, and
//! money in another shape (gift cards, vouchers, crypto, e-money), which
//! would be a way from Capita to euros (rule 3).
//!
//! A machine sees words, not things. So:
//! - every seller declares with the signature that nothing banned is
//!   offered ([`crate::offer::Offer::declared`]);
//! - a word of the list in the **title** of a thing or of work refuses the
//!   offer, on the seller's phone, at every host and on every buyer's phone;
//! - a word in the description, or in the title of a book, a song, a film
//!   („Bitcoin explained") only makes the app ask the seller;
//! - the rest is found by people: the report, and the team's
//!   [`crate::notice::Notice`].

use crate::offer::{Kind, Offer};
use crate::Fault;

/// Why something is banned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// Money in another shape.
    Money,
    /// Gambling.
    Gambling,
    /// Adult content.
    Adult,
    /// Weapons.
    Weapons,
    /// Drugs and medicines only a pharmacy may sell.
    Drugs,
    /// Software that harms.
    Malware,
    /// Copies of somebody else's work.
    Copies,
    /// Banned by law otherwise.
    Law,
    /// Not as described, or junk (rule 36).
    Junk,
}

impl Reason {
    /// All, in the order of their bytes.
    pub const ALL: [Self; 9] = [
        Self::Money,
        Self::Gambling,
        Self::Adult,
        Self::Weapons,
        Self::Drugs,
        Self::Malware,
        Self::Copies,
        Self::Law,
        Self::Junk,
    ];

    /// The name in the rules file and the app.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Money => "money",
            Self::Gambling => "gambling",
            Self::Adult => "adult",
            Self::Weapons => "weapons",
            Self::Drugs => "drugs",
            Self::Malware => "malware",
            Self::Copies => "copies",
            Self::Law => "law",
            Self::Junk => "junk",
        }
    }

    /// The reason of a name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name() == name)
    }

    /// The byte on the wire (from 1).
    #[must_use]
    pub fn byte(self) -> u8 {
        let at = Self::ALL.iter().position(|r| *r == self).unwrap_or(0);
        u8::try_from(at).unwrap_or(0).saturating_add(1)
    }

    /// The reason of a byte.
    #[must_use]
    pub fn of(byte: u8) -> Option<Self> {
        let at = usize::from(byte).checked_sub(1)?;
        Self::ALL.get(at).copied()
    }
}

/// One line of `market.offers.banned_words`: `reason/words`. A `*` at the
/// start or end of a word stands for any letters: `money/*gutschein*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    /// Why it is banned.
    pub reason: Reason,
    words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    text: String,
    open_start: bool,
    open_end: bool,
}

impl Word {
    fn fits(&self, word: &str) -> bool {
        match (self.open_start, self.open_end) {
            (false, false) => word == self.text,
            (true, false) => word.ends_with(&self.text),
            (false, true) => word.starts_with(&self.text),
            (true, true) => word.contains(&self.text),
        }
    }
}

impl Pattern {
    /// Reads a line; `None` if it is none.
    #[must_use]
    pub fn read(line: &str) -> Option<Self> {
        let (reason, phrase) = line.split_once('/')?;
        let words = phrase
            .split_whitespace()
            .map(|w| {
                let text = fold(w.trim_matches('*'));
                // One word each: what folds to several is no word.
                (!text.is_empty() && !text.contains(' ')).then_some(Word {
                    text,
                    open_start: w.starts_with('*'),
                    open_end: w.ends_with('*'),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        (!words.is_empty()).then_some(Self {
            reason: Reason::named(reason.trim())?,
            words,
        })
    }

    /// The words of `text` (already folded) it fits, if it does.
    fn found(&self, words: &[&str]) -> Option<String> {
        words.windows(self.words.len()).find_map(|part| {
            let fits = self.words.iter().zip(part).all(|(p, w)| p.fits(w));
            fits.then(|| part.join(" "))
        })
    }
}

/// `text` as it is compared and searched: small letters, no accents, every
/// other sign a space.
#[must_use]
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        let plain: &str = match c {
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'ä' | 'æ' => "ae",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' => "o",
            'ö' | 'œ' => "oe",
            'ř' => "r",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'ß' => "ss",
            'ť' | 'ţ' | 'ț' => "t",
            'ù' | 'ú' | 'û' | 'ū' | 'ů' => "u",
            'ü' => "ue",
            'ý' | 'ÿ' => "y",
            'ź' | 'ž' | 'ż' => "z",
            // Two dots that come as a sign of their own (ä written as a and
            // dots): the same letter.
            '\u{308}' if !gap && out.ends_with(['a', 'o', 'u']) => "e",
            // Any other accent belongs to the letter before it.
            '\u{300}'..='\u{36f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}' => continue,
            // Letters of double width.
            '\u{ff01}'..='\u{ff5e}' => {
                let narrow = u32::from(c).checked_sub(0xfee0).and_then(char::from_u32);
                let narrow = narrow.filter(char::is_ascii_alphanumeric);
                if gap && !out.is_empty() && narrow.is_some() {
                    out.push(' ');
                }
                gap = narrow.is_none();
                out.extend(narrow);
                continue;
            }
            c if c.is_alphanumeric() => {
                if gap && !out.is_empty() {
                    out.push(' ');
                }
                gap = false;
                out.push(c);
                continue;
            }
            // Signs nobody sees, written inside a word to hide it.
            '\u{ad}'
            | '\u{61c}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}' => continue,
            _ => {
                gap = true;
                continue;
            }
        };
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push_str(plain);
    }
    out
}

/// A word of the list the seller should look at once more: it may be
/// harmless.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doubt {
    /// Why such things are banned.
    pub reason: Reason,
    /// The words found.
    pub words: String,
}

fn search(text: &str, list: &[Pattern]) -> Option<(Reason, String)> {
    let folded = fold(text);
    let words: Vec<&str> = folded.split(' ').collect();
    list.iter()
        .find_map(|p| p.found(&words).map(|w| (p.reason, w)))
}

/// Printed books, records, films: what they are about is not what they are.
const MEDIA: u8 = 23;

/// Refuses an offer whose title says it is banned; else what the seller
/// should look at once more, if anything.
///
/// # Errors
/// [`Fault::Banned`].
pub fn check(offer: &Offer, list: &[Pattern]) -> Result<Option<Doubt>, Fault> {
    let doubt = |(reason, words)| Doubt { reason, words };
    let title = search(&offer.title, list);
    if let Some((reason, words)) = title {
        return if offer.kind == Kind::Work || offer.category == MEDIA {
            Ok(Some(Doubt { reason, words }))
        } else {
            Err(Fault::Banned(reason, words))
        };
    }
    Ok(search(&offer.text, list).map(doubt))
}
