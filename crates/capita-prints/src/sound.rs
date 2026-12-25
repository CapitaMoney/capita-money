// SPDX-License-Identifier: AGPL-3.0-only
//! The print of a sound, also of the sound of a video: Chromaprint, the
//! open print of the AcoustID project – about eight numbers a second, each
//! the shape of the tones around it.

// Loudness and time are measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::Unreadable;
use capita_core::types::Share;
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Longest sound that is read: 24 hours at 48,000 samples a second.
const MOST_SAMPLES: u64 = 24 * 3_600 * 48_000;
/// Shorter agreements than this many numbers (about five seconds) are
/// chance.
const SHORTEST: usize = 40;
/// Mean number of different bits (of 32) up to which a stretch agrees;
/// unlike sounds differ in about 16.
const DIFFERENT: u32 = 6;
/// Places at which one number is looked up in the other sound: a steady
/// tone repeats the same one a million times.
const PLACES: usize = 16;
/// Ways to lay one sound over the other that are looked at: enough for the
/// songs of an album in another order.
const SHIFTS: usize = 32;

/// The print. Empty for silence or a sound too short.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoundPrint(pub Vec<u32>);

impl SoundPrint {
    /// The share of the shorter sound found again in the longer one: equal
    /// numbers say how the two may lie over each other, then all numbers of
    /// a stretch are compared. The work grows with the length only, whatever
    /// the sounds are.
    #[must_use]
    pub fn similarity(&self, other: &Self) -> Share {
        let (short, long) = if self.0.len() <= other.0.len() {
            (&self.0, &other.0)
        } else {
            (&other.0, &self.0)
        };
        if short.len() < SHORTEST {
            return Share::ZERO;
        }
        let mut found = vec![false; short.len()];
        for shift in shifts(short, long) {
            mark(short, long, shift, &mut found);
        }
        let found = found.iter().filter(|f| **f).count();
        let ppm = u64::try_from(found)
            .unwrap_or(0)
            .saturating_mul(u64::from(Share::SCALE))
            .checked_div(u64::try_from(short.len()).unwrap_or(1))
            .and_then(|ppm| u32::try_from(ppm).ok());
        Share::from_ppm(ppm.unwrap_or(0)).unwrap_or(Share::ZERO)
    }
}

/// The likeliest ways to lay `short` over `long`: how many numbers `long`
/// is moved to the left, plus the length of `short`.
fn shifts(short: &[u32], long: &[u32]) -> Vec<usize> {
    let mut places: Vec<(u32, usize)> = long.iter().copied().zip(0..).collect();
    places.sort_unstable();
    let mut votes = vec![0_u32; short.len().saturating_add(long.len())];
    for (at, number) in short.iter().enumerate() {
        let from = places.partition_point(|(n, _)| n < number);
        for (_, place) in places
            .iter()
            .skip(from)
            .take(PLACES)
            .take_while(|(n, _)| n == number)
        {
            let shift = place.saturating_add(short.len()).saturating_sub(at);
            if let Some(vote) = votes.get_mut(shift) {
                *vote = vote.saturating_add(1);
            }
        }
    }
    let mut best: Vec<(u32, usize)> = votes.into_iter().zip(0..).filter(|v| v.0 > 0).collect();
    best.sort_unstable_by(|a, b| b.cmp(a));
    best.into_iter().take(SHIFTS).map(|(_, at)| at).collect()
}

/// Marks every number of `short` in a stretch that agrees with `long` moved
/// by `shift`.
fn mark(short: &[u32], long: &[u32], shift: usize, found: &mut [bool]) {
    let bits: Vec<u32> = short
        .iter()
        .zip(shift..)
        .map(|(number, at)| {
            at.checked_sub(short.len())
                .and_then(|at| long.get(at))
                .map_or(32, |other| (number ^ other).count_ones())
        })
        .collect();
    let most = u32::try_from(SHORTEST)
        .unwrap_or(0)
        .saturating_mul(DIFFERENT);
    let mut sum: u32 = bits.iter().take(SHORTEST).sum();
    // the first number not marked yet by this shift
    let mut next = 0_usize;
    for from in 0..=bits.len().saturating_sub(SHORTEST) {
        let to = from.saturating_add(SHORTEST);
        if sum <= most {
            if let Some(stretch) = found.get_mut(from.max(next)..to) {
                stretch.fill(true);
            }
            next = to;
        }
        let gone = bits.get(from).copied().unwrap_or(0);
        let come = bits.get(to).copied().unwrap_or(0);
        sum = sum.saturating_sub(gone).saturating_add(come);
    }
}

/// The sound in `bytes`. `None`: nothing with a sound known here.
/// `Some(None)`: silence, or too short to tell from others.
pub(crate) fn of(bytes: &[u8]) -> Result<Option<Option<SoundPrint>>, Unreadable> {
    let rules = Configuration::preset_test1();
    Ok(heard(bytes, &rules, None)?.map(|heard| {
        (heard.loud && heard.print.len() >= SHORTEST).then_some(SoundPrint(heard.print))
    }))
}

/// Seconds from the beginning AcoustID wants a print of, as its own tool
/// (`fpcalc`) makes it.
const ACOUSTID_SECONDS: u32 = 120;

/// The print as AcoustID compares it: another form of Chromaprint than
/// [`SoundPrint`] (its algorithm 1), of the first two minutes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcoustPrint {
    /// How long the whole sound is.
    pub seconds: u32,
    /// The print, packed, as Base64 for addresses.
    pub print: String,
}

impl AcoustPrint {
    /// The print of a sound. `None`: no sound, silence, or too short.
    ///
    /// # Errors
    /// [`Unreadable`], as [`crate::Prints::of`].
    pub fn of(bytes: &[u8]) -> Result<Option<Self>, Unreadable> {
        let rules = Configuration::preset_test2();
        let read = || heard(bytes, &rules, Some(ACOUSTID_SECONDS));
        let heard = catch_unwind(AssertUnwindSafe(read))
            .unwrap_or_else(|_| Err(Unreadable("its reader gave up".into())))?;
        Ok(heard
            .filter(|h| h.loud && h.print.len() >= SHORTEST)
            .map(|h| Self {
                seconds: h.seconds,
                print: base64(&FingerprintCompressor::from(&rules).compress(&h.print)),
            }))
    }
}

/// Base64 with the signs an address may hold, without filling.
fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for three in bytes.chunks(3) {
        let at = |n: usize| u32::from(three.get(n).copied().unwrap_or(0));
        let all = (at(0) << 16) | (at(1) << 8) | at(2);
        for n in 0..=three.len() {
            let six = [all >> 18, all >> 12, all >> 6, all]
                .get(n)
                .map_or(0, |v| usize::try_from(v & 63).unwrap_or(0));
            out.push(char::from(SIGNS.get(six).copied().unwrap_or(b'A')));
        }
    }
    out
}

/// What was heard of a sound.
struct Heard {
    print: Vec<u32>,
    /// Not silence, as far as the print goes.
    loud: bool,
    /// Its whole length.
    seconds: u32,
}

/// Hears a sound to its end; the print is made of the first `most` seconds.
/// `None`: nothing with a sound known here.
fn heard(
    bytes: &[u8],
    rules: &Configuration,
    most: Option<u32>,
) -> Result<Option<Heard>, Unreadable> {
    if !is_media(bytes) {
        return Ok(None);
    }
    let wrong = |e: Error| Unreadable(e.to_string());
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let Ok(probed) = symphonia::default::get_probe().format(
        &Hint::new(),
        source,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) else {
        // A video or sound of a kind nobody here reads: its hash is all.
        return Ok(None);
    };
    let mut format = probed.format;
    let Some(track) = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .cloned()
    else {
        return Ok(None);
    };
    let Ok(mut decoder) =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
    else {
        return Ok(None);
    };
    let mut printer = Fingerprinter::new(rules);
    let mut shape = None;
    let mut samples = 0_u64;
    let mut loud = false;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // The end, however it is told; what was heard counts.
            Err(Error::IoError(_) | Error::ResetRequired) => break,
            Err(e) => return Err(wrong(e)),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let heard = match decoder.decode(&packet) {
            Ok(heard) => heard,
            // One damaged packet, as every player skips it.
            Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
            Err(e) => return Err(wrong(e)),
        };
        let spec = *heard.spec();
        let channels = u32::try_from(spec.channels.count()).unwrap_or(0);
        match shape {
            None => {
                printer
                    .start(spec.rate, channels)
                    .map_err(|e| Unreadable(e.to_string()))?;
                shape = Some(spec);
            }
            // A sound that changes its form midway: only the first part.
            Some(first) if first != spec => break,
            Some(_) => {}
        }
        let mut buffer =
            SampleBuffer::<i16>::new(u64::try_from(heard.capacity()).unwrap_or(0), spec);
        buffer.copy_interleaved_ref(heard);
        let left = most.map_or(usize::MAX, |most| {
            let all = u64::from(most).saturating_mul(spec.rate.into());
            let left = all.saturating_sub(samples).saturating_mul(channels.into());
            usize::try_from(left).unwrap_or(usize::MAX)
        });
        let heard = buffer.samples();
        let heard = heard.get(..left.min(heard.len())).unwrap_or_default();
        // Of the part the print is made of: a song after two minutes of
        // silence has the print of silence.
        loud = loud || heard.iter().any(|s| s.unsigned_abs() > 64);
        printer.consume(heard);
        samples = samples.saturating_add(
            u64::try_from(buffer.samples().len())
                .unwrap_or(u64::MAX)
                .checked_div(u64::from(channels.max(1)))
                .unwrap_or(0),
        );
        if samples > MOST_SAMPLES {
            return Err(Unreadable("longer than a day".into()));
        }
    }
    if shape.is_some() {
        printer.finish();
    }
    let rate = shape.map_or(1, |s| u64::from(s.rate.max(1)));
    Ok(Some(Heard {
        print: printer.fingerprint().to_vec(),
        loud: loud && shape.is_some(),
        seconds: samples
            .checked_div(rate)
            .and_then(|s| u32::try_from(s).ok())
            .unwrap_or(u32::MAX),
    }))
}

/// Whether the first bytes are those of a sound or video known here. The
/// reader itself would search a whole book for the beginning of a song.
#[must_use]
pub fn is_media(bytes: &[u8]) -> bool {
    let at =
        |from: usize, mark: &[u8]| bytes.get(from..from.saturating_add(mark.len())) == Some(mark);
    at(0, b"ID3")
        || at(0, b"fLaC")
        || at(0, b"OggS")
        || (at(0, b"RIFF") && at(8, b"WAVE"))
        || at(4, b"ftyp")
        || at(0, &[0x1a, 0x45, 0xdf, 0xa3])
        // MPEG sound or ADTS without a title: eleven bits set
        || (at(0, &[0xff]) && bytes.get(1).is_some_and(|b| *b >= 0xe0 && *b != 0xfe && *b != 0xff))
}
