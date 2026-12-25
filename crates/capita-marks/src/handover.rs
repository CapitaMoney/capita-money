// SPDX-License-Identifier: AGPL-3.0-only
//! How a personal copy comes to the buyer (ADR 0163). The hosts of the
//! network keep one locked file that is the same for everybody
//! (`docs/adr/0130-files-of-the-market.md`); the mark has to come with what
//! only the buyer gets.

use crate::payload::Payload;
use crate::{levels, personalise, sound, Kind, MarksError};
use sha2::{Digest, Sha256};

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
    fn one(&self, work: &[u8], payload: &Payload) -> Result<Vec<u8>, MarksError>;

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

/// Sound and films: the file for everybody lacks the numbers that say how
/// loud each moment is; the buyer gets them with the key, and the mark is in
/// them. About a hundredth of an MP3, a thousandth of a film.
#[derive(Clone, Copy, Debug)]
pub struct SmallPart;

/// The ways there are.
pub const NAMES: [&str; 3] = ["none", "whole-copy", "small-part"];

/// The way of a name in the rules file for one work. What „small-part“
/// cannot carry goes as a whole copy.
///
/// # Errors
/// A name nobody knows; a kind of work that carries no mark.
pub fn handover(name: &str, work: &[u8]) -> Result<Box<dyn Handover + Send + Sync>, MarksError> {
    match name {
        "none" => Ok(Box::new(NoMark)),
        "whole-copy" => Ok(Box::new(WholeCopy)),
        "small-part" => Ok(match Kind::of(work) {
            Kind::Sound | Kind::Film => Box::new(SmallPart),
            _ => Box::new(WholeCopy),
        }),
        _ => Err(MarksError::NotSupported("this way to hand over copies")),
    }
}

impl Handover for NoMark {
    fn name(&self) -> &'static str {
        "none"
    }

    fn everybody(&self, work: &[u8]) -> Result<Vec<u8>, MarksError> {
        Ok(work.to_vec())
    }

    fn one(&self, _: &[u8], _: &Payload) -> Result<Vec<u8>, MarksError> {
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

    fn one(&self, work: &[u8], payload: &Payload) -> Result<Vec<u8>, MarksError> {
        personalise(work, payload)
    }

    fn open(&self, everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError> {
        if everybody.is_empty() {
            Ok(one.to_vec())
        } else {
            Err(apart())
        }
    }
}

/// The first bytes of a small part; the hash of the file for everybody and
/// the numbers follow.
const TAG: &[u8; 8] = b"CapitaL1";

fn apart() -> MarksError {
    MarksError::Broken("the parts do not belong together".into())
}

impl SmallPart {
    /// The numbers of a file, in their order.
    fn numbers(bytes: &[u8]) -> Result<Vec<u8>, MarksError> {
        let tracks = levels::tracks(bytes)?;
        let pieces = tracks.iter().flat_map(|t| &t.pieces);
        Ok(pieces.flat_map(|p| p.numbers(bytes)).collect())
    }

    /// Writes numbers in their places; `None` if there are more or fewer
    /// places.
    fn with(mut bytes: Vec<u8>, numbers: &[u8]) -> Result<Vec<u8>, MarksError> {
        let tracks = levels::tracks(&bytes)?;
        let pieces = || tracks.iter().flat_map(|t| &t.pieces);
        if pieces().map(|p| p.many()).sum::<usize>() != numbers.len() {
            return Err(apart());
        }
        let mut numbers = numbers.iter().copied();
        for piece in pieces() {
            piece.set(&mut bytes, &mut numbers);
        }
        Ok(bytes)
    }
}

impl Handover for SmallPart {
    fn name(&self) -> &'static str {
        "small-part"
    }

    fn everybody(&self, work: &[u8]) -> Result<Vec<u8>, MarksError> {
        let none = vec![0; Self::numbers(work)?.len()];
        Self::with(work.to_vec(), &none)
    }

    fn one(&self, work: &[u8], payload: &Payload) -> Result<Vec<u8>, MarksError> {
        let common = Sha256::digest(self.everybody(work)?);
        let numbers = Self::numbers(&sound::personalise(work, payload)?)?;
        Ok([&TAG[..], &common, &numbers].concat())
    }

    fn open(&self, everybody: Vec<u8>, one: &[u8]) -> Result<Vec<u8>, MarksError> {
        let (hash, numbers) = one
            .strip_prefix(TAG)
            .and_then(|r| r.split_at_checked(32))
            .ok_or_else(apart)?;
        if Sha256::digest(&everybody)[..] != *hash {
            return Err(apart());
        }
        Self::with(everybody, numbers)
    }
}
