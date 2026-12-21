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

//! Who writes the blocks (rules diary 31, `docs/adr/0033-layered-node-network.md`):
//! the glue between `pallet-capita-writers` and `pallet-session`.
//!
//! - A person is a member of Duniter's identities (not the creator of
//!   identities, which nobody holds a key for); the person's number is the
//!   identity index – one person, one seat.
//! - Node keys are the session keys (Aura + GRANDPA) of `pallet-session`.
//!   They are set only through `writers.join`, which checks the proof of
//!   the keys; the session pallet's own calls are closed
//!   ([`NoDirectSessionCalls`]), so that the two never disagree.
//! - The session pallet asks [`Shifts`] for the writers of each shift.

use alloc::vec::Vec;
use codec::Encode;
use frame_support::traits::tokens::{
    fungible, DepositConsequence, Fortitude, Preservation, Provenance, WithdrawConsequence,
};
use frame_support::traits::Contains;
use sp_consensus_aura::sr25519::AuthorityId as AuraId;
use sp_runtime::traits::OpaqueKeys as _;
use sp_runtime::DispatchError;

use super::genesis_config_presets::CREATOR_IDTY;
use super::{
    AccountId, Identity, IdtyIndex, Membership, Runtime, RuntimeCall, RuntimeHoldReason,
    SessionKeys, UncheckedExtrinsic, Writers,
};

/// The session index, as `pallet-session` counts: the number of a shift.
type SessionIndex = pallet_capita_writers::ShiftIndex;

/// Persons: members of Duniter's identities.
pub struct DuniterPersons;

impl pallet_capita_writers::Persons<AccountId, IdtyIndex> for DuniterPersons {
    fn person_of(who: &AccountId) -> Option<IdtyIndex> {
        let idty_index = Identity::identity_index_of(who)?;
        (idty_index != CREATOR_IDTY && Membership::is_member(&idty_index)).then_some(idty_index)
    }

    fn is_person(person: &IdtyIndex, who: &AccountId) -> bool {
        Self::person_of(who) == Some(*person)
    }
}

/// Node keys: the session keys of `pallet-session`.
pub struct SessionNodeKeys;

impl pallet_capita_writers::NodeKeys<AccountId, AuraId> for SessionNodeKeys {
    type Keys = SessionKeys;

    fn register(who: &AccountId, keys: SessionKeys, proof: &[u8]) -> Result<AuraId, DispatchError> {
        if !who.using_encoded(|owner| keys.ownership_proof_is_valid(owner, proof)) {
            return Err(pallet_session::Error::<Runtime>::InvalidProof.into());
        }
        let aura = keys.aura.clone();
        <pallet_session::Pallet<Runtime> as pallet_session::SessionInterface>::set_keys(who, keys)?;
        Ok(aura)
    }

    fn unregister(who: &AccountId) {
        // no keys: nothing to remove
        let _ =
            <pallet_session::Pallet<Runtime> as pallet_session::SessionInterface>::purge_keys(who);
    }

    fn has_keys(who: &AccountId) -> bool {
        pallet_session::NextKeys::<Runtime>::contains_key(who)
    }
}

/// Shifts whose writers stay provable (`pallet-session` historical): four
/// weeks of one-hour shifts.
pub const KEEP_SHIFTS: SessionIndex = 28 * 24;

/// The slot of the block now, from its Aura pre-digest (the block's own,
/// whatever the order of the pallets' hooks).
pub struct AuraSlot;

impl frame_support::traits::Get<pallet_capita_writers::Slot> for AuraSlot {
    fn get() -> pallet_capita_writers::Slot {
        frame_system::Pallet::<Runtime>::digest()
            .logs()
            .iter()
            .find_map(|item| {
                item.pre_runtime_try_to::<pallet_capita_writers::Slot>(
                    &sp_consensus_aura::AURA_ENGINE_ID,
                )
            })
            .unwrap_or_default()
    }
}

/// A stall of finality goes to GRANDPA: at the next shift change it forces
/// the change to the next writers, `delay` blocks later, voting on from
/// block `from` – what root's `grandpa.note_stalled` does, without root
/// (ADR 0049).
///
/// GRANDPA's nodes drop a change that was never final when a forced one
/// comes, and count one set on (`set_id + 1`); the runtime counted the
/// dropped one already. So when the change at the start of the shift that
/// ended is dropped, the runtime takes its count back: the forced change
/// then gets the number the nodes give it, and reports of votes signed
/// twice keep matching the nodes' set numbers. (The forced change is
/// scheduled in the same block and cannot fail there: no change is pending
/// at a shift start, and forced ones are hours apart.)
pub struct GrandpaStall;

impl pallet_capita_writers::Stall<super::BlockNumber> for GrandpaStall {
    fn note(delay: super::BlockNumber, from: super::BlockNumber, change_dropped: bool) {
        if change_dropped {
            let set_id = pallet_grandpa::CurrentSetId::<Runtime>::get();
            // the session pallet counts the new shift already
            let ended = pallet_session::CurrentIndex::<Runtime>::get().saturating_sub(1);
            // the set now began with the shift that ended: its forerunner
            // was last responsible for the shift before
            let began_then = set_id
                .checked_sub(1)
                .and_then(pallet_grandpa::SetIdSession::<Runtime>::get)
                .is_some_and(|last| ended.checked_sub(1) == Some(last));
            if began_then {
                pallet_grandpa::CurrentSetId::<Runtime>::put(set_id - 1);
            }
        }
        pallet_grandpa::Stalled::<Runtime>::put((delay, from));
    }
}

/// The writers of each shift, for `pallet-session` (through its historical
/// part, which notes a root of each shift's keys).
pub struct Shifts;

impl pallet_session::historical::SessionManager<AccountId, ()> for Shifts {
    fn new_session(new_index: SessionIndex) -> Option<Vec<(AccountId, ())>> {
        Writers::plan(new_index).map(identified)
    }

    fn new_session_genesis(_new_index: SessionIndex) -> Option<Vec<(AccountId, ())>> {
        Writers::plan_genesis().map(identified)
    }

    fn end_session(end_index: SessionIndex) {
        pallet_session::historical::Pallet::<Runtime>::prune_up_to(
            end_index.saturating_sub(KEEP_SHIFTS),
        );
    }

    fn start_session(start_index: SessionIndex) {
        Writers::start(start_index)
    }
}

/// The same without identification: required beside the historical one,
/// which is the one the session pallet calls.
impl pallet_session::SessionManager<AccountId> for Shifts {
    fn new_session(new_index: SessionIndex) -> Option<Vec<AccountId>> {
        Writers::plan(new_index)
    }

    fn new_session_genesis(_new_index: SessionIndex) -> Option<Vec<AccountId>> {
        Writers::plan_genesis()
    }

    fn end_session(end_index: SessionIndex) {
        <Self as pallet_session::historical::SessionManager<AccountId, ()>>::end_session(end_index)
    }

    fn start_session(start_index: SessionIndex) {
        Writers::start(start_index)
    }
}

fn identified(writers: Vec<AccountId>) -> Vec<(AccountId, ())> {
    writers.into_iter().map(|writer| (writer, ())).collect()
}

/// A writer is identified by its account alone: there is no stake behind it.
pub struct Identified;

impl sp_runtime::traits::Convert<AccountId, Option<()>> for Identified {
    fn convert(_: AccountId) -> Option<()> {
        Some(())
    }
}

/// Every call but those of `pallet-session`: node keys are set through
/// `writers.join` only. Root is not held by the filter.
pub struct NoDirectSessionCalls;

impl Contains<RuntimeCall> for NoDirectSessionCalls {
    fn contains(call: &RuntimeCall) -> bool {
        !matches!(call, RuntimeCall::Session(_))
    }
}

/// Heartbeats leave the node's offchain worker as transactions without
/// signer.
impl<LocalCall> frame_system::offchain::CreateTransactionBase<LocalCall> for Runtime
where
    RuntimeCall: From<LocalCall>,
{
    type RuntimeCall = RuntimeCall;
    type Extrinsic = UncheckedExtrinsic;
}

impl<LocalCall> frame_system::offchain::CreateBare<LocalCall> for Runtime
where
    RuntimeCall: From<LocalCall>,
{
    fn create_bare(call: RuntimeCall) -> UncheckedExtrinsic {
        UncheckedExtrinsic::new_bare(call)
    }
}

/// No money behind session keys: `pallet-session` holds a deposit when keys
/// are set, and the deposit here is zero of a currency nobody holds. The
/// chain takes no fees and no deposits (rules diary 12, 32); balances are
/// kept by `pallet-capita`, which this does not touch.
pub struct NoDeposit;

impl fungible::Inspect<AccountId> for NoDeposit {
    type Balance = u64;
    fn total_issuance() -> u64 {
        0
    }
    fn minimum_balance() -> u64 {
        0
    }
    fn total_balance(_: &AccountId) -> u64 {
        0
    }
    fn balance(_: &AccountId) -> u64 {
        0
    }
    fn reducible_balance(_: &AccountId, _: Preservation, _: Fortitude) -> u64 {
        0
    }
    fn can_deposit(_: &AccountId, _: u64, _: Provenance) -> DepositConsequence {
        DepositConsequence::Success
    }
    fn can_withdraw(_: &AccountId, _: u64) -> WithdrawConsequence<u64> {
        WithdrawConsequence::Success
    }
}

impl fungible::Unbalanced<AccountId> for NoDeposit {
    fn handle_dust(_: fungible::Dust<AccountId, Self>) {}
    fn write_balance(_: &AccountId, _: u64) -> Result<Option<u64>, DispatchError> {
        Ok(None)
    }
    fn set_total_issuance(_: u64) {}
}

impl fungible::Mutate<AccountId> for NoDeposit {}

impl fungible::hold::Inspect<AccountId> for NoDeposit {
    type Reason = RuntimeHoldReason;
    fn total_balance_on_hold(_: &AccountId) -> u64 {
        0
    }
    fn balance_on_hold(_: &Self::Reason, _: &AccountId) -> u64 {
        0
    }
}

impl fungible::hold::Unbalanced<AccountId> for NoDeposit {
    fn set_balance_on_hold(_: &Self::Reason, _: &AccountId, _: u64) -> Result<(), DispatchError> {
        Ok(())
    }
}

impl fungible::hold::Mutate<AccountId> for NoDeposit {}
