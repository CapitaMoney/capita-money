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

//! Identities by credentials: Duniter's identity and membership pallets,
//! steered by `pallet-capita-credential` instead of a web of trust.
//!
//! Wiring only (`docs/adr/0011-identity-by-credentials.md`). In Duniter a
//! member certifies a newcomer, and a distance rule decides who is a member.
//! Here an identity service states who is a person, and the credential
//! pallet decides what counts. The two Duniter pallets are used unchanged:
//! everything below reaches them through their calls, their public
//! functions and the handler types of their configuration.

use alloc::vec::Vec;

use capita_core::account::AccountStatus;
use capita_core::attributes::Attestation;
use capita_core::issuance::years::StepKind;
use capita_core::types::PersonId;
use frame_support::pallet_prelude::{DispatchError, DispatchResult};
use frame_support::weights::Weight;
use frame_support::PalletId;
use pallet_identity::{IdtyName, IdtyStatus, RemovalReason};
use pallet_membership::MembershipRemovalReason;
use sp_runtime::traits::AccountIdConversion;

use crate::{
    AccountId, Capita, Credential, Identity, IdtyIndex, Membership, Runtime, RuntimeOrigin,
};

/// Duniter's identity pallet lets only a member identity create another
/// one: the first certifier. On this chain that member is no person but
/// this account, which nobody holds a key for; the runtime acts through it
/// when a claim was accepted. It is identity 1 of the genesis block.
pub const CREDENTIAL_PALLET_ID: PalletId = PalletId(*b"cap/cred");

/// Name of the identity of [`creator`].
pub const CREATOR_NAME: &str = "capita-credentials";

/// The account in whose name identities are created.
pub fn creator() -> AccountId {
    CREDENTIAL_PALLET_ID.into_account_truncating()
}

/// The name an identity gets when its holder chooses none: `0x` and the
/// first 20 bytes of the account in hexadecimal. Chosen names may not start
/// with `0x`, so nobody can take the derived name of somebody else.
pub fn derived_name(who: &AccountId) -> IdtyName {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes: &[u8; 32] = who.as_ref();
    let mut name = Vec::with_capacity(42);
    name.extend_from_slice(b"0x");
    for byte in bytes.iter().take(20) {
        name.push(HEX[usize::from(byte >> 4)]);
        name.push(HEX[usize::from(byte & 0x0f)]);
    }
    IdtyName(name)
}

fn owner(idty_index: IdtyIndex) -> Option<AccountId> {
    Identity::identity(idty_index).map(|value| value.owner_key)
}

/// The identities of the chain for the credential pallet: Duniter's.
pub struct DuniterIdentities;

impl pallet_capita_credential::Memberships<AccountId> for DuniterIdentities {
    fn grant(who: &AccountId, name: Option<&[u8]>) -> DispatchResult {
        let idty_index = match Identity::identity_index_of(who) {
            Some(idty_index) => idty_index,
            None => {
                Identity::create_identity(RuntimeOrigin::signed(creator()), who.clone())?;
                Identity::identity_index_of(who)
                    .ok_or(DispatchError::Other("identity was not created"))?
            }
        };
        let status = Identity::identity(idty_index)
            .ok_or(DispatchError::Other("identity was not created"))?
            .status;
        match status {
            // Final in Duniter's life cycle of an identity.
            IdtyStatus::Revoked => return Err(DispatchError::Other("identity revoked")),
            IdtyStatus::Unconfirmed => {
                let name = match name {
                    Some(name) if name.starts_with(b"0x") => {
                        return Err(DispatchError::Other("names starting with 0x are reserved"))
                    }
                    Some(name) => IdtyName(name.to_vec()),
                    None => derived_name(who),
                };
                Identity::confirm_identity(RuntimeOrigin::signed(who.clone()), name)?;
            }
            IdtyStatus::Unvalidated | IdtyStatus::Member | IdtyStatus::NotMember => {}
        }
        if Membership::is_member(&idty_index) {
            Membership::try_renew_membership(idty_index)
        } else {
            Membership::try_add_membership(idty_index)
        }
    }

    fn withdraw(who: &AccountId) {
        if let Some(idty_index) = Identity::identity_index_of(who) {
            Membership::do_remove_membership(idty_index, MembershipRemovalReason::Revoked);
        }
    }

    /// The person moved to another account: the identity is removed, not
    /// revoked – a revocation would lock the account and say something
    /// went wrong. Its membership goes with it (`CredentialLink`); its name
    /// stays taken.
    fn retire(who: &AccountId) {
        if let Some(idty_index) = Identity::identity_index_of(who) {
            Identity::do_remove_identity(idty_index, RemovalReason::Root);
        }
    }
}

/// The monetary rules for the credential pallet: `pallet-capita`.
pub struct CapitaRules;

impl pallet_capita_credential::Rules<AccountId> for CapitaRules {
    fn attest(who: &AccountId, attestation: Option<Attestation>) -> DispatchResult {
        let id = Capita::id(who.clone());
        let before = Capita::known_person(&id);
        Capita::do_attest(id, attestation)?;
        crate::ballot::same_person(before, Capita::known_person(&id));
        crate::ballot::no_voter_any_more(who);
        // The first ID behind this account: what was sold without one is
        // the person's now, the violations as well (ADR 0153).
        if before.is_none() && Capita::has_person(&id) {
            let first = crate::Market::first(&id);
            crate::Works::known(&first);
            crate::Market::known(&first);
        }
        Ok(())
    }

    fn weight() -> frame_support::weights::Weight {
        // A move accounts two accounts.
        crate::Ballot::leaving_weight()
            .saturating_add(Capita::years_weight())
            .saturating_add(Capita::years_weight())
            .saturating_add(crate::Works::known_weight())
            .saturating_add(crate::Market::known_weight())
            // the desks of both keys (ADR 0196)
            .saturating_add(<Runtime as frame_system::Config>::DbWeight::get().reads_writes(2, 2))
    }

    fn prove(who: &AccountId, step: StepKind) -> DispatchResult {
        Capita::do_prove(Capita::id(who.clone()), step)
    }

    fn prove_weight() -> frame_support::weights::Weight {
        Capita::claim_weight()
    }

    fn status(who: &AccountId) -> Option<AccountStatus> {
        Capita::status_of(&Capita::id(who.clone()))
    }

    fn can_take(who: &AccountId) -> bool {
        let id = Capita::id(who.clone());
        // Works and sales of a shop name the key they began with: they would
        // be nobody's afterwards (ADR 0153). The old account needs a key
        // without a shop.
        Capita::status_of(&id) == Some(AccountStatus::Active)
            && !Capita::has_person(&id)
            && !crate::Works::has_shop(&crate::Market::first(&id))
    }

    fn set_status(who: &AccountId, status: AccountStatus) -> DispatchResult {
        Capita::do_set_status(Capita::id(who.clone()), status)
    }

    fn holder(person: &PersonId) -> Option<AccountId> {
        Capita::holder_of(person).map(|id| AccountId::from(id.0))
    }

    fn rested(who: &AccountId) -> bool {
        pallet_capita::Rested::<Runtime>::contains_key(Capita::id(who.clone()))
    }

    fn move_account(from: &AccountId, to: &AccountId, attestation: &Attestation) -> DispatchResult {
        let before = Capita::known_person(&Capita::id(from.clone()));
        // Sealed words went to the old phone: whoever has it reads no more.
        crate::Deciders::forget(from);
        crate::Deciders::forget(to);
        Capita::do_move(
            Capita::id(from.clone()),
            Capita::id(to.clone()),
            attestation,
        )?;
        // The voting secret lies on the old phone: who found it must not
        // vote with it. The new phone joins anew.
        crate::ballot::same_person(before, Some(attestation.person));
        crate::Ballot::leaves(attestation.person.0, true);
        Ok(())
    }
}

/// The moves to a new key that wait, for the ledger.
pub struct WaitingMoves;

impl pallet_capita::Moves for WaitingMoves {
    fn lock(who: &capita_core::types::AccountId, was_locked: bool) -> Option<AccountStatus> {
        crate::Credential::relock(&AccountId::from(who.0), was_locked)
    }

    fn keep_lock(who: &capita_core::types::AccountId) {
        crate::Credential::keep_lock(&AccountId::from(who.0));
    }

    fn closed(who: &capita_core::types::AccountId) {
        let who = AccountId::from(who.0);
        crate::Credential::account_closed(&who);
        crate::ballot::no_voter_any_more(&who);
        crate::Deciders::forget(&who);
    }

    fn weight() -> frame_support::weights::Weight {
        // Two moves at most: the one from the account and the one to it.
        <pallet_capita_credential::weights::SubstrateWeight<Runtime> as pallet_capita_credential::WeightInfo>::stop_move()
            .saturating_mul(2)
            .saturating_add(crate::Ballot::leaving_weight())
            // the desk of somebody who took part in a case (ADR 0196)
            .saturating_add(<Runtime as frame_system::Config>::DbWeight::get().reads_writes(1, 1))
    }
}

/// Rule 3: Capita are only earned while `door.open` is false. Its cost is
/// measured with the door open (`runtime-benchmarks`: never on a chain).
const DOOR_OPEN: bool = capita_rules::alpha::DOOR_OPEN || cfg!(feature = "runtime-benchmarks");

/// The monetary rules for the euro door: `pallet-capita`.
pub struct CapitaPurchases;

impl pallet_capita_door::Rules<AccountId> for CapitaPurchases {
    fn can_buy(who: &AccountId) -> bool {
        // Rule 3: Capita are only earned while `door.open` is false.
        let id = Capita::id(who.clone());
        DOOR_OPEN
            && Capita::can_buy(&id)
            && !<crate::kudos::Holders as pallet_capita::Holds>::barred(&id, Capita::now())
    }

    fn purchase(who: &AccountId, amount: capita_core::types::Amount) -> DispatchResult {
        frame_support::ensure!(
            DOOR_OPEN,
            sp_runtime::DispatchError::Other("the euro door is closed")
        );
        Capita::do_purchase(Capita::id(who.clone()), amount)
    }
}

/// Stands where Duniter's runtime has its web of trust: keeps identity and
/// membership of a person in step, and tells the credential pallet when a
/// membership ends or an identity is revoked.
pub struct CredentialLink;

impl sp_membership::traits::OnNewMembership<IdtyIndex> for CredentialLink {
    fn on_created(idty_index: &IdtyIndex) {
        Identity::membership_added(*idty_index);
    }

    fn on_renewed(_idty_index: &IdtyIndex) {}
}

impl sp_membership::traits::OnRemoveMembership<IdtyIndex> for CredentialLink {
    fn on_removed(idty_index: &IdtyIndex) -> Weight {
        let weight = Identity::membership_removed(*idty_index);
        if let Some(owner) = owner(*idty_index) {
            Credential::membership_ended(&owner);
        }
        // The past years of life accounted before the verification ends.
        weight.saturating_add(Capita::years_weight())
    }
}

impl pallet_identity::traits::OnRemoveIdty<Runtime> for CredentialLink {
    fn on_removed(idty_index: &IdtyIndex) -> Weight {
        Membership::do_remove_membership(*idty_index, MembershipRemovalReason::System)
    }

    fn on_revoked(idty_index: &IdtyIndex) -> Weight {
        let weight =
            Membership::do_remove_membership(*idty_index, MembershipRemovalReason::Revoked);
        // The identity pallet reports a rejected invitation here as well;
        // only a revocation concerns the account.
        if let Some(value) = Identity::identity(*idty_index) {
            if value.status == IdtyStatus::Revoked {
                Credential::identity_revoked(&value.owner_key);
            }
        }
        weight
    }
}

/// Identities come from claims: nobody creates one by hand, as Duniter's
/// members do for newcomers.
impl pallet_identity::traits::CheckIdtyCallAllowed<Runtime> for CredentialLink {
    fn check_create_identity(creator_index: IdtyIndex) -> Result<(), DispatchError> {
        if owner(creator_index) == Some(creator()) {
            Ok(())
        } else {
            Err(DispatchError::Other(
                "identities are created by presenting a claim",
            ))
        }
    }
}

/// An identity stays with its key: Duniter's own change of key would leave
/// the account, its money and its claim behind with the old one. A lost key
/// is replaced another way – the person verifies again with a new account,
/// and the old account moves there as a whole (`credential.requestMove`,
/// `capita_core::recovery`).
impl pallet_identity::traits::KeyChange<Runtime> for CredentialLink {
    fn on_changed(_idty_index: IdtyIndex, _account: AccountId) -> Result<(), DispatchError> {
        Err(DispatchError::Other(
            "an identity cannot move to another key",
        ))
    }
}
