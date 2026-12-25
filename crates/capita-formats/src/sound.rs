// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Songs, sound effects, audiobooks: sold as MP3, which every player since
//! 1998 plays and nobody holds a patent on any more.
//!
//! An MP3 stays as it is, frame by frame; only what is around the frames is
//! written anew. WAV, FLAC, AIFF and OGG are turned into MP3; the original of
//! a WAV or FLAC comes along as an extra, without the notes in it.

// Sound is waves; there is no money in here.
#![allow(clippy::float_arithmetic)]

use crate::{many, Beside, Good, Kind, Made, Role, Rules, Said};
use capita_safe::mp3::{frames, is_notes, Head};
use capita_safe::{count, index, le16, le32, Refusal};
use std::io::Cursor;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CodecParameters, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Longest sound, in seconds.
const LONGEST: u64 = 24 * 3_600;
/// Most chapters: a table of contents holds no more (one byte).
const CHAPTERS: usize = 250;

/// What turns waves into the frames of an MP3. One implementation today;
/// another stands beside it under a name of its own (ADR 0034).
pub trait Encoder {
    /// Its name.
    fn name(&self) -> &'static str;
    /// Takes the next samples, channel by channel in turn, −1 to 1.
    ///
    /// # Errors
    /// A sound it cannot write.
    fn push(&mut self, samples: &[f32]) -> Result<(), String>;
    /// The whole file.
    ///
    /// # Errors
    /// A sound it cannot write.
    fn done(self: Box<Self>) -> Result<Vec<u8>, String>;
}

/// `rusty_mp3` (Apache-2.0): Rust only, so it runs in the app as well.
struct Rusty {
    encoder: rusty_mp3::Mp3Encoder,
    rate: u32,
    channels: u16,
    out: Vec<u8>,
    first: usize,
}

impl Rusty {
    fn drain(&mut self) {
        while let Ok(packet) = self.encoder.next_packet() {
            if self.first == 0 {
                self.first = packet.len();
            }
            self.out.extend_from_slice(&packet);
        }
    }
}

impl Encoder for Rusty {
    fn name(&self) -> &'static str {
        "rusty-mp3"
    }

    fn push(&mut self, samples: &[f32]) -> Result<(), String> {
        self.encoder
            .push_pcm_f32(samples, self.channels, self.rate)
            .map_err(|e| e.to_string())?;
        self.drain();
        Ok(())
    }

    fn done(mut self: Box<Self>) -> Result<Vec<u8>, String> {
        self.encoder.finish();
        self.drain();
        // the first frame says how long the sound is; now it is known
        if let Some(notes) = self.encoder.lame_tag_frame() {
            if let Some(place) = self.out.get_mut(..self.first) {
                if place.len() == notes.len() {
                    place.copy_from_slice(notes);
                }
            }
        }
        Ok(self.out)
    }
}

/// The encoder in use.
#[must_use]
pub fn encoder(rate: u32, channels: u16, kbps: u32) -> Box<dyn Encoder> {
    let config = rusty_mp3::Mp3EncoderConfig {
        bitrate_kbps: kbps,
        vbr_quality: None,
    };
    Box::new(Rusty {
        encoder: rusty_mp3::Mp3Encoder::new(config),
        rate,
        channels,
        out: Vec::new(),
        first: 0,
    })
}

/// `true` if the bytes begin like a sound this program reads.
#[must_use]
pub fn is_sound(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ID3")
        || bytes.starts_with(b"fLaC")
        || bytes.starts_with(b"OggS")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"))
        || (bytes.starts_with(b"FORM") && matches!(bytes.get(8..12), Some(b"AIFF" | b"AIFC")))
        || Head::read(bytes).is_some()
}

/// `true` if the bytes are an MP3, not one of the other sounds.
fn is_mp3(bytes: &[u8]) -> bool {
    let behind = bytes
        .get(capita_safe::mp3::tag(bytes)..)
        .unwrap_or_default();
    (bytes.starts_with(b"ID3") && !behind.starts_with(b"fLaC")) || Head::read(bytes).is_some()
}

/// The rate, the channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    rate: u32,
    channels: u16,
}

type Open = (Box<dyn FormatReader>, u32, CodecParameters);

fn opened(bytes: &[u8]) -> Result<Open, Refusal> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let options = FormatOptions {
        enable_gapless: true,
        ..FormatOptions::default()
    };
    let probed = symphonia::default::get_probe()
        .format(&Hint::new(), source, &options, &MetadataOptions::default())
        .map_err(Refusal::damaged)?;
    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .map(|t| (t.id, t.codec_params.clone()));
    let (id, params) = track.ok_or_else(|| {
        Refusal::new(
            "other-sound",
            "no reader for the sound in it; save it as WAV, FLAC or MP3",
        )
    })?;
    Ok((probed.format, id, params))
}

/// Hears a sound piece by piece.
type Hear<'a> = &'a mut dyn FnMut(Shape, &[f32]) -> Result<(), Refusal>;

/// Plays a sound to `hear`, which gets the samples as they come. The answer
/// is its shape, how long it is in samples and the loudest of them.
fn play(bytes: &[u8], hear: Hear<'_>) -> Result<(Shape, u64, f32), Refusal> {
    let (mut format, id, params) = opened(bytes)?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|_| {
            Refusal::new(
                "other-sound",
                "no reader for the sound in it (Opus, perhaps); save it as WAV, FLAC or MP3",
            )
        })?;
    let mut shape: Option<Shape> = None;
    let (mut long, mut loudest) = (0u64, 0f32);
    let (mut good, mut bad) = (0u64, 0u64);
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(_) | Error::ResetRequired) => break,
            Err(e) => return Err(Refusal::damaged(e)),
        };
        if packet.track_id() != id {
            continue;
        }
        let heard = match decoder.decode(&packet) {
            Ok(heard) => heard,
            Err(Error::DecodeError(_) | Error::IoError(_)) => {
                bad = bad.saturating_add(1);
                continue;
            }
            Err(e) => return Err(Refusal::damaged(e)),
        };
        good = good.saturating_add(1);
        let spec = *heard.spec();
        let now = Shape {
            rate: spec.rate,
            channels: u16::try_from(spec.channels.count()).unwrap_or(u16::MAX),
        };
        if *shape.get_or_insert(now) != now {
            return Err(Refusal::damaged("its shape changes in the middle"));
        }
        if !(1..=2).contains(&now.channels) || now.rate == 0 {
            return Err(Refusal::new(
                "channels",
                "it has more than two channels; save it in stereo",
            ));
        }
        let mut buffer = SampleBuffer::<f32>::new(count(heard.capacity()), spec);
        buffer.copy_interleaved_ref(heard);
        let samples = buffer.samples();
        for s in samples {
            if !s.is_finite() {
                return Err(Refusal::damaged("samples that are no numbers"));
            }
            loudest = loudest.max(s.abs());
        }
        let each = count(samples.len())
            .checked_div(u64::from(now.channels))
            .unwrap_or(0);
        long = long.saturating_add(each);
        if long > LONGEST.saturating_mul(now.rate.into()) {
            return Err(Refusal::too_much("a sound longer than a day"));
        }
        hear(now, samples)?;
    }
    let shape = shape.ok_or_else(|| Refusal::damaged("no sound in it"))?;
    // one damaged frame is skipped by every player, many are no sound
    if bad > 2 && bad.saturating_mul(50) > good {
        return Err(Refusal::damaged("much of its sound cannot be played"));
    }
    if loudest < 0.001 {
        return Err(Refusal::new("silent", "there is nothing to hear in it"));
    }
    Ok((shape, long, loudest))
}

/// Half as many samples a second: a low pass of 63 points before every
/// second sample is dropped.
struct Halved {
    points: Vec<f32>,
    /// The last samples of each channel.
    past: Vec<Vec<f32>>,
    odd: bool,
}

impl Halved {
    fn new(channels: u16) -> Self {
        let half = 31;
        let points: Vec<f32> = (-31i16..=half)
            .map(|n| {
                let x = f32::from(n) * std::f32::consts::FRAC_PI_2 * 0.92;
                let wave = if n == 0 { 1.0 } else { x.sin() / x };
                let window = (std::f32::consts::PI * f32::from(n) / 32.0).cos();
                wave * (0.54 + 0.46 * window)
            })
            .collect();
        let sum: f32 = points.iter().sum();
        Self {
            past: vec![vec![0.0; points.len()]; usize::from(channels)],
            points: points.iter().map(|p| p / sum).collect(),
            odd: false,
        }
    }

    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(samples.len() / 2);
        for one in samples.chunks_exact(self.past.len().max(1)) {
            for (past, s) in self.past.iter_mut().zip(one) {
                past.rotate_left(1);
                if let Some(last) = past.last_mut() {
                    *last = *s;
                }
            }
            self.odd = !self.odd;
            if self.odd {
                out.extend(self.past.iter().map(|past| {
                    past.iter()
                        .zip(&self.points)
                        .map(|(s, p)| s * p)
                        .sum::<f32>()
                }));
            }
        }
        out
    }
}

/// Turns a sound into an MP3.
fn encode(bytes: &[u8], kbps: &dyn Fn(u16) -> u32) -> Result<Vec<u8>, Refusal> {
    let mut encoder: Option<Box<dyn Encoder>> = None;
    let mut halves: Vec<Halved> = Vec::new();
    let mut whole = |shape: Shape, samples: &[f32]| {
        let wrong = |e: String| Refusal::new("other-sound", e);
        if encoder.is_none() {
            let mut rate = shape.rate;
            while rate > 48_000 && rate.is_multiple_of(2) && halves.len() < 2 {
                rate /= 2;
                halves.push(Halved::new(shape.channels));
            }
            let known = [
                48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
            ];
            if !known.contains(&rate) {
                return Err(Refusal::new(
                    "rate",
                    format!(
                        "an MP3 cannot hold {} samples a second; save it with 44100 or 48000",
                        shape.rate
                    ),
                ));
            }
            encoder = Some(self::encoder(rate, shape.channels, kbps(shape.channels)));
        }
        let mut now = std::borrow::Cow::Borrowed(samples);
        for h in &mut halves {
            now = h.push(&now).into();
        }
        let clear: Vec<f32> = now.iter().map(|s| s.clamp(-1.0, 1.0)).collect();
        encoder
            .as_mut()
            .map_or(Ok(()), |e| e.push(&clear).map_err(wrong))
    };
    play(bytes, &mut whole)?;
    encoder
        .ok_or_else(|| Refusal::damaged("no sound in it"))?
        .done()
        .map_err(|e| Refusal::new("other-sound", e))
}

/// The frames of an MP3 without anything around them.
struct Track<'a> {
    head: Head,
    frames: Vec<(Head, &'a [u8])>,
    /// Samples at the beginning and the end that are not part of the sound,
    /// as the encoder noted them.
    trim: Option<[u8; 3]>,
    strange: usize,
}

fn track(bytes: &[u8]) -> Result<Track<'_>, Refusal> {
    let found = frames(bytes);
    let mut list = found.frames;
    let mut trim = None;
    if let Some((head, first)) = list.first().filter(|(_, f)| is_notes(f)) {
        // behind the table of places: the encoder's name, 21 bytes on the delay
        let at = head.side().saturating_add(141);
        trim = at
            .checked_add(3)
            .and_then(|to| first.get(at..to))
            .and_then(|t| t.try_into().ok())
            .filter(|t| *t != [0; 3]);
        list.remove(0);
    }
    let head = list.first().map(|(h, _)| *h);
    let head = head
        .filter(|_| list.len() >= 5)
        .ok_or_else(|| Refusal::damaged("no sound in it"))?;
    Ok(Track {
        head,
        frames: list,
        trim,
        strange: found.strange,
    })
}

/// A first frame that says how long the sound is and where to jump, for
/// players that show a bar.
fn notes(first: &[u8], frames: &[(Head, &[u8])], trim: Option<[u8; 3]>) -> Option<Vec<u8>> {
    let [a, b, c, d] = *first.first_chunk::<4>()?;
    // no checksum, no padding, a size that holds the notes
    let (head, start) = (1u8..=14).find_map(|kbps| {
        let start = [a, b | 1, (c & 0x0c) | (kbps << 4), d];
        let head = Head::read(&start)?;
        (head.bytes >= head.side().saturating_add(156)).then_some((head, start))
    })?;
    let mut out = vec![0u8; head.bytes];
    out.get_mut(..4)?.copy_from_slice(&start);
    let bytes = frames
        .iter()
        .fold(head.bytes, |sum, (_, f)| sum.saturating_add(f.len()));
    let steady = frames
        .iter()
        .all(|(h, _)| Some(h.kbps) == frames.first().map(|f| f.0.kbps));
    let mut said = if steady { *b"Info" } else { *b"Xing" }.to_vec();
    said.extend_from_slice(&7u32.to_be_bytes());
    said.extend_from_slice(&u32::try_from(frames.len()).ok()?.to_be_bytes());
    said.extend_from_slice(&u32::try_from(bytes).ok()?.to_be_bytes());
    let mut places = Vec::with_capacity(frames.len());
    let mut at = head.bytes;
    for (_, f) in frames {
        places.push(at);
        at = at.saturating_add(f.len());
    }
    for n in 0..100usize {
        let place = places.get(n.checked_mul(places.len())? / 100).copied()?;
        let share = count(place).checked_mul(256)?.checked_div(count(bytes))?;
        said.push(u8::try_from(share).unwrap_or(u8::MAX));
    }
    if let Some(trim) = trim {
        said.extend_from_slice(&[0; 4]);
        // players look for this name before they believe the numbers
        said.extend_from_slice(b"LAME3.100");
        said.extend_from_slice(&[0; 12]);
        said.extend_from_slice(&trim);
    }
    let from = head.side();
    out.get_mut(from..from.checked_add(said.len())?)?
        .copy_from_slice(&said);
    Some(out)
}

/// A chapter: its title and where it begins and ends, in milliseconds.
struct Chapter {
    title: String,
    from: u32,
    to: u32,
}

/// The title of a sound (ID3 2.3, which old players read as well).
fn id3(title: &str, author: Option<&str>, chapters: &[Chapter]) -> Vec<u8> {
    let frame = |name: &[u8; 4], inside: &[u8]| {
        let mut out = name.to_vec();
        out.extend_from_slice(&u32::try_from(inside.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(inside);
        out
    };
    let letters = |name: &[u8; 4], text: &str| {
        let mut inside = vec![1, 0xff, 0xfe];
        let plain = text.chars().filter(|c| !c.is_control()).take(250);
        let mut two = [0u16; 2];
        for unit in plain.flat_map(|c| c.encode_utf16(&mut two).to_vec()) {
            inside.extend_from_slice(&unit.to_le_bytes());
        }
        frame(name, &inside)
    };
    let mut body = letters(b"TIT2", title);
    if let Some(author) = author.filter(|a| !a.trim().is_empty()) {
        body.extend(letters(b"TPE1", author));
    }
    if !chapters.is_empty() {
        let name = |n: usize| format!("c{n}\0");
        let mut list = b"toc\0\x03".to_vec();
        list.push(u8::try_from(chapters.len()).unwrap_or(u8::MAX));
        for n in 0..chapters.len() {
            list.extend_from_slice(name(n).as_bytes());
        }
        body.extend(frame(b"CTOC", &list));
        for (n, c) in chapters.iter().enumerate() {
            let mut inside = name(n).into_bytes();
            inside.extend_from_slice(&c.from.to_be_bytes());
            inside.extend_from_slice(&c.to.to_be_bytes());
            inside.extend_from_slice(&[0xff; 8]);
            inside.extend(letters(b"TIT2", &c.title));
            body.extend(frame(b"CHAP", &inside));
        }
    }
    let len = u32::try_from(body.len()).unwrap_or(0);
    let seven = |shift: u32| u8::try_from((len >> shift) & 0x7f).unwrap_or(0);
    let mut out = b"ID3\x03\0\0".to_vec();
    out.extend_from_slice(&[seven(21), seven(14), seven(7), seven(0)]);
    out.extend(body);
    out
}

fn written(tag: Vec<u8>, frames: &[(Head, &[u8])], trim: Option<[u8; 3]>) -> Vec<u8> {
    let mut out = tag;
    if let Some(notes) = frames.first().and_then(|(_, f)| notes(f, frames, trim)) {
        out.extend(notes);
    }
    for (_, f) in frames {
        out.extend_from_slice(f);
    }
    out
}

fn millis(samples: u64, rate: u32) -> u32 {
    let ms = samples
        .saturating_mul(1_000)
        .checked_div(rate.into())
        .unwrap_or(0);
    u32::try_from(ms).unwrap_or(u32::MAX)
}

fn samples(frames: &[(Head, &[u8])]) -> u64 {
    frames.iter().map(|(h, _)| u64::from(h.samples)).sum()
}

/// „3:05" or „1:02:03".
pub(crate) fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn shown(good: &mut Good, head: &Head, long: u64) {
    good.fact(
        "length",
        clock(long.checked_div(head.rate.into()).unwrap_or(0)),
    );
    good.fact(
        "channels",
        if head.channels == 1 { "mono" } else { "stereo" },
    );
}

/// Makes one sound ready.
pub(crate) fn make(
    bytes: &[u8],
    title: &str,
    beside: &Beside,
    rules: &Rules,
) -> Result<Good, Said> {
    let mut good = Good::new(Kind::Sound);
    let made;
    let mp3 = if is_mp3(bytes) {
        // it stays as it is, if it can be played to the end
        play(bytes, &mut |_, _| Ok(()))?;
        bytes
    } else {
        made = encode(bytes, &|channels| rate_for(rules.kbps, channels))?;
        &made
    };
    let track = track(mp3)?;
    if track.strange > 0 {
        good.note(
            "strange-bytes",
            format!(
                "{} bytes in the file are neither sound nor a title; left out",
                track.strange
            ),
        );
    }
    let slowest = track
        .frames
        .iter()
        .map(|(h, _)| u32::from(h.kbps))
        .max()
        .unwrap_or(0);
    if slowest < 96 && track.head.channels == 2 {
        good.note(
            "weak-sound",
            format!("only {slowest} kbit/s: buyers of music will hear that"),
        );
    }
    let long = samples(&track.frames);
    shown(&mut good, &track.head, long);
    let tag = id3(title, beside.author.as_deref(), &[]);
    let work = written(tag, &track.frames, track.trim);
    good.files
        .push(Made::new(Role::Work, "mp3", "audio/mpeg", work));
    if let Some(taste) = taste(&track, title, beside, rules) {
        good.files.push(taste);
    }
    if let Some((ending, mime, original)) = original(bytes)? {
        good.files
            .push(Made::new(Role::Original, ending, mime, original));
    }
    Ok(good)
}

/// The rates every MP3 may have, whatever its number of samples.
const RATES: [u32; 10] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160];

/// The copy for listening tickets: at most half as exact as the work, or
/// nobody would have a reason to keep the song.
pub(crate) fn listening(work: &[u8], rules: &Rules) -> Result<Good, Said> {
    if !is_mp3(work) {
        return Err(Refusal::new("other-sound", "only an MP3 on sale has a listening copy").into());
    }
    let track = track(work)?;
    let best = track
        .frames
        .iter()
        .map(|(h, _)| u32::from(h.kbps))
        .max()
        .unwrap_or(0);
    let channels = u16::from(track.head.channels);
    let most = (best / 2).min(rate_for(rules.listen_kbps, channels));
    let rate = RATES.into_iter().rev().find(|r| *r <= most);
    let rate = rate.ok_or_else(|| {
        Refusal::new(
            "weak-sound",
            format!("only {best} kbit/s: a copy for listening would be no worse than the work"),
        )
    })?;
    let copy = encode(work, &|_| rate)?;
    let heard = self::track(&copy)?;
    let mut good = Good::new(Kind::Sound);
    shown(&mut good, &heard.head, samples(&heard.frames));
    good.files.push(Made::new(
        Role::Listening,
        "mp3",
        "audio/mpeg",
        written(Vec::new(), &heard.frames, heard.trim),
    ));
    Ok(good)
}

/// Half for one channel: there is half to say.
const fn rate_for(kbps: u32, channels: u16) -> u32 {
    if channels == 1 {
        kbps / 2
    } else {
        kbps
    }
}

/// A piece of the MP3, cut between frames.
fn taste(track: &Track<'_>, title: &str, beside: &Beside, rules: &Rules) -> Option<Made> {
    let per_second = u64::from(track.head.rate).checked_div(track.head.samples.into())?;
    let all = track.frames.len();
    let long = index(per_second.checked_mul(rules.taste.into())?);
    // no taste of a sound that is hardly longer: it would be the work
    if long == 0 || all < long.saturating_mul(2) {
        return None;
    }
    let from =
        index(per_second.saturating_mul(beside.taste_from.into())).min(all.saturating_sub(long));
    let piece = track.frames.get(from..from.saturating_add(long))?;
    let tag = id3(&format!("{title} (taste)"), beside.author.as_deref(), &[]);
    Some(Made::new(
        Role::Taste,
        "mp3",
        "audio/mpeg",
        written(tag, piece, None),
    ))
}

type Original = (&'static str, &'static str, Vec<u8>);

/// The sound without loss, without the notes around it.
fn original(bytes: &[u8]) -> Result<Option<Original>, Refusal> {
    if bytes.starts_with(b"RIFF") {
        return Ok(Some(("wav", "audio/wav", wav(bytes)?)));
    }
    if bytes.starts_with(b"fLaC") {
        return Ok(Some(("flac", "audio/flac", flac(bytes)?)));
    }
    Ok(None)
}

/// A WAV with nothing but its shape and its samples.
fn wav(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let wrong = || Refusal::damaged("a piece of the WAV is longer than the WAV");
    let (mut shape, mut data) = (None, None);
    let mut at = 12usize;
    while let Some(name) = bytes.get(at..at.saturating_add(4)) {
        let len = index(le32(bytes, at.saturating_add(4)).ok_or_else(wrong)?.into());
        let from = at.saturating_add(8);
        let to = from.saturating_add(len);
        match name {
            b"fmt " => shape = Some(bytes.get(from..to).ok_or_else(wrong)?),
            // programs that broke off leave a length that is too large
            b"data" => data = Some(bytes.get(from..to.min(bytes.len())).ok_or_else(wrong)?),
            _ => {}
        }
        at = to.saturating_add(len % 2);
    }
    let (Some(shape), Some(data)) = (shape, data) else {
        return Err(Refusal::damaged("no sound in it"));
    };
    let read = |at| le16(shape, at).ok_or_else(wrong);
    let (mut form, channels, bits) = (read(0)?, read(2)?, read(14)?);
    if form == 0xfffe {
        // the long form names the short one
        form = read(24)?;
    }
    if !matches!(form, 1 | 3) || !matches!(bits, 8 | 16 | 24 | 32 | 64) {
        return Err(Refusal::new(
            "other-sound",
            "the WAV holds packed sound; save it as plain WAV (PCM) or FLAC",
        ));
    }
    let rate = le32(shape, 4).ok_or_else(wrong)?;
    let block = channels.saturating_mul(bits / 8).max(1);
    let whole = data.len().checked_div(block.into()).unwrap_or(0);
    let data = data
        .get(..whole.saturating_mul(block.into()))
        .unwrap_or_default();
    let odd = data.len() % 2;
    let len = u32::try_from(data.len()).map_err(|_| Refusal::too_much("sound"))?;
    let odd_len = u32::try_from(odd).unwrap_or(0);
    let mut out = Vec::with_capacity(data.len().saturating_add(45));
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&len.saturating_add(36).saturating_add(odd_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt \x10\0\0\0");
    out.extend_from_slice(&form.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&rate.saturating_mul(block.into()).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(data);
    out.extend(std::iter::repeat_n(0u8, odd));
    Ok(out)
}

/// A FLAC with nothing but its shape and its frames.
fn flac(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let info = bytes
        .get(8..42)
        .filter(|_| bytes.get(4).is_some_and(|b| b & 0x7f == 0))
        .ok_or_else(|| Refusal::damaged("its first page is missing"))?;
    let mut out = b"fLaC\x80\0\0\x22".to_vec();
    out.extend_from_slice(info);
    let (mut format, id, _) = opened(bytes)?;
    // the reader hands on whole frames, never what lies between them
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() == id {
            out.extend_from_slice(&packet.data);
        }
    }
    Ok(out)
}

/// The title of a chapter from the name of its file: without the number in
/// front.
#[must_use]
pub fn chapter_title(name: &str, number: usize) -> String {
    let stem = crate::stem(name);
    let bare = stem
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start_matches([' ', '-', '_', '.', ')', '\u{2013}'])
        .trim();
    let bare = bare.replace('_', " ");
    if bare.is_empty() {
        format!("{number}")
    } else {
        bare
    }
}

/// Many sounds, one book: MP3 with chapters; more than one file only if one
/// would be larger than the market takes.
pub(crate) fn audiobook(
    parts: &[(String, &[u8])],
    beside: &Beside,
    rules: &Rules,
) -> Result<Good, Said> {
    if parts.is_empty() || parts.len() > CHAPTERS {
        return Err(Said::new(
            "chapters",
            format!("an audiobook has 1 to {CHAPTERS} chapters"),
        ));
    }
    let about = |title: &str, e: Refusal| {
        Said::new(
            e.code,
            format!(
                "chapter \u{201c}{}\u{201d}: {}",
                capita_safe::quoted(title),
                e.words
            ),
        )
    };
    // MP3s of one shape are only put behind each other, without loss
    let mut shape: Option<Head> = None;
    let mut all_fit = true;
    for (_, bytes) in parts {
        let head = is_mp3(bytes).then(|| track(bytes).ok()).flatten();
        match (head, shape) {
            (Some(t), None) => shape = Some(t.head),
            (Some(t), Some(s)) if s.fits(&t.head) => {}
            _ => all_fit = false,
        }
    }
    let mut sounds: Vec<std::borrow::Cow<'_, [u8]>> = Vec::with_capacity(parts.len());
    for (title, bytes) in parts {
        if all_fit {
            play(bytes, &mut |_, _| Ok(())).map_err(|e| about(title, e))?;
            sounds.push((*bytes).into());
        } else {
            let kbps = |channels: u16| {
                rules
                    .speech_kbps
                    .saturating_mul(u32::from(channels.clamp(1, 2)))
            };
            sounds.push(encode(bytes, &kbps).map_err(|e| about(title, e))?.into());
        }
    }
    let mut tracks = Vec::with_capacity(sounds.len());
    for ((title, _), sound) in parts.iter().zip(&sounds) {
        tracks.push(track(sound).map_err(|e| about(title, e))?);
    }
    let first = tracks.first().map(|t| t.head);
    let head = first.ok_or_else(|| Said::from(Refusal::damaged("no sound in it")))?;
    if let Some(at) = tracks.iter().position(|t| !t.head.fits(&head)) {
        let title = parts.get(at).map_or("", |(t, _)| t);
        return Err(Said::new(
            "chapters-differ",
            format!(
                "chapter \u{201c}{}\u{201d} was recorded in another way than the first one (samples a second, mono or stereo); save all chapters alike",
                capita_safe::quoted(title)
            ),
        ));
    }
    let mut good = Good::new(Kind::Sound);
    let strange = tracks.iter().filter(|t| t.strange > 0).count();
    if strange > 0 {
        good.note(
            "strange-bytes",
            format!("{strange} chapters held bytes that are neither sound nor a title; left out"),
        );
    }
    // as many chapters into one file as it holds; room for the titles
    let most = index(rules.file_bytes.into()).saturating_sub(200_000);
    let mut files: Vec<Vec<usize>> = vec![Vec::new()];
    let mut size = 0usize;
    for (n, t) in tracks.iter().enumerate() {
        let bytes = t.frames.iter().map(|(_, f)| f.len()).sum::<usize>();
        if size > 0 && size.saturating_add(bytes) > most {
            files.push(Vec::new());
            size = 0;
        }
        size = size.saturating_add(bytes);
        if let Some(last) = files.last_mut() {
            last.push(n);
        }
    }
    let title = beside.title.clone().unwrap_or_default();
    let parts_of = files.len();
    for (n, chapters) in files.iter().enumerate() {
        let n = n.saturating_add(1);
        let mut at = 0u64;
        let mut marks = Vec::new();
        let mut frames = Vec::new();
        for c in chapters {
            let (Some(t), Some((name, _))) = (tracks.get(*c), parts.get(*c)) else {
                continue;
            };
            let from = millis(at, head.rate);
            at = at.saturating_add(samples(&t.frames));
            marks.push(Chapter {
                title: name.clone(),
                from,
                to: millis(at, head.rate),
            });
            frames.extend_from_slice(&t.frames);
        }
        let (role, title) = if parts_of == 1 {
            (Role::Work, title.clone())
        } else {
            let role = Role::Part(u16::try_from(n).unwrap_or(u16::MAX));
            (role, format!("{title} ({n}/{parts_of})"))
        };
        let tag = id3(&title, beside.author.as_deref(), &marks);
        good.files.push(Made::new(
            role,
            "mp3",
            "audio/mpeg",
            written(tag, &frames, None),
        ));
    }
    let long = tracks.iter().map(|t| samples(&t.frames)).sum();
    shown(&mut good, &head, long);
    good.fact("chapters", many(parts.len(), "chapter"));
    if parts_of > 1 {
        good.note(
            "parts",
            format!(
                "the book is larger than one file may be: {parts_of} files, cut between chapters"
            ),
        );
    }
    if let Some(t) = tracks.first() {
        if let Some(taste) = taste(t, &title, beside, rules) {
            good.files.push(taste);
        }
    }
    Ok(good)
}
