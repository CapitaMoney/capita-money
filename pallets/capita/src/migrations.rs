// Capita Money – the rules as a pallet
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

//! What an update of the runtime has to do with records written before it
//! (task 2.70, ADR 0082).
//!
//! **Whoever changes the form of a stored record adds a step here** and
//! raises [`STORAGE_VERSION`](crate::pallet::STORAGE_VERSION). A record the
//! runtime cannot read counts as absent: without its rules a chain pays
//! nobody and accepts nothing.

use alloc::vec::Vec;

use capita_core::attributes::{AttrKey, VerificationLevel};
use capita_core::issuance::policy::Policies;
use capita_core::issuance::schedule::{BaselineChange, LiveNumbers};
use capita_core::params::{
    AgeGroups, BackingParams, BaselineParams, CapParams, ClosedBalance, DemurrageParams, GniParams,
    IssuanceParams, LadderStep, LoanParams, Params, PayoutCeilingParams, WelcomeParams,
};
use capita_core::types::{Amount, Duration, ParamsVersion, Timestamp, WeightedYears};
use codec::{Decode, DecodeAll as _, Encode};
use frame_support::migrations::VersionedMigration;
use frame_support::storage::unhashed;
use frame_support::traits::{Get as _, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;

use crate::pallet::{Config, DayRecords, Pallet, ParamsVersions};

/// Every step so far, in order. Each runs once, on a chain that has not
/// done it yet.
pub type Migrations<T> = (ToV1<T>,);

/// 0 → 1: the rule versions know the age ladder, the daily numbers its step
/// (ADR 0050).
pub type ToV1<T> =
    VersionedMigration<0, 1, AgeLadder<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// `IssuanceParams` before ADR 0050.
#[derive(Encode, Decode)]
struct OldIssuance {
    min_level: VerificationLevel,
    age_group: AgeGroups,
    gni: GniParams,
    baseline: BaselineParams,
    payout_ceiling: PayoutCeilingParams,
    welcome: WelcomeParams,
    policy: Policies,
    backing: BackingParams,
    new_member_hold_days: u16,
}

/// `Params` before ADR 0050.
#[derive(Encode, Decode)]
struct OldParams {
    version: ParamsVersion,
    valid_from: Timestamp,
    ladder: Vec<LadderStep>,
    issuance: OldIssuance,
    claim_window: Duration,
    caps: CapParams,
    loans: LoanParams,
    demurrage: DemurrageParams,
    ripening: Duration,
    sponsor_keys: Vec<AttrKey>,
    closed_balance: ClosedBalance,
}

impl From<OldParams> for Params {
    fn from(old: OldParams) -> Self {
        let issuance = old.issuance;
        Self {
            version: old.version,
            valid_from: old.valid_from,
            ladder: old.ladder,
            issuance: IssuanceParams {
                min_level: issuance.min_level,
                age_group: issuance.age_group,
                gni: issuance.gni,
                baseline: issuance.baseline,
                payout_ceiling: issuance.payout_ceiling,
                welcome: issuance.welcome,
                policy: issuance.policy,
                backing: issuance.backing,
                new_member_hold_days: issuance.new_member_hold_days,
                // The ladder was in no version of that time: it stays off
                // in them. New numbers come with a new version of the rules.
                dose: IssuanceParams::off().dose,
            },
            claim_window: old.claim_window,
            caps: old.caps,
            loans: old.loans,
            demurrage: old.demurrage,
            ripening: old.ripening,
            sponsor_keys: old.sponsor_keys,
            closed_balance: old.closed_balance,
        }
    }
}

/// `LiveNumbers` before ADR 0050.
#[derive(Encode, Decode)]
struct OldNumbers {
    verified_members: u64,
    expected_new_members: u64,
    market_revenue_last_365_days: Amount,
    capita_in_circulation: Amount,
    uncovered_room: Amount,
    total_age_weight: WeightedYears,
    distribution_baseline: Amount,
    payout_ceiling: Amount,
    distribution_baseline_change: BaselineChange,
}

impl From<OldNumbers> for LiveNumbers {
    fn from(old: OldNumbers) -> Self {
        Self {
            verified_members: old.verified_members,
            expected_new_members: old.expected_new_members,
            market_revenue_last_365_days: old.market_revenue_last_365_days,
            capita_in_circulation: old.capita_in_circulation,
            uncovered_room: old.uncovered_room,
            total_age_weight: old.total_age_weight,
            distribution_baseline: old.distribution_baseline,
            payout_ceiling: old.payout_ceiling,
            distribution_baseline_change: old.distribution_baseline_change,
            dose_step: None,
        }
    }
}

/// Rewrites the record at `key` from the form `Old` into `New`. A record
/// that has the new form already stays: test chains were started between the
/// change and this step. What is neither is left alone, for `try_state` to
/// find.
fn rewrite<Old: Decode + Into<New>, New: Decode + Encode>(key: &[u8]) {
    let Some(bytes) = unhashed::get_raw(key) else {
        return;
    };
    if New::decode_all(&mut &bytes[..]).is_ok() {
        return;
    }
    if let Ok(old) = Old::decode_all(&mut &bytes[..]) {
        unhashed::put(key, &old.into());
    }
}

/// The work of [`ToV1`].
pub struct AgeLadder<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for AgeLadder<T> {
    fn on_runtime_upgrade() -> Weight {
        // Rule versions are few, daily numbers one a day: ten years of them
        // are about half a second, one block.
        let rules: Vec<_> = ParamsVersions::<T>::iter_keys().collect();
        let days: Vec<_> = DayRecords::<T>::iter_keys().collect();
        let records = u64::try_from(rules.len().saturating_add(days.len())).unwrap_or(u64::MAX);
        for at in rules {
            rewrite::<OldParams, Params>(&ParamsVersions::<T>::hashed_key_for(at));
        }
        for at in days {
            rewrite::<OldNumbers, LiveNumbers>(&DayRecords::<T>::hashed_key_for(at));
        }
        T::DbWeight::get().reads_writes(records.saturating_mul(2).saturating_add(2), records)
    }
}
