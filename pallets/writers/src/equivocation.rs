// Capita Money – pallet-capita-writers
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
//
// The shape of the report system follows the BABE pallet of the Polkadot SDK
// (`frame/babe/src/equivocation.rs`, Apache-2.0); Aura has none, the code
// here is new.

//! A writer that wrote two blocks for one slot (ADR 0049).
//!
//! Aura gives each slot one writer. A node that signs two different blocks
//! for its slot – usually the same keys running on two machines, sometimes
//! an attack – splits the chain. Any node that sees both blocks reports
//! them ([`BlockEquivocationProof`]); the chain checks the two signatures
//! and that the key wrote in that shift (a proof of `pallet-session`'s
//! historical part), and hands the offence to `pallet-offences`, which
//! counts each one once and calls [`crate::Pallet`] as the handler: the
//! person is barred from writing, the node's keys are removed.
//!
//! GRANDPA votes signed twice take the same road through the GRANDPA
//! pallet's own report system.

use alloc::vec::Vec;
use codec::{Decode, Encode};
use frame_support::traits::{Get, KeyOwnerProofSystem};
use frame_system::pallet_prelude::HeaderFor;
use sp_consensus_aura::AURA_ENGINE_ID;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionValidityError};
use sp_runtime::{DigestItem, DispatchError, KeyTypeId, Perbill, RuntimeAppPublic};
use sp_session::{GetSessionNumber, GetValidatorCount};
use sp_staking::offence::{Kind, Offence, OffenceReportSystem, ReportOffence};
use sp_staking::SessionIndex;

pub use sp_consensus_slots::{EquivocationProof as BlockEquivocationProof, Slot};

use crate::{Call, Config, Error, Pallet};

/// Whether `header` was sealed for `slot` by `key`: its Aura pre-digest
/// names `slot`, its last digest item is an Aura seal, and the seal is the
/// key's signature of the header without it (what Aura signs).
pub fn sealed_by<H, A>(header: &H, slot: Slot, key: &A) -> bool
where
    H: sp_runtime::traits::Header,
    A: RuntimeAppPublic,
{
    let mut header = header.clone();
    let Some(DigestItem::Seal(engine, signature)) = header.digest_mut().pop() else {
        return false;
    };
    if engine != AURA_ENGINE_ID {
        return false;
    }
    let Ok(signature) = A::Signature::decode(&mut &signature[..]) else {
        return false;
    };
    let pre_slot = header
        .digest()
        .logs()
        .iter()
        .find_map(|item| item.pre_runtime_try_to::<Slot>(&AURA_ENGINE_ID));
    pre_slot == Some(slot) && key.verify(&header.hash(), &signature)
}

/// Whether `proof` shows two different blocks, both sealed for its slot by
/// its offender.
pub fn check_block_equivocation_proof<H, A>(proof: &BlockEquivocationProof<H, A>) -> bool
where
    H: sp_runtime::traits::Header,
    A: RuntimeAppPublic,
{
    proof.first_header.hash() != proof.second_header.hash()
        && sealed_by(&proof.first_header, proof.slot, &proof.offender)
        && sealed_by(&proof.second_header, proof.slot, &proof.offender)
}

/// Two blocks of one writer for one slot, as `pallet-offences` keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct BlockEquivocationOffence<Offender> {
    /// The slot both blocks were written for.
    pub slot: Slot,
    /// The shift of that slot.
    pub session_index: SessionIndex,
    /// How many wrote in that shift.
    pub validator_set_count: u32,
    /// Who wrote them.
    pub offender: Offender,
}

impl<Offender: Clone> Offence<Offender> for BlockEquivocationOffence<Offender> {
    const ID: Kind = *b"capita:aura:equi";
    type TimeSlot = Slot;

    fn offenders(&self) -> Vec<Offender> {
        alloc::vec![self.offender.clone()]
    }

    fn session_index(&self) -> SessionIndex {
        self.session_index
    }

    fn validator_set_count(&self) -> u32 {
        self.validator_set_count
    }

    fn time_slot(&self) -> Self::TimeSlot {
        self.slot
    }

    /// Nothing is taken: there is no stake (rules diary 31). The handler
    /// bars the writer instead.
    fn slash_fraction(&self, _offenders_count: u32) -> Perbill {
        Perbill::zero()
    }
}

/// The report system for two blocks of one writer for one slot: published
/// as a transaction without signer from the node that saw them, checked in
/// full before the pool takes it, handed to `pallet-offences` (`R`) with the
/// key's owner as `pallet-session`'s historical part (`P`) proves it.
pub struct EquivocationReportSystem<T, R, P, L>(core::marker::PhantomData<(T, R, P, L)>);

type Evidence<T> = (
    BlockEquivocationProof<HeaderFor<T>, <T as Config>::AuthorityId>,
    <T as Config>::KeyOwnerProof,
);

impl<T, R, P, L> EquivocationReportSystem<T, R, P, L>
where
    T: Config,
    R: ReportOffence<
        T::AccountId,
        P::IdentificationTuple,
        BlockEquivocationOffence<P::IdentificationTuple>,
    >,
    P: KeyOwnerProofSystem<(KeyTypeId, T::AuthorityId), Proof = T::KeyOwnerProof>,
    P::IdentificationTuple: Clone,
{
    /// The offence the evidence proves, or why it proves none.
    fn offence(
        evidence: Evidence<T>,
    ) -> Result<BlockEquivocationOffence<P::IdentificationTuple>, Error<T>> {
        let (proof, key_owner_proof) = evidence;
        if !check_block_equivocation_proof(&proof) {
            return Err(Error::<T>::InvalidEquivocationProof);
        }
        let session_index = key_owner_proof.session();
        // the key must have written in the shift of that slot, not in another
        if !Pallet::<T>::slot_in_shift(proof.slot, session_index) {
            return Err(Error::<T>::InvalidKeyOwnershipProof);
        }
        let validator_set_count = key_owner_proof.validator_count();
        let offender = P::check_proof(
            (<T::AuthorityId as RuntimeAppPublic>::ID, proof.offender),
            key_owner_proof,
        )
        .ok_or(Error::<T>::InvalidKeyOwnershipProof)?;
        Ok(BlockEquivocationOffence {
            slot: proof.slot,
            session_index,
            validator_set_count,
            offender,
        })
    }
}

impl<T, R, P, L> OffenceReportSystem<Option<T::AccountId>, Evidence<T>>
    for EquivocationReportSystem<T, R, P, L>
where
    T: Config,
    R: ReportOffence<
        T::AccountId,
        P::IdentificationTuple,
        BlockEquivocationOffence<P::IdentificationTuple>,
    >,
    P: KeyOwnerProofSystem<(KeyTypeId, T::AuthorityId), Proof = T::KeyOwnerProof>,
    P::IdentificationTuple: Clone,
    L: Get<u64>,
{
    type Longevity = L;

    fn publish_evidence(evidence: Evidence<T>) -> Result<(), ()> {
        use frame_system::offchain::SubmitTransaction;
        let (proof, key_owner_proof) = evidence;
        let call = Call::<T>::report_block_equivocation {
            proof: alloc::boxed::Box::new(proof),
            key_owner_proof,
        };
        SubmitTransaction::<T, Call<T>>::submit_transaction(T::create_bare(call.into()))
    }

    /// The whole check, not only the key: the pool takes no report that
    /// would fail in the block.
    fn check_evidence(evidence: Evidence<T>) -> Result<(), TransactionValidityError> {
        let offence = Self::offence(evidence).map_err(|_| InvalidTransaction::BadProof)?;
        if R::is_known_offence(&[offence.offender], &offence.slot) {
            return Err(InvalidTransaction::Stale.into());
        }
        Ok(())
    }

    fn process_evidence(
        reporter: Option<T::AccountId>,
        evidence: Evidence<T>,
    ) -> Result<(), DispatchError> {
        let offence = Self::offence(evidence)?;
        R::report_offence(reporter.into_iter().collect(), offence)
            .map_err(|_| Error::<T>::DuplicateOffenceReport)?;
        Ok(())
    }
}

/// Where the chain notes a stall of finality: the runtime hands it to
/// GRANDPA, which forces the change to the next writers at the next shift.
pub trait Stall<BlockNumber> {
    /// Finality has stood still: the next writers take over `delay` blocks
    /// after the next shift starts and vote on from block `from`.
    /// `change_dropped`: the change of writers at the start of the shift
    /// that ended was never final – GRANDPA's nodes drop it when the forced
    /// change comes.
    fn note(delay: BlockNumber, from: BlockNumber, change_dropped: bool);
}

impl<BlockNumber> Stall<BlockNumber> for () {
    fn note(_delay: BlockNumber, _from: BlockNumber, _change_dropped: bool) {}
}

/// From the finality reports of a shift (`(block, finalized)` of each
/// writer's last report), whether finality stands still: at least one
/// writer reported within the last `window` blocks before `now`, and more
/// than half of those saw no final block for more than `window` blocks.
/// Answers the lowest final block they saw: a liar can only push it down,
/// which makes the next writers vote again over blocks already final –
/// harmless; a final block higher than some node's own would make that
/// node refuse the forced change (ADR 0049).
pub fn stalled<N>(reports: &[(N, N)], now: N, window: N) -> Option<N>
where
    N: Copy + Ord + sp_runtime::Saturating,
{
    let recent: Vec<(N, N)> = reports
        .iter()
        .copied()
        .filter(|(at, _)| now.saturating_sub(*at) <= window)
        .collect();
    if recent.is_empty() {
        return None;
    }
    let behind = recent
        .iter()
        .filter(|(at, finalized)| at.saturating_sub(*finalized) > window)
        .count();
    if behind.saturating_mul(2) <= recent.len() {
        return None;
    }
    recent.iter().map(|(_, finalized)| *finalized).min()
}
