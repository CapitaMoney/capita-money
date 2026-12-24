// SPDX-License-Identifier: AGPL-3.0-only
//! Records of older runtimes (ADR 0082).

use alloc::vec::Vec;

use capita_ballot::wire::{Field32, Point};
use codec::{Decode, Encode};
use frame_support::migrations::VersionedMigration;
use frame_support::traits::{Get, UncheckedOnRuntimeUpgrade};
use frame_support::weights::Weight;
use frame_support::BoundedVec;

use crate::pallet::{
    Config, Emptied, EmptiedEnds, InUse, Leaf, LeafOf, Leaves, LookAgain, OpenPolls, Pallet, Place,
    Poll, Polls, Voters,
};

/// Every step, the oldest first.
pub type Migrations<T> = (ToV1<T>, ToV2<T>);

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

/// Emptied leaves are filled again, and a poll knows its voters: the leaves
/// say since when, the places too, the polls how many voters they had.
pub type ToV2<T> =
    VersionedMigration<1, 2, CountVoters<T>, Pallet<T>, <T as frame_system::Config>::DbWeight>;

#[derive(Encode, Decode)]
struct OldLeaf {
    commitment: Field32,
    removed: Option<u32>,
}

#[derive(Encode, Decode)]
struct OldPoll {
    council: u32,
    question: Vec<u8>,
    options: Vec<Vec<u8>>,
    min: u8,
    max: u8,
    opens: u64,
    closes: u64,
    root: Field32,
    census_size: u32,
    census_version: u32,
    scope: Field32,
    key: Point,
    voters: u32,
    result: Option<Vec<u64>>,
}

/// The work of [`ToV2`], in one block: test chains with some hundred voters.
pub struct CountVoters<T>(core::marker::PhantomData<T>);

impl<T: Config> UncheckedOnRuntimeUpgrade for CountVoters<T> {
    fn on_runtime_upgrade() -> Weight {
        let mut done: u64 = 0;
        // Every leaf was placed once. When, nobody wrote down; a poll knows
        // how many there were.
        let mut leaves: Vec<(u32, Option<u32>)> = Vec::new();
        Leaves::<T>::translate::<Vec<OldLeaf>, _>(|page, old| {
            done = done.saturating_add(1);
            let first = page.saturating_mul(crate::PAGE);
            leaves.extend((first..).zip(&old).map(|(at, leaf)| (at, leaf.removed)));
            Some(BoundedVec::truncate_from(
                old.into_iter()
                    .map(|leaf| Leaf {
                        commitment: leaf.commitment,
                        placed: 0,
                        removed: leaf.removed,
                    })
                    .collect(),
            ))
        });
        let in_force = |size: u32, version: u32| {
            let count = leaves
                .iter()
                .filter(|(at, removed)| *at < size && removed.is_none_or(|v| v > version))
                .count();
            u32::try_from(count).unwrap_or(u32::MAX)
        };
        Voters::<T>::put(in_force(u32::MAX, u32::MAX));
        let mut emptied: Vec<(u32, u32)> = leaves
            .iter()
            .filter_map(|(at, removed)| removed.map(|version| (version, *at)))
            .collect();
        emptied.sort_unstable();
        let mut end: u32 = 0;
        for (version, leaf) in emptied {
            Emptied::<T>::insert(end, (leaf, version));
            end = end.saturating_add(1);
        }
        EmptiedEnds::<T>::put((0, end));
        LeafOf::<T>::translate::<u32, _>(|_, leaf| {
            done = done.saturating_add(1);
            Some(Place { leaf, since: 0 })
        });
        Polls::<T>::translate::<OldPoll, _>(|_, old| {
            done = done.saturating_add(1);
            Some(Poll {
                council: old.council,
                question: BoundedVec::truncate_from(old.question),
                options: BoundedVec::truncate_from(
                    old.options
                        .into_iter()
                        .map(BoundedVec::truncate_from)
                        .collect(),
                ),
                min: old.min,
                max: old.max,
                opens: old.opens,
                closes: old.closes,
                root: old.root,
                census_size: old.census_size,
                census_version: old.census_version,
                scope: old.scope,
                key: old.key,
                voters: old.voters,
                result: old.result.map(BoundedVec::truncate_from),
                eligible: in_force(old.census_size, old.census_version),
            })
        });
        let open: Vec<(u32, u64)> = OpenPolls::<T>::get()
            .iter()
            .filter_map(Polls::<T>::get)
            .map(|p| (p.census_version, p.closes))
            .collect();
        InUse::<T>::put(BoundedVec::truncate_from(open));
        let writes = done.saturating_add(u64::from(end)).saturating_add(3);
        T::DbWeight::get().reads_writes(done.saturating_add(65), writes)
    }
}
