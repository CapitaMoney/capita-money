// Capita Money – pallet-capita-funnel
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

//! # pallet-capita-funnel
//!
//! Counts the funnel pattern (owner H3, `verification.md` §9.7,
//! `docs/adr/0046-funnel-notice.md`): many accounts passing almost all of
//! each payout to one address. The rule is `capita_core::funnel`; this
//! pallet keeps what it needs, in the open:
//!
//! - [`Passes`]: per sending account its latest payout and where most of it
//!   went – one small record, never a list of pairs;
//! - [`Senders`]: per receiver the number of accounts whose latest payout
//!   it received almost whole.
//!
//! The ledger (`pallet-capita`) tells it of every payout, payment and
//! account that is gone; the runtime wires the two ([`Pallet::paid_out`],
//! [`Pallet::paid`], [`Pallet::gone`]). The pallet has no calls and no
//! events, and decides nothing about anybody: each sender's app reads its
//! own record and its receiver's number and shows a private notice from
//! `funnel.notice_from` senders on (`app/features/funnel/`).

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

#[frame_support::pallet]
pub mod pallet {
    use capita_core::funnel::{self, FunnelRules, Pass, Step};
    use capita_core::types::{AccountId as CoreId, Amount, Duration, Share, Timestamp};
    use frame_support::pallet_prelude::*;
    use frame_system::pallet_prelude::BlockNumberFor;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// The values of rule namespace `funnel` (`rules/alpha.toml`).
    #[pallet::config]
    pub trait Config: frame_system::Config {
        /// The part of a payout that, sent to one receiver, passes it on
        /// (`funnel.pass_share`), in parts per million.
        #[pallet::constant]
        type PassShare: Get<u32>;
        /// How long after a payout the payments count
        /// (`funnel.pass_within`), in seconds.
        #[pallet::constant]
        type PassWithin: Get<u64>;
    }

    /// Per sending account: its latest payout and where most of it went.
    #[pallet::storage]
    pub type Passes<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Pass>;

    /// Per receiver: the accounts whose latest payout it received almost
    /// whole.
    #[pallet::storage]
    pub type Senders<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, u32, ValueQuery>;

    impl<T: Config> Pallet<T> {
        /// The rules as the core takes them.
        fn rules() -> FunnelRules {
            FunnelRules {
                // Checked when the rules crate was built: at most 100 %.
                pass_share: Share::from_ppm(T::PassShare::get()).unwrap_or(Share::ONE),
                pass_within: Duration::from_secs(T::PassWithin::get()),
            }
        }

        /// `account` received a payout of `amount` at `now`.
        pub fn paid_out(account: &CoreId, amount: Amount, now: Timestamp) {
            let old = Passes::<T>::get(account);
            if let Some(step) = funnel::paid_out(old.as_ref(), amount, now) {
                Self::apply(account, step);
            }
        }

        /// `from` paid `amount` to `to` at `now`.
        pub fn paid(from: &CoreId, to: &CoreId, amount: Amount, now: Timestamp) {
            let old = Passes::<T>::get(from);
            // An overflow only on sums far beyond all money: then nothing
            // is counted, and the payment stands.
            if let Ok(Some(step)) = funnel::paid(old.as_ref(), *to, amount, now, &Self::rules()) {
                Self::apply(from, step);
            }
        }

        /// `account` is gone: moved to a new key, or closed.
        pub fn gone(account: &CoreId) {
            let old = Passes::<T>::get(account);
            if let Some(step) = funnel::gone(old.as_ref()) {
                Self::apply(account, step);
            }
        }

        /// The most any of the three costs: the record read and written,
        /// one receiver's number read and written.
        pub fn weight() -> Weight {
            T::DbWeight::get().reads_writes(2, 2)
        }

        fn apply(account: &CoreId, step: Step) {
            match step.pass {
                Some(pass) => Passes::<T>::insert(account, pass),
                None => Passes::<T>::remove(account),
            }
            if let Some(receiver) = step.remove {
                Senders::<T>::mutate_exists(receiver, |n| {
                    *n = n.and_then(|n| n.checked_sub(1)).filter(|n| *n > 0);
                });
            }
            if let Some(receiver) = step.add {
                Senders::<T>::mutate(receiver, |n| *n = n.saturating_add(1));
            }
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    impl<T: Config> Pallet<T> {
        /// Every receiver's number is the number of records that pass on to
        /// it, and none is kept at zero.
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut counted = alloc::collections::BTreeMap::<CoreId, u32>::new();
            for (_, pass) in Passes::<T>::iter() {
                if let (true, Some(to)) = (pass.passed, pass.to) {
                    let n = counted.entry(to).or_default();
                    *n = n.saturating_add(1);
                }
            }
            for (receiver, n) in Senders::<T>::iter() {
                if counted.remove(&receiver) != Some(n) {
                    return Err("a receiver's number is not its passed records");
                }
            }
            if counted.is_empty() {
                Ok(())
            } else {
                Err("passed records whose receiver has no number")
            }
        }
    }
}

extern crate alloc;
