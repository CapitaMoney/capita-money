// SPDX-License-Identifier: AGPL-3.0-only
//! The print of a picture: its coarse shapes (a perceptual hash).
//!
//! The picture in grey, shrunk to 64 × 64, as a sum of waves (discrete
//! cosine transform); of the 16 × 16 slowest waves all but the mean, one
//! bit each: stronger than the middle one, or weaker. Size, format, colour
//! and light touch-ups change a few bits; an unrelated picture half of them.

// Shapes are measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::Unreadable;
use capita_core::types::Share;
use image::{ImageReader, Limits};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// Side of the shrunk picture.
const SIDE: u32 = 64;
/// Slow waves kept in each direction.
const WAVES: u32 = 16;
/// Longest side of a picture that is read at all, in points.
const LONGEST: u32 = 20_000;
/// Most memory a picture may unpack to: a photo of 100 million points.
const MEMORY: u64 = 512 * 1024 * 1024;
/// Below this strength of its middle wave a picture is as good as empty.
const EMPTY: f32 = 0.05;

/// The print: 255 bits, the first bit unused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePrint(pub [u8; 32]);

impl ImagePrint {
    /// The share of bits two pictures agree in; about 50 % for pictures
    /// that have nothing in common.
    #[must_use]
    pub fn similarity(&self, other: &Self) -> Share {
        let apart: u32 = self
            .0
            .iter()
            .zip(other.0)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum();
        let ppm = u64::from(255_u32.saturating_sub(apart))
            .saturating_mul(u64::from(Share::SCALE))
            .checked_div(255)
            .and_then(|ppm| u32::try_from(ppm).ok());
        Share::from_ppm(ppm.unwrap_or(0)).unwrap_or(Share::ZERO)
    }
}

/// The picture in `bytes`. `None`: not a picture of a kind known here.
/// `Some(None)`: a picture without shapes (one colour), which would be like
/// every other such picture.
pub(crate) fn of(bytes: &[u8]) -> Result<Option<Option<ImagePrint>>, Unreadable> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Unreadable(e.to_string()))?;
    if !reader.format().is_some_and(|f| f.reading_enabled()) {
        return Ok(None);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(LONGEST);
    limits.max_image_height = Some(LONGEST);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let picture = reader.decode().map_err(|e| Unreadable(e.to_string()))?;
    // Transparent points show white, as in a shop.
    let mut rgba = picture
        .thumbnail_exact(SIDE.saturating_mul(4), SIDE.saturating_mul(4))
        .to_rgba8();
    for p in rgba.pixels_mut() {
        let [r, g, b, a] = p.0;
        let on_white = |c: u8| {
            let (c, a) = (u16::from(c), u16::from(a));
            let sum = c
                .saturating_mul(a)
                .saturating_add(u16::from(u8::MAX).saturating_mul(255_u16.saturating_sub(a)));
            u8::try_from(sum / 255).unwrap_or(u8::MAX)
        };
        p.0 = [on_white(r), on_white(g), on_white(b), u8::MAX];
    }
    let grey = image::DynamicImage::ImageRgba8(rgba)
        .resize_exact(SIDE, SIDE, image::imageops::FilterType::Triangle)
        .to_luma8();
    let rows: Vec<Vec<f32>> = grey
        .rows()
        .map(|row| slow_waves(&row.map(|p| f32::from(p.0[0])).collect::<Vec<_>>()))
        .collect();
    let mut waves = Vec::new();
    for x in 0..usize::try_from(WAVES).unwrap_or(0) {
        let column: Vec<f32> = rows.iter().filter_map(|r| r.get(x).copied()).collect();
        waves.extend(slow_waves(&column));
    }
    Ok(Some(bits(&waves)))
}

/// The slowest waves of a row of values.
fn slow_waves(row: &[f32]) -> Vec<f32> {
    let n = f32::from(u16::try_from(row.len()).unwrap_or(u16::MAX));
    (0..u16::try_from(WAVES).unwrap_or(0))
        .map(|k| {
            let step = std::f32::consts::PI * f32::from(k) / n;
            let sum: f32 = (0u16..)
                .zip(row)
                .map(|(i, v)| v * (step * (f32::from(i) + 0.5)).cos())
                .sum();
            sum * 2.0 / n
        })
        .collect()
}

fn bits(waves: &[f32]) -> Option<ImagePrint> {
    // the first is the mean brightness: no shape
    let shapes = waves.get(1..)?;
    let mut strengths: Vec<f32> = shapes.iter().map(|w| w.abs()).collect();
    strengths.sort_by(f32::total_cmp);
    if strengths
        .get(strengths.len() / 2)
        .is_none_or(|m| *m < EMPTY)
    {
        return None;
    }
    let mut sorted = shapes.to_vec();
    sorted.sort_by(f32::total_cmp);
    let middle = sorted.get(sorted.len() / 2).copied()?;
    let mut print = [0u8; 32];
    for (at, wave) in waves.iter().enumerate().skip(1) {
        if *wave > middle {
            if let Some(byte) = print.get_mut(at / 8) {
                *byte |= 0x80 >> (at % 8);
            }
        }
    }
    Some(ImagePrint(print))
}
