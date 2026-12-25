// Capita Money – capita-ballot
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Reports of ratings in the chat (ADR 0173): handed in with the same proof
//! of membership as a petition's signature ([`petition::make::proof`]).
//! "I am one of the census, and this is my only report of this month."
//!
//! [`petition::make::proof`]: crate::petition

use ark_bn254::Fr;
use ark_ff::PrimeField;
use blake2::{Blake2b512, Digest};

use crate::petition::{hashed, short};
use crate::wire::Field32;

/// The scope of the reports about month `month` of the chain whose first
/// block is `chain`: another tag every month, so that nobody can join the
/// months of one person up.
#[must_use]
pub fn scope(chain: &[u8; 32], month: u32) -> Field32 {
    let h = hashed(b"capita-ratings/report", chain, month);
    Field32::of(&Fr::from_le_bytes_mod_order(&h.finalize()))
}

/// What the proof is bound to: the month and every number of the report.
#[must_use]
pub fn digest(scope: &Field32, report: &[u8]) -> Field32 {
    let mut h = Blake2b512::new();
    h.update(b"capita-ratings/report-digest");
    h.update(scope.0);
    h.update((report.len() as u64).to_le_bytes());
    h.update(report);
    short(h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::petition::{opening_scope, signing_scope};

    #[test]
    fn a_month_shares_its_scope_with_nothing_else() {
        let chain = [2; 32];
        let here = scope(&chain, 4);
        for other in [
            scope(&chain, 5),
            scope(&[3; 32], 4),
            opening_scope(&chain, 4),
            signing_scope(&chain, 4),
        ] {
            assert_ne!(here, other);
        }
        assert_ne!(digest(&here, &[1, 2]), digest(&here, &[1, 3]));
        assert_ne!(digest(&here, &[1]), digest(&scope(&chain, 5), &[1]));
    }
}
