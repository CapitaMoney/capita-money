// SPDX-License-Identifier: AGPL-3.0-only
//! Marks in sound, also in the sound of a film (ADR 0163): every stretch of
//! a quarter of a second to a second is 1.5 dB quieter, or not. The steps lie
//! where the sound itself changes most.

// Loudness is measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::levels::{tracks, Track};
use crate::payload::Mark;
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
const WANTED: usize = 300;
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
    energy.iter().map(|e| 10.0 * e.max(FLOOR).log10()).collect()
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

/// `true` if there is nothing to hear in it.
pub(crate) fn is_silent(bytes: &[u8]) -> bool {
    // what no player opens is silent as well
    loudness(bytes).map_or(true, |all| all.iter().flatten().all(|e| *e < 1e-6))
}

/// The copy of `bytes` for the sale of `sold`. It is as long as the original.
pub(crate) fn personalise(bytes: &[u8], sold: &Mark) -> Result<Vec<u8>, MarksError> {
    let tracks = tracks(bytes)?;
    let loud = loudness(bytes)?;
    if tracks.len() != loud.len() {
        return Err(MarksError::NotSupported(
            "a sound of which only a part can be heard",
        ));
    }
    let mut out = bytes.to_vec();
    let work = crate::hash(bytes);
    let mut marked = Vec::new();
    for (n, (track, loud)) in tracks.iter().zip(&loud).enumerate() {
        let ends = cells(loud);
        let heard = track.pieces.iter().filter(|p| p.is_read()).count();
        // a kind of AAC whose numbers are not found
        if ends.len() < FEWEST || heard.saturating_mul(10) < track.pieces.len().saturating_mul(9) {
            continue;
        }
        mark(&mut out, track, &ends, &mut Coins::new(sold, KIND, &work));
        marked.push((n, ends));
    }
    if marked.is_empty() {
        return Err(MarksError::NotSupported("a sound shorter than 25 seconds"));
    }
    // What comes out has to sound like the original. One step is a factor of
    // 1.41; near silence it matters less, and a few moments in ten thousand
    // may fall out of line.
    let (before, after) = (loud, loudness(&out)?);
    let alike = before.len() == after.len()
        && before.iter().zip(&after).all(|(a, b)| {
            let other = a.iter().zip(b).filter(|(a, b)| {
                let (a, b) = (a.max(FLOOR) * 1.01, b.max(FLOOR));
                b > a * 1.6 + 1e-5 || (a > b * 2.5 && a >= 1e-5)
            });
            a.len() == b.len() && other.count() <= a.len() / 10_000
        });
    // and each mark has to lie where it is looked for: a player may count the
    // time of a film in another way
    let found = marked.iter().all(|(n, ends)| {
        let (Some(a), Some(b)) = (before.get(*n), after.get(*n)) else {
            return false;
        };
        let mut from = 0;
        let differ: Vec<_> = ends
            .iter()
            .map(|end| {
                let cell = inside(from..*end);
                from = *end;
                louder(a.get(cell.clone())?, b.get(cell)?)
            })
            .collect();
        let cells = Cells {
            kind: KIND,
            work,
            differ: sharpened(&differ, 6, 2.0),
        };
        cells.is_clear(sold)
    });
    if alike && found {
        Ok(out)
    } else {
        Err(MarksError::NotSupported("sound written in this way"))
    }
}

/// A cell without its edges: they are soft.
const fn inside(cell: Range<usize>) -> Range<usize> {
    cell.start.saturating_add(3)..cell.end.saturating_sub(3)
}

/// How much louder the copy is than the original; `None` near silence.
fn louder(original: &[f32], copy: &[f32]) -> Option<f32> {
    let (o, c) = (original.iter().sum::<f32>(), copy.iter().sum::<f32>());
    (o > FLOOR * 30.0 && c > FLOOR).then(|| 10.0 * (c / o).log10())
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

/// Where in `all` (within `range`) `piece` fits, and how well: the best
/// places, at most `most`. Music repeats itself; which of them it is shows
/// only a closer look.
fn best(all: &[f32], piece: &[f32], range: Range<usize>, most: usize) -> Vec<(usize, f32)> {
    let n = piece.len();
    let many = f32::from(u16::try_from(n).unwrap_or(u16::MAX));
    let mut fits: Vec<(usize, f32)> = (range.start..range.end.min(all.len()))
        .map_while(|at| Some((at, all.get(at..at.checked_add(n)?)?)))
        .map(|(at, there)| {
            let (mut dot, mut sum, mut square) = (0f32, 0f32, 0f32);
            for (p, t) in piece.iter().zip(there) {
                dot += p * t;
                sum += t;
                square += t * t;
            }
            let spread = square - sum * sum / many;
            (
                at,
                if spread > 0.0 {
                    dot / spread.sqrt()
                } else {
                    0.0
                },
            )
        })
        .collect();
    let mut found = Vec::new();
    while found.len() < most {
        let Some(top) = fits.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            break;
        };
        found.push(top);
        // its neighbours are the same place
        fits.retain(|f| f.0.abs_diff(top.0) > 2);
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

/// The copy beside the original, both roughly and exactly.
struct Beside<'a> {
    original: &'a [f32],
    copy: &'a [f32],
    rough: (Vec<f32>, Vec<f32>),
}

/// Four hundredths of a second are enough to find a place.
const ROUGH: usize = 4;

impl Beside<'_> {
    /// The best place in the original for the piece of the copy at `from`,
    /// within `range` (in rough steps), and how well it fits.
    fn place(&self, from: usize, range: Range<usize>, most: usize) -> Vec<(usize, f32)> {
        let (mut rough, mut exact) = (Vec::new(), Vec::new());
        let at = from / ROUGH;
        let pieces = (
            self.rough.1.get(at..at.saturating_add(PIECE / ROUGH)),
            self.copy.get(from..from.saturating_add(PIECE)),
        );
        let (Some(few), Some(all)) = pieces else {
            return Vec::new();
        };
        if !level(few, &mut rough) || !level(all, &mut exact) {
            return Vec::new();
        }
        let found = best(&self.rough.0, &rough, range, most);
        let exactly = |(there, _): (usize, f32)| {
            let there = there.saturating_mul(ROUGH);
            let to = there.saturating_add(ROUGH + 1);
            best(self.original, &exact, there.saturating_sub(ROUGH)..to, 1).pop()
        };
        let mut found: Vec<_> = found.into_iter().filter_map(exactly).collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        found
    }

    /// The same, a quarter of a second around a place.
    fn near(&self, from: usize, there: usize) -> Option<(usize, f32)> {
        let around = (there / ROUGH).saturating_sub(6)..(there / ROUGH).saturating_add(7);
        self.place(from, around, 2).into_iter().next()
    }
}

/// Finds the stretches of the copy in the original: `(where in the copy,
/// where in the original)`, each [`PIECE`] steps long.
fn places(original: &[f32], copy: &[f32]) -> Vec<(usize, usize)> {
    let beside = Beside {
        original,
        copy,
        rough: (coarse(original, ROUGH), coarse(copy, ROUGH)),
    };
    let pieces: Vec<usize> = (0..copy.len() / PIECE)
        .map(|n| n.saturating_mul(PIECE))
        .collect();
    let step = pieces.len().div_ceil(SEARCHES).max(1);
    let searched: Vec<(usize, Vec<(usize, f32)>)> = pieces
        .iter()
        .step_by(step)
        .map(|from| (*from, beside.place(*from, 0..usize::MAX, 6)))
        .collect();
    // Music repeats itself, a copy runs on: the beginning with which most
    // pieces fit. Counted from the end of the copy, so that it is no
    // negative number.
    let shift = |from: usize, there: usize| there.saturating_add(copy.len()).saturating_sub(from);
    let mut shifts: Vec<usize> = searched
        .iter()
        .flat_map(|(from, found)| found.iter().map(|f| shift(*from, f.0)))
        .collect();
    shifts.sort_unstable();
    shifts.dedup_by(|a, b| a.abs_diff(*b) < 4);
    let there = |from: usize, shift: usize| shift.saturating_add(from).checked_sub(copy.len());
    let whole = shifts.into_iter().max_by_key(|s| {
        searched
            .iter()
            .filter_map(|(from, _)| beside.near(*from, there(*from, *s)?))
            .filter(|f| f.1 >= FITS)
            .fold(0u32, |sum, f| sum.saturating_add(thousandths(f.1)))
    });
    let Some(mut now) = whole else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for from in pieces {
        let lead = there(from, now).and_then(|t| beside.near(from, t));
        // cut and put together in another way: where it fits much better
        let other = searched
            .iter()
            .find(|s| s.0 == from)
            .and_then(|s| s.1.first().copied())
            .filter(|o| lead.is_none_or(|l| o.1 > l.1 + 0.15));
        if let Some((there, _)) = other.or(lead).filter(|f| f.1 >= FITS) {
            now = shift(from, there);
            out.push((from, there));
        }
    }
    out
}

fn thousandths(fit: f32) -> u32 {
    (0..1_000u16)
        .find(|n| f32::from(*n) >= fit * 1_000.0)
        .map_or(1_000, u32::from)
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
            let from = there.len().saturating_sub(PIECE * 2).checked_div(*n)?;
            let to = from.saturating_add(PIECE * 2).min(there.len());
            (from < to).then_some(from..to)
        })
        .collect();
    let mut speed = (1.0, 0usize);
    for s in SPEEDS {
        let found = probe
            .iter()
            .filter_map(|r| there.get(r.clone()))
            .map(|p| places(&loud, &at_speed(p, 1.0 / s)).len())
            .sum();
        if found > speed.1 {
            speed = (s, found);
        }
        // nothing to search for
        if s == 1.0 && found >= probe.len() {
            break;
        }
    }
    let speed = speed.0;
    let (there, copy) = (at_speed(&there, 1.0 / speed), at_speed(copy, 1.0 / speed));
    let ends = cells(original);
    let mut sums = vec![(0f32, 0u16); ends.len()];
    for (from, at) in places(&loud, &there) {
        let mut begin = 0;
        for (sum, end) in sums.iter_mut().zip(&ends) {
            let inner = inside(begin..*end);
            begin = *end;
            if inner.start < at || inner.end > at.saturating_add(PIECE) || inner.is_empty() {
                continue;
            }
            let moved = |o: usize| o.saturating_sub(at).saturating_add(from);
            let here = copy.get(moved(inner.start)..moved(inner.end));
            let more = original.get(inner).zip(here);
            if let Some(more) = more.and_then(|(o, c)| louder(o, c)) {
                sum.0 += more;
                sum.1 = sum.1.saturating_add(1);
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
    let work = crate::hash(original);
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
        work,
        differ: sharpened(&most, 6, 2.0),
    })
}
