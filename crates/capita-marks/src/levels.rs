// SPDX-License-Identifier: AGPL-3.0-only
//! The numbers in an MP3 or MP4 that say how loud each short piece of sound
//! is. They are one byte each, at a place of their own: whoever changes them
//! changes the loudness and nothing else, and the file keeps its length. One
//! step is 1.5 dB.

use crate::MarksError;
use capita_safe::film::Film;
use capita_safe::mp3::{frames, is_notes, Head};
use std::ops::Range;

/// Below this number other numbers that build on it could fall under zero.
const LEAST: u8 = 80;

/// So many bytes at the beginning of a piece of AAC are kept from everybody:
/// how loud it is and how the rest is to be read. The number of the first
/// channel always lies in them.
const FIRST: usize = 20;
/// What stands there instead: a piece that ends where it begins.
const ENDS: u8 = 0xe0;

/// A piece of sound (about 25 thousandths of a second) and its numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    /// Where it lies in the file.
    range: Range<usize>,
    /// Bits from its beginning at which a number begins.
    at: Vec<usize>,
    /// An MP3 with a checksum over these numbers.
    sum: Option<usize>,
    /// AAC, not MP3.
    aac: bool,
}

/// One track of sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Track {
    pub pieces: Vec<Piece>,
    /// How long a piece lasts: samples, and samples a second.
    pub samples: u32,
    pub rate: u32,
}

/// Reads bits, highest first.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<u32> {
        let mut out = 0u32;
        for _ in 0..n {
            let byte = *self.bytes.get(self.at / 8)?;
            out = out << 1 | u32::from(byte >> (7usize.checked_sub(self.at % 8)?) & 1);
            self.at = self.at.checked_add(1)?;
        }
        Some(out)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n)?;
        (self.at <= self.bytes.len().checked_mul(8)?).then_some(())
    }
}

/// The numbers of a frame of an MP3: in the notes on each half of the frame
/// and each channel.
fn mp3(frame: &[u8], head: &Head) -> Option<(Vec<usize>, Option<usize>)> {
    let summed = frame.get(1)? & 1 == 0;
    let first = head.samples == 1_152;
    let begins = if summed { 48 } else { 32 };
    let one = head.channels == 1;
    // before the first notes: what is borrowed from earlier frames, bits for
    // nobody, what both halves share
    let (common, halves, each) = match (first, one) {
        (true, true) => (18usize, 2usize, 59usize),
        (true, false) => (20, 2, 59),
        (false, true) => (9, 1, 63),
        (false, false) => (10, 1, 63),
    };
    let notes = halves.checked_mul(usize::from(head.channels))?;
    let mut at = Vec::with_capacity(notes);
    for n in 0..notes {
        // the length of the piece (12) and of its loud part (9) come first
        at.push(
            n.checked_mul(each)?
                .checked_add(begins)?
                .checked_add(common)?
                .checked_add(21)
                .filter(|a| a.div_ceil(8) < frame.len())?,
        );
    }
    let side = notes.checked_mul(each)?.checked_add(common)?.div_ceil(8);
    let end = side.checked_add(6)?;
    let sum = (summed && end <= frame.len()).then_some(end);
    Some((at, sum))
}

/// The number of the first channel of a piece of AAC. That of a second one
/// lies behind sound of unknown length.
fn aac(piece: &[u8]) -> Option<Vec<usize>> {
    let mut bits = Bits {
        bytes: piece,
        at: 0,
    };
    loop {
        match bits.take(3)? {
            // one channel
            0 => {
                bits.skip(4)?;
                break;
            }
            // two channels
            1 => {
                bits.skip(4)?;
                if bits.take(1)? == 1 {
                    bits.skip(1)?;
                    let short = bits.take(2)? == 2;
                    bits.skip(1)?;
                    let (bands, groups) = if short {
                        let bands = bits.take(4)?;
                        let joined = bits.take(7)?.count_ones();
                        (bands, 8u32.checked_sub(joined)?)
                    } else {
                        let bands = bits.take(6)?;
                        // sound foretold from earlier sound: another kind of AAC
                        if bits.take(1)? == 1 {
                            return None;
                        }
                        (bands, 1)
                    };
                    if bits.take(2)? == 1 {
                        bits.skip(usize::try_from(bands.checked_mul(groups)?).ok()?)?;
                    }
                }
                break;
            }
            // bytes of others
            4 => {
                bits.skip(4)?;
                let aligned = bits.take(1)? == 1;
                let mut n = bits.take(8)?;
                if n == 255 {
                    n = n.checked_add(bits.take(8)?)?;
                }
                if aligned {
                    bits.at = bits.at.next_multiple_of(8);
                }
                bits.skip(usize::try_from(n).ok()?.checked_mul(8)?)?;
            }
            // filling
            6 => {
                let mut n = bits.take(4)?;
                if n == 15 {
                    n = n.checked_add(bits.take(8)?)?.checked_sub(1)?;
                }
                bits.skip(usize::try_from(n).ok()?.checked_mul(8)?)?;
            }
            _ => return None,
        }
    }
    let at = bits.at;
    bits.skip(8)?;
    (bits.at <= FIRST.saturating_mul(8)).then(|| vec![at])
}

fn piece(bytes: &[u8], range: Range<usize>) -> Option<(Piece, Option<Head>)> {
    let own = bytes.get(range.clone())?;
    // AAC never begins with these bits: there they mean the end
    let head = Head::read(own);
    let (at, sum) = match &head {
        Some(head) => mp3(own, head)?,
        None => (aac(own)?, None),
    };
    let aac = head.is_none();
    Some((
        Piece {
            range,
            at,
            sum,
            aac,
        },
        head,
    ))
}

/// The tracks of sound in a file. A piece without numbers has none.
pub(crate) fn tracks(bytes: &[u8]) -> Result<Vec<Track>, MarksError> {
    let track = |rate: u32, places: Vec<Range<usize>>| {
        let mut samples = 1_024;
        let pieces = places
            .into_iter()
            .map(|range| match piece(bytes, range.clone()) {
                Some((piece, head)) => {
                    samples = head.map_or(samples, |h| u32::from(h.samples));
                    piece
                }
                None => Piece {
                    range: range.clone(),
                    at: Vec::new(),
                    sum: None,
                    aac: bytes.get(range.clone()).and_then(Head::read).is_none(),
                },
            })
            .collect();
        Track {
            pieces,
            samples,
            rate,
        }
    };
    if bytes.get(4..8) == Some(b"ftyp") {
        let film = Film::read(bytes).map_err(|e| MarksError::Broken(e.to_string()))?;
        let sounds = film.sounds(bytes).into_iter();
        return Ok(sounds.map(|(rate, places)| track(rate, places)).collect());
    }
    let begins = bytes.as_ptr().addr();
    let mut rate = 0;
    let places = frames(bytes)
        .frames
        .into_iter()
        .filter(|(_, frame)| !is_notes(frame))
        .filter_map(|(head, frame)| {
            rate = head.rate;
            let at = frame.as_ptr().addr().checked_sub(begins)?;
            Some(at..at.checked_add(frame.len())?)
        })
        .collect::<Vec<_>>();
    if places.is_empty() {
        return Err(MarksError::Broken("there is no sound in it".into()));
    }
    Ok(vec![track(rate, places)])
}

/// The checksum of a frame of an MP3 (CRC-16, 0x8005).
fn checksum(bytes: impl Iterator<Item = u8>) -> u16 {
    bytes.fold(0xffff, |mut sum, byte| {
        sum ^= u16::from(byte) << 8;
        for _ in 0..8 {
            sum = if sum & 0x8000 == 0 {
                sum << 1
            } else {
                sum << 1 ^ 0x8005
            };
        }
        sum
    })
}

impl Piece {
    fn number(own: &[u8], at: usize) -> Option<u8> {
        let mut bits = Bits { bytes: own, at };
        u8::try_from(bits.take(8)?).ok()
    }

    fn put(own: &mut [u8], at: usize, number: u8) -> Option<()> {
        let shift = u32::try_from(at % 8).ok()?;
        let new = (u16::from(number) << 8 >> shift).to_be_bytes();
        let mask = (0xff00u16 >> shift).to_be_bytes();
        for ((byte, new), mask) in own.get_mut(at / 8..)?.iter_mut().zip(new).zip(mask) {
            *byte = *byte & !mask | new;
        }
        Some(())
    }

    /// `true` if its numbers were found.
    pub(crate) const fn is_read(&self) -> bool {
        !self.at.is_empty()
    }

    /// How many bytes [`Self::kept`] has.
    pub(crate) fn many(&self) -> usize {
        if self.aac {
            self.range.len().min(FIRST)
        } else {
            self.at.len()
        }
    }

    /// What is kept from everybody: the numbers of an MP3 piece, the
    /// beginning of an AAC piece. Without it there is nothing to hear.
    pub(crate) fn kept(&self, bytes: &[u8], out: &mut Vec<u8>) {
        if self.aac {
            let own = bytes.get(self.range.clone()).unwrap_or_default();
            out.extend(own.iter().take(FIRST));
        } else {
            out.extend(self.numbers(bytes));
        }
    }

    /// Takes away what is kept.
    pub(crate) fn hush(&self, bytes: &mut [u8]) {
        let first = self.aac.then_some(ENDS);
        self.give(bytes, &mut first.into_iter().chain(std::iter::repeat(0)));
    }

    /// Puts back what was kept.
    pub(crate) fn give(&self, bytes: &mut [u8], kept: &mut impl Iterator<Item = u8>) {
        if self.aac {
            let own = bytes.get_mut(self.range.clone()).unwrap_or_default();
            for (byte, kept) in own.iter_mut().take(FIRST).zip(kept) {
                *byte = kept;
            }
        } else {
            self.set(bytes, kept);
        }
    }

    /// Its numbers in `bytes`.
    pub(crate) fn numbers(&self, bytes: &[u8]) -> impl Iterator<Item = u8> {
        let own = bytes.get(self.range.clone()).unwrap_or_default();
        self.at
            .iter()
            .map(|at| Self::number(own, *at).unwrap_or(0))
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// Writes its numbers, and the checksum over them.
    pub(crate) fn set(&self, bytes: &mut [u8], numbers: &mut impl Iterator<Item = u8>) {
        let Some(own) = bytes.get_mut(self.range.clone()) else {
            return;
        };
        for (at, number) in self.at.iter().zip(numbers) {
            Self::put(own, *at, number);
        }
        if let Some(end) = self.sum {
            let head = own.get(2..4).unwrap_or_default();
            let side = own.get(6..end).unwrap_or_default();
            let sum = checksum(head.iter().chain(side).copied()).to_be_bytes();
            if let Some(place) = own.get_mut(4..6) {
                place.copy_from_slice(&sum);
            }
        }
    }

    /// One step quieter.
    pub(crate) fn quieter(&self, bytes: &mut [u8]) {
        let less: Vec<u8> = self
            .numbers(bytes)
            .map(|n| if n > LEAST { n.saturating_sub(1) } else { n })
            .collect();
        self.set(bytes, &mut less.into_iter());
    }
}
