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

use capita_core::account::{AccountState, AccountStatus, CapRamp, IssuanceState, LoanState};
use capita_core::attributes::{AttrKey, Residence, VerificationLevel};
use capita_core::issuance::policy::Policies;
use capita_core::issuance::schedule::{BaselineChange, LiveNumbers};
use capita_core::issuance::years::YearsOfLife;
use capita_core::params::{
    AgeGroups, BackingParams, BaselineParams, CapParams, ClosedBalance, DemurrageParams,
    DoseParams, GniParams, IssuanceParams, LadderStep, LoanParams, Params, PayoutCeilingParams,
    WelcomeParams,
};
use capita_core::types::{
    AccountId, Amount, Date, Duration, Factor, ParamsVersion, PersonId, Share, TierId, Timestamp,
    WeightedYears,
};
use codec::{Decode, DecodeAll as _, Encode};
use frame_support::migrations::VersionedMigration;
use frame_support::storage::unhashed;
use frame_support::traits::{Get as _, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;

use crate::pallet::{Accounts, Config, DayRecords, Members, Pallet, ParamsVersions};

/// Every step so far, in order. Each runs once, on a chain that has not
/// done it yet.
pub type Migrations<T> = (ToV1<T>, ToV2<T>, ToV3<T>);

/// 0 → 1: the rule versions know the age ladder, the daily numbers its step
/// (ADR 0050). Writes the form of today; the steps after it leave those as
/// they are.
pub type ToV1<T> =
    VersionedMigration<0, 1, AgeLadder<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 1 → 2: the rule versions know the years of life, the accounts which of
/// them were paid (ADR 0120).
pub type ToV2<T> =
    VersionedMigration<1, 2, Years<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 2 → 3: the ledger knows when the verification of each member ends, and
/// stops counting them then (ADR 0036).
pub type ToV3<T> =
    VersionedMigration<2, 3, Ends<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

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
                years: IssuanceParams::off().years,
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
fn rewrite<Old: Decode, New: Decode + Encode>(key: &[u8], into: impl Fn(Old) -> New) {
    let Some(bytes) = unhashed::get_raw(key) else {
        return;
    };
    if New::decode_all(&mut &bytes[..]).is_ok() {
        return;
    }
    if let Ok(old) = Old::decode_all(&mut &bytes[..]) {
        unhashed::put(key, &into(old));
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
            rewrite::<OldParams, Params>(&ParamsVersions::<T>::hashed_key_for(at), Into::into);
        }
        for at in days {
            rewrite::<OldNumbers, LiveNumbers>(&DayRecords::<T>::hashed_key_for(at), Into::into);
        }
        T::DbWeight::get().reads_writes(records.saturating_mul(2).saturating_add(2), records)
    }
}

/// `DoseParams` before ADR 0120.
#[derive(Encode, Decode)]
struct DoseV1 {
    start: Amount,
    rise: Amount,
    max: Amount,
    step_month: u8,
    step_day: u8,
    window_days: u16,
    min_active_members: u32,
    unspent_hold_above: Share,
    empty_rise_above: Share,
    empty_below: Share,
    working_age_lid: bool,
    elderly_factor: Factor,
}

/// `Params` before ADR 0120.
#[derive(Encode, Decode)]
struct ParamsV1 {
    version: ParamsVersion,
    valid_from: Timestamp,
    ladder: Vec<LadderStep>,
    // The fields up to `new_member_hold_days` are those before ADR 0050.
    issuance: OldIssuance,
    dose: DoseV1,
    claim_window: Duration,
    caps: CapParams,
    loans: LoanParams,
    demurrage: DemurrageParams,
    ripening: Duration,
    sponsor_keys: Vec<AttrKey>,
    closed_balance: ClosedBalance,
}

impl From<ParamsV1> for Params {
    fn from(old: ParamsV1) -> Self {
        let dose = old.dose;
        let mut new = Self::from(OldParams {
            version: old.version,
            valid_from: old.valid_from,
            ladder: old.ladder,
            issuance: old.issuance,
            claim_window: old.claim_window,
            caps: old.caps,
            loans: old.loans,
            demurrage: old.demurrage,
            ripening: old.ripening,
            sponsor_keys: old.sponsor_keys,
            closed_balance: old.closed_balance,
        });
        // The signals decided until now, the years of life were in no
        // version: a running chain goes on as before. New values come with
        // a new version of the rules.
        new.issuance.dose = DoseParams {
            start: dose.start,
            rise: dose.rise,
            max: dose.max,
            step_month: dose.step_month,
            step_day: dose.step_day,
            window_days: dose.window_days,
            min_active_members: dose.min_active_members,
            unspent_hold_above: dose.unspent_hold_above,
            empty_rise_above: dose.empty_rise_above,
            empty_below: dose.empty_below,
            working_age_lid: dose.working_age_lid,
            elderly_factor: dose.elderly_factor,
            signals: true,
        };
        new
    }
}

/// `AccountState` before ADR 0120.
#[derive(Encode, Decode)]
struct AccountV1 {
    id: AccountId,
    person: Option<PersonId>,
    status: AccountStatus,
    opened_at: Timestamp,
    tier: TierId,
    tier_since: Timestamp,
    level: VerificationLevel,
    level_until: Option<Timestamp>,
    residence: Option<Residence>,
    born: Option<Date>,
    welcome_gift_made: bool,
    held_until: Option<Timestamp>,
    cap_ramp: CapRamp,
    issuance: IssuanceState,
    loan: LoanState,
    demurrage_settled_at: Timestamp,
    demurrage_carry: u64,
    last_seen: Timestamp,
    next_op_seq: u64,
    revision: u64,
}

impl AccountV1 {
    /// A member keeps the welcome gift as year 1; the years up to the age at
    /// the opening of the account may flow in once the rules say so.
    fn into_new(self, now: Timestamp) -> AccountState {
        let years = match self.born {
            Some(born) if self.welcome_gift_made => {
                YearsOfLife::of_member(born, self.opened_at, self.issuance.paid_until, now)
                    .unwrap_or_default()
            }
            _ => YearsOfLife::default(),
        };
        AccountState {
            id: self.id,
            person: self.person,
            status: self.status,
            opened_at: self.opened_at,
            tier: self.tier,
            tier_since: self.tier_since,
            level: self.level,
            level_until: self.level_until,
            residence: self.residence,
            born: self.born,
            welcome_gift_made: self.welcome_gift_made,
            held_until: self.held_until,
            cap_ramp: self.cap_ramp,
            issuance: self.issuance,
            loan: self.loan,
            demurrage_settled_at: self.demurrage_settled_at,
            demurrage_carry: self.demurrage_carry,
            last_seen: self.last_seen,
            next_op_seq: self.next_op_seq,
            revision: self.revision,
            years,
        }
    }
}

/// The work of [`ToV2`]. All accounts in one block: about 10 000 fit, far
/// more than any test chain has. A chain with more needs a migration over
/// several blocks.
pub struct Years<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for Years<T> {
    fn on_runtime_upgrade() -> Weight {
        let rules: Vec<_> = ParamsVersions::<T>::iter_keys().collect();
        let accounts: Vec<_> = Accounts::<T>::iter_keys().collect();
        let records = u64::try_from(rules.len().saturating_add(accounts.len())).unwrap_or(u64::MAX);
        for at in rules {
            rewrite::<ParamsV1, Params>(&ParamsVersions::<T>::hashed_key_for(at), Into::into);
        }
        let now = Pallet::<T>::now();
        for id in accounts {
            rewrite::<AccountV1, AccountState>(&Accounts::<T>::hashed_key_for(id), |old| {
                old.into_new(now)
            });
        }
        T::DbWeight::get().reads_writes(records.saturating_mul(2).saturating_add(3), records)
    }
}

/// The work of [`ToV3`]: notes the end of every member's verification. Whose
/// ran out already leaves the counts before the next day is closed. All
/// members in one block, like [`Years`]: some 5 000 fit.
pub struct Ends<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for Ends<T> {
    fn on_runtime_upgrade() -> Weight {
        let members: Vec<_> = Members::<T>::iter_keys().collect();
        let count = u64::try_from(members.len()).unwrap_or(u64::MAX);
        for account in members {
            let Some(state) = Accounts::<T>::get(account) else {
                continue;
            };
            // Taken back: there is no day on which it ends.
            let done = if state.level.0 == 0 {
                Pallet::<T>::lapse(account)
            } else {
                Pallet::<T>::note_end(account, state.level_until)
            };
            if done.is_err() {
                frame_support::defensive!("the end of a member's verification");
            }
        }
        T::DbWeight::get().reads_writes(
            count.saturating_mul(8).saturating_add(2),
            count.saturating_mul(7).saturating_add(1),
        )
    }
}
