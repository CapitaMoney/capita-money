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
//!
//! Records there are few of are converted in the block of the update
//! ([`Migrations`]). Records that grow with the members – accounts, members,
//! anything there is one of for each of them – go through
//! [`OverBlocks`](crate::walk): while they are converted, the chain stands
//! still for everybody (ADR 0170).

use alloc::vec::Vec;

use capita_core::account::{AccountState, AccountStatus, CapRamp, IssuanceState, LoanState};
use capita_core::attributes::{AttrKey, Residence, VerificationLevel};
use capita_core::issuance::policy::Policies;
use capita_core::issuance::schedule::{BaselineChange, LiveNumbers};
use capita_core::issuance::years::{YearsOfLife, YearsParams};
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
use frame_support::storage::{unhashed, with_storage_layer, StoragePrefixedMap as _};
use frame_support::traits::{
    Get as _, GetStorageVersion as _, OnRuntimeUpgrade, StorageVersion, UncheckedOnRuntimeUpgrade,
};
use frame_support::weights::Weight;

use crate::pallet::{Accounts, Config, DayRecords, LapsedMembers, Members, Pallet, ParamsVersions};
use crate::walk::{self, Convert};

/// What an update does in its first block: the few records without which the
/// chain cannot run at all.
pub type Migrations<T> = (ToV1<T>, RulesV2<T>, RulesV6<T>);

/// What follows over as many blocks as it takes ([`crate::walk`]): the
/// records there is one of for every member.
pub type OverBlocks<T> = (ToV2<T>, ToV3<T>, ToV4<T>, ToV5<T>, ToV6<T>);

/// 0 → 1: the rule versions know the age ladder, the daily numbers its step
/// (ADR 0050). Writes the form of today; the steps after it leave those as
/// they are.
pub type ToV1<T> =
    VersionedMigration<0, 1, AgeLadder<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 1 → 2: the accounts know which years of life were paid (ADR 0120). The
/// rules, which know them too, come first ([`RulesV2`]).
pub type ToV2<T> =
    walk::OverBlocks<1, 2, Years<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 2 → 3: the ledger knows when the verification of each member ends, and
/// stops counting them then (ADR 0036).
pub type ToV3<T> =
    walk::OverBlocks<2, 3, Ends<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 3 → 4: every verified member has a place, for whoever draws lots among
/// them (ADR 0191).
pub type ToV4<T> =
    walk::OverBlocks<3, 4, PlaceEach<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 4 → 5: the day a member's verification ran out, from which the years
/// until the account closes by itself are counted (ADR 0193).
pub type ToV5<T> =
    walk::OverBlocks<4, 5, Lapses<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// 5 → 6: the accounts know what waits for a document that proves the age
/// (ADR 0195). The rules, which know the lid, come first ([`RulesV6`]).
pub type ToV6<T> =
    walk::OverBlocks<5, 6, Held<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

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
                unproven_age: IssuanceParams::off().unproven_age,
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
        self.with(years)
    }

    fn with(self, years: YearsOfLife) -> AccountState {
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

/// The rule versions of version 1 in the form of today, at once: without its
/// rules the chain cannot close a day. [`ToV2`] raises the version, once the
/// accounts are done too.
pub struct RulesV2<T>(core::marker::PhantomData<T>);

impl<T: Config> OnRuntimeUpgrade for RulesV2<T> {
    fn on_runtime_upgrade() -> Weight {
        let db = T::DbWeight::get();
        if Pallet::<T>::on_chain_storage_version() != StorageVersion::new(1) {
            return db.reads(1);
        }
        let rules: Vec<_> = ParamsVersions::<T>::iter_keys().collect();
        let count = u64::try_from(rules.len()).unwrap_or(u64::MAX);
        for at in rules {
            rewrite::<ParamsV1, Params>(&ParamsVersions::<T>::hashed_key_for(at), Into::into);
        }
        db.reads_writes(count.saturating_mul(2).saturating_add(1), count)
    }
}

/// `Params` before ADR 0195.
#[derive(Encode, Decode)]
struct ParamsV5 {
    version: ParamsVersion,
    valid_from: Timestamp,
    ladder: Vec<LadderStep>,
    // The fields up to `new_member_hold_days` are those before ADR 0050.
    issuance: OldIssuance,
    dose: DoseParams,
    years: YearsParams,
    claim_window: Duration,
    caps: CapParams,
    loans: LoanParams,
    demurrage: DemurrageParams,
    ripening: Duration,
    sponsor_keys: Vec<AttrKey>,
    closed_balance: ClosedBalance,
}

impl From<ParamsV5> for Params {
    /// Every stated age counted in full until now: a running chain goes on
    /// as before, the lid comes with a new version of the rules.
    fn from(old: ParamsV5) -> Self {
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
        new.issuance.dose = old.dose;
        new.issuance.years = old.years;
        new
    }
}

/// `AccountState` before ADR 0195: its last field had no `held` yet.
#[derive(Encode, Decode)]
struct AccountV5 {
    rest: AccountV1,
    proven: u8,
    paid: u128,
    until: Option<u16>,
    since: Timestamp,
    locked: Amount,
}

impl From<AccountV5> for AccountState {
    fn from(old: AccountV5) -> Self {
        old.rest.with(YearsOfLife {
            proven: old.proven,
            paid: old.paid,
            until: old.until,
            since: old.since,
            locked: old.locked,
            held: Amount::ZERO,
        })
    }
}

/// The record of `account` in the form of today. The steps between 2 and 6
/// read accounts, which a chain of that time has in the form of 5.
fn of_today<T: Config>(account: AccountId) {
    let key = Accounts::<T>::hashed_key_for(account);
    rewrite::<AccountV5, AccountState>(&key, Into::into);
}

/// The rule versions of versions 2 to 5 in the form of today, at once, like
/// [`RulesV2`]. [`ToV6`] raises the version, once the accounts are done too.
pub struct RulesV6<T>(core::marker::PhantomData<T>);

impl<T: Config> OnRuntimeUpgrade for RulesV6<T> {
    fn on_runtime_upgrade() -> Weight {
        let db = T::DbWeight::get();
        let at = Pallet::<T>::on_chain_storage_version();
        if at < StorageVersion::new(2) || at > StorageVersion::new(5) {
            return db.reads(1);
        }
        let rules: Vec<_> = ParamsVersions::<T>::iter_keys().collect();
        let count = u64::try_from(rules.len()).unwrap_or(u64::MAX);
        for at in rules {
            rewrite::<ParamsV5, Params>(&ParamsVersions::<T>::hashed_key_for(at), Into::into);
        }
        db.reads_writes(count.saturating_mul(2).saturating_add(1), count)
    }
}

/// What converting one record takes beside the database, in picoseconds. A
/// test holds both against what was measured (`runtime/src/costs.rs`).
const ACCOUNT_TIME: u64 = 45_000_000;
const MEMBER_TIME: u64 = 140_000_000;
const PLACE_TIME: u64 = 20_000_000;

/// The work of [`ToV2`].
pub struct Years<T>(core::marker::PhantomData<T>);

impl<T: Config> Convert for Years<T> {
    fn prefix() -> [u8; 32] {
        Accounts::<T>::final_prefix()
    }

    fn cost() -> Weight {
        T::DbWeight::get()
            .reads_writes(2, 1)
            .saturating_add(Weight::from_parts(ACCOUNT_TIME, 0))
    }

    fn convert(key: &[u8]) -> Weight {
        let now = Pallet::<T>::now();
        rewrite::<AccountV1, AccountState>(key, |old| old.into_new(now));
        Self::cost()
    }
}

/// The work of [`ToV6`].
pub struct Held<T>(core::marker::PhantomData<T>);

impl<T: Config> Convert for Held<T> {
    fn prefix() -> [u8; 32] {
        Accounts::<T>::final_prefix()
    }

    fn cost() -> Weight {
        T::DbWeight::get()
            .reads_writes(2, 1)
            .saturating_add(Weight::from_parts(ACCOUNT_TIME, 0))
    }

    fn convert(key: &[u8]) -> Weight {
        rewrite::<AccountV5, AccountState>(key, Into::into);
        Self::cost()
    }
}

/// The work of [`ToV4`].
pub struct PlaceEach<T>(core::marker::PhantomData<T>);

impl<T: Config> Convert for PlaceEach<T> {
    fn prefix() -> [u8; 32] {
        Members::<T>::final_prefix()
    }

    fn cost() -> Weight {
        T::DbWeight::get()
            .reads_writes(4, 4)
            .saturating_add(Weight::from_parts(PLACE_TIME, 0))
    }

    fn convert(key: &[u8]) -> Weight {
        // The hash before the account: `Blake2_128Concat`.
        if let Some(account) = key
            .get(48..)
            .and_then(|mut id| AccountId::decode_all(&mut id).ok())
        {
            of_today::<T>(account);
            Pallet::<T>::take_place(account);
        }
        Self::cost()
    }
}

/// The work of [`ToV5`].
pub struct Lapses<T>(core::marker::PhantomData<T>);

impl<T: Config> Convert for Lapses<T> {
    fn prefix() -> [u8; 32] {
        LapsedMembers::<T>::final_prefix()
    }

    fn cost() -> Weight {
        T::DbWeight::get()
            .reads_writes(7, 5)
            .saturating_add(Weight::from_parts(MEMBER_TIME, 0))
    }

    fn convert(key: &[u8]) -> Weight {
        // The hash before the account: `Twox64Concat`.
        if let Some(account) = key
            .get(40..)
            .and_then(|mut id| AccountId::decode_all(&mut id).ok())
            // Filed by the step before in the same update.
            .filter(|account| LapsedMembers::<T>::get(account).is_none())
        {
            of_today::<T>(account);
            Pallet::<T>::file_lapsed(account);
        }
        Self::cost()
    }
}

/// The work of [`ToV3`]: notes the end of every member's verification. Whose
/// ran out already leaves the counts before the next day is closed.
pub struct Ends<T>(core::marker::PhantomData<T>);

impl<T: Config> Convert for Ends<T> {
    fn prefix() -> [u8; 32] {
        Members::<T>::final_prefix()
    }

    fn cost() -> Weight {
        T::DbWeight::get()
            .reads_writes(15, 14)
            .saturating_add(Weight::from_parts(MEMBER_TIME, 0))
    }

    fn convert(key: &[u8]) -> Weight {
        // The hash before the account: `Blake2_128Concat`.
        let Some(account) = key
            .get(48..)
            .and_then(|mut id| AccountId::decode_all(&mut id).ok())
        else {
            return Self::cost();
        };
        of_today::<T>(account);
        let Some(state) = Accounts::<T>::get(account) else {
            return Self::cost();
        };
        // Taken back: there is no day on which it ends.
        let done = if state.level.0 == 0 {
            with_storage_layer(|| Pallet::<T>::lapse(account))
        } else {
            with_storage_layer(|| Pallet::<T>::note_end(account, state.level_until))
        };
        if done.is_err() {
            frame_support::defensive!("the end of a member's verification");
        }
        Self::cost()
    }
}
