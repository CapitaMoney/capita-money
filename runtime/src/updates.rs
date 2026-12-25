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

//! An update whose conversions take more than one block (task 2.89, ADR
//! 0170): what the chain does meanwhile, and what it does when a conversion
//! fails.
//!
//! `pallet-migrations` walks the records ([`pallet_capita::walk`]). Until the
//! last one is done nobody's account can be relied on: one not converted yet
//! reads as if it did not exist. So the chain goes on writing blocks and
//! changing its writers, and takes nothing else ([`open_to`]); whatever falls
//! due waits ([`Paused`]).
//!
//! A conversion that fails must neither lock the authority out nor let
//! anybody at half converted records. So the block builder is set free, the
//! chain stays closed for everybody else ([`Halt`]), and the authority brings
//! a repaired runtime. Its update goes on with what is not converted yet.

use frame_support::migrations::{FailedMigrationHandler, FailedMigrationHandling};
use frame_support::traits::{Contains, Get};
use frame_support::weights::{constants::WEIGHT_REF_TIME_PER_MILLIS, Weight};
use sp_runtime::transaction_validity::InvalidTransaction;

use crate::{Runtime, RuntimeCall, UncheckedExtrinsic};

/// Why a transaction is not let in, as the number of
/// `InvalidTransaction::Custom`: an update converts the records. The same
/// transaction, signed anew, works some minutes later. (32 and 33 are the
/// quota's, `pallet_capita_quota`.)
pub const UPDATING: u8 = 34;

/// Every conversion that takes more than one block, in order. One that is
/// done is never run again, so it may stay here. Never leave the list empty
/// while a chain may still stand at a failed conversion ([`Failed`]): with
/// nothing to do nothing ends either, and the chain would stay closed.
#[cfg(not(feature = "runtime-benchmarks"))]
pub type OverBlocks = pallet_capita::migrations::OverBlocks<Runtime>;
/// `pallet-migrations` measures itself with these.
#[cfg(feature = "runtime-benchmarks")]
pub type OverBlocks = pallet_migrations::mock_helpers::MockedMigrations;

frame_support::parameter_types! {
    /// What the conversions may use of a block: as much as the calls of
    /// everybody may otherwise, whose place they take.
    pub const PerBlock: Weight = Weight::from_parts(1_500 * WEIGHT_REF_TIME_PER_MILLIS, u64::MAX);
}

/// A conversion failed, and no update has repaired it yet.
#[frame_support::storage_alias]
pub type Failed = StorageValue<Updates, ()>;

/// Whether the records are being converted, or a conversion failed.
pub struct Paused;

impl Get<bool> for Paused {
    fn get() -> bool {
        pallet_migrations::Cursor::<Runtime>::exists() || Failed::exists()
    }
}

/// What the chain takes while [`Paused`]: the block's own entries, what
/// keeps the writers going, and the authority with its repair. While records
/// are converted a block holds nothing but its own entries anyway; the rest
/// counts once a conversion failed.
///
/// The circle of holders brings a program in two steps (ADR 0101): its plan
/// names the hash, then anybody brings the bytes. Only the named ones count.
#[must_use]
pub fn open_to(call: &RuntimeCall) -> bool {
    matches!(
        call,
        RuntimeCall::Timestamp(_)
            | RuntimeCall::Grandpa(_)
            | RuntimeCall::Writers(_)
            | RuntimeCall::Sudo(_)
            | RuntimeCall::Holders(_)
            | RuntimeCall::System(frame_system::Call::apply_authorized_upgrade { .. })
    )
}

/// Every call the runtime takes now: none of `pallet-session` (node keys are
/// set through `writers.join`), and only a few while [`Paused`]. Root is not
/// held by the filter.
pub struct Allowed;

impl Contains<RuntimeCall> for Allowed {
    fn contains(call: &RuntimeCall) -> bool {
        crate::writers::NoDirectSessionCalls::contains(call) && (open_to(call) || !Paused::get())
    }
}

/// Why the pool does not take `transaction` now. Said before anything about
/// its sender is looked up: they may not be readable.
#[must_use]
pub fn refused(transaction: &UncheckedExtrinsic) -> Option<InvalidTransaction> {
    (!open_to(&transaction.function) && Paused::get())
        .then_some(InvalidTransaction::Custom(UPDATING))
}

/// When a conversion fails: the chain takes blocks with transactions again,
/// but only those of [`open_to`], until an update went through.
pub struct Halt;

impl FailedMigrationHandler for Halt {
    fn failed(_migration: Option<u32>) -> FailedMigrationHandling {
        Failed::put(());
        FailedMigrationHandling::ForceUnstuck
    }
}

impl frame_support::migrations::MigrationStatusHandler for Halt {
    fn completed() {
        Failed::kill();
    }
}
