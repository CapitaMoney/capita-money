// Capita Money – pallet-capita-family
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! What an update of the runtime does with records written before it.

use frame_support::migrations::VersionedMigration;
use frame_support::traits::{Get, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;

use crate::{Config, Helpers, Ledger, Pallet};

/// In the block of the update: there are few helpers.
pub type Migrations<T> = ToV1<T>;

/// 0 → 1: the role of a helper ends (ADR 0195). Who holds it at the update
/// has it for a full term from then on.
pub type ToV1<T> =
    VersionedMigration<0, 1, Terms<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// The step itself; runs through [`ToV1`] only.
pub struct Terms<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for Terms<T> {
    fn on_runtime_upgrade() -> Weight {
        let until = T::Ledger::now().saturating_add(T::HelperTerm::get());
        let mut count = 0_u64;
        Helpers::<T>::translate::<(), _>(|_, ()| {
            count = count.saturating_add(1);
            Some(until)
        });
        T::DbWeight::get().reads_writes(count.saturating_add(1), count)
    }
}
