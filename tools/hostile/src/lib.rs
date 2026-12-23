// Capita Money – hostile bytes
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

//! Changes good bytes into bad ones, and watches what a reader does with
//! them (task 2.69, `docs/adr/0081-red-team.md`).
//!
//! Not a fuzzer that learns: blind changes of good examples, always the same
//! for the same seed, so that they run in every build and on every computer.
//! `CAPITA_HOSTILE_ROUNDS=1000000` looks longer.

#![forbid(unsafe_code)]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use std::time::{Duration, Instant};

/// Even, repeatable dice (SplitMix64).
#[derive(Clone, Debug)]
pub struct Dice(u64);

impl Dice {
    /// Dice that fall the same way for the same `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 bits.
    pub fn throw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `end`; 0 for `end` 0.
    pub fn below(&mut self, end: usize) -> usize {
        let end = u64::try_from(end).unwrap_or(u64::MAX).max(1);
        usize::try_from(self.throw() % end).unwrap_or(0)
    }
}

/// Longest one input of at most [`LONGEST`] bytes may take, in a build
/// without optimisation on a busy computer.
pub const PATIENCE: Duration = Duration::from_secs(5);
/// Changed inputs grow to at most this many bytes.
pub const LONGEST: usize = 64 * 1024;

/// One to four changes of `good`: bits, bytes, lengths, pieces cut out,
/// doubled, or taken from another example.
#[must_use]
pub fn spoil(dice: &mut Dice, good: &[u8], other: &[u8]) -> Vec<u8> {
    const TELLING: [u8; 8] = [0, 1, 0x7f, 0x80, 0x82, 0x84, 0xfe, 0xff];
    let mut out = good.to_vec();
    for _ in 0..=dice.below(4) {
        let len = out.len();
        if len == 0 {
            out.push(TELLING[dice.below(8)]);
            continue;
        }
        let from = dice.below(len);
        let piece = from..(from + 1 + dice.below(64)).min(len);
        match dice.below(9) {
            0 | 1 => out[from] ^= 1 << dice.below(8),
            2 | 3 => out[from] = TELLING[dice.below(8)],
            4 => out.truncate(from),
            5 => drop(out.drain(piece)),
            6 => {
                let piece = out[piece].to_vec();
                for _ in 0..=dice.below(40) {
                    out.splice(from..from, piece.iter().copied());
                }
            }
            7 => out.extend((0..=dice.below(40)).map(|_| TELLING[from % 8])),
            _ if !other.is_empty() => {
                let start = dice.below(other.len());
                let end = (start + 1 + dice.below(200)).min(other.len());
                out.splice(piece, other[start..end].iter().copied());
            }
            _ => {}
        }
        out.truncate(LONGEST);
    }
    out
}

/// Gives `reader` the good examples and `rounds` spoilt ones. A crash of the
/// reader is a crash of the test; what takes too long fails it.
///
/// # Panics
/// A reader that takes longer than [`PATIENCE`].
pub fn feed(name: &str, good: &[Vec<u8>], rounds: u32, mut reader: impl FnMut(&[u8])) {
    let mut dice = Dice::new(name.bytes().map(u64::from).sum());
    let mut slowest = (Duration::ZERO, Vec::new());
    let mut try_one = |bytes: Vec<u8>| {
        let start = Instant::now();
        reader(&bytes);
        let took = start.elapsed();
        if took > slowest.0 {
            slowest = (took, bytes);
        }
    };
    good.iter().cloned().for_each(&mut try_one);
    for _ in 0..rounds {
        let (one, other) = (dice.below(good.len()), dice.below(good.len()));
        try_one(spoil(&mut dice, &good[one], &good[other]));
    }
    let (took, bytes) = slowest;
    println!("{name}: slowest {took:?} ({} bytes)", bytes.len());
    assert!(
        took < PATIENCE,
        "{name}: {took:?} for {} bytes, beginning {:02x?}",
        bytes.len(),
        &bytes[..bytes.len().min(200)]
    );
}

/// Rounds per reader: `CAPITA_HOSTILE_ROUNDS`, else `usual`.
#[must_use]
pub fn rounds(usual: u32) -> u32 {
    std::env::var("CAPITA_HOSTILE_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(usual)
}
