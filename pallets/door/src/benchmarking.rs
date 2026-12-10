// Capita Money – pallet-capita-door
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

//! Benchmarks of every call of the pallet (frame-benchmarking v2), each in
//! its worst case. `scripts/benchmark-pallet.sh` runs them in the runtime
//! and writes `weights.rs`.
//!
//! A voucher comes as a transaction without signer: a block checks it twice,
//! before the call (`pre_dispatch`, the check of the pool) and in it.
//! `redeem` measures both. The key of the door is made in the keystore the
//! benchmark command of the node provides (the tests give one too).

use capita_core::types::{AccountId as CoreId, Amount};
use capita_door::encoding::voucher_bytes;
use capita_door::types::{Door, DoorId, DoorSignature, DoorStatus, PaymentRef, Voucher};
use frame_benchmarking::v2::*;
use frame_support::traits::{EnsureOrigin, UnfilteredDispatchable};
use frame_support::unsigned::ValidateUnsigned;
use frame_system::RawOrigin;
use sp_core::crypto::KeyTypeId;

use crate::*;

/// Key type of the door keys in the keystore of the benchmarks.
const DOOR: KeyTypeId = KeyTypeId(*b"door");

/// Most Capita a door of the benchmarks signs for, in cents.
const MOST: u64 = 100_000;

/// The payment of the benchmarks.
const PAYMENT: PaymentRef = PaymentRef([7; 32]);

fn entry(key: [u8; 32], status: DoorStatus) -> Door {
    Door {
        key,
        max_amount: Amount::from_cents(MOST),
        status,
    }
}

/// A door on the list whose key is in the keystore: its number and key.
fn listed<T: Config>() -> (DoorId, sp_core::ed25519::Public) {
    let key = sp_io::crypto::ed25519_generate(DOOR, None);
    let id = NextDoor::<T>::get();
    Doors::<T>::insert(DoorId(id), entry(key.0, DoorStatus::Active));
    NextDoor::<T>::put(id.saturating_add(1));
    (DoorId(id), key)
}

fn registry<T: Config>() -> Result<T::RuntimeOrigin, BenchmarkError> {
    T::RegistryOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A voucher for the most its door may sign, to an account that can
    /// receive: checked before the call and in it, minted, recorded.
    #[benchmark]
    fn redeem() -> Result<(), BenchmarkError> {
        let (door, key) = listed::<T>();
        let account: T::AccountId = account("buyer", 0, 0);
        T::BenchmarkHelper::open(&account);
        let voucher = Voucher {
            door,
            payment: PAYMENT,
            account: CoreId(account.into()),
            amount: Amount::from_cents(MOST),
        };
        let bytes = voucher_bytes(&Pallet::<T>::audience(), &voucher);
        let signature = sp_io::crypto::ed25519_sign(DOOR, &key, &bytes)
            .ok_or(BenchmarkError::Stop("no key in the keystore"))?;
        let call = Call::<T>::redeem {
            voucher,
            signature: DoorSignature(signature.0),
        };
        #[block]
        {
            Pallet::<T>::pre_dispatch(&call)
                .map_err(|_| BenchmarkError::Stop("the voucher was refused"))?;
            call.dispatch_bypass_filter(RawOrigin::None.into())?;
        }
        assert!(Redeemed::<T>::contains_key(PAYMENT));
        Ok(())
    }

    /// A door is put on the list.
    #[benchmark]
    fn register_door() -> Result<(), BenchmarkError> {
        let origin = registry::<T>()?;
        let id = NextDoor::<T>::get();
        #[extrinsic_call]
        _(
            origin as T::RuntimeOrigin,
            entry([1; 32], DoorStatus::Active),
        );
        assert!(Doors::<T>::contains_key(DoorId(id)));
        Ok(())
    }

    /// The entry of a door changes: another key, suspended.
    #[benchmark]
    fn update_door() -> Result<(), BenchmarkError> {
        let origin = registry::<T>()?;
        let (door, _) = listed::<T>();
        #[extrinsic_call]
        _(
            origin as T::RuntimeOrigin,
            door,
            entry([2; 32], DoorStatus::Suspended),
        );
        assert_eq!(
            Doors::<T>::get(door).map(|d| d.status),
            Some(DoorStatus::Suspended)
        );
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
