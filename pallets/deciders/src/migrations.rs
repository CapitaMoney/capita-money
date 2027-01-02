// SPDX-License-Identifier: AGPL-3.0-only
//! Records of older runtimes (ADR 0082).

use frame_support::migrations::VersionedMigration;
use frame_support::traits::{Get, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;

use crate::pallet::{Cases, Config, DueFrom, Pallet, PartyTo};

/// Every step, the oldest first.
pub type Migrations<T> = (ToV1<T>, ToV2<T>);

/// Cases opened before ADR 0196: whoever is party to one finds it, and those
/// of the board are looked at again like new ones.
pub type ToV1<T> =
    VersionedMigration<0, 1, NoteAll<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// The work of [`ToV1`].
pub struct NoteAll<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for NoteAll<T> {
    fn on_runtime_upgrade() -> Weight {
        let (rules, now) = (T::Rules::get(), T::ShiftNow::get());
        let (mut read, mut written): (u64, u64) = (3, 1);
        let all: alloc::vec::Vec<_> = Cases::<T>::iter().collect();
        for (subject, mut case) in all {
            read = read.saturating_add(1);
            for party in &case.parties {
                PartyTo::<T>::insert(party, &subject, ());
                written = written.saturating_add(1);
            }
            if case.seats == 0 {
                Pallet::<T>::look_again(&rules, now, &subject, &mut case);
                Cases::<T>::insert(&subject, case);
                written = written.saturating_add(3);
            }
        }
        if DueFrom::<T>::get() == 0 {
            DueFrom::<T>::put(now);
        }
        T::DbWeight::get().reads_writes(read, written)
    }
}

/// A jury drawn before its answers were sealed: the board decides instead.
/// What its members said so far stood open on the ledger and goes.
pub type ToV2<T> =
    VersionedMigration<1, 2, NoOpenJury<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// The work of [`ToV2`].
pub struct NoOpenJury<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for NoOpenJury<T> {
    fn on_runtime_upgrade() -> Weight {
        let (rules, now) = (T::Rules::get(), T::ShiftNow::get());
        let (mut read, mut written): (u64, u64) = (2, 0);
        let all: alloc::vec::Vec<_> = Cases::<T>::iter().collect();
        for (subject, case) in all {
            read = read.saturating_add(1);
            if case.seats > 0 {
                written = written.saturating_add(u64::from(case.seats).saturating_add(8));
                Pallet::<T>::to_board(&rules, now, subject, case);
            }
        }
        T::DbWeight::get().reads_writes(read, written)
    }
}
