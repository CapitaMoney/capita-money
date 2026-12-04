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

//! The passive depth check (ADR 0038): is the face flat?
//!
//! Eyes and mouth corners lie nearly in one plane; the tip of the nose
//! stands in front of it. Four points of a plane seen from two directions
//! are related by one homography – exactly, whatever the camera. So the
//! homography that takes eyes and mouth corners of the straight look to
//! those of a turned look also tells where the nose would be if it lay in
//! the plane. A real nose misses that place by its parallax; the nose of a
//! printed photo or of a still on a screen, moved or tilted before the
//! camera, does not. The miss, in eye distances, is the depth.
//!
//! A replayed video of a real face shows the parallax of that face: the
//! random challenge stands against it, not this check.

use crate::detect::Face;
use crate::Point;

/// The homography taking the four points `src` onto `dst`, in coordinates
/// moved and scaled to their own centres (`src` by `s`, `dst` by `d`);
/// `None` if three of them lie on one line.
struct Homography {
    h: [f64; 9],
    s: (f64, f64, f64),
    d: (f64, f64, f64),
}

/// Centre and mean distance from it.
fn frame(points: &[Point; 4]) -> (f64, f64, f64) {
    let (mut x, mut y) = (0.0f64, 0.0f64);
    for p in points {
        x += f64::from(p.x);
        y += f64::from(p.y);
    }
    let (x, y) = (x / 4.0, y / 4.0);
    let mut spread = 0.0f64;
    for p in points {
        spread += (f64::from(p.x) - x).hypot(f64::from(p.y) - y);
    }
    (x, y, spread / 4.0)
}

fn local(p: Point, (cx, cy, scale): (f64, f64, f64)) -> (f64, f64) {
    ((f64::from(p.x) - cx) / scale, (f64::from(p.y) - cy) / scale)
}

impl Homography {
    fn between(src: &[Point; 4], dst: &[Point; 4]) -> Option<Self> {
        let (s, d) = (frame(src), frame(dst));
        if s.2.is_nan() || d.2.is_nan() || s.2 <= 1e-6 || d.2 <= 1e-6 {
            return None;
        }
        // a·h = b, h = (h0 … h7), h8 = 1
        let mut a = [[0.0f64; 9]; 8];
        for (i, (p, q)) in src.iter().zip(dst).enumerate() {
            let (x, y) = local(*p, s);
            let (u, v) = local(*q, d);
            a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
            a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
        }
        let h = solve(a)?;
        Some(Self {
            h: [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0],
            s,
            d,
        })
    }

    fn map(&self, p: Point) -> Option<Point> {
        let (x, y) = local(p, self.s);
        let h = &self.h;
        let w = h[6] * x + h[7] * y + h[8];
        if w.abs() < 1e-9 {
            return None;
        }
        let u = (h[0] * x + h[1] * y + h[2]) / w;
        let v = (h[3] * x + h[4] * y + h[5]) / w;
        let (cx, cy, scale) = self.d;
        Some(Point {
            x: (u * scale + cx) as f32,
            y: (v * scale + cy) as f32,
        })
    }
}

/// Gaussian elimination with partial pivoting of 8 equations (augmented
/// with the right side as the ninth column).
fn solve(mut a: [[f64; 9]; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let pivot = (col..8).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-9 {
            return None;
        }
        a.swap(col, pivot);
        for row in 0..8 {
            if row != col {
                let f = a[row][col] / a[col][col];
                if f != 0.0 {
                    let pivot_row = a[col];
                    for (x, p) in a[row].iter_mut().zip(pivot_row).skip(col) {
                        *x -= f * p;
                    }
                }
            }
        }
    }
    let mut h = [0.0f64; 8];
    for (i, slot) in h.iter_mut().enumerate() {
        *slot = a[i][8] / a[i][i];
    }
    h.iter().all(|x| x.is_finite()).then_some(h)
}

/// The four points of the face's plane: eyes and mouth corners.
fn plane(f: &Face) -> [Point; 4] {
    let [el, er, _, ml, mr] = f.landmarks;
    [el, er, ml, mr]
}

/// How far the nose of `moved` misses the place the plane of `straight`
/// predicts, in eye distances of the straight look (scaled by the change
/// of the face's width); `None` if it cannot be computed.
pub fn parallax(straight: &Face, moved: &Face) -> Option<f32> {
    let h = Homography::between(&plane(straight), &plane(moved))?;
    let predicted = h.map(straight.landmarks[2])?;
    let nose = moved.landmarks[2];
    let miss = (nose.x - predicted.x).hypot(nose.y - predicted.y);
    let scale = straight.eye_distance() * (moved.w / straight.w.max(f32::EPSILON));
    if scale.is_nan() || scale <= f32::EPSILON {
        return None;
    }
    let depth = miss / scale;
    depth.is_finite().then_some(depth)
}

/// The depth of a take: the least parallax over the frames that showed the
/// asked movements, against the first straight look. Every movement must
/// show depth; `None` if none could be measured.
pub fn of_take(faces: &[&Face], straight: usize, moved: &[usize]) -> Option<f32> {
    let s = faces.get(straight)?;
    moved
        .iter()
        .filter_map(|&n| faces.get(n).and_then(|m| parallax(s, m)))
        .reduce(f32::min)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A face in 3-D, eye distance 1: eyes, nose tip `nose` in front of the
    /// plane, mouth corners; seen by a pinhole camera at distance `far`
    /// after turning by `yaw` and nodding by `pitch` (radians).
    pub(crate) fn seen(yaw: f32, pitch: f32, nose: f32, far: f32) -> Face {
        let points = [
            (-0.5f32, 0.0f32, 0.0f32),
            (0.5, 0.0, 0.0),
            (0.0, 0.57, -nose),
            (-0.4, 1.16, 0.0),
            (0.4, 1.16, 0.0),
        ];
        let (cy, sy, cp, sp) = (yaw.cos(), yaw.sin(), pitch.cos(), pitch.sin());
        let px = 100.0;
        let landmarks = points.map(|(x, y, z)| {
            // turn about the vertical axis, then nod about the horizontal one
            let (x1, z1) = (x * cy + z * sy, -x * sy + z * cy);
            let (y2, z2) = (y * cp - z1 * sp, y * sp + z1 * cp);
            let depth = far + z2;
            Point {
                x: 320.0 + px * far * x1 / depth,
                y: 240.0 + px * far * y2 / depth,
            }
        });
        Face {
            x: 220.0,
            y: 150.0,
            w: 200.0,
            h: 250.0,
            score: 0.9,
            landmarks,
        }
    }

    #[test]
    fn a_real_nose_shows_depth_when_the_head_turns_or_nods() {
        let straight = seen(0.0, 0.0, 0.6, 8.0);
        for (yaw, pitch) in [(0.4, 0.0), (-0.4, 0.0), (0.0, 0.23), (0.0, -0.23)] {
            let d = parallax(&straight, &seen(yaw, pitch, 0.6, 8.0)).unwrap_or(0.0);
            assert!(d > 0.1, "yaw {yaw} pitch {pitch}: {d}");
        }
    }

    #[test]
    fn a_flat_picture_shows_none_however_it_is_held() {
        let straight = seen(0.0, 0.0, 0.0, 8.0);
        for (yaw, pitch, far) in [(0.6, 0.0, 3.0), (-0.5, 0.3, 2.0), (0.0, -0.4, 5.0)] {
            let d = parallax(&straight, &seen(yaw, pitch, 0.0, far)).unwrap_or(1.0);
            assert!(d < 0.01, "yaw {yaw} pitch {pitch} far {far}: {d}");
        }
    }

    #[test]
    fn the_take_counts_its_weakest_movement() {
        // the second "movement" is the straight look again: no parallax
        let faces = [
            seen(0.0, 0.0, 0.6, 8.0),
            seen(0.4, 0.0, 0.6, 8.0),
            seen(0.0, 0.0, 0.6, 8.0),
        ];
        let refs: Vec<&Face> = faces.iter().collect();
        let both = of_take(&refs, 0, &[1, 2]).unwrap_or(1.0);
        assert!(both < 0.01);
        assert!(of_take(&refs, 0, &[1]).unwrap_or(0.0) > 0.1);
        assert_eq!(of_take(&refs, 0, &[]), None);
        assert_eq!(of_take(&refs, 7, &[1]), None);
    }

    #[test]
    fn points_on_one_line_give_no_homography() {
        let mut flat = seen(0.0, 0.0, 0.0, 8.0);
        for p in &mut flat.landmarks {
            p.y = 240.0;
        }
        assert_eq!(parallax(&flat, &flat), None);
    }
}
