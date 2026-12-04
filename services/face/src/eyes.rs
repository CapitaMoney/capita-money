// Capita Money – capita-face
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! Open or closed eyes, for the "close your eyes" step of a challenge
//! (ADR 0038), without an extra model.
//!
//! On the aligned 112 × 112 cut-out ([`crate::align`]) the eyes always sit
//! at the same places. Around each, a window of rows: an open eye shows a
//! band of dark rows (iris, pupil, lashes), a closed one only the thin line
//! of the lashes. The height of the dark band, in pixels of the cut-out, is
//! the eye's openness; a frame counts as "eyes closed" when it falls below
//! a share (`ondevice.blink_share`) of the person's own open-eye height
//! ([`crate::live::check_steps`]).

use crate::align::REFERENCE;
use crate::Point;
use image::RgbImage;

/// Half the width of the window around an eye, in pixels of the cut-out.
const HALF_W: i64 = 8;
/// Half its height: stays below the eyebrows of the aligned face.
const HALF_H: i64 = 7;
/// Least difference between the darkest and the brightest row: below it
/// the window shows nothing to measure (too dark, too even).
const MIN_CONTRAST: f32 = 12.0;

/// Openness of both eyes on an aligned cut-out: the mean height of their
/// dark bands, in pixels; `None` where an eye cannot be measured.
pub fn openness(crop: &RgbImage) -> Option<f32> {
    let [left, right, ..] = REFERENCE;
    let a = dark_height(crop, left)?;
    let b = dark_height(crop, right)?;
    Some((a + b) / 2.0)
}

fn luminance(crop: &RgbImage, x: i64, y: i64) -> Option<f32> {
    let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
    let p = crop.get_pixel_checked(x, y)?;
    Some(0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]))
}

/// Rows of the window around `centre` darker than the middle between its
/// darkest and its brightest row.
fn dark_height(crop: &RgbImage, centre: Point) -> Option<f32> {
    let (cx, cy) = (centre.x.round() as i64, centre.y.round() as i64);
    let mut rows = Vec::with_capacity(2 * HALF_H as usize + 1);
    for dy in -HALF_H..=HALF_H {
        let mut sum = 0.0f32;
        let mut n = 0u32;
        for dx in -HALF_W..=HALF_W {
            sum += luminance(crop, cx + dx, cy + dy)?;
            n += 1;
        }
        rows.push(sum / n.max(1) as f32);
    }
    let lo = rows.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = rows.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let contrast = hi - lo;
    if contrast.is_nan() || contrast < MIN_CONTRAST {
        return None;
    }
    let middle = (lo + hi) / 2.0;
    Some(rows.iter().filter(|m| **m < middle).count() as f32)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::Rgb;

    /// A drawn cut-out: skin, and eyes of half-height `open` (0 = closed:
    /// one row of lashes).
    pub(crate) fn drawn(open: f32) -> RgbImage {
        RgbImage::from_fn(112, 112, |x, y| {
            let (x, y) = (x as f32, y as f32);
            for e in [REFERENCE[0], REFERENCE[1]] {
                let (dx, dy) = ((x - e.x) / 7.0, y - e.y);
                if open > 0.0 {
                    if dx * dx + (dy / open) * (dy / open) <= 1.0 {
                        return Rgb([45, 35, 30]);
                    }
                } else if dx.abs() <= 1.0 && dy.round() == 0.0 {
                    return Rgb([60, 45, 40]);
                }
            }
            Rgb([205, 165, 140])
        })
    }

    #[test]
    fn open_eyes_show_a_band_closed_eyes_a_line() {
        let open = openness(&drawn(4.0)).unwrap_or(0.0);
        let closed = openness(&drawn(0.0)).unwrap_or(99.0);
        assert!(open >= 5.0, "open {open}");
        assert!(closed <= 1.0, "closed {closed}");
        assert!(closed < 0.6 * open);
        let half = openness(&drawn(2.0)).unwrap_or(0.0);
        assert!(half > closed && half < open, "half {half}");
    }

    #[test]
    fn an_even_window_cannot_be_measured() {
        let even = RgbImage::from_pixel(112, 112, Rgb([120, 120, 120]));
        assert_eq!(openness(&even), None);
        let small = RgbImage::from_pixel(20, 20, Rgb([120, 120, 120]));
        assert_eq!(openness(&small), None);
    }
}
