// SPDX-License-Identifier: AGPL-3.0-only
//! Records of older runtimes (ADR 0082).

use frame_support::migrations::VersionedMigration;
use frame_support::traits::{Get, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;

use crate::pallet::{Config, LeafOf, LookAgain, Pallet};

/// Every step, the oldest first.
pub type Migrations<T> = (ToV1<T>,);

/// Voters of before are looked at like those who join now: a verification
/// that ends takes the place in the census along.
pub type ToV1<T> =
    VersionedMigration<0, 1, LookAtAll<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

/// The work of [`ToV1`].
pub struct LookAtAll<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for LookAtAll<T> {
    fn on_runtime_upgrade() -> Weight {
        // At once due: the next blocks look at a few each and set the right time.
        let mut voters: u64 = 0;
        for person in LeafOf::<T>::iter_keys() {
            LookAgain::<T>::insert([0; 8], person, ());
            voters = voters.saturating_add(1);
        }
        T::DbWeight::get().reads_writes(voters.saturating_add(1), voters)
    }
}
