// SPDX-License-Identifier: AGPL-3.0-only
//! Marks in sound, also in the sound of a film (ADR 0163): every stretch of
//! a quarter of a second to a second is 1.5 dB quieter, or not. The steps lie
//! where the sound itself changes most.

// Loudness is measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::levels::{tracks, Track};
use crate::payload::Payload;
use crate::trace::{sharpened, Cells, Coins};
use crate::MarksError;
use std::io::Cursor;
use std::ops::Range;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Loudness is measured so many times a second.
const STEPS: u32 = 100;
/// Longest sound: a day.
const LONGEST: usize = 24 * 3_600 * 100;
/// A sound is cut into about so many cells, each within these steps.
const WANTED: usize = 240;
const CELL: Range<usize> = 25..100;
/// Fewer cells name nobody, whatever happens.
const FEWEST: usize = 100;
/// A piece of a copy that is looked for in the original.
const PIECE: usize = 12 * 100;
/// How well it has to fit.
const FITS: f32 = 0.7;
/// Most pieces that are looked for everywhere.
const SEARCHES: usize = 60;
/// The silence below which nothing is told apart.
const FLOOR: f32 = 1e-7;

const KIND: &str = "sound";

/// The loudness of each track, a hundred times a second.
fn loudness(bytes: &[u8]) -> Result<Vec<Vec<f32>>, MarksError> {
    let wrong = |e: Error| MarksError::Broken(e.to_string());
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let mut format = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(wrong)?
        .format;
    struct Heard {
        id: u32,
        decoder: Box<dyn symphonia::core::codecs::Decoder>,
        steps: Vec<f32>,
        sum: f32,
        /// Samples in the step, and how far it is.
        n: u32,
        phase: u32,
    }
    let mut heard: Vec<Heard> = format
        .tracks()
        .iter()
        .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .filter_map(|t| {
            let decoder = symphonia::default::get_codecs()
                .make(&t.codec_params, &DecoderOptions::default())
                .ok()?;
            Some(Heard {
                id: t.id,
                decoder,
                steps: Vec::new(),
                sum: 0.0,
                n: 0,
                phase: 0,
            })
        })
        .collect();
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(_) | Error::ResetRequired) => break,
            Err(e) => return Err(wrong(e)),
        };
        let Some(track) = heard.iter_mut().find(|h| h.id == packet.track_id()) else {
            continue;
        };
        let decoded = match track.decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
            Err(e) => return Err(wrong(e)),
        };
        let spec = *decoded.spec();
        let room = u64::try_from(decoded.capacity()).unwrap_or(0);
        let mut buffer = SampleBuffer::<f32>::new(room, spec);
        buffer.copy_interleaved_ref(decoded);
        for all in buffer.samples().chunks_exact(spec.channels.count().max(1)) {
            track.sum += all.iter().map(|s| s * s).sum::<f32>();
            track.n = track.n.saturating_add(1);
            track.phase = track.phase.saturating_add(STEPS);
            if track.phase >= spec.rate {
                track.phase = track.phase.saturating_sub(spec.rate);
                let many = f32::from(u16::try_from(track.n).unwrap_or(u16::MAX));
                let mean = track.sum / many;
                track.steps.push(if mean.is_finite() { mean } else { 0.0 });
                (track.sum, track.n) = (0.0, 0);
            }
        }
        if track.steps.len() > LONGEST {
            return Err(MarksError::Broken("a sound longer than a day".into()));
        }
    }
    let steps: Vec<Vec<f32>> = heard
        .into_iter()
        .map(|h| h.steps)
        .filter(|s| !s.is_empty())
        .collect();
    if steps.is_empty() {
        return Err(MarksError::NotSupported("a file without sound"));
    }
    Ok(steps)
}

fn decibel(energy: &[f32]) -> Vec<f32> {
    energy
        .iter()
        .map(|e| 10.0 * e.max(FLOOR).log10())
        .collect()
}

/// Where the cells of a sound end: near an even row, at the strongest rise.
fn cells(energy: &[f32]) -> Vec<usize> {
    let loud = decibel(energy);
    let wide = (loud.len() / WANTED).clamp(CELL.start, CELL.end);
    let mean = |r: Range<usize>| loud.get(r).map(|v| v.iter().sum::<f32>());
    let mut ends = Vec::new();
    let mut middle = wide;
    while middle.saturating_add(wide) <= loud.len() {
        let near = wide / 4;
        let rise = |at: usize| {
            let before = mean(at.saturating_sub(4)..at).unwrap_or(0.0);
            mean(at..at.saturating_add(4)).unwrap_or(0.0) - before
        };
        let range = middle.saturating_sub(near)..=middle.saturating_add(near);
        ends.push(
            range
                .max_by(|a, b| rise(*a).total_cmp(&rise(*b)))
                .unwrap_or(middle),
        );
        middle = middle.saturating_add(wide);
    }
    ends.push(loud.len());
    ends
}

fn mark(bytes: &mut [u8], track: &Track, ends: &[usize], coins: &mut Coins) {
    let long = u64::from(track.samples).saturating_mul(u64::from(STEPS));
    for (n, piece) in (0u64..).zip(&track.pieces) {
        // the middle of the piece
        let twice = n.saturating_mul(2).saturating_add(1).saturating_mul(long);
        let at = twice
            .checked_div(u64::from(track.rate).saturating_mul(2))
            .and_then(|a| usize::try_from(a).ok())
            .unwrap_or(usize::MAX);
        let cell = ends.partition_point(|end| *end <= at);
        if !coins.toss(cell) {
            piece.quieter(bytes);
        }
    }
}

/// The copy of `bytes` for `payload`. It is as long as the original.
pub(crate) fn personalise(bytes: &[u8], payload: &Payload) -> Result<Vec<u8>, MarksError> {
    let tracks = tracks(bytes)?;
    let loud = loudness(bytes)?;
    if tracks.len() != loud.len() {
        return Err(MarksError::NotSupported(
            "a sound of which only a part can be heard",
        ));
    }
    let mut out = bytes.to_vec();
    let mut marked = false;
    for (track, loud) in tracks.iter().zip(&loud) {
        let ends = cells(loud);
        let heard = track.pieces.iter().filter(|p| p.is_read()).count();
        // a kind of AAC whose numbers are not found
        if ends.len() < FEWEST || heard.saturating_mul(10) < track.pieces.len().saturating_mul(9) {
            continue;
        }
        mark(&mut out, track, &ends, &mut Coins::new(payload, KIND));
        marked = true;
    }
    if !marked {
        return Err(MarksError::NotSupported("a sound shorter than 25 seconds"));
    }
    // what comes out has to sound like the original
    let (before, after) = (loud, loudness(&out)?);
    let alike = before.len() == after.len()
        && before.iter().zip(&after).all(|(a, b)| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    let (a, b) = (a.max(FLOOR) * 1.01, b.max(FLOOR));
                    // one step is a factor of 1.41
                    b <= a * 1.6 && (a <= b * 2.5 || a < 1e-5)
                })
        });
    if alike {
        Ok(out)
    } else {
        Err(MarksError::NotSupported("sound written in this way"))
    }
}

/// A stretch of loudness, ready to be compared: middle 0, length 1.
fn level(piece: &[f32], out: &mut Vec<f32>) -> bool {
    let many = f32::from(u16::try_from(piece.len()).unwrap_or(u16::MAX)).max(1.0);
    let mean = piece.iter().sum::<f32>() / many;
    out.clear();
    out.extend(piece.iter().map(|v| v - mean));
    let long = out.iter().map(|v| v * v).sum::<f32>().sqrt();
    // nothing happens in it: it fits everywhere
    if long < many.sqrt() * 0.7 {
        return false;
    }
    out.iter_mut().for_each(|v| *v /= long);
    true
}

/// Every `n`-th value, as the middle of `n`.
fn coarse(values: &[f32], n: usize) -> Vec<f32> {
    let many = f32::from(u16::try_from(n).unwrap_or(1));
    values
        .chunks_exact(n.max(1))
        .map(|c| c.iter().sum::<f32>() / many)
        .collect()
}

/// Where in `all` (within `range`) `piece` fits best, and how well.
fn best(all: &[f32], piece: &[f32], range: Range<usize>) -> Option<(usize, f32)> {
    let n = piece.len();
    let many = f32::from(u16::try_from(n).ok()?);
    let to = range.end.min(all.len().checked_sub(n)?.checked_add(1)?);
    let mut found: Option<(usize, f32)> = None;
    for at in range.start..to {
        let there = all.get(at..at.checked_add(n)?)?;
        let (mut dot, mut sum, mut square) = (0f32, 0f32, 0f32);
        // four sums side by side: the machine adds them at once
        for (p, t) in piece.iter().zip(there) {
            dot += p * t;
            sum += t;
            square += t * t;
        }
        let spread = square - sum * sum / many;
        let fit = if spread > 0.0 { dot / spread.sqrt() } else { 0.0 };
        if found.is_none_or(|(_, f)| fit > f) {
            found = Some((at, fit));
        }
    }
    found
}

/// The steps of a copy that runs `speed` times as fast as the original, laid
/// out at the original's speed.
fn at_speed(values: &[f32], speed: f64) -> Vec<f32> {
    let mut out = Vec::new();
    let mut at = 0f64;
    let mut left = values.iter().copied();
    let (mut now, mut next) = (left.next(), left.next());
    while let (Some(a), Some(b)) = (now, next) {
        while at < 1.0 {
            #[allow(clippy::cast_possible_truncation)] // between 0 and 1
            let part = at as f32;
            out.push(a + (b - a) * part);
            at += 1.0 / speed;
        }
        at -= 1.0;
        now = next;
        next = left.next();
    }
    out
}

/// Finds the stretches of the copy in the original: `(where in the copy,
/// where in the original)`, each [`PIECE`] steps long.
fn places(original: &[f32], copy: &[f32], most: usize) -> Vec<(usize, usize)> {
    // four hundredths of a second are enough to find a place
    const ROUGH: usize = 4;
    let rough = (coarse(original, ROUGH), coarse(copy, ROUGH));
    let mut out = Vec::new();
    let mut shape = Vec::new();
    let mut searched = 0usize;
    let mut before: Option<(usize, usize)> = None;
    for at in (0..rough.1.len()).step_by(PIECE / ROUGH) {
        let end = at.saturating_add(PIECE / ROUGH);
        let Some(piece) = rough.1.get(at..end) else {
            break;
        };
        if !level(piece, &mut shape) {
            continue;
        }
        // where the last one leads, else everywhere
        let near = before.and_then(|(c, o)| {
            let from = o.saturating_add(at.saturating_sub(c)).saturating_sub(25);
            best(&rough.0, &shape, from..from.saturating_add(50))
        });
        let mut found = near.filter(|f| f.1 >= FITS);
        if found.is_none() && searched < most {
            searched = searched.saturating_add(1);
            found = best(&rough.0, &shape, 0..usize::MAX).filter(|f| f.1 >= FITS);
        }
        let Some((there, _)) = found else {
            continue;
        };
        before = Some((at, there));
        // exactly
        let fine = at.saturating_mul(ROUGH);
        let there = there.saturating_mul(ROUGH);
        let Some(piece) = copy.get(fine..fine.saturating_add(PIECE)) else {
            continue;
        };
        if level(piece, &mut shape) {
            let from = there.saturating_sub(2 * ROUGH);
            let to = there.saturating_add(2 * ROUGH + 1);
            out.extend(best(original, &shape, from..to).map(|(o, _)| (fine, o)));
        }
    }
    out
}

/// Speeds a copy may have been changed to; the cinema's 24 pictures a second
/// as television's 25 are among them.
const SPEEDS: [f64; 15] = [
    1.0, 0.99, 1.01, 0.98, 1.02, 0.97, 1.03, 0.96, 1.04, 1.041_667, 0.959_04, 0.95, 1.05, 0.94,
    1.06,
];

/// How the cells of `original` sound in `copy`.
fn differ(original: &[f32], copy: &[f32]) -> Vec<Option<f32>> {
    let (loud, there) = (decibel(original), decibel(copy));
    // which speed: three stretches of the copy tell
    let probe: Vec<Range<usize>> = [4usize, 2, 1]
        .iter()
        .filter_map(|n| {
            let from = there.len().saturating_sub(PIECE * 2) / n;
            let to = from.saturating_add(PIECE * 2).min(there.len());
            (from < to).then_some(from..to)
        })
        .collect();
    let mut speed = (1.0, 0usize);
    for s in SPEEDS {
        let found = probe
            .iter()
            .filter_map(|r| there.get(r.clone()))
            .map(|p| places(&loud, &at_speed(p, 1.0 / s), 1).len())
            .sum();
        if found > speed.1 {
            speed = (s, found);
        }
        // nothing to search for
        if s <= 1.0 && s >= 1.0 && found >= probe.len() {
            break;
        }
    }
    let speed = speed.0;
    let (there, copy) = (at_speed(&there, 1.0 / speed), at_speed(copy, 1.0 / speed));
    let ends = cells(original);
    let mut sums = vec![(0f32, 0u16); ends.len()];
    for (from, at) in places(&loud, &there, SEARCHES) {
        let mut begin = 0;
        for (sum, end) in sums.iter_mut().zip(&ends) {
            // the edges of a cell are soft
            let cell = begin..*end;
            begin = *end;
            let inner = cell.start.saturating_add(3)..cell.end.saturating_sub(3);
            if inner.start < at || inner.end > at.saturating_add(PIECE) || inner.is_empty() {
                continue;
            }
            let moved = |o: usize| o.saturating_sub(at).saturating_add(from);
            let energy = |v: &[f32], r: Range<usize>| v.get(r).map(|v| v.iter().sum::<f32>());
            let here = energy(&copy, moved(inner.start)..moved(inner.end));
            if let (Some(o), Some(c)) = (energy(original, inner), here) {
                if o > FLOOR * 30.0 && c > FLOOR {
                    sum.0 += 10.0 * (c / o).log10();
                    sum.1 = sum.1.saturating_add(1);
                }
            }
        }
    }
    sums.into_iter()
        .map(|(sum, n)| (n > 0).then(|| sum / f32::from(n)))
        .collect()
}

/// Lays `copy` beside the `original`. With several tracks of sound: the one
/// that fits best.
pub(crate) fn compare(original: &[u8], copy: &[u8]) -> Result<Cells, MarksError> {
    let (ours, theirs) = (loudness(original)?, loudness(copy)?);
    let mut most = Vec::new();
    for original in &ours {
        for copy in &theirs {
            let differ = differ(original, copy);
            if differ.iter().flatten().count() >= most.iter().flatten().count() {
                most = differ;
            }
        }
    }
    Ok(Cells {
        kind: KIND,
        differ: sharpened(&most, 6, 2.0),
    })
}
