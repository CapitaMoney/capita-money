// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Films and sound in the form MP4 (also MOV and M4A): read down to the
//! single pictures and pieces of sound, and written anew from them.
//!
//! What a camera or a program keeps beside them is not read, so it cannot
//! come along: place, time, name of the device, tracks with coordinates,
//! pieces that were cut away but are still in the file.
//!
//! Taken are pictures as H.264 and sound as AAC or MP3, which every phone,
//! television and browser plays.

use crate::boxes::{boxed, find, row, Boxed, Name};
use crate::subtitles::Cue;
use crate::{be16, be32, be64, count, index, quoted, Refusal};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;

/// Most pictures and pieces of sound of a film.
const SAMPLES: usize = 2_000_000;
/// Longest film in seconds.
const LONGEST: u64 = 24 * 3_600;
/// Most tracks that are kept.
const TRACKS: usize = 32;

/// What a track holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holds {
    /// Pictures: dots wide and high as shown before turning.
    Pictures(u16, u16),
    /// Sound: channels and samples a second.
    Sound(u16, u32),
}

/// One picture or a short piece of sound.
#[derive(Clone, Debug)]
struct Sample<'a> {
    bytes: Cow<'a, [u8]>,
    /// How long until the next one, in the track's own time.
    long: u32,
    /// How much later it is shown than read.
    later: i32,
    /// It can be drawn without the ones before it.
    whole: bool,
}

/// One track.
#[derive(Clone, Debug)]
pub struct Track<'a> {
    /// What it holds.
    pub holds: Holds,
    /// Its language, three letters; `und` if unknown.
    pub language: [u8; 3],
    /// Steps of its time in a second.
    pace: u32,
    /// How the picture is turned.
    turned: [u32; 9],
    /// The entry that tells a player how to read it, written anew.
    entry: Vec<u8>,
    samples: Vec<Sample<'a>>,
    /// Silence before it begins, in thousandths of a second.
    waits: u64,
    /// What is shown begins here in its own time, and lasts so long.
    shown: Range<u64>,
}

/// A film, or sound alone.
#[derive(Clone, Debug)]
pub struct Film<'a> {
    /// Pictures first.
    pub tracks: Vec<Track<'a>>,
    /// Subtitles that were in it, with their language.
    pub subtitles: Vec<(String, Vec<Cue>)>,
    /// What was not taken: kinds of tracks.
    pub left_out: BTreeSet<String>,
}

fn short() -> Refusal {
    Refusal::damaged("a table of the film ends too early")
}

fn number(bytes: &[u8], at: usize) -> Result<u32, Refusal> {
    be32(bytes, at).ok_or_else(short)
}

fn need<'a>(row: &[Boxed<'a>], name: &Name) -> Result<&'a [u8], Refusal> {
    find(row, name).map(|b| b.inside).ok_or_else(|| {
        Refusal::damaged(format!(
            "the film has no {}",
            quoted(&String::from_utf8_lossy(name))
        ))
    })
}

fn no_codec(name: &str) -> Refusal {
    let words = match name {
        "hvc1" | "hev1" | "dvh1" | "dvhe" => {
            "its pictures are HEVC (H.265), which many devices do not play. iPhone: Settings, Camera, Formats, Most Compatible; for a film you have, export it as H.264"
        }
        "av01" | "vp09" | "vp08" => {
            "its pictures are AV1 or VP9, which many devices do not play; export it as H.264"
        }
        "alac" => "its sound is ALAC, which many devices do not play; save it as WAV or FLAC, or as AAC",
        "drms" | "drmi" | "enca" | "encv" => "it is locked by the shop it was bought from",
        _ => return Refusal::new(
            "codec",
            format!(
                "it is written in a way many devices do not play ({}); export it as MP4 with H.264 and AAC",
                quoted(name)
            ),
        ),
    };
    Refusal::new("codec", words)
}

/// Rows of numbers in a table: `(how many, what)`.
fn pairs(table: &[u8]) -> Result<Vec<(u32, u32)>, Refusal> {
    let n = index(u64::from(number(table, 4)?));
    let all = table.get(8..).unwrap_or_default();
    if n > all.len() / 8 {
        return Err(short());
    }
    Ok(all
        .chunks_exact(8)
        .take(n)
        .filter_map(|c| Some((be32(c, 0)?, be32(c, 4)?)))
        .collect())
}

/// Spreads a table of runs over `n` samples.
fn spread(table: &[u8], n: usize) -> Result<Vec<u32>, Refusal> {
    let mut out = Vec::with_capacity(n.min(1 << 20));
    for (many, what) in pairs(table)? {
        let left = n.saturating_sub(out.len());
        let many = index(u64::from(many)).min(left);
        out.resize(out.len().saturating_add(many), what);
    }
    if out.len() < n {
        return Err(short());
    }
    Ok(out)
}

/// Where each sample lies: place and length.
fn places(table: &[Boxed<'_>], left: &mut Left) -> Result<Vec<(u64, u32)>, Refusal> {
    let sizes = need(table, b"stsz")?;
    let same = number(sizes, 4)?;
    let n = index(u64::from(number(sizes, 8)?));
    if n > left.samples {
        return Err(Refusal::too_much("pictures in a film"));
    }
    left.samples = left.samples.saturating_sub(n);
    if n == 0 {
        return Ok(Vec::new());
    }
    let each = sizes.get(12..).unwrap_or_default();
    if same == 0 && n > each.len() / 4 {
        return Err(short());
    }
    let chunks: Vec<u64> = if let Some(t) = find(table, b"stco") {
        let all = t.inside.get(8..).unwrap_or_default();
        all.chunks_exact(4)
            .filter_map(|c| be32(c, 0).map(u64::from))
            .take(index(u64::from(number(t.inside, 4)?)))
            .collect()
    } else {
        let t = need(table, b"co64")?;
        let all = t.get(8..).unwrap_or_default();
        all.chunks_exact(8)
            .filter_map(|c| be64(c, 0))
            .take(index(u64::from(number(t, 4)?)))
            .collect()
    };
    let runs = need(table, b"stsc")?;
    let many = index(u64::from(number(runs, 4)?));
    let runs: Vec<(u32, u32, u32)> = runs
        .get(8..)
        .unwrap_or_default()
        .chunks_exact(12)
        .take(many)
        .filter_map(|c| Some((be32(c, 0)?, be32(c, 4)?, be32(c, 8)?)))
        .collect();
    let mut out: Vec<(u64, u32)> = Vec::with_capacity(n.min(1 << 20));
    let mut run = runs.iter().peekable();
    let mut now = 0u32;
    for (nth, chunk) in (1u32..).zip(chunks) {
        while let Some((_, samples, entry)) = run.next_if(|(first, _, _)| *first <= nth) {
            if *entry != 1 {
                return Err(together());
            }
            now = *samples;
        }
        let mut at = chunk;
        for _ in 0..now {
            if out.len() == n {
                return Ok(out);
            }
            let size = if same == 0 {
                number(each, out.len().saturating_mul(4))?
            } else {
                same
            };
            out.push((at, size));
            at = at.saturating_add(u64::from(size));
        }
    }
    if out.len() < n {
        return Err(short());
    }
    Ok(out)
}

fn together() -> Refusal {
    Refusal::new(
        "joined",
        "the film was put together from pieces without being written anew; export it as one file",
    )
}

/// `v` counted in steps of `from` a second, in steps of `to` a second.
fn paced(v: u64, from: u32, to: u32) -> u64 {
    let v = u128::from(v).saturating_mul(u128::from(to));
    let v = v.checked_div(u128::from(from)).unwrap_or(0);
    u64::try_from(v).unwrap_or(u64::MAX)
}

fn as_i32(v: u32) -> i32 {
    i32::from_be_bytes(v.to_be_bytes())
}

fn as_u32(v: i32) -> u32 {
    u32::from_be_bytes(v.to_be_bytes())
}

/// What all tracks of a film together may still hold: the same bytes named
/// again and again would make a small file huge.
struct Left {
    bytes: u64,
    samples: usize,
}

fn samples<'a>(
    bytes: &'a [u8],
    table: &[Boxed<'a>],
    left: &mut Left,
) -> Result<Vec<Sample<'a>>, Refusal> {
    let places = places(table, left)?;
    let n = places.len();
    let longs = spread(need(table, b"stts")?, n)?;
    let laters = match find(table, b"ctts") {
        Some(t) => spread(t.inside, n)?,
        None => vec![0; n],
    };
    // without this table every picture is whole
    let whole: Option<BTreeSet<u32>> = find(table, b"stss").map(|t| {
        let all = t.inside.get(8..).unwrap_or_default();
        all.chunks_exact(4).filter_map(|c| be32(c, 0)).collect()
    });
    let mut out = Vec::with_capacity(n);
    for ((nth, (at, size)), (long, later)) in
        (1u32..).zip(places).zip(longs.into_iter().zip(laters))
    {
        left.bytes = left
            .bytes
            .checked_sub(u64::from(size))
            .ok_or_else(|| Refusal::new("bomb", "the film unpacks to far more than it holds"))?;
        let end = at.saturating_add(u64::from(size));
        let piece = bytes
            .get(index(at)..index(end))
            .ok_or_else(|| Refusal::damaged("a picture or sound of the film is missing"))?;
        out.push(Sample {
            bytes: Cow::Borrowed(piece),
            long,
            later: as_i32(later),
            whole: whole.as_ref().is_none_or(|w| w.contains(&nth)),
        });
    }
    Ok(out)
}

/// Time, length and language of a track: pace, language.
fn media(head: &[u8]) -> Result<(u32, [u8; 3]), Refusal> {
    let long = head.first() == Some(&1);
    let pace = number(head, if long { 20 } else { 12 })?;
    let language = be16(head, if long { 32 } else { 20 }).unwrap_or(0);
    if !(1..=10_000_000).contains(&pace) {
        return Err(Refusal::damaged("a track without a pace"));
    }
    let letter = |shift: u32| {
        let five = (language >> shift & 31).to_le_bytes()[0];
        five.saturating_add(0x60)
    };
    let name = [letter(10), letter(5), letter(0)];
    let good = name.iter().all(u8::is_ascii_lowercase);
    Ok((pace, if good { name } else { *b"und" }))
}

/// The piece of a track that is shown.
struct Edit {
    /// Its beginning in the track's time.
    from: u64,
    /// How long, in the film's time; 0: to the end.
    lasts: u64,
}

/// What is shown of a track: silence before (thousandths of a second), and
/// the piece, unless it is all.
fn edits(track: &[Boxed<'_>], movie: u32) -> Result<(u64, Option<Edit>), Refusal> {
    let Some(edts) = find(track, b"edts") else {
        return Ok((0, None));
    };
    let Some(list) = find(&row(edts.inside)?, b"elst") else {
        return Ok((0, None));
    };
    let list = list.inside;
    let long = list.first() == Some(&1);
    let n = number(list, 4)?;
    let step = if long { 20 } else { 12 };
    let mut waits = 0u64;
    let mut shown: Option<Edit> = None;
    let rows = list.get(8..).unwrap_or_default().chunks_exact(step);
    for r in rows.take(index(u64::from(n))) {
        let (lasts, from) = if long {
            (be64(r, 0), be64(r, 8).filter(|f| *f != u64::MAX))
        } else {
            (
                be32(r, 0).map(u64::from),
                be32(r, 4).filter(|f| *f != u32::MAX).map(u64::from),
            )
        };
        let lasts = lasts.ok_or_else(short)?;
        match from {
            None if shown.is_none() => {
                let ms = paced(lasts, movie, 1_000);
                waits = waits.saturating_add(ms);
            }
            None => {}
            Some(from) => {
                if shown.is_some() {
                    return Err(together());
                }
                shown = Some(Edit { from, lasts });
            }
        }
    }
    Ok((waits, shown))
}

/// A picture of an H.264 film without what is no picture: names of
/// programs, notes of the camera, filling.
fn pictures(sample: &mut Sample<'_>, len: usize) -> Result<(), Refusal> {
    let wrong = || Refusal::damaged("a picture of the film cannot be read");
    let mut kept: Vec<Range<usize>> = Vec::new();
    let mut at = 0usize;
    while at < sample.bytes.len() {
        let head = sample
            .bytes
            .get(at..at.saturating_add(len))
            .ok_or_else(wrong)?;
        let size = head.iter().fold(0usize, |n, b| n << 8 | usize::from(*b));
        let from = at.saturating_add(len);
        let end = from.saturating_add(size);
        let unit = sample.bytes.get(from..end).ok_or_else(wrong)?;
        let kind = unit.first().map_or(0, |b| b & 31);
        let note = kind == 6 && !only_timing(unit.get(1..).unwrap_or_default());
        if matches!(kind, 1..=11 | 13..=15 | 19 | 20) && !note {
            kept.push(at..end);
        }
        at = end;
    }
    let all: usize = kept.iter().map(ExactSizeIterator::len).sum();
    if all == 0 {
        return Err(wrong());
    }
    if all < sample.bytes.len() {
        let new = kept
            .into_iter()
            .filter_map(|r| sample.bytes.get(r))
            .flatten()
            .copied()
            .collect();
        sample.bytes = Cow::Owned(new);
    }
    Ok(())
}

/// `true` if the messages beside a picture say only when and how to show it.
/// Others hold words of any kind: the settings of a program, the place where
/// the film was made.
fn only_timing(unit: &[u8]) -> bool {
    // a 3 stands behind two zeros that are none of a beginning
    let mut plain = Vec::with_capacity(unit.len());
    let mut zeros = 0u8;
    for b in unit {
        if zeros >= 2 && *b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if *b == 0 { zeros.saturating_add(1) } else { 0 };
        plain.push(*b);
    }
    let mut rest = plain.as_slice();
    let mut any = false;
    // the last byte ends the unit
    while rest.len() > 1 {
        let mut number = || {
            let mut sum = 0usize;
            loop {
                let (first, more) = rest.split_first()?;
                rest = more;
                sum = sum.checked_add(usize::from(*first))?;
                if *first != 0xff {
                    return Some(sum);
                }
            }
        };
        let (Some(kind), Some(size)) = (number(), number()) else {
            return false;
        };
        // buffering, clock, where to begin; how it lies; colours of light
        if !matches!(kind, 0 | 1 | 6 | 45 | 47 | 137 | 144 | 147) {
            return false;
        }
        let Some(more) = rest.get(size..) else {
            return false;
        };
        rest = more;
        any = true;
    }
    any && rest == [0x80]
}

/// How H.264 pictures are to be read, written anew: the length of a length,
/// the box.
fn h264(config: &[u8]) -> Result<(usize, Vec<u8>), Refusal> {
    let wrong = || Refusal::damaged("the film does not say how to read its pictures");
    let head = config.get(..6).ok_or_else(wrong)?;
    let (Some(1), Some(profile)) = (head.first(), head.get(1)) else {
        return Err(wrong());
    };
    if matches!(profile, 110 | 122 | 144 | 244 | 44) {
        return Err(Refusal::new(
            "codec",
            "its pictures are written for studios (10 bits or 4:2:2), which phones do not play; export it as H.264 High, 8 bits",
        ));
    }
    let len = head
        .get(4)
        .map_or(4, |b| usize::from(b & 3).saturating_add(1));
    let mut out = head.to_vec();
    let mut at = 5usize;
    for sets in 0..2 {
        let many = config.get(at).copied().ok_or_else(wrong)?;
        let many = if sets == 0 { many & 31 } else { many };
        if sets == 1 {
            out.push(many);
        }
        at = at.saturating_add(1);
        for _ in 0..many {
            let size = usize::from(be16(config, at).ok_or_else(wrong)?);
            let end = at.saturating_add(2).saturating_add(size);
            out.extend_from_slice(config.get(at..end).ok_or_else(wrong)?);
            at = end;
        }
    }
    if *profile == 100 {
        if let Some(more) = config.get(at..at.saturating_add(3)) {
            out.extend_from_slice(more);
            out.push(0);
        }
    }
    Ok((len, out))
}

/// One entry of the table of kinds.
fn only_entry<'a>(table: &[Boxed<'a>]) -> Result<Boxed<'a>, Refusal> {
    let list = need(table, b"stsd")?;
    let all = row(list.get(8..).ok_or_else(short)?)?;
    match all.as_slice() {
        [one] => Ok(*one),
        [first, ..] => {
            // a camera of a phone repeats itself
            if all
                .iter()
                .all(|e| e.inside == first.inside && e.name == first.name)
            {
                return Ok(*first);
            }
            Err(together())
        }
        [] => Err(short()),
    }
}

/// Reads what is said about pictures: how long a length is, size, entry.
fn picture_entry(entry: Boxed<'_>) -> Result<(usize, Holds, Vec<u8>), Refusal> {
    let name = String::from_utf8_lossy(&entry.name).into_owned();
    if name != "avc1" {
        return Err(no_codec(&name));
    }
    let (wide, high) = (be16(entry.inside, 24), be16(entry.inside, 26));
    let (Some(wide), Some(high)) = (wide, high) else {
        return Err(short());
    };
    if !(16..=8_192).contains(&wide) || !(16..=8_192).contains(&high) {
        return Err(Refusal::damaged("pictures without a size"));
    }
    let more = row(entry.inside.get(78..).ok_or_else(short)?)?;
    let (len, config) = h264(need(&more, b"avcC")?)?;
    let mut head = vec![0, 0, 0, 0, 0, 0, 0, 1];
    head.resize(24, 0);
    head.extend_from_slice(&wide.to_be_bytes());
    head.extend_from_slice(&high.to_be_bytes());
    head.extend_from_slice(&[0, 72, 0, 0, 0, 72, 0, 0, 0, 0, 0, 0, 0, 1]);
    head.resize(74, 0);
    head.extend_from_slice(&[0, 24, 0xff, 0xff]);
    let mut out = vec![head, boxed(b"avcC", &[&config])];
    // dots that are not square; which red is meant
    if let Some(b) = find(&more, b"pasp").filter(|b| b.inside.len() == 8) {
        out.push(boxed(b"pasp", &[b.inside]));
    }
    if let Some(b) = find(&more, b"colr") {
        let known = match b.inside.get(..4) {
            Some(b"nclx") => b.inside.len() == 11,
            Some(b"nclc") => b.inside.len() == 10,
            _ => false,
        };
        if known {
            out.push(boxed(b"colr", &[b.inside]));
        }
    }
    let out: Vec<&[u8]> = out.iter().map(Vec::as_slice).collect();
    Ok((len, Holds::Pictures(wide, high), boxed(b"avc1", &out)))
}

/// Parts of an `esds`: a kind, a length in steps of seven bits, something.
fn described(bytes: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(kind) = bytes.get(at) {
        let mut size = 0usize;
        at = at.saturating_add(1);
        for _ in 0..4 {
            let Some(b) = bytes.get(at) else { return out };
            at = at.saturating_add(1);
            size = size << 7 | usize::from(b & 127);
            if b & 128 == 0 {
                break;
            }
        }
        let end = at.saturating_add(size);
        let Some(inside) = bytes.get(at..end) else {
            return out;
        };
        out.push((*kind, inside));
        at = end;
    }
    out
}

fn describe(kind: u8, inside: &[&[u8]]) -> Vec<u8> {
    let inside = inside.concat();
    // four bytes for the length, as most programs write it
    let n = u32::try_from(inside.len()).unwrap_or(0);
    let seven = |shift: u32| (n >> shift & 127).to_le_bytes()[0];
    let mut out = vec![
        kind,
        seven(21) | 128,
        seven(14) | 128,
        seven(7) | 128,
        seven(0),
    ];
    out.extend_from_slice(&inside);
    out
}

fn sound_entry(entry: Boxed<'_>) -> Result<(Holds, Vec<u8>), Refusal> {
    let name = String::from_utf8_lossy(&entry.name).into_owned();
    if name != "mp4a" {
        return Err(no_codec(&name));
    }
    let wrong = || Refusal::damaged("the film does not say how to read its sound");
    let inside = entry.inside;
    let head = match be16(inside, 8) {
        Some(0) => 28,
        // QuickTime
        Some(1) => 44,
        Some(2) => 64,
        _ => return Err(wrong()),
    };
    let mut more = row(inside.get(head..).ok_or_else(short)?)?;
    if let Some(wave) = find(&more, b"wave") {
        more = row(wave.inside)?;
    }
    let esds = need(&more, b"esds")?.get(4..).ok_or_else(wrong)?;
    let all = described(esds);
    let whole = all.iter().find(|(k, _)| *k == 3).ok_or_else(wrong)?.1;
    // number, then flags that may announce more
    let flags = whole.get(2).copied().ok_or_else(wrong)?;
    if flags & 0xe0 != 0 {
        return Err(wrong());
    }
    let parts = described(whole.get(3..).unwrap_or_default());
    let config = parts.iter().find(|(k, _)| *k == 4).ok_or_else(wrong)?.1;
    let codec = config.first().copied().ok_or_else(wrong)?;
    let special = described(config.get(13..).unwrap_or_default());
    let special = special.iter().find(|(k, _)| *k == 5).map(|(_, s)| *s);
    let (mut channels, mut rate) = (
        be16(inside, 16).unwrap_or(2),
        be32(inside, 24).map_or(0, |r| r >> 16),
    );
    let special = match (codec, special) {
        (0x40 | 0x66..=0x68, Some(s)) if s.len() >= 2 && s.len() <= 64 => {
            let (c, r) = aac(s).ok_or_else(wrong)?;
            (channels, rate) = (c.unwrap_or(channels), r.unwrap_or(rate));
            describe(5, &[s])
        }
        (0x69 | 0x6b, _) => Vec::new(),
        _ => return Err(no_codec("mp4a")),
    };
    if !(1..=8).contains(&channels) || !(8_000..=96_000).contains(&rate) {
        return Err(wrong());
    }
    let speeds = config.get(2..13).ok_or_else(wrong)?;
    let kind = [codec, 0x15];
    let config = describe(4, &[&kind, speeds, &special]);
    let esds = describe(3, &[&[0, 0, 0], &config, &describe(6, &[&[2]])]);
    let mut head = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    head.extend_from_slice(&channels.to_be_bytes());
    head.extend_from_slice(&[0, 16, 0, 0, 0, 0]);
    let shown = u16::try_from(rate).unwrap_or(0);
    head.extend_from_slice(&shown.to_be_bytes());
    head.extend_from_slice(&[0, 0]);
    let esds = boxed(b"esds", &[&[0, 0, 0, 0], &esds]);
    Ok((
        Holds::Sound(channels, rate),
        boxed(b"mp4a", &[&head, &esds]),
    ))
}

/// Channels and rate of AAC as its own words have them; nothing for the
/// kinds of AAC that say it elsewhere.
#[allow(clippy::type_complexity)]
fn aac(config: &[u8]) -> Option<(Option<u16>, Option<u32>)> {
    let two = be16(config, 0)?;
    let kind = two >> 11;
    // LC, SBR, PS: what players read
    if !matches!(kind, 2 | 5 | 29) {
        return None;
    }
    let rates = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000,
    ];
    let rate = rates.get(usize::from(two >> 7 & 15)).copied();
    let channels = two >> 3 & 15;
    Some((
        (kind == 2 && (1..=6).contains(&channels)).then_some(channels),
        rate.filter(|_| kind == 2),
    ))
}

/// Subtitles in the form `tx3g`.
fn words(samples: &[Sample<'_>], pace: u32, waits: u64) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut now = 0u64;
    let ms = |t: u64| paced(t, pace, 1_000).saturating_add(waits);
    for s in samples {
        let end = now.saturating_add(u64::from(s.long));
        let size = be16(&s.bytes, 0).map_or(0, usize::from);
        let text = s.bytes.get(2..size.saturating_add(2)).unwrap_or_default();
        let text: String = String::from_utf8_lossy(text)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(1_000)
            .collect();
        if !text.trim().is_empty() && ms(end) > ms(now) {
            out.push(Cue {
                from: ms(now),
                to: ms(end),
                text: text.trim().to_owned(),
            });
        }
        now = end;
    }
    out
}

impl<'a> Film<'a> {
    /// Reads a film.
    ///
    /// # Errors
    /// Why it is not taken.
    pub fn read(bytes: &'a [u8]) -> Result<Self, Refusal> {
        let all = row(bytes)?;
        if find(&all, b"moof").is_some() {
            return Err(Refusal::new(
                "in-pieces",
                "the film is written in pieces, as programs record it; export it as a normal MP4",
            ));
        }
        let moov = row(need(&all, b"moov")?)?;
        if find(&moov, b"cmov").is_some() {
            return Err(Refusal::damaged("an old form of QuickTime"));
        }
        let head = need(&moov, b"mvhd")?;
        let movie = number(head, if head.first() == Some(&1) { 20 } else { 12 })?;
        let mut film = Self {
            tracks: Vec::new(),
            subtitles: Vec::new(),
            left_out: BTreeSet::new(),
        };
        // sound that cannot be read matters only if there is no other
        let mut unread = None;
        let mut left = Left {
            bytes: count(bytes.len()),
            samples: SAMPLES,
        };
        for t in moov.iter().filter(|b| b.name == *b"trak") {
            if film.tracks.len() >= TRACKS {
                return Err(Refusal::too_much("tracks in a film"));
            }
            match film.track(bytes, t.inside, movie, &mut left) {
                Ok(()) => {}
                Err(no) if no.code == "codec" => unread = unread.or(Some(no)),
                Err(no) => return Err(no),
            }
        }
        film.tracks
            .sort_by_key(|t| matches!(t.holds, Holds::Sound(..)));
        let has = |sound: bool| {
            film.tracks
                .iter()
                .any(|t| matches!(t.holds, Holds::Sound(..)) == sound)
        };
        if let Some(no) = unread {
            if !has(true) || !has(false) {
                return Err(no);
            }
            film.left_out.insert("sound".into());
        }
        if film.tracks.is_empty() {
            return Err(Refusal::new("empty", "there is no film and no sound in it"));
        }
        Ok(film)
    }

    fn track(
        &mut self,
        bytes: &'a [u8],
        inside: &'a [u8],
        movie: u32,
        left: &mut Left,
    ) -> Result<(), Refusal> {
        let track = row(inside)?;
        let mdia = row(need(&track, b"mdia")?)?;
        let handler = need(&mdia, b"hdlr")?;
        let kind = handler.get(8..12).unwrap_or_default();
        let minf = row(need(&mdia, b"minf")?)?;
        let (pace, language) = media(need(&mdia, b"mdhd")?)?;
        if !matches!(kind, b"vide" | b"soun" | b"sbtl" | b"text") {
            let kind = quoted(&String::from_utf8_lossy(kind));
            self.left_out.insert(kind);
            return Ok(());
        }
        // pictures and sound that lie in another file
        if let Some(b) = find(&minf, b"dinf") {
            if let Some(list) = find(&row(b.inside)?, b"dref") {
                let refs = row(list.inside.get(8..).unwrap_or_default())?;
                let here = |r: &Boxed<'_>| r.inside.get(3).is_some_and(|f| f & 1 == 1);
                if !refs.iter().all(here) {
                    return Err(Refusal::new(
                        "elsewhere",
                        "parts of the film lie in another file; export it as one file",
                    ));
                }
            }
        }
        let table = row(need(&minf, b"stbl")?)?;
        let entry = only_entry(&table)?;
        let mut samples = samples(bytes, &table, left)?;
        if matches!(kind, b"sbtl" | b"text") {
            if entry.name == *b"tx3g" && self.subtitles.len() < TRACKS {
                let (waits, _) = edits(&track, movie)?;
                let cues = words(&samples, pace, waits);
                if !cues.is_empty() {
                    let long = find(&mdia, b"elng").and_then(|b| b.inside.get(4..));
                    let name = long
                        .map(|l| String::from_utf8_lossy(l).trim_end_matches('\0').to_owned())
                        .filter(|l| crate::subtitles::language(l).is_ok())
                        .unwrap_or_else(|| String::from_utf8_lossy(&language).into_owned());
                    self.subtitles.push((name, cues));
                }
            } else {
                self.left_out.insert("text".into());
            }
            return Ok(());
        }
        if samples.is_empty() {
            return Ok(());
        }
        let video = kind == b"vide";
        if video
            && self
                .tracks
                .iter()
                .any(|t| matches!(t.holds, Holds::Pictures(..)))
        {
            // a small picture of the cover, a second camera
            self.left_out.insert("second film".into());
            return Ok(());
        }
        let (holds, entry) = if video {
            let (len, holds, entry) = picture_entry(entry)?;
            for s in &mut samples {
                pictures(s, len)?;
            }
            (holds, entry)
        } else {
            sound_entry(entry)?
        };
        // the last moment a picture is seen: some are shown later than read
        let mut now = 0u64;
        let all = samples.iter().fold(0u64, |last, s| {
            now = now.saturating_add(u64::from(s.long));
            last.max(now.saturating_add_signed(s.later.into()))
        });
        if paced(all, pace, 1) > LONGEST {
            return Err(Refusal::too_much("hours in a film"));
        }
        let (waits, edit) = edits(&track, movie)?;
        let shown = match edit {
            None => 0..all,
            Some(Edit { from, lasts: 0 }) => from.min(all)..all,
            Some(Edit { from, lasts }) => {
                let own = paced(lasts, movie, pace);
                from.min(all)..from.saturating_add(own).min(all)
            }
        };
        let head = need(&track, b"tkhd")?;
        let at: usize = if head.first() == Some(&1) { 52 } else { 40 };
        let mut turned = [0u32; 9];
        for (n, v) in turned.iter_mut().enumerate() {
            *v = be32(head, at.saturating_add(n.saturating_mul(4))).ok_or_else(short)?;
        }
        let mut track = Track {
            holds,
            language,
            pace,
            turned: upright(turned),
            entry,
            samples,
            waits: waits.min(LONGEST.saturating_mul(1_000)),
            shown,
        };
        track.cut();
        if !track.samples.is_empty() {
            self.tracks.push(track);
        }
        Ok(())
    }

    /// Where the pieces of sound lie in `bytes`, the ones it was read from:
    /// a row for each track of sound, its samples a second beside it.
    #[must_use]
    pub fn sounds(&self, bytes: &[u8]) -> Vec<(u32, Vec<Range<usize>>)> {
        let begins = bytes.as_ptr().addr();
        let place = |piece: &[u8]| {
            let at = piece.as_ptr().addr().checked_sub(begins)?;
            let range = at..at.checked_add(piece.len())?;
            (range.end <= bytes.len()).then_some(range)
        };
        self.tracks
            .iter()
            .filter_map(|t| match t.holds {
                Holds::Sound(_, rate) => Some((
                    rate,
                    t.samples.iter().filter_map(|s| place(&s.bytes)).collect(),
                )),
                Holds::Pictures(..) => None,
            })
            .collect()
    }

    /// Thousandths of a second from the beginning to the end.
    #[must_use]
    pub fn long(&self) -> u64 {
        self.tracks.iter().map(Track::long).max().unwrap_or(0)
    }

    /// `true` if there are pictures in it.
    #[must_use]
    pub fn has_pictures(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| matches!(t.holds, Holds::Pictures(..)))
    }

    /// Wide and high as it is seen.
    #[must_use]
    pub fn size(&self) -> Option<(u16, u16)> {
        self.tracks.iter().find_map(|t| match t.holds {
            Holds::Pictures(w, h) if t.turned.first() == Some(&0) => Some((h, w)),
            Holds::Pictures(w, h) => Some((w, h)),
            Holds::Sound(..) => None,
        })
    }

    /// A piece of it, `from` and `long` in seconds. Pictures begin with the
    /// last whole one before.
    #[must_use]
    pub fn piece(&self, from: u32, long: u32) -> Self {
        let mut out = self.clone();
        for t in &mut out.tracks {
            let at = |s: u64| {
                let ms = s.saturating_mul(1_000).saturating_sub(t.waits);
                t.shown.start.saturating_add(paced(ms, 1_000, t.pace))
            };
            let start = at(u64::from(from)).min(t.shown.end);
            let end = at(u64::from(from).saturating_add(u64::from(long))).min(t.shown.end);
            t.waits = t
                .waits
                .saturating_sub(u64::from(from).saturating_mul(1_000));
            t.shown = start..end.max(start);
            t.cut();
        }
        out.tracks.retain(|t| !t.samples.is_empty());
        out.subtitles.clear();
        out
    }
}

/// Only turned by quarters, or mirrored; never moved or bent.
fn upright(m: [u32; 9]) -> [u32; 9] {
    let one = 0x1_0000u32;
    let [a, b, _, c, d, _, x, y, _] = m;
    let unit = |v: u32| v == one || v == one.wrapping_neg();
    let straight = unit(a) && unit(d) && b == 0 && c == 0;
    let lying = unit(b) && unit(c) && a == 0 && d == 0;
    if straight || lying {
        [a, b, 0, c, d, 0, x, y, 0x4000_0000]
    } else {
        [one, 0, 0, 0, one, 0, 0, 0, 0x4000_0000]
    }
}

impl Track<'_> {
    /// Drops what is never shown. Players hide it, but it is in the file:
    /// what a seller cut away shall not be sold.
    fn cut(&mut self) {
        let mut now = 0u64;
        let times: Vec<u64> = self
            .samples
            .iter()
            .map(|s| {
                let t = now;
                now = now.saturating_add(u64::from(s.long));
                t
            })
            .collect();
        let shows = |t: u64, s: &Sample<'_>| t.saturating_add_signed(i64::from(s.later));
        // sound needs a little before it, pictures the last whole one
        let before = match self.holds {
            Holds::Sound(..) => 3,
            Holds::Pictures(..) => 0,
        };
        let begins = times
            .iter()
            .zip(&self.samples)
            .rposition(|(t, s)| s.whole && shows(*t, s) <= self.shown.start)
            .unwrap_or(0)
            .saturating_sub(before);
        let ends = times.partition_point(|t| *t < self.shown.end);
        let first = times.get(begins).copied().unwrap_or(0);
        self.samples.truncate(ends);
        self.samples.drain(..begins.min(self.samples.len()));
        self.shown = self.shown.start.saturating_sub(first)..self.shown.end.saturating_sub(first);
    }

    /// Thousandths of a second it lasts, silence before it included.
    #[must_use]
    pub fn long(&self) -> u64 {
        self.shown_ms().saturating_add(self.waits)
    }

    fn shown_ms(&self) -> u64 {
        let own = self.shown.end.saturating_sub(self.shown.start);
        own.saturating_mul(1_000).div_ceil(u64::from(self.pace))
    }
}

/// Two letters of a language as three, for old players.
fn three(language: &str) -> [u8; 3] {
    const KNOWN: &[(&str, &[u8; 3])] = &[
        ("ar", b"ara"),
        ("bg", b"bul"),
        ("cs", b"ces"),
        ("da", b"dan"),
        ("de", b"deu"),
        ("el", b"ell"),
        ("en", b"eng"),
        ("es", b"spa"),
        ("et", b"est"),
        ("fa", b"fas"),
        ("fi", b"fin"),
        ("fr", b"fra"),
        ("he", b"heb"),
        ("hi", b"hin"),
        ("hr", b"hrv"),
        ("hu", b"hun"),
        ("id", b"ind"),
        ("it", b"ita"),
        ("ja", b"jpn"),
        ("ko", b"kor"),
        ("lt", b"lit"),
        ("lv", b"lav"),
        ("nl", b"nld"),
        ("no", b"nor"),
        ("pl", b"pol"),
        ("pt", b"por"),
        ("ro", b"ron"),
        ("ru", b"rus"),
        ("sk", b"slk"),
        ("sl", b"slv"),
        ("sr", b"srp"),
        ("sv", b"swe"),
        ("sw", b"swa"),
        ("th", b"tha"),
        ("tr", b"tur"),
        ("uk", b"ukr"),
        ("ur", b"urd"),
        ("vi", b"vie"),
        ("zh", b"zho"),
    ];
    let first = language.split('-').next().unwrap_or_default();
    if let Ok(three) = <[u8; 3]>::try_from(first.as_bytes()) {
        return three;
    }
    KNOWN
        .iter()
        .find(|(two, _)| *two == first)
        .map_or(*b"und", |(_, three)| **three)
}

/// A sample in the tables: length, time, later, whole.
type Row = (u32, u32, i32, bool);

/// What a player needs to know of a track, whatever it holds.
struct Table {
    handler: &'static [u8; 4],
    head: Vec<u8>,
    language: [u8; 3],
    long_language: Option<String>,
    pace: u32,
    entry: Vec<u8>,
    turned: [u32; 9],
    size: (u16, u16),
    waits: u64,
    shown: Range<u64>,
    shown_ms: u64,
    group: u8,
    on: bool,
    samples: Vec<Row>,
}

/// Samples that lie one behind the other: samples, begin in thousandths,
/// place in the file.
struct Chunk {
    samples: Range<usize>,
    ms: u64,
}

impl Table {
    /// About half a second each, so that a player need not jump.
    fn chunks(&self) -> Vec<Chunk> {
        let mut out: Vec<Chunk> = Vec::new();
        let mut now = 0u64;
        let step = u64::from(self.pace) / 2;
        let mut next = 0u64;
        for (n, s) in self.samples.iter().enumerate() {
            if now >= next || n == 0 {
                next = now.saturating_add(step.max(1));
                out.push(Chunk {
                    samples: n..n,
                    ms: paced(now, self.pace, 1_000),
                });
            }
            if let Some(c) = out.last_mut() {
                c.samples.end = n.saturating_add(1);
            }
            now = now.saturating_add(u64::from(s.1));
        }
        out
    }

    fn write(&self, id: u32, places: &[u32], chunks: &[Chunk]) -> Vec<u8> {
        let long = self
            .samples
            .iter()
            .fold(0u64, |t, s| t.saturating_add(u64::from(s.1)));
        let full = |v: u32| v.to_be_bytes();
        let mut tkhd = vec![0, 0, 0, if self.on { 3 } else { 2 }];
        tkhd.extend_from_slice(&[0; 8]);
        tkhd.extend_from_slice(&full(id));
        tkhd.extend_from_slice(&[0; 4]);
        tkhd.extend_from_slice(&full(small(self.waits.saturating_add(self.shown_ms))));
        tkhd.extend_from_slice(&[0; 10]);
        tkhd.extend_from_slice(&[0, self.group]);
        let loud = if self.handler == b"soun" { 1 } else { 0 };
        tkhd.extend_from_slice(&[loud, 0, 0, 0]);
        self.turned
            .iter()
            .for_each(|v| tkhd.extend_from_slice(&full(*v)));
        for v in [self.size.0, self.size.1] {
            tkhd.extend_from_slice(&v.to_be_bytes());
            tkhd.extend_from_slice(&[0, 0]);
        }

        let mut elst = Vec::new();
        let mut rows = 0u32;
        if self.waits > 0 {
            rows = rows.saturating_add(1);
            elst.extend_from_slice(&full(small(self.waits)));
            elst.extend_from_slice(&full(u32::MAX));
            elst.extend_from_slice(&[0, 1, 0, 0]);
        }
        rows = rows.saturating_add(1);
        elst.extend_from_slice(&full(small(self.shown_ms)));
        elst.extend_from_slice(&full(small(self.shown.start)));
        elst.extend_from_slice(&[0, 1, 0, 0]);
        let elst = boxed(b"elst", &[&[0; 4], &full(rows), &elst]);

        let five = |b: u8| u16::from(b.saturating_sub(0x60) & 31);
        let [l0, l1, l2] = self.language;
        let language = five(l0) << 10 | five(l1) << 5 | five(l2);
        let mut mdhd = Vec::new();
        if let Ok(long) = u32::try_from(long) {
            mdhd.extend_from_slice(&[0; 12]);
            mdhd.extend_from_slice(&full(self.pace));
            mdhd.extend_from_slice(&full(long));
        } else {
            mdhd.extend_from_slice(&[1, 0, 0, 0]);
            mdhd.extend_from_slice(&[0; 16]);
            mdhd.extend_from_slice(&full(self.pace));
            mdhd.extend_from_slice(&long.to_be_bytes());
        }
        mdhd.extend_from_slice(&language.to_be_bytes());
        mdhd.extend_from_slice(&[0, 0]);

        let mut hdlr = vec![0; 8];
        hdlr.extend_from_slice(self.handler);
        hdlr.extend_from_slice(&[0; 13]);

        let runs = |of: fn(&Row) -> u32| {
            let mut out: Vec<(u32, u32)> = Vec::new();
            for s in &self.samples {
                let v = of(s);
                match out.last_mut() {
                    Some((n, last)) if *last == v => *n = n.saturating_add(1),
                    _ => out.push((1, v)),
                }
            }
            out
        };
        let table = |version: u8, rows: Vec<Vec<u32>>| {
            let mut out = vec![version, 0, 0, 0];
            out.extend_from_slice(&full(small(count(rows.len()))));
            rows.iter()
                .flatten()
                .for_each(|v| out.extend_from_slice(&full(*v)));
            out
        };
        let twos = |all: Vec<(u32, u32)>| all.into_iter().map(|(a, b)| vec![a, b]).collect();
        let mut stbl = vec![
            boxed(b"stsd", &[&[0; 4], &full(1), &self.entry]),
            boxed(b"stts", &[&table(0, twos(runs(|s| s.1)))]),
        ];
        if self.samples.iter().any(|s| s.2 != 0) {
            let below = self.samples.iter().any(|s| s.2 < 0);
            let rows = twos(runs(|s| as_u32(s.2)));
            stbl.push(boxed(b"ctts", &[&table(u8::from(below), rows)]));
        }
        if !self.samples.iter().all(|s| s.3) {
            let rows = (1u32..)
                .zip(&self.samples)
                .filter(|(_, s)| s.3)
                .map(|(n, _)| vec![n])
                .collect();
            stbl.push(boxed(b"stss", &[&table(0, rows)]));
        }
        let mut stsc: Vec<Vec<u32>> = Vec::new();
        for (nth, c) in (1u32..).zip(chunks) {
            let n = small(count(c.samples.len()));
            if stsc.last().is_none_or(|l| l.get(1) != Some(&n)) {
                stsc.push(vec![nth, n, 1]);
            }
        }
        stbl.push(boxed(b"stsc", &[&table(0, stsc)]));
        let sizes = self.samples.iter().map(|s| vec![s.0]).collect();
        // one more number than the other tables: all have the same length, or 0
        let mut stsz = table(0, sizes);
        stsz.splice(4..4, [0; 4]);
        stbl.push(boxed(b"stsz", &[&stsz]));
        let places = places.iter().map(|p| vec![*p]).collect();
        stbl.push(boxed(b"stco", &[&table(0, places)]));
        let stbl: Vec<&[u8]> = stbl.iter().map(Vec::as_slice).collect();

        let here = boxed(b"url ", &[&[0, 0, 0, 1]]);
        let dinf = boxed(b"dinf", &[&boxed(b"dref", &[&[0; 4], &full(1), &here])]);
        let minf = boxed(b"minf", &[&self.head, &dinf, &boxed(b"stbl", &stbl)]);
        let elng = self
            .long_language
            .as_ref()
            .map(|l| boxed(b"elng", &[&[0; 4], l.as_bytes(), &[0]]))
            .unwrap_or_default();
        let mdia = boxed(
            b"mdia",
            &[
                &boxed(b"mdhd", &[&mdhd]),
                &elng,
                &boxed(b"hdlr", &[&hdlr]),
                &minf,
            ],
        );
        boxed(
            b"trak",
            &[&boxed(b"tkhd", &[&tkhd]), &boxed(b"edts", &[&elst]), &mdia],
        )
    }
}

fn small(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Subtitles as samples: every moment has one, an empty one where nothing
/// is said.
fn as_samples(cues: &[Cue], long: u64) -> Vec<(Vec<u8>, u32)> {
    let mut times: Vec<u64> = cues.iter().flat_map(|c| [c.from, c.to]).collect();
    times.push(0);
    times.push(long);
    times.retain(|t| *t <= long);
    times.sort_unstable();
    times.dedup();
    let mut waiting = cues.iter().peekable();
    let mut now: Vec<&Cue> = Vec::new();
    let mut out: Vec<(Vec<u8>, u32)> = Vec::new();
    for pair in times.windows(2) {
        let [from, to] = pair else { continue };
        now.retain(|c| c.to > *from);
        while let Some(c) = waiting.next_if(|c| c.from <= *from) {
            now.push(c);
        }
        let words: Vec<&str> = now.iter().take(8).map(|c| c.text.as_str()).collect();
        let words = words.join("\n");
        let size = u16::try_from(words.len()).unwrap_or(0);
        let mut bytes = size.to_be_bytes().to_vec();
        if size > 0 {
            bytes.extend_from_slice(words.as_bytes());
        }
        out.push((bytes, small(to.saturating_sub(*from))));
    }
    out
}

fn words_entry() -> Vec<u8> {
    let mut e = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0xff];
    e.extend_from_slice(&[0; 4]); // nothing behind the letters
    e.extend_from_slice(&[0; 8]); // everywhere
    e.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 18, 255, 255, 255, 255]);
    let font = boxed(b"ftab", &[&[0, 1, 0, 1, 10], b"Sans-Serif"]);
    boxed(b"tx3g", &[&e, &font])
}

impl Film<'_> {
    /// Writes the film: what a player needs first, then pictures, sound and
    /// words by turns.
    ///
    /// # Errors
    /// More than such a file holds.
    pub fn write(&self) -> Result<Vec<u8>, Refusal> {
        let long = self.long();
        let mut tables: Vec<Table> = Vec::new();
        let mut bytes: Vec<Vec<&[u8]>> = Vec::new();
        let mut sounds = 0u32;
        for t in &self.tracks {
            let sound = matches!(t.holds, Holds::Sound(..));
            let size = match t.holds {
                Holds::Pictures(w, h) => (w, h),
                Holds::Sound(..) => (0, 0),
            };
            tables.push(Table {
                handler: if sound { b"soun" } else { b"vide" },
                head: if sound {
                    boxed(b"smhd", &[&[0; 8]])
                } else {
                    boxed(b"vmhd", &[&[0, 0, 0, 1], &[0; 8]])
                },
                language: t.language,
                long_language: None,
                pace: t.pace,
                entry: t.entry.clone(),
                turned: t.turned,
                size,
                waits: t.waits,
                shown: t.shown.clone(),
                shown_ms: t.shown_ms(),
                group: u8::from(sound),
                on: !sound || sounds == 0,
                samples: t
                    .samples
                    .iter()
                    .map(|s| (small(count(s.bytes.len())), s.long, s.later, s.whole))
                    .collect(),
            });
            bytes.push(t.samples.iter().map(|s| s.bytes.as_ref()).collect());
            sounds = sounds.saturating_add(u32::from(sound));
        }
        let words: Vec<Vec<(Vec<u8>, u32)>> = self
            .subtitles
            .iter()
            .map(|(_, cues)| as_samples(cues, long))
            .collect();
        let size = self.size().unwrap_or((640, 360));
        for ((language, _), words) in self.subtitles.iter().zip(&words) {
            let mut turned = upright([0; 9]);
            // the lowest fifth
            let high = size.1 / 5;
            if let Some(y) = turned.get_mut(7) {
                *y = u32::from(size.1.saturating_sub(high)) << 16;
            }
            tables.push(Table {
                handler: b"sbtl",
                head: boxed(b"nmhd", &[&[0; 4]]),
                language: three(language),
                long_language: Some(language.clone()),
                pace: 1_000,
                entry: words_entry(),
                turned,
                size: (size.0, high),
                waits: 0,
                shown: 0..long,
                shown_ms: long,
                group: 2,
                on: false,
                samples: words
                    .iter()
                    .map(|(b, l)| (small(count(b.len())), *l, 0, true))
                    .collect(),
            });
            bytes.push(words.iter().map(|(b, _)| b.as_slice()).collect());
        }
        lay(&tables, &bytes, long, self.has_pictures())
    }
}

/// Lays everything behind each other.
fn lay(
    tables: &[Table],
    bytes: &[Vec<&[u8]>],
    long: u64,
    pictures: bool,
) -> Result<Vec<u8>, Refusal> {
    let all = bytes
        .iter()
        .flatten()
        .fold(0u64, |n, b| n.saturating_add(count(b.len())));
    if all > 3 << 30 {
        return Err(Refusal::too_much("bytes in a film"));
    }
    let chunks: Vec<Vec<Chunk>> = tables.iter().map(Table::chunks).collect();
    let mut order: Vec<(u64, usize, usize)> = Vec::new();
    for (t, all) in chunks.iter().enumerate() {
        order.extend(all.iter().enumerate().map(|(c, chunk)| (chunk.ms, t, c)));
    }
    order.sort_unstable();
    let ftyp = if pictures {
        boxed(b"ftyp", &[b"isom\0\0\x02\0isomiso2avc1mp41"])
    } else {
        boxed(b"ftyp", &[b"M4A \0\0\0\0M4A mp42isom"])
    };
    // where the chunks begin depends on how long the tables are, not on
    // what is in them: written twice
    let mut places: Vec<Vec<u32>> = chunks.iter().map(|c| vec![0; c.len()]).collect();
    let mut moov = Vec::new();
    for _ in 0..2 {
        let mut mvhd = vec![0; 12];
        mvhd.extend_from_slice(&1_000u32.to_be_bytes());
        mvhd.extend_from_slice(&small(long).to_be_bytes());
        mvhd.extend_from_slice(&[0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for v in upright([0; 9]) {
            mvhd.extend_from_slice(&v.to_be_bytes());
        }
        mvhd.extend_from_slice(&[0; 24]);
        let next = small(count(tables.len())).saturating_add(1);
        mvhd.extend_from_slice(&next.to_be_bytes());
        let mut inside = vec![boxed(b"mvhd", &[&mvhd])];
        for (((id, t), places), chunks) in (1u32..).zip(tables).zip(&places).zip(&chunks) {
            inside.push(t.write(id, places, chunks));
        }
        let inside: Vec<&[u8]> = inside.iter().map(Vec::as_slice).collect();
        moov = boxed(b"moov", &inside);
        let mut at = count(ftyp.len())
            .saturating_add(count(moov.len()))
            .saturating_add(8);
        for (_, t, c) in &order {
            let place = places.get_mut(*t).and_then(|p| p.get_mut(*c));
            let (Some(place), Some(chunk), Some(samples)) =
                (place, chunks.get(*t).and_then(|x| x.get(*c)), bytes.get(*t))
            else {
                continue;
            };
            *place = small(at);
            for s in samples.get(chunk.samples.clone()).unwrap_or_default() {
                at = at.saturating_add(count(s.len()));
            }
        }
    }
    let mut out = ftyp;
    // All of it at once: a buffer that grows needs up to three times the
    // film, more than a small phone has (ADR 0190).
    let more = all.saturating_add(count(moov.len())).saturating_add(8);
    let more = usize::try_from(more).unwrap_or(usize::MAX);
    if out.try_reserve_exact(more).is_err() {
        return Err(Refusal::too_much("bytes in a film"));
    }
    out.extend_from_slice(&moov);
    out.extend_from_slice(&small(all.saturating_add(8)).to_be_bytes());
    out.extend_from_slice(b"mdat");
    for (_, t, c) in &order {
        let Some(chunk) = chunks.get(*t).and_then(|x| x.get(*c)) else {
            continue;
        };
        let samples = bytes.get(*t).and_then(|b| b.get(chunk.samples.clone()));
        for s in samples.unwrap_or_default() {
            out.extend_from_slice(s);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::only_timing;

    #[test]
    fn notes_beside_a_picture() {
        assert!(only_timing(&[6, 1, 9, 0x80]));
        // a 3 that belongs to no message
        assert!(only_timing(&[1, 4, 0, 0, 3, 1, 7, 6, 1, 9, 0x80]));
        for bad in [
            &[5, 3, b'G', b'P', b'S', 0x80][..],
            &[6, 1, 9, 5, 3, b'G', b'P', b'S', 0x80],
            &[6, 1, 9, 0x80, b'G', b'P', b'S'],
            &[0xff, 0xff],
            &[6, 9, 1],
            &[],
        ] {
            assert!(!only_timing(bad), "{bad:?}");
        }
    }
}
