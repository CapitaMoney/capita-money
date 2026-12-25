// SPDX-License-Identifier: AGPL-3.0-only
//! How a personal copy comes to the buyer (ADR 0163). The hosts of the
//! network keep one locked file that is the same for everybody
//! (`docs/adr/0130-files-of-the-market.md`); the mark has to come with what
//! only the buyer gets.

use crate::payload::Mark;
use crate::{carries, hash, levels, personalise, sound, Kind, MarksError};

/// A way to hand over personal copies, picked by its name
/// (`marks.handover` in the rules file).
pub trait Handover {
    /// Its name in the rules file.
    fn name(&self) -> &'static str;

    /// What hosts keep for everybody, still to be locked; empty if there is
    /// nothing for everybody.
    ///
    /// # Errors
    /// A work this way cannot carry.
    fn everybody(&self, work: &[u8]) -> Result<Vec<u8>, MarksError>;

    /// What only the buyer gets, with the key.
    ///
    /// # Errors
    /// A work this way cannot carry.
    fn one(&self, work: &[u8], mark: &Mark) -> Result<Vec<u8>, MarksError>;

    /// Puts both together on the buyer's device. The result comes from a
    /// stranger still: `capita_safe::gate::pass` looks at it before it is
    /// opened.
    ///
    /// # Errors
    /// Parts that do not belong together.
    fn open(&self, everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError>;
}

/// Everybody gets the same file, without a mark.
#[derive(Clone, Copy, Debug)]
pub struct NoMark;

/// Each buyer gets a file of their own, straight from the seller.
#[derive(Clone, Copy, Debug)]
pub struct WholeCopy;

/// Sound and films: the file for everybody lacks what says how loud each
/// moment is; the buyer gets that with the key, and the mark is in it. About
/// a hundredth of an MP3, a kilobyte for each second of a film.
#[derive(Clone, Copy, Debug)]
pub struct SmallPart;

/// The ways there are.
pub const NAMES: [&str; 3] = ["none", "whole-copy", "small-part"];

/// The way of a name in the rules file (`way`) for one work (`name` with its
/// ending, and its bytes), tried out, so that no sale fails later. What a
/// small part cannot carry goes as a whole copy, and what carries no mark at
/// all as it is ([`NoMark`]): its name says which it is.
///
/// # Errors
/// A way nobody knows; a work the buyer's device would not open
/// (`capita_safe::gate`).
pub fn handover(
    way: &str,
    name: &str,
    work: &[u8],
) -> Result<Box<dyn Handover + Send + Sync>, MarksError> {
    let ways: Vec<Box<dyn Handover + Send + Sync>> = match way {
        "none" => vec![],
        "whole-copy" => vec![Box::new(WholeCopy)],
        "small-part" => vec![Box::new(SmallPart), Box::new(WholeCopy)],
        _ => return Err(MarksError::NotSupported("this way to hand over copies")),
    };
    passes(name, work)?;
    for way in ways {
        match works(way.as_ref(), name, work) {
            Ok(true) => return Ok(way),
            Ok(false) | Err(MarksError::NotSupported(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Box::new(NoMark))
}

fn passes(name: &str, bytes: &[u8]) -> Result<(), MarksError> {
    let seen = capita_safe::gate::look(name, bytes);
    seen.map(drop)
        .map_err(|no| MarksError::Broken(no.words.into()))
}

/// `true` if a copy handed over this way passes and names its sale.
fn works(way: &dyn Handover, name: &str, work: &[u8]) -> Result<bool, MarksError> {
    let mark = Mark::for_sale(&[0; 32], "a sale to try", 0).map_err(MarksError::Broken)?;
    let everybody = way.everybody(work)?;
    if way.name() == SmallPart.name() && !sound::is_silent(&everybody) {
        return Ok(false);
    }
    let copy = way.open(everybody, &way.one(work, &mark)?)?;
    passes(name, &copy)?;
    carries(work, &copy, &mark)
}

impl Handover for NoMark {
    fn name(&self) -> &'static str {
        "none"
    }

    fn everybody(&self, work: &[u8]) -> Result<Vec<u8>, MarksError> {
        Ok(work.to_vec())
    }

    fn one(&self, _: &[u8], _: &Mark) -> Result<Vec<u8>, MarksError> {
        Ok(Vec::new())
    }

    fn open(&self, everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError> {
        if one.is_empty() {
            Ok(everybody)
        } else {
            Err(apart())
        }
    }
}

impl Handover for WholeCopy {
    fn name(&self) -> &'static str {
        "whole-copy"
    }

    fn everybody(&self, _: &[u8]) -> Result<Vec<u8>, MarksError> {
        Ok(Vec::new())
    }

    fn one(&self, work: &[u8], mark: &Mark) -> Result<Vec<u8>, MarksError> {
        personalise(work, mark)
    }

    fn open(&self, everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError> {
        if everybody.is_empty() {
            Ok(one.to_vec())
        } else {
            Err(apart())
        }
    }
}

/// The first bytes of a small part. The hash of the file for everybody, the
/// hash of the finished copy and what was kept follow.
const TAG: &[u8; 8] = b"CapitaL1";

fn apart() -> MarksError {
    MarksError::Broken("the parts do not belong together".into())
}

impl SmallPart {
    /// What is kept from everybody, in its order.
    fn kept(bytes: &[u8]) -> Result<Vec<u8>, MarksError> {
        let mut out = Vec::new();
        for piece in levels::tracks(bytes)?.iter().flat_map(|t| &t.pieces) {
            piece.kept(bytes, &mut out);
        }
        Ok(out)
    }
}

impl Handover for SmallPart {
    fn name(&self) -> &'static str {
        "small-part"
    }

    fn everybody(&self, work: &[u8]) -> Result<Vec<u8>, MarksError> {
        if !matches!(Kind::of(work), Kind::Sound | Kind::Film) {
            return Err(MarksError::NotSupported("a work without sound"));
        }
        let mut out = work.to_vec();
        for piece in levels::tracks(work)?.iter().flat_map(|t| &t.pieces) {
            piece.hush(&mut out);
        }
        Ok(out)
    }

    fn one(&self, work: &[u8], mark: &Mark) -> Result<Vec<u8>, MarksError> {
        let copy = sound::personalise(work, mark)?;
        let common = hash(&self.everybody(work)?);
        Ok([&TAG[..], &common, &hash(&copy), &Self::kept(&copy)?].concat())
    }

    fn open(&self, mut everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError> {
        let (common, rest) = one
            .strip_prefix(TAG)
            .and_then(|r| r.split_at_checked(32))
            .ok_or_else(apart)?;
        let (copy, kept) = rest.split_at_checked(32).ok_or_else(apart)?;
        if hash(&everybody)[..] != *common {
            return Err(apart());
        }
        let tracks = levels::tracks(&everybody)?;
        let pieces = || tracks.iter().flat_map(|t| &t.pieces);
        let many = pieces().fold(0usize, |sum, p| sum.saturating_add(p.many()));
        if many != kept.len() {
            return Err(apart());
        }
        let mut kept = kept.iter().copied();
        for piece in pieces() {
            piece.give(&mut everybody, &mut kept);
        }
        if hash(&everybody)[..] == *copy {
            Ok(everybody)
        } else {
            Err(apart())
        }
    }
}
