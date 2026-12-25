// Capita Money – capita-prints
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! What is left of a work to compare it with others (ADR 0058).
//!
//! | Kind | Print | Finds again | Does not find |
//! |---|---|---|---|
//! | every file | SHA-256 | the very same file | one changed byte |
//! | text (EPUB, PDF, plain) | MinHash of runs of five words | other formats, small edits, extracts of half the book | translations |
//! | picture | 255 bits of its coarse shapes | other sizes, formats, small touch-ups | crops, mirror images |
//! | sound, also the sound of a video | Chromaprint, the print of AcoustID | other formats and bit rates, cut pieces | cover versions, other speeds, a book read aloud anew |
//!
//! A book read aloud is found by its text: [`speech`] says how members'
//! phones turn pieces of it into text (rule 28, OW18, OW19). That part is
//! an interface; no phone does it yet.
//!
//! The files come from anybody. This crate reads them with memory-safe
//! readers, bounds what they may unpack to, and turns a reader that gives
//! up in panic into an error; the service around it adds a process of its
//! own with a limit of time and memory.

#![forbid(unsafe_code)]

pub mod image;
pub mod sound;
pub mod speech;

use capita_goods::fingerprint::{ContentHash, Fingerprint, TextPrint};
use capita_goods::registry::{Match, Print};
use capita_goods::GoodsParams;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub use image::ImagePrint;
pub use sound::{AcoustPrint, SoundPrint};

/// Every print of a file. A file has at most one besides its hash, except a
/// video, whose pictures are not compared (reports only, ADR 0058).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prints {
    /// SHA-256 of the file.
    pub hash: ContentHash,
    /// Of its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextPrint>,
    /// Of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImagePrint>,
    /// Of its sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<SoundPrint>,
}

/// The file cannot be read: damaged, or made to harm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable(pub String);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the file cannot be read: {}", self.0)
    }
}

impl std::error::Error for Unreadable {}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The exact print of a file alone.
#[must_use]
pub fn hash(bytes: &[u8]) -> ContentHash {
    ContentHash(sha256(bytes))
}

impl Prints {
    /// The prints of a file.
    ///
    /// # Errors
    /// [`Unreadable`] if it says it is a book, a picture or a sound and is
    /// not: such a file is not sold. A kind nobody here knows has its hash
    /// alone (rule 28: weak checks do not keep a work out).
    pub fn of(bytes: &[u8]) -> Result<Self, Unreadable> {
        catch_unwind(AssertUnwindSafe(|| Self::read(bytes)))
            .unwrap_or_else(|_| Err(Unreadable("its reader gave up".into())))
    }

    fn read(bytes: &[u8]) -> Result<Self, Unreadable> {
        let mut prints = Self {
            hash: hash(bytes),
            text: None,
            image: None,
            sound: None,
        };
        if let Some(picture) = image::of(bytes)? {
            prints.image = picture;
        } else if let Some(sound) = sound::of(bytes)? {
            prints.sound = sound;
        } else {
            let (_, print): (_, Fingerprint) =
                capita_marks::fingerprint(bytes).map_err(|e| Unreadable(e.to_string()))?;
            prints.text = print.text;
        }
        Ok(prints)
    }

    /// The hash that goes on the ledger: whoever keeps the prints can show
    /// later that they are of that day.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut out = b"capita-prints-v1".to_vec();
        out.extend_from_slice(&self.hash.0);
        let mut part = |tag: u8, bytes: Vec<u8>| {
            out.push(tag);
            out.extend_from_slice(&sha256(&bytes));
        };
        if let Some(text) = &self.text {
            part(1, text.0.iter().flat_map(|n| n.to_be_bytes()).collect());
        }
        if let Some(image) = &self.image {
            part(2, image.0.to_vec());
        }
        if let Some(sound) = &self.sound {
            part(3, sound.0.iter().flat_map(|n| n.to_be_bytes()).collect());
        }
        sha256(&out)
    }
}

impl Print for Prints {
    fn matches(&self, other: &Self, params: &GoodsParams) -> Option<Match> {
        if self.hash == other.hash {
            return Some(Match::SameFile);
        }
        let text = || Some(self.text.as_ref()?.similarity(other.text.as_ref()?));
        let image = || Some(self.image.as_ref()?.similarity(other.image.as_ref()?));
        let sound = || Some(self.sound.as_ref()?.similarity(other.sound.as_ref()?));
        let alike = |of: Option<_>, threshold| of.filter(|s| *s >= threshold);
        alike(text(), params.match_threshold)
            .or_else(|| alike(image(), params.image_threshold))
            .or_else(|| alike(sound(), params.match_threshold))
            .map(Match::Similar)
    }
}
