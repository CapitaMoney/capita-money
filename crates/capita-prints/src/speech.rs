// SPDX-License-Identifier: AGPL-3.0-only
//! Speech turned into text on members' phones: the interface (rule 28,
//! OW18, OW19). Nothing here runs yet; a phone app and the consent of the
//! member (P04.3) come first.
//!
//! A spoken work is cut into slices of about two minutes that overlap by a
//! few seconds, so that no word is lost at a cut and nobody holds the whole
//! work. Each slice goes to one phone. Some slices, chosen by chance, go to
//! a second phone: two honest phones hear nearly the same words, and
//! [`agree`] tells. The texts, joined, have an ordinary [`TextPrint`] and
//! are compared with every book.

use capita_core::types::Share;
use capita_goods::fingerprint::TextPrint;

/// Length of a slice, in seconds (owner: about two minutes).
pub const SLICE: u32 = 120;
/// What a slice repeats of the one before, in seconds.
pub const OVERLAP: u32 = 5;

/// One slice of a sound: from second to second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slice {
    /// Its number, from 0.
    pub number: u32,
    /// Where it begins.
    pub from: u32,
    /// Where it ends.
    pub to: u32,
}

/// The slices of a sound of `seconds`.
#[must_use]
pub fn slices(seconds: u32) -> Vec<Slice> {
    let step = SLICE.saturating_sub(OVERLAP);
    (0..seconds)
        .step_by(usize::try_from(step).unwrap_or(1))
        .zip(0..)
        // what is left lies in the slice before
        .take_while(|(from, number)| *number == 0 || from.saturating_add(OVERLAP) < seconds)
        .map(|(from, number)| Slice {
            number,
            from,
            to: from.saturating_add(SLICE).min(seconds),
        })
        .collect()
}

/// What a phone does: a slice of sound (mono, 16,000 samples a second) in,
/// the words heard out.
pub trait Listener {
    /// Why it could not.
    type Error;
    /// The words of `samples`; empty for music or silence.
    ///
    /// # Errors
    /// If the phone could not do it; the slice goes to another one.
    fn listen(&self, samples: &[i16]) -> Result<String, Self::Error>;
}

/// Whether two phones heard the same: single words, not runs of them,
/// because one misheard word would break five runs. Both silent agree.
#[must_use]
pub fn agree(a: &str, b: &str, at_least: Share) -> bool {
    let words = |text: &str| -> std::collections::BTreeSet<u64> {
        capita_goods::fingerprint::word_hashes(text)
            .into_iter()
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let all = a.union(&b).count();
    let both = a.intersection(&b).count();
    if all == 0 {
        return true;
    }
    let ppm = u64::try_from(both)
        .unwrap_or(0)
        .saturating_mul(u64::from(Share::SCALE))
        .checked_div(u64::try_from(all).unwrap_or(1))
        .unwrap_or(0);
    ppm >= u64::from(at_least.ppm())
}

/// The print of a spoken work from the texts of its slices, in order.
#[must_use]
pub fn print<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<TextPrint> {
    TextPrint::of_text(&texts.into_iter().collect::<Vec<_>>().join(" "))
}
