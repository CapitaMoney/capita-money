// Capita Money – runtime of the test chain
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

//! Ratings in the chat on this chain (task 2.73, ADR 0173): the rules of
//! `ratings.*`, and the secret ballot whose census hands in the reports.

use capita_ballot::{Field32, MembershipPublic};
use capita_ratings::Limits;
use capita_rules::alpha;
use frame_support::weights::Weight;
use pallet_capita_petition::Voting as Door;
use pallet_capita_ratings::Rules;
use sp_runtime::DispatchResult;

/// The rules of `ratings.*` in `rules/alpha.toml`.
#[must_use]
pub fn rules() -> Rules {
    Rules {
        on: alpha::RATINGS_ON,
        period: alpha::RATINGS_PERIOD.secs(),
        fewest: alpha::RATINGS_FEWEST_PEOPLE,
        limits: Limits {
            kinds: alpha::RATINGS_KINDS,
            per_row: alpha::RATINGS_PER_ROW,
        },
        per_block: alpha::RATINGS_PER_BLOCK,
    }
}

/// The census of the secret ballot (ADR 0035), as the petition door uses it.
pub struct SecretBallot;

impl pallet_capita_ratings::Census for SecretBallot {
    fn chain() -> [u8; 32] {
        <crate::petition::SecretBallot as Door>::chain()
    }

    fn now() -> (Field32, u32, u32, u32) {
        let now = <crate::petition::SecretBallot as Door>::census();
        (now.root, now.size, now.version, now.voters)
    }

    fn keep(version: u32, until: u64) -> DispatchResult {
        <crate::petition::SecretBallot as Door>::keep(version, until)
    }

    fn proves(proof: &[u8], public: &MembershipPublic) -> bool {
        <crate::petition::SecretBallot as Door>::proves(proof, public)
    }

    fn proof_weight() -> Weight {
        <crate::petition::SecretBallot as Door>::proof_weight()
    }
}
