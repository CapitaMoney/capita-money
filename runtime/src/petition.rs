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

//! The petition door in this runtime (rule 22, ADR 0131): the rules of
//! `petition.*`, the topics – every rule of the register, and something
//! new –, and the secret ballot whose census signs and votes.

use alloc::vec::Vec;

use capita_ballot::{MembershipProof as _, MembershipPublic};
use capita_rules::alpha;
use frame_support::traits::Get;
use frame_support::weights::Weight;
use pallet_capita_ballot::WeightInfo as _;
use pallet_capita_petition::{Census, Rules, Standing};
use sp_runtime::{DispatchError, DispatchResult};

use crate::{Ballot, Runtime};

/// The answers of every petition's poll, in this order.
const ANSWERS: [&[u8]; 2] = [b"Yes", b"No"];

/// The rules of `petition.*` in `rules/alpha.toml`.
#[must_use]
pub fn rules() -> Rules {
    Rules {
        on: alpha::PETITION_ON,
        roll_every: alpha::PETITION_ROLL_EVERY.secs(),
        share: alpha::PETITION_SHARE_PPM,
        fewest: alpha::PETITION_FEWEST,
        collect: alpha::PETITION_COLLECT.secs(),
        companions: alpha::PETITION_COMPANIONS.secs(),
        topic_pause: alpha::PETITION_TOPIC_PAUSE.secs(),
        discussion: alpha::PETITION_DISCUSSION.secs(),
        report: alpha::PETITION_REPORT.secs(),
        report_ordinary: alpha::PETITION_REPORT_ORDINARY.secs(),
        proposal: alpha::PETITION_PROPOSAL.secs(),
        answer_max: alpha::PETITION_ANSWER_MAX.secs(),
        vote: alpha::PETITION_VOTE.secs(),
        quorum_share: alpha::PETITION_QUORUM_PPM,
        quorum_fewest: alpha::PETITION_FEWEST_VOTES,
        core_majority: alpha::PETITION_CORE_MAJORITY_PPM,
        per_block: alpha::PETITION_PER_BLOCK,
    }
}

/// Verified members: what signatures and votes are measured by. That number
/// leaves out members without a date of birth; whoever is in the census
/// counts in any case.
pub struct Members;

impl Get<u64> for Members {
    fn get() -> u64 {
        pallet_capita::VerifiedMembers::<Runtime>::get()
            .max(pallet_capita_ballot::Voters::<Runtime>::get().into())
    }
}

/// Every rule of the register, and something new (`petition.ordinary` says
/// which are not core).
pub struct Topics;

impl pallet_capita_petition::Topics for Topics {
    fn core(topic: &[u8]) -> Option<bool> {
        alpha::PETITION_TOPICS
            .iter()
            .find(|(id, _)| id.as_bytes() == topic)
            .map(|(_, core)| *core)
    }
}

/// The census and the polls of the secret ballot (ADR 0035).
pub struct SecretBallot;

type BallotWeights = <Runtime as pallet_capita_ballot::Config>::WeightInfo;
type Membership = <Runtime as pallet_capita_ballot::Config>::Membership;

impl pallet_capita_petition::Voting for SecretBallot {
    fn chain() -> [u8; 32] {
        Ballot::chain()
    }

    fn census() -> Census {
        Census {
            root: pallet_capita_ballot::Root::<Runtime>::get(),
            size: pallet_capita_ballot::LeafCount::<Runtime>::get(),
            version: pallet_capita_ballot::CensusVersion::<Runtime>::get(),
            voters: pallet_capita_ballot::Voters::<Runtime>::get(),
        }
    }

    fn keep(version: u32, until: u64) -> DispatchResult {
        Ballot::keep(version, until)
    }

    fn proves(proof: &[u8], public: &MembershipPublic) -> bool {
        let key = pallet_capita_ballot::VerifyingKey::<Runtime>::get();
        !key.is_empty() && Membership::verify(&key, proof, public).is_ok()
    }

    fn open_poll(
        question: Vec<u8>,
        duration: u64,
        proposal: Vec<u8>,
        basis: Vec<u8>,
    ) -> Result<u32, DispatchError> {
        let council = Ballot::ready_council().ok_or(DispatchError::Unavailable)?;
        let answers = ANSWERS.iter().map(|a| a.to_vec()).collect();
        Ballot::open_poll(council, question, answers, 1, 1, duration, proposal, basis)
    }

    fn poll(poll: u32) -> Option<Standing> {
        let poll = pallet_capita_ballot::Polls::<Runtime>::get(poll)?;
        let counts = poll
            .result
            .as_ref()
            .and_then(|r| Some((*r.first()?, *r.get(1)?)));
        Some(Standing {
            closes: poll.closes,
            count_until: poll
                .closes
                .saturating_add(alpha::VOTING_COUNT_WINDOW.secs()),
            counts,
        })
    }

    fn blank(poll: u32) {
        Ballot::blank_question(poll);
    }

    /// A ballot with one option holds the same proof and more besides.
    fn proof_weight() -> Weight {
        BallotWeights::cast(1)
    }

    /// The poll, and the search for a council that is ready.
    fn poll_weight() -> Weight {
        let looked_at = u64::from(pallet_capita_ballot::COUNCILS_LOOKED_AT);
        BallotWeights::create_poll(2).saturating_add(
            <Runtime as frame_system::Config>::DbWeight::get()
                .reads_writes(looked_at.saturating_add(8), 2),
        )
    }
}
