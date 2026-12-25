// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The frames of an MP3 (MPEG sound, layer III). A sound is a row of frames
//! and nothing else; what lies before, between and behind them are titles,
//! pictures, or something that does not belong there.

use crate::{be32, index};

/// What the head of a frame says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// Samples a second.
    pub rate: u32,
    /// One channel or two.
    pub channels: u8,
    /// Thousand bits a second.
    pub kbps: u16,
    /// Samples in the frame, for each channel.
    pub samples: u16,
    /// Bytes of the frame, its head included.
    pub bytes: usize,
    /// MPEG 1; else one of the slower kinds.
    first: bool,
}

const FIRST: [u16; 14] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const SECOND: [u16; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

impl Head {
    /// The head at the beginning of `bytes`.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let head = be32(bytes, 0)?;
        let bits = |from: u32, wide: u32| {
            let mask = 1u32.checked_shl(wide)?.checked_sub(1)?;
            Some(head.checked_shr(from)? & mask)
        };
        // eleven bits set, layer III
        if bits(21, 11)? != 0x7ff || bits(17, 2)? != 1 {
            return None;
        }
        let (first, slower) = match bits(19, 2)? {
            3 => (true, 1),
            2 => (false, 2),
            0 => (false, 4),
            _ => return None,
        };
        let table = if first { &FIRST } else { &SECOND };
        let kbps = *table.get(index(bits(12, 4)?.checked_sub(1)?.into()))?;
        let rate = [44_100u32, 48_000, 32_000]
            .get(index(bits(10, 2)?.into()))?
            .checked_div(slower)?;
        let samples = if first { 1_152 } else { 576 };
        let bytes = u32::from(samples)
            .checked_div(8)?
            .checked_mul(u32::from(kbps))?
            .checked_mul(1_000)?
            .checked_div(rate)?
            .checked_add(bits(9, 1)?)?;
        Some(Self {
            rate,
            channels: if bits(6, 2)? == 3 { 1 } else { 2 },
            kbps,
            samples,
            bytes: index(bytes.into()),
            first,
        })
    }

    /// `true` if `other` can stand in the same sound.
    #[must_use]
    pub const fn fits(&self, other: &Self) -> bool {
        self.rate == other.rate && self.channels == other.channels
    }

    /// Where the sound begins in a frame: behind the head and the notes on
    /// the frame (checksum left aside).
    #[must_use]
    pub const fn side(&self) -> usize {
        match (self.first, self.channels) {
            (true, 1) | (false, 2) => 21,
            (true, _) => 36,
            (false, _) => 13,
        }
    }
}

/// `true` if the frame holds no sound but notes about the whole file
/// (`Xing`, `Info`, `VBRI`).
#[must_use]
pub fn is_notes(frame: &[u8]) -> bool {
    let at = |from: usize| {
        from.checked_add(4)
            .and_then(|to| frame.get(from..to))
            .unwrap_or_default()
    };
    let Some(head) = Head::read(frame) else {
        return false;
    };
    let side = at(head.side());
    side == b"Xing" || side == b"Info" || at(36) == b"VBRI"
}

/// How long an ID3v2 tag at the beginning of `bytes` is; 0 without one.
#[must_use]
pub fn tag(bytes: &[u8]) -> usize {
    if !bytes.starts_with(b"ID3") {
        return 0;
    }
    let size = bytes.get(6..10).unwrap_or_default();
    let size = size
        .iter()
        .fold(0usize, |sum, b| (sum << 7) | usize::from(*b & 0x7f));
    let foot = bytes.get(5).is_some_and(|f| f & 0x10 != 0);
    let all = size.saturating_add(if foot { 20 } else { 10 });
    all.min(bytes.len())
}

/// `true` if the tag, where there is one, holds letters and chapters only,
/// as those written here do: no cover, no file.
#[must_use]
pub fn is_plain_tag(bytes: &[u8]) -> bool {
    let end = tag(bytes);
    if end == 0 {
        return true;
    }
    // version 2.3 without anything special
    if bytes.get(3..6) != Some(&[3, 0, 0]) {
        return false;
    }
    let mut at = 10usize;
    while at < end {
        let name = bytes.get(at..at.saturating_add(4)).unwrap_or_default();
        let known = name.starts_with(b"T") || name == b"CHAP" || name == b"CTOC";
        let size = crate::be32(bytes, at.saturating_add(4));
        let next = size.map(|s| at.saturating_add(10).saturating_add(crate::index(s.into())));
        let whole = bytes.get(at..next.unwrap_or(0)).unwrap_or_default();
        if !known || whole.is_empty() || next.is_none_or(|n| n > end) {
            return false;
        }
        // chapters hold titles of their own
        if whole.windows(4).any(|w| w == b"APIC" || w == b"GEOB") {
            return false;
        }
        at = next.unwrap_or(end);
    }
    true
}

/// The sound of a file: its frames, and what is no sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frames<'a> {
    /// Each frame with its head.
    pub frames: Vec<(Head, &'a [u8])>,
    /// Bytes that are neither frames nor titles.
    pub strange: usize,
}

/// Finds the frames. A frame counts if another one follows it, or the end:
/// two bytes that look like a head are found in every picture.
#[must_use]
pub fn frames(bytes: &[u8]) -> Frames<'_> {
    let mut out = Frames::default();
    let mut at = tag(bytes);
    // tags of old and new kinds behind the sound
    let mut end = bytes.len();
    let title = end.saturating_sub(128);
    if bytes.get(title..).is_some_and(|t| t.starts_with(b"TAG")) {
        end = title;
    }
    let foot = end.saturating_sub(32);
    if let Some(ape) = bytes.get(foot..end).filter(|f| f.starts_with(b"APETAGEX")) {
        let size = crate::le32(ape, 12).unwrap_or(0);
        let head = if ape.get(23).is_some_and(|f| f & 0x80 != 0) {
            32
        } else {
            0
        };
        let size = index(size.into()).saturating_add(head);
        end = end.saturating_sub(size).max(at);
    }
    let first = |out: &Frames<'_>| out.frames.first().map(|(h, _)| *h);
    while let Some(rest) = bytes.get(at..end).filter(|r| r.len() >= 4) {
        let head = Head::read(rest).filter(|h| first(&out).is_none_or(|f| f.fits(h)));
        let good = head.filter(|h| {
            let next = rest.get(h.bytes..).unwrap_or_default();
            h.bytes <= rest.len() && (next.len() < 4 || Head::read(next).is_some_and(|n| n.fits(h)))
        });
        let frame = good.and_then(|h| Some((h, rest.get(..h.bytes)?)));
        if let Some((h, frame)) = frame {
            out.frames.push((h, frame));
            at = at.saturating_add(h.bytes);
        } else {
            // empty bytes between frames are the habit of some programs
            if rest.first() != Some(&0) {
                out.strange = out.strange.saturating_add(1);
            }
            at = at.saturating_add(1);
        }
    }
    out.strange = out.strange.saturating_add(end.saturating_sub(at));
    out
}
