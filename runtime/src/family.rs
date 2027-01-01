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

//! Children (owner A′ 2026-12-13, `docs/adr/0052-children.md`).
//!
//! Wiring only. `pallet-capita-family` knows which account is a child's and
//! who leads it; the credential pallet asks it whether a move is a child
//! passing its own check, and tells it of moves.

use capita_core::account::AccountStatus;
use capita_core::types::Date;
use capita_credential::types::{Claim, Signature};
use frame_support::dispatch::DispatchResult;
use frame_support::traits::Contains;
use frame_support::weights::Weight;
use pallet_capita::WeightInfo as _;
use pallet_capita_credential::WeightInfo as _;

use crate::{AccountId, Capita, Credential, Family, Runtime, RuntimeCall, RuntimeOrigin};

/// The families for the credential pallet.
pub struct Families;

impl pallet_capita_credential::Families<AccountId> for Families {
    fn leaves_home(from: &AccountId, claim: &Claim) -> bool {
        Family::leaves_home(from, claim)
    }

    fn may_ask(from: &AccountId, claim: &Claim) -> bool {
        Family::may_ask(from, claim)
    }

    fn may_go(from: &AccountId, claim: &Claim) -> bool {
        Family::may_go(from, claim)
    }

    fn moved(from: &AccountId, to: &AccountId) {
        Family::moved(from, to);
    }

    fn admits(who: &AccountId, claim: &Claim) -> bool {
        Family::admit(who, claim)
    }

    fn weight() -> Weight {
        // With what a move costs the holds (reserved kudos, purchases).
        Family::weight().saturating_add(<crate::kudos::Holders as pallet_capita::Holds>::weight())
    }
}

/// Whether the account of `who` is in normal operation.
fn active(who: &AccountId) -> bool {
    Capita::status_of(&Capita::id(who.clone())) == Some(AccountStatus::Active)
}

/// The verification level `who` has now: the claim that counts, zero if it
/// ran out or the account is not in normal operation.
pub fn level(who: &AccountId) -> u8 {
    let id = Capita::id(who.clone());
    if !active(who) {
        return 0;
    }
    Capita::level_of(&id).0
}

/// Claims and accounts for the family pallet.
pub struct Ledger;

impl pallet_capita_family::Ledger<AccountId> for Ledger {
    fn now() -> u64 {
        Capita::now().secs()
    }

    fn level(who: &AccountId) -> u8 {
        level(who)
    }

    fn born(who: &AccountId) -> Option<Date> {
        pallet_capita::Accounts::<Runtime>::get(Capita::id(who.clone()))?.born
    }

    fn active(who: &AccountId) -> bool {
        active(who)
    }

    fn closed(who: &AccountId) -> bool {
        Capita::status_of(&Capita::id(who.clone())) == Some(AccountStatus::Closed)
    }

    fn today(who: &AccountId) -> AccountId {
        // Every move takes its waiting time: nobody makes this many.
        const MOST: usize = 256;
        let mut id = Capita::id(who.clone());
        for _ in 0..MOST {
            match pallet_capita::MovedTo::<Runtime>::get(id) {
                Some(to) => id = to,
                None => break,
            }
        }
        AccountId::from(id.0)
    }

    fn lives(who: &AccountId) -> bool {
        // Waiting to take over a child's account counts: its money comes.
        !Self::closed(who)
            && (Capita::has_person(&Capita::id(who.clone()))
                || pallet_capita_credential::MoveOf::<Runtime>::contains_key(who))
    }

    fn open(who: &AccountId) -> DispatchResult {
        if Capita::status_of(&Capita::id(who.clone())).is_some() {
            return Ok(());
        }
        Capita::open(RuntimeOrigin::signed(who.clone()))
    }

    fn present(who: &AccountId, claim: Claim, signature: Signature) -> DispatchResult {
        Credential::present(RuntimeOrigin::signed(who.clone()), claim, signature, None)
    }

    fn request_move(who: &AccountId, claim: Claim, signature: Signature) -> DispatchResult {
        Credential::request_move(RuntimeOrigin::signed(who.clone()), claim, signature, None)
    }

    fn weight() -> Weight {
        type Claims = pallet_capita_credential::weights::SubstrateWeight<Runtime>;
        pallet_capita::weights::SubstrateWeight::<Runtime>::open()
            .saturating_add(Claims::present())
            .saturating_add(Claims::request_move())
            .saturating_add(Claims::complete_move())
            .saturating_add(Claims::stop_move())
            .saturating_add(<crate::identity::CapitaRules as pallet_capita_credential::Rules<
                AccountId,
            >>::weight())
    }
}

/// What a parent may do with a child's account: receive what is due, spend
/// it on raising the child, and object to a move. Everything else – vote,
/// sell, chat, vouch, lend, close – is not for children.
pub struct ChildCalls;

impl Contains<RuntimeCall> for ChildCalls {
    fn contains(call: &RuntimeCall) -> bool {
        SpendingCalls::contains(call)
            || ObjectingCalls::contains(call)
            || matches!(call, RuntimeCall::Capita(pallet_capita::Call::claim { .. }))
    }
}

/// Of these, what a parent may do while their own account is locked.
pub struct ObjectingCalls;

impl Contains<RuntimeCall> for ObjectingCalls {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::Credential(pallet_capita_credential::Call::stop_move { .. })
        )
    }
}

/// Who depends on an account, for the ledger: children.
pub struct Dependants;

impl pallet_capita::Dependants for Dependants {
    fn any(who: &capita_core::types::AccountId) -> bool {
        Family::leads(&AccountId::from(who.0))
    }

    /// A family of 50; whoever leads more costs the block a little more.
    fn weight() -> Weight {
        <Runtime as frame_system::Config>::DbWeight::get().reads(151)
    }
}

/// Of these, what spends the child's money (`issuance.kids.hold_until_age`).
pub struct SpendingCalls;

impl Contains<RuntimeCall> for SpendingCalls {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::Capita(pallet_capita::Call::transfer { .. })
        )
    }
}
