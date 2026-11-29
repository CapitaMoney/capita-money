// Capita Money – capita-ballot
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

//! How the count is made, behind the trait [`CountMethod`] (ADR 0034: picked
//! by name in the rules file, `voting.count_method`). The one method now,
//! [`HomomorphicElGamal`]: the chain keeps the encrypted sum of the last
//! ballot of every voter; trustees decrypt only that sum.
//!
//! A mix network (each ballot decrypted after shuffling) would be another
//! implementation next to this one: it counts write-in answers and ranked
//! choices, at the price of more work for the trustees.

use alloc::vec::Vec;

use crate::elgamal::Pair;
use crate::trustee::{check_counts, decrypted, verify_partials, Partial};
use crate::wire::{Ciphertext, Point};
use crate::Error;

/// A way to count encrypted ballots.
pub trait CountMethod {
    /// The name the rules file uses (`voting.count_method`).
    const NAME: &'static str;

    /// The running sum after `old` (the voter's earlier ballot, if any) is
    /// replaced by `new`. `sum` empty: nothing counted yet.
    fn replace(
        sum: &[Ciphertext],
        old: Option<&[Ciphertext]>,
        new: &[Ciphertext],
    ) -> Result<Vec<Ciphertext>, Error>;

    /// Checks one trustee's decryption of the sum.
    fn check_partials(
        scope: &[u8; 32],
        trustee: u16,
        share: &Point,
        sum: &[Ciphertext],
        partials: &[Partial],
    ) -> Result<(), Error>;

    /// Checks claimed counts with checked decryptions of at least
    /// `threshold` trustees.
    fn check_result(
        sum: &[Ciphertext],
        by: &[(u16, &[Partial])],
        threshold: u16,
        counts: &[u64],
    ) -> Result<(), Error>;
}

/// Exponential ElGamal, summed while encrypted.
pub struct HomomorphicElGamal;

impl CountMethod for HomomorphicElGamal {
    const NAME: &'static str = "homomorphic-elgamal";

    fn replace(
        sum: &[Ciphertext],
        old: Option<&[Ciphertext]>,
        new: &[Ciphertext],
    ) -> Result<Vec<Ciphertext>, Error> {
        if (!sum.is_empty() && sum.len() != new.len()) || old.is_some_and(|o| o.len() != new.len())
        {
            return Err(Error::Shape);
        }
        let mut out = Vec::with_capacity(new.len());
        for (option, fresh) in new.iter().enumerate() {
            let mut total = match sum.get(option) {
                Some(s) => s.pair()?,
                None => Pair::zero(),
            };
            if let Some(previous) = old.and_then(|o| o.get(option)) {
                total = total.sub(&previous.pair()?);
            }
            out.push(total.add(&fresh.pair()?).wire());
        }
        Ok(out)
    }

    fn check_partials(
        scope: &[u8; 32],
        trustee: u16,
        share: &Point,
        sum: &[Ciphertext],
        partials: &[Partial],
    ) -> Result<(), Error> {
        verify_partials(scope, trustee, share, sum, partials)
    }

    fn check_result(
        sum: &[Ciphertext],
        by: &[(u16, &[Partial])],
        threshold: u16,
        counts: &[u64],
    ) -> Result<(), Error> {
        check_counts(&decrypted(sum, by, threshold)?, counts)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
    use curve25519_dalek::scalar::Scalar;

    #[test]
    fn replacing_a_ballot_keeps_one_vote() {
        let x = Scalar::from(77u64);
        let key = x * G;
        let enc = |m: [u64; 2], r: u64| -> Vec<Ciphertext> {
            m.iter()
                .map(|v| Pair::encrypt(&key, *v, &Scalar::from(r)).wire())
                .collect()
        };
        let first = enc([1, 0], 5);
        let sum = HomomorphicElGamal::replace(&[], None, &first).unwrap();
        let other = enc([1, 0], 6);
        let sum = HomomorphicElGamal::replace(&sum, None, &other).unwrap();
        // voter one changes to option 2
        let changed = enc([0, 1], 7);
        let sum = HomomorphicElGamal::replace(&sum, Some(&first), &changed).unwrap();
        let open = |c: &Ciphertext| {
            let p = c.pair().unwrap();
            p.b - x * p.a
        };
        assert_eq!(open(&sum[0]), G);
        assert_eq!(open(&sum[1]), G);
    }
}
