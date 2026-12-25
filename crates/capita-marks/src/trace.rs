// SPDX-License-Identifier: AGPL-3.0-only
//! Whose copy is it? The one calculation behind the marks in sound and
//! pictures (ADR 0163).
//!
//! A work is cut into cells: short stretches of a sound, small squares of a
//! picture. In a personal copy each cell is a touch stronger or weaker; which
//! of the two, the mark of the sale decides like a coin for each cell.
//! Whoever looks for the source of a leaked copy lays the original beside it,
//! sees how much each cell differs, and asks for every sale how well its
//! coins fit.
//!
//! How sure that is can be said without knowing what happened to the copy:
//! for a sale that has nothing to do with it the coins are chance, and chance
//! reaches a score of `t` at most once in `exp(t²/2)` cases (Hoeffding).

// Loudness and brightness are measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::payload::{Mark, Payload};
use sha2::{Digest, Sha256};

/// Out of so many searches in which nobody of the asked is the source, one
/// names an innocent (as the exponent of e: about a billion).
const SURE: f64 = 20.7;

/// The coins of one sale for one work.
pub(crate) struct Coins {
    seed: Sha256,
    now: [u8; 32],
    block: Option<usize>,
}

impl Coins {
    /// `work`: the hash of the original, so that nobody learns the coins of
    /// one work by comparing copies of others.
    pub(crate) fn new(mark: &Mark, kind: &str, work: &[u8; 32]) -> Self {
        let mut seed = Sha256::new();
        seed.update(b"capita-trace-v1\0");
        seed.update(kind);
        seed.update(b"\0");
        seed.update(work);
        seed.update(mark.seed);
        Self {
            seed,
            now: [0; 32],
            block: None,
        }
    }

    /// `true`: the cell stays strong.
    pub(crate) fn toss(&mut self, cell: usize) -> bool {
        let block = cell / 256;
        if self.block != Some(block) {
            let mut seed = self.seed.clone();
            seed.update(u64::try_from(block).unwrap_or(u64::MAX).to_be_bytes());
            self.now = seed.finalize().into();
            self.block = Some(block);
        }
        let byte = self.now.get(cell / 8 % 32).copied().unwrap_or(0);
        byte >> (cell % 8) & 1 == 1
    }
}

/// How the cells of a copy differ from the original; `None`: not seen.
#[derive(Clone, Debug)]
pub struct Cells {
    pub(crate) kind: &'static str,
    /// The hash of the original.
    pub(crate) work: [u8; 32],
    pub(crate) differ: Vec<Option<f32>>,
}

/// What is known about the source of a copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    /// Cells that could be compared.
    pub cells: usize,
    /// The score a sale needs to be named among so many.
    pub needed: f64,
    /// The sales whose marks are in it, the clearest first. Two or more:
    /// copies were mixed.
    pub sales: Vec<(Payload, f64)>,
    /// The best score, named or not.
    pub best: f64,
}

impl Cells {
    /// Cells that were seen.
    #[must_use]
    pub fn seen(&self) -> usize {
        self.differ.iter().flatten().count()
    }

    /// How well the mark of one sale fits: about 0 for all others, at most
    /// the root of the number of cells.
    #[must_use]
    pub fn score(&self, mark: &Mark) -> f64 {
        let mut coins = Coins::new(mark, self.kind, &self.work);
        let (mut sum, mut all) = (0f64, 0f64);
        for (cell, d) in self.differ.iter().enumerate() {
            if let Some(d) = d {
                let d = f64::from(*d);
                all += d * d;
                sum += if coins.toss(cell) { d } else { -d };
            }
        }
        if all > 0.0 {
            sum / all.sqrt()
        } else {
            0.0
        }
    }

    /// Which of `sales` the copy comes from.
    #[must_use]
    pub fn trace(&self, sales: &[Mark]) -> Trace {
        let many = f64::from(u32::try_from(sales.len()).unwrap_or(u32::MAX)).max(1.0);
        let needed = (2.0 * (SURE + many.ln())).sqrt();
        let mut scores: Vec<(Payload, f64)> =
            sales.iter().map(|m| (m.payload, self.score(m))).collect();
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        scores.dedup_by_key(|s| s.0);
        Trace {
            cells: self.seen(),
            needed,
            best: scores.first().map_or(0.0, |s| s.1),
            sales: scores.into_iter().filter(|s| s.1 >= needed).collect(),
        }
    }
}

impl Cells {
    /// `true` if the mark is so clear in an untouched copy that it would be
    /// found among a million sales.
    pub(crate) fn is_clear(&self, mark: &Mark) -> bool {
        self.score(mark) >= (2.0 * (SURE + 1e6f64.ln())).sqrt()
    }
}

/// Takes from each value the mean of its neighbours (`near` on each side):
/// what changes slowly – loudness, brightness – is nobody's mark. What is
/// further than `most` from their middle counts as `most`.
pub(crate) fn sharpened(values: &[Option<f32>], near: usize, most: f32) -> Vec<Option<f32>> {
    let mut around: Vec<f32> = Vec::with_capacity(near.saturating_mul(2).saturating_add(1));
    (0..values.len())
        .map(|at| {
            let own = values
                .get(at)
                .copied()
                .flatten()
                .filter(|v| v.is_finite())?;
            let to = at.saturating_add(near).saturating_add(1).min(values.len());
            around.clear();
            around.extend(
                values
                    .get(at.saturating_sub(near)..to)?
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|v| v.is_finite()),
            );
            around.sort_by(f32::total_cmp);
            let middle = around.get(around.len() / 2).copied()?;
            let held = |v: f32| (v - middle).clamp(-most, most);
            let many = f32::from(u16::try_from(around.len()).unwrap_or(u16::MAX));
            Some(held(own) - around.iter().map(|v| held(*v)).sum::<f32>() / many)
        })
        .collect()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;

    fn sale(n: u32) -> Mark {
        Mark::for_sale(&[7; 32], &n.to_string(), 0).unwrap()
    }

    /// The promise behind every answer: chance does not reach the score.
    #[test]
    fn an_innocent_sale_is_not_named() {
        let sales: Vec<Mark> = (0..3_000).map(sale).collect();
        for kind in ["sound", "picture"] {
            // differences of every shape, among them one cell that outweighs all
            for shape in 0..4u16 {
                let differ = (0..400u16)
                    .map(|n| {
                        Some(match shape {
                            0 => 1.0,
                            1 => f32::from(n % 7) - 3.0,
                            2 => f32::from(n),
                            _ => {
                                if n == 0 {
                                    1e6
                                } else {
                                    0.1
                                }
                            }
                        })
                    })
                    .collect();
                let trace = Cells {
                    kind,
                    work: [1; 32],
                    differ,
                }
                .trace(&sales);
                assert!(trace.sales.is_empty() && trace.best < 6.0, "{trace:?}");
            }
        }
        let none = Cells {
            kind: "sound",
            work: [1; 32],
            differ: vec![None; 9],
        };
        assert_eq!(none.trace(&sales).best, 0.0);
    }

    #[test]
    fn the_source_is_named_and_so_are_two_that_mixed() {
        let sales: Vec<Mark> = (0..1_000).map(sale).collect();
        let copy = |n: usize| -> Vec<f32> {
            let mut coins = Coins::new(&sales[n], "sound", &[1; 32]);
            (0..300)
                .map(|c| if coins.toss(c) { 1.0 } else { -1.0 })
                .collect()
        };
        let cells = |differ: Vec<f32>| Cells {
            kind: "sound",
            work: [1; 32],
            differ: differ.into_iter().map(Some).collect(),
        };
        let one = cells(copy(5)).trace(&sales);
        assert_eq!(one.sales.len(), 1);
        assert_eq!(one.sales[0].0, sales[5].payload);
        // another work of the same sale has other coins
        let elsewhere = Cells {
            work: [2; 32],
            ..cells(copy(5))
        };
        assert!(elsewhere.trace(&sales).sales.is_empty());
        let both = copy(5).iter().zip(copy(9)).map(|(a, b)| a + b).collect();
        let both = cells(both).trace(&sales);
        let mut named: Vec<Payload> = both.sales.iter().map(|s| s.0).collect();
        named.sort();
        let mut meant = vec![sales[5].payload, sales[9].payload];
        meant.sort();
        assert_eq!(named, meant);
    }
}
