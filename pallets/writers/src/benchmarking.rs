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

//! Benchmarks of every call of the pallet and of the plan of a shift
//! (frame-benchmarking v2), each in its worst case: the most anchors, the
//! keys of a node replaced, every candidate to be dropped or online.
//! `scripts/benchmark-pallet.sh` runs them in the runtime and writes
//! `weights.rs`.
//!
//! Persons and node keys come from the runtime
//! ([`crate::BenchmarkHelper`]); node keys are made in the keystore the
//! benchmark command of the node provides, so that they sign heartbeats. A
//! heartbeat comes as a transaction without signer: a block checks it twice,
//! before the call (`pre_dispatch`) and in it. Both are measured.

use alloc::vec::Vec;

use frame_benchmarking::v2::*;
use frame_support::traits::{EnsureOrigin, Get, UnfilteredDispatchable};
use frame_support::unsigned::ValidateUnsigned;
use frame_support::BoundedVec;
use frame_system::RawOrigin;
use sp_runtime::RuntimeAppPublic;

use crate::*;

/// New node keys of `who`, registered: the key that signs heartbeats.
fn keys_of<T: Config>(who: &T::AccountId) -> Result<T::AuthorityId, BenchmarkError> {
    let (keys, proof) = T::BenchmarkHelper::node_keys(who);
    T::NodeKeys::register(who, keys, &proof)
        .map_err(|_| BenchmarkError::Stop("the node keys were refused"))
}

fn enrol<T: Config>(
    person: T::PersonId,
    account: &T::AccountId,
    key: &T::AuthorityId,
    last_heartbeat: Option<ShiftIndex>,
) {
    KeyOwner::<T>::insert(key, person);
    Candidates::<T>::insert(
        person,
        Candidate {
            account: account.clone(),
            key: key.clone(),
            ring: ring_of(&person),
            last_heartbeat,
        },
    );
}

/// A candidate: its account, person and node key.
type Enrolled<T> = (
    <T as frame_system::Config>::AccountId,
    <T as Config>::PersonId,
    <T as Config>::AuthorityId,
);

/// Candidate `i`: a person with a node with keys.
fn candidate<T: Config>(
    i: u32,
    last_heartbeat: Option<ShiftIndex>,
) -> Result<Enrolled<T>, BenchmarkError> {
    let who: T::AccountId = account("candidate", i, 0);
    let person = T::BenchmarkHelper::person(&who);
    let key = keys_of::<T>(&who)?;
    enrol::<T>(person, &who, &key, last_heartbeat);
    Ok((who, person, key))
}

/// Candidate `i` to be dropped: its node runs under an account that is no
/// person (the person's claim lapsed, the account moved), with keys to be
/// removed.
fn lapsed<T: Config>(i: u32) -> Result<(), BenchmarkError> {
    let person = T::BenchmarkHelper::person(&account("lapsed", i, 0));
    let node: T::AccountId = account("node", i, 0);
    let key = keys_of::<T>(&node)?;
    enrol::<T>(person, &node, &key, Some(0));
    Ok(())
}

/// `count` anchors on the list.
fn anchors<T: Config>(count: u32) -> Vec<T::AccountId> {
    let list: Vec<T::AccountId> = (0..count).map(|i| account("anchor", i, 0)).collect();
    Anchors::<T>::put(BoundedVec::truncate_from(list.clone()));
    list
}

fn authority<T: Config>() -> Result<T::RuntimeOrigin, BenchmarkError> {
    T::AuthorityOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A person registers a node with new keys; the node registered before
    /// ran under another account with other keys, which are removed.
    #[benchmark]
    fn join() -> Result<(), BenchmarkError> {
        anchors::<T>(T::MaxAnchors::get());
        let who: T::AccountId = account("joiner", 0, 0);
        let person = T::BenchmarkHelper::person(&who);
        let old: T::AccountId = account("old node", 0, 0);
        let old_key = keys_of::<T>(&old)?;
        enrol::<T>(person, &old, &old_key, Some(0));
        let (keys, proof) = T::BenchmarkHelper::node_keys(&who);
        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()), keys, proof);
        assert!(!KeyOwner::<T>::contains_key(&old_key));
        assert!(!T::NodeKeys::has_keys(&old));
        assert!(T::NodeKeys::has_keys(&who));
        Ok(())
    }

    /// A candidate leaves, beside the most anchors.
    #[benchmark]
    fn leave() -> Result<(), BenchmarkError> {
        anchors::<T>(T::MaxAnchors::get());
        let (who, person, _) = candidate::<T>(0, Some(0))?;
        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()));
        assert!(!Candidates::<T>::contains_key(person));
        assert!(!T::NodeKeys::has_keys(&who));
        Ok(())
    }

    /// The heartbeat of a node for the present shift.
    #[benchmark]
    fn heartbeat() -> Result<(), BenchmarkError> {
        let shift: ShiftIndex = 5;
        CurrentShift::<T>::put(shift);
        let (_, person, key) = candidate::<T>(0, Some(shift - 1))?;
        // the dearer way: one that opens the secret of the shift before
        let secret = [7; 32];
        Seals::<T>::insert(person, (shift - 1, seal_of(&person, shift - 1, &secret)));
        let beat = Heartbeat {
            person,
            shift,
            opens: Some(secret),
            seals: [8; 32],
        };
        let signature = key
            .sign(&heartbeat_payload(&beat))
            .ok_or(BenchmarkError::Stop("the node key is not in the keystore"))?;
        let call = Call::<T>::heartbeat {
            heartbeat: beat,
            signature,
        };
        #[block]
        {
            Pallet::<T>::pre_dispatch(&call)
                .map_err(|_| BenchmarkError::Stop("the heartbeat was refused"))?;
            call.dispatch_bypass_filter(RawOrigin::None.into())?;
        }
        assert_eq!(
            Candidates::<T>::get(person).and_then(|c| c.last_heartbeat),
            Some(shift)
        );
        Ok(())
    }

    /// The last free place on the list of anchors is taken.
    #[benchmark]
    fn add_anchor() -> Result<(), BenchmarkError> {
        let origin = authority::<T>()?;
        let most = T::MaxAnchors::get();
        anchors::<T>(most - 1);
        let anchor: T::AccountId = account("anchor", most - 1, 0);
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, anchor);
        assert_eq!(Anchors::<T>::get().len(), most as usize);
        Ok(())
    }

    /// The last of the most anchors leaves the list.
    #[benchmark]
    fn remove_anchor() -> Result<(), BenchmarkError> {
        let origin = authority::<T>()?;
        let most = T::MaxAnchors::get();
        let mut list = anchors::<T>(most);
        let anchor = list.pop().ok_or(BenchmarkError::Weightless)?;
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, anchor);
        assert_eq!(Anchors::<T>::get().len(), list.len());
        Ok(())
    }

    /// A candidate is blacklisted: its node and keys are removed.
    #[benchmark]
    fn blacklist() -> Result<(), BenchmarkError> {
        let origin = authority::<T>()?;
        let (who, person, _) = candidate::<T>(0, Some(0))?;
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, person);
        assert!(Blacklist::<T>::contains_key(person));
        assert!(!T::NodeKeys::has_keys(&who));
        Ok(())
    }

    /// A person leaves the blacklist.
    #[benchmark]
    fn unblacklist() -> Result<(), BenchmarkError> {
        let origin = authority::<T>()?;
        let person = T::BenchmarkHelper::person(&account("person", 0, 0));
        Blacklist::<T>::insert(person, ());
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, person);
        assert!(!Blacklist::<T>::contains_key(person));
        Ok(())
    }

    /// The plan of a shift: the most anchors with keys, `o` online
    /// candidates, `g` candidates to be dropped with their keys.
    #[benchmark]
    fn plan(
        o: Linear<0, { T::MaxCandidates::get() }>,
        g: Linear<0, { T::MaxCandidates::get() }>,
    ) -> Result<(), BenchmarkError> {
        for anchor in anchors::<T>(T::MaxAnchors::get()) {
            keys_of::<T>(&anchor)?;
        }
        let ended: ShiftIndex = 10;
        CurrentShift::<T>::put(ended);
        for i in 0..o {
            candidate::<T>(i, Some(ended))?;
        }
        for i in 0..g {
            lapsed::<T>(i)?;
        }
        Cursor::<T>::put([0x80; 16]);
        #[block]
        {
            Pallet::<T>::plan(ended + 2);
        }
        assert_eq!(Candidates::<T>::count(), o);
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
