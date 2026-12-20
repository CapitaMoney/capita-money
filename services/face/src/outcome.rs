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

//! What a checked phone reports after the face check (ADR 0038), and the
//! digest its attested key signs: request digest v2.
//!
//! One function, [`request_digest`], for both sides: the app runs it in
//! WebAssembly (`capita-face-wasm`), the identity service natively. Shared
//! test vector: `tests/vectors/document-v2.json`.
//!
//! The phone reports numbers, not a verdict ([`Outcome`]); the identity
//! service applies the thresholds of its rules file ([`crate::judge`]).
//!
//! When the identity service does face dedup (rule 33, ADR 0030), the phone
//! adds the face print of the chip photo ([`print_to_bytes`]) – never the
//! photo – and the digest covers it: `… ‖ outcome ‖ SHA-256(print)`. Without
//! dedup the phone sends no print and the digest is unchanged.

use crate::embed::{Print, DIM};
use crate::live::{Fault, Step};
use capita_mrtd::digests::GroupDigests;
use sha2::{Digest, Sha256};

/// Version byte of the outcome.
pub const VERSION: u8 = 1;
/// Length of [`Outcome::to_bytes`].
pub const LEN: usize = 13;
/// Domain tag of request digest v2.
pub const DIGEST_TAG: &[u8] = b"capita/document/v2";
/// Fault number: the document photo shows no single face.
pub const DOCUMENT_PHOTO: u8 = 7;
/// A number not measured.
const NOT_MEASURED: i32 = i32::MIN;
/// Length of [`print_to_bytes`]: 128 numbers of 4 bytes.
pub const PRINT_LEN: usize = DIM * 4;
/// How far a print's length may lie from 1 – the recogniser's prints are
/// scaled to length 1; anything else did not come from it.
const PRINT_LENGTH_SLACK: f32 = 0.01;

/// The face print as it travels and is signed: each number as an IEEE 754
/// single, big-endian.
pub fn print_to_bytes(print: &Print) -> [u8; PRINT_LEN] {
    let mut out = [0u8; PRINT_LEN];
    for (four, number) in out.chunks_exact_mut(4).zip(print.0.iter()) {
        four.copy_from_slice(&number.to_be_bytes());
    }
    out
}

/// From [`print_to_bytes`]; `None` for another length, a number that is not
/// finite, or a print whose length is not 1.
pub fn print_from_bytes(bytes: &[u8]) -> Option<Print> {
    if bytes.len() != PRINT_LEN {
        return None;
    }
    let mut print = [0f32; DIM];
    for (slot, four) in print.iter_mut().zip(bytes.chunks_exact(4)) {
        *slot = f32::from_be_bytes(four.try_into().ok()?);
        if !slot.is_finite() {
            return None;
        }
    }
    let length = print.iter().map(|x| x * x).sum::<f32>().sqrt();
    ((length - 1.0).abs() <= PRINT_LENGTH_SLACK).then_some(Print(print))
}

/// What the face check on the phone found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outcome {
    /// Frames filmed.
    pub frames: u16,
    /// 0 none; 1 – 6 [`Fault::code`]; 7 [`DOCUMENT_PHOTO`].
    pub fault: u8,
    /// Likeness (cosine) of the weaker straight look to the document photo.
    pub likeness: Option<f32>,
    /// Least nose parallax of the movements, in eye distances
    /// ([`crate::depth`]).
    pub depth: Option<f32>,
    /// Closed eyes were seen where the challenge asked for them.
    pub blink_seen: bool,
}

fn millionths(x: Option<f32>) -> i32 {
    match x {
        Some(v) if v.is_finite() => {
            let m = (f64::from(v) * 1e6).round();
            // within the range: −2³¹ means "not measured"
            m.clamp(-2_147_483_647.0, 2_147_483_647.0) as i32
        }
        _ => NOT_MEASURED,
    }
}

fn number(m: i32) -> Option<f32> {
    (m != NOT_MEASURED).then(|| (f64::from(m) / 1e6) as f32)
}

impl Outcome {
    /// The outcome of frames that never reached a comparison.
    pub fn fault(frames: usize, fault: u8) -> Self {
        Self {
            frames: u16::try_from(frames).unwrap_or(u16::MAX),
            fault,
            likeness: None,
            depth: None,
            blink_seen: false,
        }
    }

    /// The fault as the movement check names it; `None` for none and for
    /// the document photo.
    pub fn live_fault(&self) -> Option<Fault> {
        Fault::from_code(self.fault)
    }

    /// `1` ‖ frames (2 bytes) ‖ fault (1) ‖ likeness ‖ depth (4 bytes each,
    /// signed millionths, −2³¹ = not measured) ‖ blink seen (1); big-endian.
    pub fn to_bytes(&self) -> [u8; LEN] {
        let mut out = [0u8; LEN];
        out[0] = VERSION;
        out[1..3].copy_from_slice(&self.frames.to_be_bytes());
        out[3] = self.fault;
        out[4..8].copy_from_slice(&millionths(self.likeness).to_be_bytes());
        out[8..12].copy_from_slice(&millionths(self.depth).to_be_bytes());
        out[12] = u8::from(self.blink_seen);
        out
    }

    /// From [`Outcome::to_bytes`]; `None` for any other version, length,
    /// fault number or blink byte.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let b: &[u8; LEN] = bytes.try_into().ok()?;
        if b[0] != VERSION || b[3] > DOCUMENT_PHOTO || b[12] > 1 {
            return None;
        }
        let int = |i: usize| -> Option<i32> {
            Some(i32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
        };
        Some(Self {
            frames: u16::from_be_bytes([b[1], b[2]]),
            fault: b[3],
            likeness: number(int(4)?),
            depth: number(int(8)?),
            blink_seen: b[12] == 1,
        })
    }
}

/// Everything a v2 request carries, as its digest covers it.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// The session's nonce (the phone's attestation challenge).
    pub nonce: &'a [u8; 32],
    /// The session's name.
    pub session: &'a str,
    /// EF.SOD.
    pub sod: &'a [u8],
    /// DG1.
    pub dg1: &'a [u8],
    /// DG14, if the chip has it.
    pub dg14: Option<&'a [u8]>,
    /// DG15, if the chip has it.
    pub dg15: Option<&'a [u8]>,
    /// The chip's answer to active authentication, if any.
    pub active: Option<&'a [u8]>,
    /// The phone ran chip authentication successfully.
    pub chip_authenticated: bool,
    /// DG2 – the photo the phone keeps – as its hashes.
    pub dg2: &'a GroupDigests,
    /// The challenge answered.
    pub steps: &'a [Step],
    /// SHA-256 of the detector model the phone ran.
    pub detector: &'a [u8; 32],
    /// SHA-256 of the recogniser model.
    pub recogniser: &'a [u8; 32],
    /// What the check found.
    pub outcome: &'a Outcome,
    /// The face print of the chip photo – only for face dedup.
    pub print: Option<&'a Print>,
}

/// Request digest v2 (ADR 0038):
///
/// `SHA-256("capita/document/v2" ‖ nonce ‖ SHA-256(session) ‖ SHA-256 of
/// EF.SOD, DG1, DG14, DG15, chip answer – absent = empty ‖ chip
/// authenticated (1 byte) ‖ DG2 under SHA-1 ‖ SHA-224 ‖ SHA-256 ‖ SHA-384 ‖
/// SHA-512 ‖ SHA-256(challenge words joined by ",") ‖ detector ‖
/// recogniser ‖ outcome [‖ SHA-256(print)])` – the print only when the
/// phone sends one (face dedup). Every part before it has a fixed length,
/// so a digest with a print never equals one without.
pub fn request_digest(r: &Request<'_>) -> [u8; 32] {
    let h = |b: &[u8]| Sha256::digest(b);
    let mut d = Sha256::new();
    d.update(DIGEST_TAG);
    d.update(r.nonce);
    d.update(h(r.session.as_bytes()));
    for file in [
        r.sod,
        r.dg1,
        r.dg14.unwrap_or(&[]),
        r.dg15.unwrap_or(&[]),
        r.active.unwrap_or(&[]),
    ] {
        d.update(h(file));
    }
    d.update([u8::from(r.chip_authenticated)]);
    d.update(r.dg2.to_bytes());
    d.update(h(Step::words(r.steps).as_bytes()));
    d.update(r.detector);
    d.update(r.recogniser);
    d.update(r.outcome.to_bytes());
    if let Some(print) = r.print {
        d.update(h(&print_to_bytes(print)));
    }
    d.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes_round_trip_through_their_bytes() {
        let o = Outcome {
            frames: 23,
            fault: 0,
            likeness: Some(0.712_345),
            depth: Some(0.183),
            blink_seen: true,
        };
        let back = Outcome::from_bytes(&o.to_bytes());
        assert_eq!(back.map(|b| b.to_bytes()), Some(o.to_bytes()));
        let b = back.unwrap_or(Outcome::fault(0, 0));
        assert!((b.likeness.unwrap_or(0.0) - 0.712_345).abs() < 1e-6);
        let none = Outcome::fault(70_000, 5);
        let back = Outcome::from_bytes(&none.to_bytes());
        assert_eq!(back, Some(Outcome::fault(65_535, 5)));
        assert_eq!(none.live_fault(), Some(Fault::WrongMoves));
        assert_eq!(Outcome::fault(3, DOCUMENT_PHOTO).live_fault(), None);
    }

    #[test]
    fn odd_numbers_are_kept_apart_from_not_measured() {
        let o = Outcome {
            frames: 1,
            fault: 0,
            likeness: Some(f32::NAN),
            depth: Some(-1e12),
            blink_seen: false,
        };
        let back = Outcome::from_bytes(&o.to_bytes());
        assert_eq!(back.and_then(|b| b.likeness), None);
        assert!(back.and_then(|b| b.depth).unwrap_or(0.0) < -2000.0);
    }

    #[test]
    fn wrong_bytes_are_refused() {
        let good = Outcome::fault(4, 0).to_bytes();
        assert!(Outcome::from_bytes(&good).is_some());
        assert_eq!(Outcome::from_bytes(&good[..12]), None);
        for (at, value) in [(0usize, 2u8), (3, 8), (12, 2)] {
            let mut bad = good;
            bad[at] = value;
            assert_eq!(Outcome::from_bytes(&bad), None, "byte {at} = {value}");
        }
    }

    #[test]
    fn every_part_changes_the_digest() {
        let dg2 = GroupDigests::of(b"photo");
        let other = GroupDigests::of(b"other photo");
        let outcome = Outcome::fault(9, 0);
        let changed = Outcome::fault(9, 5);
        let steps = [Step::Blink];
        let base = Request {
            nonce: &[1; 32],
            session: "s",
            sod: b"sod",
            dg1: b"dg1",
            dg14: None,
            dg15: Some(b"dg15"),
            active: Some(b"answer"),
            chip_authenticated: false,
            dg2: &dg2,
            steps: &steps,
            detector: &[2; 32],
            recogniser: &[3; 32],
            outcome: &outcome,
            print: None,
        };
        let d = request_digest(&base);
        let mut unit = [0f32; DIM];
        unit[0] = 0.6;
        unit[1] = 0.8;
        let print = Print(unit);
        unit.swap(0, 1);
        let other_print = Print(unit);
        let variants = [
            Request {
                nonce: &[9; 32],
                ..base
            },
            Request {
                session: "t",
                ..base
            },
            Request { sod: b"x", ..base },
            Request { dg1: b"x", ..base },
            Request {
                dg14: Some(b""),
                ..base
            },
            Request { dg15: None, ..base },
            Request {
                active: None,
                ..base
            },
            Request {
                chip_authenticated: true,
                ..base
            },
            Request {
                dg2: &other,
                ..base
            },
            Request { steps: &[], ..base },
            Request {
                detector: &[3; 32],
                ..base
            },
            Request {
                recogniser: &[2; 32],
                ..base
            },
            Request {
                outcome: &changed,
                ..base
            },
            Request {
                print: Some(&print),
                ..base
            },
        ];
        for (i, v) in variants.iter().enumerate() {
            // an absent DG14 and an empty one hash alike, by the definition
            if i == 4 {
                assert_eq!(request_digest(v), d);
            } else {
                assert_ne!(request_digest(v), d, "part {i}");
            }
        }
        let with = Request {
            print: Some(&print),
            ..base
        };
        let with_other = Request {
            print: Some(&other_print),
            ..base
        };
        assert_ne!(request_digest(&with), request_digest(&with_other));
    }

    #[test]
    fn prints_round_trip_and_odd_ones_are_refused() {
        let mut unit = [0f32; DIM];
        unit[3] = -0.6;
        unit[127] = 0.8;
        let print = Print(unit);
        let bytes = print_to_bytes(&print);
        assert_eq!(bytes[12..16], (-0.6f32).to_be_bytes());
        assert_eq!(print_from_bytes(&bytes), Some(print));
        assert_eq!(print_from_bytes(&bytes[..PRINT_LEN - 4]), None);
        let mut long = unit;
        long[0] = 0.5; // length ≈ 1.118
        assert_eq!(print_from_bytes(&print_to_bytes(&Print(long))), None);
        assert_eq!(print_from_bytes(&[0u8; PRINT_LEN]), None);
        let mut nan = bytes;
        nan[0..4].copy_from_slice(&f32::NAN.to_be_bytes());
        assert_eq!(print_from_bytes(&nan), None);
    }
}
