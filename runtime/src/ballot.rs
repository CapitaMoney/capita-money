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

//! The secret ballot in this runtime (ADR 0035): who is a person for the
//! census, the verifying key of the first block, and the check that the
//! swappable parts wired here are the ones the rules file names (ADR 0034).

use capita_ballot::count::CountMethod;
use capita_ballot::snark::MembershipProof;
use capita_core::account::AccountStatus;
use capita_core::types::PersonId;

use crate::{AccountId, Capita};

/// The census asks `pallet-capita`: one person, one account (rules diary
/// 29), and so one leaf. Only who was verified by a document of their own
/// votes: not a child, nor somebody only vouched for (ADR 0052).
pub struct VerifiedPersons;

impl pallet_capita_ballot::Persons<AccountId> for VerifiedPersons {
    fn person(who: &AccountId) -> Option<[u8; 32]> {
        let person = Capita::person_of(&Capita::id(who.clone()))
            .filter(|_| crate::family::level(who) >= capita_rules::alpha::DOCUMENT_LEVEL)
            .map(|person| person.0);
        #[cfg(feature = "runtime-benchmarks")]
        let person = person.or_else(|| benchmark_person(who));
        person
    }

    fn until(person: &[u8; 32]) -> Option<u64> {
        voter_until(&PersonId(*person))
    }

    /// The benchmarks' persons: a mark of their own in storage, read in
    /// place of a verified account (one read, as the real check).
    #[cfg(feature = "runtime-benchmarks")]
    fn make_person(who: &AccountId) {
        let key = benchmark_key(who);
        frame_support::storage::unhashed::put_raw(&key, &[1]);
    }
}

/// The state of `who` changed: a voter whose account is closed, or whose
/// verification ended or fell below a document of their own, leaves the
/// census. For the others the census looks again when their verification
/// of now ends.
pub fn no_voter_any_more(who: &AccountId) {
    if let Some(person) = Capita::known_person(&Capita::id(who.clone())) {
        match voter_until(&person) {
            Some(until) => crate::Ballot::look_at(person.0, until),
            None => crate::Ballot::leaves(person.0, false),
        }
    }
}

/// A person goes by another identifier now (a new document): the place in
/// the census goes with them, for one person has one.
pub fn same_person(before: Option<PersonId>, now: Option<PersonId>) {
    if let (Some(before), Some(now)) = (before, now) {
        if before != now {
            crate::Ballot::renamed(before.0, now.0);
        }
    }
}

/// Until when `person` is a voter; `None`: no longer. A locked account is
/// still its person's.
fn voter_until(person: &PersonId) -> Option<u64> {
    let id = Capita::holder_of(person)?;
    let votes = Capita::person_of(&id) == Some(*person)
        && Capita::status_of(&id) != Some(AccountStatus::Closed)
        && Capita::level_of(&id).0 >= capita_rules::alpha::DOCUMENT_LEVEL;
    votes.then(|| Capita::level_until(&id).map_or(u64::MAX, |until| until.secs()))
}

#[cfg(feature = "runtime-benchmarks")]
fn benchmark_key(who: &AccountId) -> alloc::vec::Vec<u8> {
    let mut key = b":bench:person:".to_vec();
    key.extend_from_slice(who.as_ref());
    key
}

#[cfg(feature = "runtime-benchmarks")]
fn benchmark_person(who: &AccountId) -> Option<[u8; 32]> {
    frame_support::storage::unhashed::get_raw(&benchmark_key(who))
        .map(|_| sp_core::hashing::blake2_256(who.as_ref()))
}

/// The verifying key of the census proof of the test chains (single-party
/// test setup: `crates/capita-ballot/examples/test_setup.rs`). The app holds
/// the proving key that belongs to it.
pub const TEST_VERIFYING_KEY: &[u8] =
    include_bytes!("../../crates/capita-ballot/keys/census-20.vk");

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

// The rules file picks the parts by name; this runtime is built with these.
const _: () = assert!(
    same(
        capita_rules::alpha::VOTING_PROOF_SYSTEM,
        <capita_ballot::Groth16Poseidon as MembershipProof>::NAME
    ),
    "voting.proof_system names another membership proof than the runtime wires"
);
const _: () = assert!(
    same(
        capita_rules::alpha::VOTING_COUNT_METHOD,
        <capita_ballot::HomomorphicElGamal as CountMethod>::NAME
    ),
    "voting.count_method names another count method than the runtime wires"
);
// The test keys are made for a census of depth 20.
const _: () = assert!(
    capita_rules::alpha::VOTING_CENSUS_DEPTH == 20,
    "voting.census_depth changed: make new keys (test_setup) and name them here"
);
