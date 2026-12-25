// SPDX-License-Identifier: AGPL-3.0-only
//! Marks in pictures (ADR 0163): a net of small squares lies over the
//! picture, and in each the picture is a touch lighter or darker – half a
//! step of 255 where it is smooth, one and a half where much happens. Nobody
//! sees it; whoever has the original beside it can add thousands of squares
//! together.

// Light is measured, not counted: nothing here is money. Numbers of dots fit
// into every kind of number used here (pictures have at most 40,000 a side).
#![allow(
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::payload::Mark;
use crate::trace::{Cells, Coins};
use crate::MarksError;
use image::codecs::{jpeg, png};
use image::imageops::{self, FilterType};
use image::{
    DynamicImage, ImageBuffer, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Luma,
};
use std::io::Cursor;

/// Squares on the long side, and dots a square has at least.
const SQUARES: u32 = 128;
const LEAST: u32 = 8;
/// A square as the comparison sees it, in dots.
const SEEN: usize = 8;
/// Fewer squares name nobody, whatever happens.
const FEWEST: usize = 400;
/// How well a copy has to fit on the original.
const FITS: f32 = 0.9;
/// Seen from afar it fits at least so well, or looking closer is no use.
const FITS_FROM_AFAR: f32 = 0.7;
/// The long side of a copy while its place is looked for.
const LONG: f32 = 24.0;
/// The quality of a marked JPEG.
const QUALITY: u8 = 93;
/// Most dots of a picture that is opened.
const MOST: u64 = 60_000_000;
/// The long side of a copy while it is compared: as many as the original has
/// there.
const ENOUGH: f32 = (SQUARES as usize * SEEN) as f32;

const KIND: &str = "picture";

type Grey = ImageBuffer<Luma<f32>, Vec<f32>>;

fn wrong(e: impl std::fmt::Display) -> MarksError {
    MarksError::Broken(e.to_string())
}

/// `true` for a JPEG or PNG.
pub(crate) fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// The picture, what it is written in, and what its colours mean.
fn open(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat, Option<Vec<u8>>), MarksError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(wrong)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let format = reader.format().ok_or_else(|| wrong("no picture"))?;
    let mut decoder = reader.into_decoder().map_err(wrong)?;
    let (wide, high) = decoder.dimensions();
    if u64::from(wide).saturating_mul(u64::from(high)) > MOST {
        return Err(MarksError::NotSupported("a picture of so many dots"));
    }
    let colours = decoder.icc_profile().map_err(wrong)?;
    let turned = decoder.orientation().map_err(wrong)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(wrong)?;
    picture.apply_orientation(turned);
    Ok((picture, format, colours))
}

/// The net over a picture.
struct Net {
    /// Dots a side of a square has.
    square: u32,
    columns: usize,
    rows: usize,
}

impl Net {
    fn over(wide: u32, high: u32) -> Self {
        let square = wide.max(high).div_ceil(SQUARES).max(LEAST);
        Self {
            square,
            columns: wide.div_ceil(square) as usize,
            rows: high.div_ceil(square) as usize,
        }
    }

    fn cell(&self, column: usize, row: usize) -> usize {
        row.saturating_mul(self.columns).saturating_add(column)
    }
}

/// From 0 to 1: `image` cuts off what is larger.
fn grey(picture: &DynamicImage) -> Grey {
    picture.to_luma32f()
}

fn sized(picture: &Grey, wide: f32, high: f32) -> Grey {
    let side = |v: f32| (v.round() as u32).max(1);
    imageops::resize(picture, side(wide), side(high), FilterType::Triangle)
}

/// The original with squares of [`SEEN`] dots.
fn small(grey: &Grey, net: &Net) -> Grey {
    let by = SEEN as f32 / net.square as f32;
    sized(grey, grey.width() as f32 * by, grey.height() as f32 * by)
}

/// How much happens in each square: how far its dots are from their middle.
fn rough(small: &Grey, net: &Net) -> Vec<f32> {
    let mut sums = vec![(0f32, 0f32, 0f32); net.columns.saturating_mul(net.rows)];
    for (x, y, Luma([v])) in small.enumerate_pixels() {
        let cell = net.cell(x as usize / SEEN, y as usize / SEEN);
        if let Some(s) = sums.get_mut(cell) {
            let v = v * 255.0;
            *s = (s.0 + 1.0, s.1 + v, s.2 + v * v);
        }
    }
    sums.into_iter()
        .map(|(n, sum, square)| {
            let n = n.max(1.0);
            (square / n - (sum / n).powi(2)).max(0.0).sqrt()
        })
        .collect()
}

/// Thresholds that turn parts of a step into a pattern of whole ones.
fn threshold(x: u32, y: u32) -> f32 {
    let mut out = 0u32;
    for bit in 0..3u32 {
        let (a, b) = (x >> bit & 1, y >> bit & 1);
        out = out << 2 | (a ^ b) << 1 | b;
    }
    (out as f32 + 0.5) / 64.0
}

/// `false` for pictures that would come out with other colours: four inks,
/// more than eight bits, a brightness or colours of their own.
fn keeps_colours(bytes: &[u8]) -> bool {
    /// White, red, green and blue of sRGB as PNG writes them.
    const USUAL: [u32; 8] = [
        31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000,
    ];
    let four = |at: usize| {
        let four = bytes.get(at..at.checked_add(4)?)?;
        four.try_into().ok().map(u32::from_be_bytes)
    };
    if bytes.starts_with(b"\x89PNG") {
        // each piece: length, name, what is in it, a sum
        let mut at = 8usize;
        // the first two say it better than brightness and the four colours
        let (mut named, mut odd) = (false, false);
        while let (Some(long), Some(name)) = (four(at), at.checked_add(4).and_then(four)) {
            let inside = at.saturating_add(8);
            let near = |n: usize, usual: u32, by: u32| {
                let v = four(inside.saturating_add(n.saturating_mul(4)));
                v.is_some_and(|v| v.abs_diff(usual) <= by)
            };
            match &name.to_be_bytes() {
                b"IHDR" if bytes.get(inside.saturating_add(8)).is_none_or(|b| *b > 8) => {
                    return false;
                }
                b"cICP" => return false,
                b"sRGB" | b"iCCP" => named = true,
                b"gAMA" => odd |= !near(0, 45_455, 2_300),
                b"cHRM" => odd |= !(0..).zip(USUAL).all(|(n, usual)| near(n, usual, 1_000)),
                b"IDAT" => break,
                _ => {}
            }
            at = inside.saturating_add(long as usize).saturating_add(4);
        }
        return named || !odd;
    }
    // each piece of a JPEG: ff, its kind, length
    let mut at = 2usize;
    while let Some([0xff, kind, high, low]) = four(at).map(u32::to_be_bytes) {
        if matches!(kind, 0xc0..=0xcf) && !matches!(kind, 0xc4 | 0xc8 | 0xcc) {
            let (depth, inks) = (at.saturating_add(4), at.saturating_add(9));
            return bytes.get(depth) == Some(&8) && bytes.get(inks).is_some_and(|n| *n < 4);
        }
        let long = usize::from(u16::from_be_bytes([high, low]));
        at = at.saturating_add(2).saturating_add(long);
    }
    false
}

/// The copy of `bytes` for the sale of `mark`.
pub(crate) fn personalise(bytes: &[u8], mark: &Mark) -> Result<Vec<u8>, MarksError> {
    let (mut picture, format, colours) = open(bytes)?;
    // a profile says for which colours it is
    let is_for = |space: &[u8]| {
        colours
            .as_ref()
            .is_some_and(|c| c.get(16..20) == Some(space))
    };
    if matches!(picture, DynamicImage::ImageLuma8(_)) && is_for(b"RGB ") {
        picture = picture.into_rgb8().into();
    }
    let meant: &[u8] = match picture {
        DynamicImage::ImageLuma8(_) => b"GRAY",
        _ => b"RGB ",
    };
    if !keeps_colours(bytes) || (colours.is_some() && !is_for(meant)) {
        return Err(MarksError::NotSupported("a picture in these colours"));
    }
    let net = Net::over(picture.width(), picture.height());
    let rough = rough(&small(&grey(&picture), &net), &net);
    if rough.len() < FEWEST {
        return Err(MarksError::NotSupported("a picture smaller than 160 dots"));
    }
    let mut coins = Coins::new(mark, KIND, &crate::hash(bytes));
    let touch: Vec<f32> = (0..rough.len())
        .zip(&rough)
        .map(|(cell, rough)| {
            let strong = (0.5 + rough / 15.0).min(1.5);
            if coins.toss(cell) {
                strong
            } else {
                -strong
            }
        })
        .collect();
    let square = net.square as f32;
    let at = |column: usize, row: usize| {
        let (c, r) = (
            column.min(net.columns.saturating_sub(1)),
            row.min(net.rows.saturating_sub(1)),
        );
        touch.get(net.cell(c, r)).copied().unwrap_or(0.0)
    };
    // between the middles of the squares it changes slowly
    let light = |x: u32, y: u32| {
        let place = |v: u32| ((v as f32 + 0.5) / square - 0.5).max(0.0);
        let (px, py) = (place(x), place(y));
        let (c, r) = (px as usize, py as usize);
        let (u, v) = (px.fract(), py.fract());
        let upper = at(c, r) * (1.0 - u) + at(c.saturating_add(1), r) * u;
        let below = r.saturating_add(1);
        let lower = at(c, below) * (1.0 - u) + at(c.saturating_add(1), below) * u;
        upper * (1.0 - v) + lower * v
    };
    let new = |old: u8, x: u32, y: u32| {
        (f32::from(old) + light(x, y) + threshold(x, y)).clamp(0.0, 255.0) as u8
    };
    match &mut picture {
        DynamicImage::ImageLuma8(p) => {
            for (x, y, dot) in p.enumerate_pixels_mut() {
                dot.0 = dot.0.map(|v| new(v, x, y));
            }
        }
        DynamicImage::ImageRgb8(p) => {
            for (x, y, dot) in p.enumerate_pixels_mut() {
                dot.0 = dot.0.map(|v| new(v, x, y));
            }
        }
        other => {
            let mut p = other.to_rgba8();
            for (x, y, dot) in p.enumerate_pixels_mut() {
                let [r, g, b, seen] = dot.0;
                dot.0 = [new(r, x, y), new(g, x, y), new(b, x, y), seen];
            }
            picture = p.into();
        }
    }
    written(&picture, format, colours)
}

fn written(
    picture: &DynamicImage,
    format: ImageFormat,
    colours: Option<Vec<u8>>,
) -> Result<Vec<u8>, MarksError> {
    fn put(
        mut encoder: impl ImageEncoder,
        picture: &DynamicImage,
        colours: Option<Vec<u8>>,
    ) -> Result<(), MarksError> {
        if let Some(colours) = colours {
            encoder.set_icc_profile(colours).map_err(wrong)?;
        }
        picture.write_with_encoder(encoder).map_err(wrong)
    }
    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
            let encoder = jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY);
            if matches!(picture, DynamicImage::ImageRgba8(_)) {
                put(encoder, &picture.to_rgb8().into(), colours)?;
            } else {
                put(encoder, picture, colours)?;
            }
        }
        ImageFormat::Png => {
            let encoder = png::PngEncoder::new_with_quality(
                &mut out,
                png::CompressionType::Default,
                png::FilterType::Adaptive,
            );
            put(encoder, picture, colours)?;
        }
        _ => return Err(MarksError::NotSupported("this kind of picture")),
    }
    Ok(out)
}

/// Where a copy lies on the original, as parts of its width and height.
#[derive(Clone, Copy, Debug)]
struct Place {
    x: f32,
    y: f32,
    wide: f32,
    high: f32,
}

/// The value between four dots; `None` outside.
fn between(p: &Grey, x: f32, y: f32) -> Option<f32> {
    let (x, y) = (x - 0.5, y - 0.5);
    let (last_x, last_y) = (p.width() as f32 - 1.0, p.height() as f32 - 1.0);
    if x < -0.5 || y < -0.5 || x > last_x + 0.5 || y > last_y + 0.5 {
        return None;
    }
    let (x, y) = (x.clamp(0.0, last_x), y.clamp(0.0, last_y));
    let (c, r) = (x as u32, y as u32);
    let (u, v) = (x.fract(), y.fract());
    let right = c.saturating_add(1).min(p.width().saturating_sub(1));
    let below = r.saturating_add(1).min(p.height().saturating_sub(1));
    let at = |c: u32, r: u32| p.get_pixel(c, r).0[0];
    let upper = at(c, r) * (1.0 - u) + at(right, r) * u;
    let lower = at(c, below) * (1.0 - u) + at(right, below) * u;
    Some(upper * (1.0 - v) + lower * v)
}

/// Sums of two rows of values, for how alike they run (-1 to 1).
#[derive(Default)]
struct Alike {
    n: f32,
    a: f32,
    b: f32,
    aa: f32,
    bb: f32,
    ab: f32,
}

impl Alike {
    fn put(&mut self, a: f32, b: f32) {
        self.n += 1.0;
        self.a += a;
        self.b += b;
        self.aa += a * a;
        self.bb += b * b;
        self.ab += a * b;
    }

    fn fit(&self) -> f32 {
        let n = self.n.max(1.0);
        let (aa, bb) = (self.aa - self.a * self.a / n, self.bb - self.b * self.b / n);
        if aa <= 0.0 || bb <= 0.0 {
            return 0.0;
        }
        (self.ab - self.a * self.b / n) / (aa.sqrt() * bb.sqrt())
    }
}

/// How well `copy` fits at `place`, from about 4,000 of its dots.
fn fit(original: &Grey, copy: &Grey, place: Place) -> f32 {
    let (w, h) = (copy.width(), copy.height());
    let step = ((w as f32 * h as f32 / 4_096.0).sqrt() as usize).max(1);
    let mut alike = Alike::default();
    let mut all = 0f32;
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            all += 1.0;
            let part = |v: u32, of: u32| (v as f32 + 0.5) / of as f32;
            let ox = (place.x + part(x, w) * place.wide) * original.width() as f32;
            let oy = (place.y + part(y, h) * place.high) * original.height() as f32;
            if let Some(o) = between(original, ox, oy) {
                alike.put(o, copy.get_pixel(x, y).0[0]);
            }
        }
    }
    // what lies beside the original fits nothing
    if alike.n < all * 0.95 {
        return 0.0;
    }
    alike.fit()
}

/// How well `little`, whose values have the mean 0 and the size 1, fits on
/// the corner `x`, `y` of `there`; eight dots at a time.
fn fit_at(there: &Grey, little: &[f32], wide: usize, x: usize, y: usize) -> f32 {
    const LANES: usize = 8;
    let (mut a, mut aa, mut ab) = ([0f32; LANES], [0f32; LANES], [0f32; LANES]);
    let across = there.width() as usize;
    let rows = there.as_raw().chunks_exact(across.max(1)).skip(y);
    for (row, own) in rows.zip(little.chunks_exact(wide.max(1))) {
        let row = row.get(x..).unwrap_or_default();
        for (os, vs) in row.chunks(LANES).zip(own.chunks(LANES)) {
            let sums = a.iter_mut().zip(&mut aa).zip(&mut ab);
            for (((a, aa), ab), (o, v)) in sums.zip(os.iter().zip(vs)) {
                *a += o;
                *aa += o * o;
                *ab += o * v;
            }
        }
    }
    let sum = |lanes: [f32; LANES]| lanes.iter().sum::<f32>();
    let size = sum(aa) - sum(a).powi(2) / little.len().max(1) as f32;
    if size <= 1e-6 {
        return 0.0;
    }
    sum(ab) / size.sqrt()
}

/// Looks for the copy everywhere on the original, at every size; the best
/// places.
fn search(original: &Grey, copy: &Grey) -> Vec<(f32, Place)> {
    let (ow, oh) = (original.width() as f32, original.height() as f32);
    let (cw, ch) = (copy.width() as f32, copy.height() as f32);
    let by = LONG / cw.max(ch);
    let little = sized(copy, cw * by, ch * by);
    let (w, h) = (little.width(), little.height());
    let mut little = little.into_raw();
    let mean = little.iter().sum::<f32>() / little.len().max(1) as f32;
    let size = little.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
    if size <= 1e-6 {
        return Vec::new();
    }
    for v in &mut little {
        *v = (*v - mean) / size.sqrt();
    }
    let mut found: Vec<(f32, Place)> = Vec::new();
    // the largest size at which it still lies on the original
    let largest = (ow / cw).min(oh / ch);
    let mut size = largest;
    while size > largest / 6.0 {
        let scale = by / size;
        let there = sized(original, ow * scale, oh * scale);
        let mut best: Option<(f32, Place)> = None;
        for y in 0..=there.height().saturating_sub(h) {
            for x in 0..=there.width().saturating_sub(w) {
                let fit = fit_at(&there, &little, w as usize, x as usize, y as usize);
                if best.is_none_or(|(b, _)| fit > b) {
                    let part = |v: u32, of: u32| v as f32 / of as f32;
                    let place = Place {
                        x: part(x, there.width()),
                        y: part(y, there.height()),
                        wide: part(w, there.width()),
                        high: part(h, there.height()),
                    };
                    best = Some((fit, place));
                }
            }
        }
        found.extend(best);
        size *= 0.96;
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(6);
    found
}

/// Moves and stretches a place until it fits best, from coarse to fine.
fn settled(original: &Grey, copy: &Grey, mut place: Place) -> (f32, Place) {
    let long = |p: &Grey| p.width().max(p.height()) as f32;
    let share = place.wide.max(place.high).max(0.01);
    // finer than both are nothing is to be seen
    let finest = long(copy).min(long(original) * share);
    let mut now = 48f32;
    loop {
        now = now.min(finest);
        let by = now / long(copy);
        let little = sized(copy, copy.width() as f32 * by, copy.height() as f32 * by);
        let on = now / (long(original) * share);
        let there = sized(
            original,
            original.width() as f32 * on,
            original.height() as f32 * on,
        );
        let mut best = fit(&there, &little, place);
        let mut step = 1.0 / now;
        while step > 0.06 / now {
            let tries = |p: Place| {
                let (w, h) = (step * p.wide, step * p.high);
                [
                    Place { x: p.x + w, ..p },
                    Place { x: p.x - w, ..p },
                    Place { y: p.y + h, ..p },
                    Place { y: p.y - h, ..p },
                    // around the middle
                    Place {
                        x: p.x - w,
                        wide: p.wide + 2.0 * w,
                        ..p
                    },
                    Place {
                        x: p.x + w,
                        wide: p.wide - 2.0 * w,
                        ..p
                    },
                    Place {
                        y: p.y - h,
                        high: p.high + 2.0 * h,
                        ..p
                    },
                    Place {
                        y: p.y + h,
                        high: p.high - 2.0 * h,
                        ..p
                    },
                    Place {
                        x: p.x - w,
                        y: p.y - h,
                        wide: p.wide + 2.0 * w,
                        high: p.high + 2.0 * h,
                    },
                    Place {
                        x: p.x + w,
                        y: p.y + h,
                        wide: p.wide - 2.0 * w,
                        high: p.high - 2.0 * h,
                    },
                ]
            };
            let next = tries(place)
                .into_iter()
                .map(|p| (fit(&there, &little, p), p))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match next {
                Some((better, p)) if better > best + 1e-6 => (best, place) = (better, p),
                _ => step /= 2.0,
            }
        }
        if now >= finest || best < FITS_FROM_AFAR {
            return (best, place);
        }
        now *= 2.0;
    }
}

/// Where the copy lies on the original, and the copy turned that way.
fn placed(original: &Grey, copy: &Grey) -> Option<(Grey, Place)> {
    /// Places that are looked at closely.
    const CLOSE: usize = 8;
    let whole = Place {
        x: 0.0,
        y: 0.0,
        wide: 1.0,
        high: 1.0,
    };
    // turned and mirrored in every way
    let turned: Vec<Grey> = (0..8u8)
        .map(|turn| {
            let turned = match turn % 4 {
                0 => copy.clone(),
                1 => imageops::rotate90(copy),
                2 => imageops::rotate180(copy),
                _ => imageops::rotate270(copy),
            };
            if turn < 4 {
                turned
            } else {
                imageops::flip_horizontal(&turned)
            }
        })
        .collect();
    let mut starts: Vec<(f32, &Grey, Place)> = Vec::new();
    for copy in &turned {
        let stretched = sized(copy, LONG, LONG);
        let there = sized(original, LONG, LONG);
        starts.push((fit(&there, &stretched, whole), copy, whole));
        let found = search(original, copy);
        starts.extend(found.into_iter().map(|(fits, place)| (fits, copy, place)));
    }
    starts.sort_by(|a, b| b.0.total_cmp(&a.0));
    starts.into_iter().take(CLOSE).find_map(|(_, copy, start)| {
        let (fits, place) = settled(original, copy, start);
        (fits >= FITS).then(|| (copy.clone(), place))
    })
}

/// What each grey of the original has become in the copy: lighter, darker,
/// more or less contrast is nobody's mark.
fn become_grey(pairs: &[(f32, f32)]) -> impl Fn(f32) -> f32 {
    const BINS: usize = 32;
    let mut sums = [(0f32, 0f32, 0f32); BINS];
    for (o, c) in pairs {
        let bin = (*o / 256.0 * BINS as f32) as usize;
        if let Some(s) = sums.get_mut(bin) {
            *s = (s.0 + 1.0, s.1 + o, s.2 + c);
        }
    }
    let known: Vec<(f32, f32)> = sums
        .iter()
        .filter(|s| s.0 >= 16.0)
        .map(|(n, o, c)| (o / n, c / n))
        .collect();
    move |o| {
        let next = known.partition_point(|k| k.0 < o);
        let (a, b) = (
            known.get(next.saturating_sub(1)).copied(),
            known.get(next).copied(),
        );
        match (a, b) {
            (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (o - a.0) / (b.0 - a.0),
            (Some(k), _) | (_, Some(k)) => k.1 + (o - k.0),
            _ => o,
        }
    }
}

/// Lays `copy` over the `original`.
pub(crate) fn compare(original: &[u8], copy: &[u8]) -> Result<Cells, MarksError> {
    let work = crate::hash(original);
    let original = grey(&open(original)?.0);
    let copy = grey(&open(copy)?.0);
    let by = ENOUGH / copy.width().max(copy.height()) as f32;
    let copy = if by < 1.0 {
        sized(&copy, copy.width() as f32 * by, copy.height() as f32 * by)
    } else {
        copy
    };
    let net = Net::over(original.width(), original.height());
    let original = small(&original, &net);
    let nothing = |seen: usize| Cells {
        kind: KIND,
        work,
        differ: vec![None; seen],
    };
    let all = net.columns.saturating_mul(net.rows);
    let Some((copy, place)) = placed(&original, &copy) else {
        return Ok(nothing(all));
    };
    // the copy as large as the original is here
    let (ow, oh) = (original.width() as f32, original.height() as f32);
    let (cw, ch) = (copy.width() as f32, copy.height() as f32);
    let (sw, sh) = ((place.wide * ow).max(1.0), (place.high * oh).max(1.0));
    let copy = if cw > sw || ch > sh {
        sized(&copy, sw.min(cw), sh.min(ch))
    } else {
        copy
    };
    let there = |x: u32, y: u32| {
        let u = ((x as f32 + 0.5) / ow - place.x) / place.wide;
        let v = ((y as f32 + 0.5) / oh - place.y) / place.high;
        let inside = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
        inside
            .then(|| between(&copy, u * copy.width() as f32, v * copy.height() as f32))
            .flatten()
    };
    let mut dots = Vec::with_capacity(original.len());
    let mut pairs = Vec::with_capacity(original.len());
    for (x, y, Luma([o])) in original.enumerate_pixels() {
        if let Some(c) = there(x, y) {
            let (o, c) = (o * 255.0, c * 255.0);
            pairs.push((o, c));
            dots.push((x, y, o, c));
        }
    }
    let meant = become_grey(&pairs);
    let mut sums = vec![(0f32, 0f32); all];
    for (x, y, o, c) in dots {
        // the middle of a square shows its own mark, the edge half a stranger's
        let inner = |v: u32| (1..SEEN.saturating_sub(1)).contains(&(v as usize % SEEN));
        if inner(x) && inner(y) {
            let cell = net.cell(x as usize / SEEN, y as usize / SEEN);
            if let Some(s) = sums.get_mut(cell) {
                *s = (s.0 + 1.0, s.1 + c - meant(o));
            }
        }
    }
    let full = SEEN.saturating_sub(2).pow(2) as f32;
    let rough = rough(&original, &net);
    let differ: Vec<Option<f32>> = sums
        .iter()
        .zip(&rough)
        // where much happens the copy differs for other reasons as well
        .map(|((n, sum), rough)| (*n >= full).then(|| sum / n / (1.0 + rough / 10.0)))
        .collect();
    Ok(Cells {
        kind: KIND,
        work,
        differ: smoothed(&differ, &net),
    })
}

/// Takes from each square the mean of those around it, and lets none count
/// for many.
fn smoothed(differ: &[Option<f32>], net: &Net) -> Vec<Option<f32>> {
    const NEAR: usize = 2;
    let out: Vec<Option<f32>> = (0..differ.len())
        .map(|cell| {
            let own = differ.get(cell).copied().flatten()?;
            let column = cell.checked_rem(net.columns)?;
            let row = cell.checked_div(net.columns)?;
            let (mut n, mut sum) = (0f32, 0f32);
            for r in row.saturating_sub(NEAR)..=row.saturating_add(NEAR) {
                for c in column.saturating_sub(NEAR)..=column.saturating_add(NEAR) {
                    let near = differ.get(net.cell(c, r)).copied().flatten();
                    if let Some(d) = near.filter(|_| c < net.columns) {
                        (n, sum) = (n + 1.0, sum + d);
                    }
                }
            }
            Some(own - sum / n.max(1.0))
        })
        .collect();
    let mut sizes: Vec<f32> = out.iter().flatten().map(|d| d.abs()).collect();
    sizes.sort_by(f32::total_cmp);
    let most = sizes.get(sizes.len() / 2).map_or(1.0, |m| m * 3.0);
    out.into_iter()
        .map(|d| d.map(|d| d.clamp(-most, most)))
        .collect()
}
