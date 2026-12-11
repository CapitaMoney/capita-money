// Capita Money – pallet-capita-quota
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

//! Benchmarks of the two questions the ways into the chain ask
//! (frame-benchmarking v2). The pallet has no calls: what it costs is
//! charged by those who ask – the nonce check of signed transactions and the
//! actions of device keys. `scripts/benchmark-pallet.sh` runs them in the
//! runtime and writes `weights.rs`.
//!
//! Worst case of both: a key without a person, right before its transaction
//! runs – the runtime asks who stands behind the key, the call is checked
//! against the list of calls open to new keys, and the count of the block
//! is read (and, by `spend`, written) besides the count of the day.

use frame_benchmarking::v2::*;

use crate::*;

/// A key nobody stands behind, which sent one transaction in this block
/// already – so that the count of the block is there to be read.
fn new_key<T: Config>() -> T::AccountId {
    let block = frame_system::Pallet::<T>::block_number();
    NewKeysInBlock::<T>::put((block, 0));
    account("new key", 0, 0)
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// Whether a key without a person may send a call now.
    #[benchmark]
    fn check() -> Result<(), BenchmarkError> {
        let who = new_key::<T>();
        let call = T::BenchmarkHelper::new_key_call();
        #[block]
        {
            Pallet::<T>::check(&who, &call, true)
                .map_err(|_| BenchmarkError::Stop("not let in"))?;
        }
        Ok(())
    }

    /// The transaction of a key without a person runs: checked again,
    /// counted for the day and for the block.
    #[benchmark]
    fn spend() -> Result<(), BenchmarkError> {
        let who = new_key::<T>();
        let call = T::BenchmarkHelper::new_key_call();
        #[block]
        {
            Pallet::<T>::spend(&who, &call).map_err(|_| BenchmarkError::Stop("not let in"))?;
        }
        assert_eq!(Pallet::<T>::new_keys_in_block(), 1);
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
