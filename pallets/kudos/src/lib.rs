// Capita Money – pallet-capita-kudos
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

//! # pallet-capita-kudos
//!
//! Kudos reserved for somebody without an account (rule 38, owner O106 –
//! O108, Claude defaults C108/C109; `docs/adr/0048-reserved-kudos.md`).
//! The rule is `capita_core::kudos`; this pallet keeps the reservations:
//!
//! - [`Open`]: per giver the open reservations – one-time key, amount, end;
//! - [`Givers`]: per one-time key the giver who reserved under it.
//!
//! [`Call::reserve`] holds Capita back in the giver's own account: the
//! ledger (`pallet-capita`) asks this pallet what is held
//! ([`Pallet::held`]) before the giver's key spends. [`Call::claim`] moves
//! them to the account of whoever signs the claim with the one-time key –
//! the receiver, who got its secret half in the giver's own mail. Unclaimed
//! after `kudos.reserve_for` the hold simply ends. The runtime wires the
//! ledger in through [`Ledger`]; neither pallet knows the other.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;

/// What the pallet needs of the ledger.
pub trait Ledger {
    /// The time of the chain.
    fn now() -> Timestamp;
    /// What `account` could give away now: its balance less every hold
    /// (this pallet's included), never credit; nothing unless active.
    fn spendable(account: &CoreId) -> Amount;
    /// The account `account` moved to, or itself.
    fn resolve(account: &CoreId) -> CoreId;
    /// Whether a verified person stands behind `account`.
    fn is_member(account: &CoreId) -> bool;
    /// Pays `amount` from `from` to `to`, with the checks of a payment.
    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult;
    /// The most [`Ledger::pay`] costs.
    fn pay_weight() -> Weight;
}

#[frame_support::pallet]
pub mod pallet {
    use super::Ledger;
    use capita_core::kudos::{self, Change, KudosError, KudosRules, Reservation};
    use capita_core::types::{AccountId as CoreId, Amount, Duration, Timestamp};
    use frame_support::pallet_prelude::*;
    use frame_system::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// The values of rule namespace `kudos` (`rules/alpha.toml`) and the
    /// ledger.
    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>, AccountId: Into<[u8; 32]>>
    {
        /// The ledger: balances, payments, members.
        type Ledger: Ledger;
        /// How long kudos stay reserved (`kudos.reserve_for`), in seconds.
        #[pallet::constant]
        type ReserveFor: Get<u64>;
        /// Most open reservations of one giver (`kudos.max_open`).
        #[pallet::constant]
        type MaxOpen: Get<u32>;
    }

    /// Per giver: the open reservations.
    #[pallet::storage]
    pub type Open<T: Config> =
        StorageMap<_, Blake2_128Concat, CoreId, BoundedVec<Reservation, T::MaxOpen>, ValueQuery>;

    /// Per one-time key: the giver who reserved under it (the account then;
    /// it may have moved to a new key since).
    #[pallet::storage]
    pub type Givers<T: Config> = StorageMap<_, Blake2_128Concat, [u8; 32], CoreId>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// `amount` of `giver` is reserved under `key` until `until`.
        Reserved {
            giver: CoreId,
            key: [u8; 32],
            amount: Amount,
            until: Timestamp,
        },
        /// The kudos under `key` went from `giver` to `receiver`: `paid` of
        /// the `amount` reserved (less only if the giver's account no longer
        /// holds them all).
        Claimed {
            key: [u8; 32],
            giver: CoreId,
            receiver: CoreId,
            amount: Amount,
            paid: Amount,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Nothing to reserve: the amount is zero.
        NothingToReserve,
        /// The giver's free Capita do not cover the amount.
        NotEnough,
        /// The giver has as many reservations open as the rules allow.
        TooMany,
        /// That key is in use: every reservation needs a new one.
        KeyInUse,
        /// No reservation under that key.
        NotReserved,
        /// The reservation has ended: unclaimed in time.
        Expired,
        /// The signature is not the one-time key's for this account.
        BadSignature,
        /// Only a verified member can claim kudos.
        NotAMember,
        /// A giver cannot claim their own kudos back.
        OwnKudos,
        /// The giver's account cannot pay now (frozen, or nothing left).
        GiverCannotPay,
        /// A sum beyond all money.
        Overflow,
    }

    impl<T> From<KudosError> for Error<T> {
        fn from(e: KudosError) -> Self {
            match e {
                KudosError::NothingToReserve => Self::NothingToReserve,
                KudosError::NotEnough => Self::NotEnough,
                KudosError::TooMany => Self::TooMany,
                KudosError::NotReserved => Self::NotReserved,
                KudosError::Expired => Self::Expired,
                KudosError::Arithmetic(_) => Self::Overflow,
            }
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Reserve `amount` of the caller's Capita for whoever holds the
        /// secret half of the one-time key `key`. They stay in the
        /// caller's account, locked, until claimed or `kudos.reserve_for`
        /// has passed.
        #[pallet::call_index(0)]
        #[pallet::weight(Pallet::<T>::reserve_weight())]
        pub fn reserve(origin: OriginFor<T>, key: [u8; 32], amount: Amount) -> DispatchResult {
            let giver = CoreId(ensure_signed(origin)?.into());
            ensure!(!Givers::<T>::contains_key(key), Error::<T>::KeyInUse);
            let now = T::Ledger::now();
            let free = T::Ledger::spendable(&giver);
            let open = Open::<T>::get(giver);
            let change = kudos::reserve(&open, key, amount, free, now, Self::rules())
                .map_err(Error::<T>::from)?;
            let until = change.open.last().map_or(now, |r| r.until);
            Self::write(&giver, change)?;
            Givers::<T>::insert(key, giver);
            Self::deposit_event(Event::Reserved {
                giver,
                key,
                amount,
                until,
            });
            Ok(())
        }

        /// Claim the kudos reserved under `key` into the caller's account:
        /// `signature` is the one-time key's over
        /// `capita_core::kudos::claim_message(key, caller)`.
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::claim_weight())]
        pub fn claim(origin: OriginFor<T>, key: [u8; 32], signature: [u8; 64]) -> DispatchResult {
            let receiver = CoreId(ensure_signed(origin)?.into());
            let message = kudos::claim_message(&key, &receiver);
            ensure!(
                sp_io::crypto::ed25519_verify(
                    &sp_core::ed25519::Signature::from_raw(signature),
                    &message,
                    &sp_core::ed25519::Public::from_raw(key),
                ),
                Error::<T>::BadSignature
            );
            ensure!(T::Ledger::is_member(&receiver), Error::<T>::NotAMember);
            let first = Givers::<T>::get(key).ok_or(Error::<T>::NotReserved)?;
            let giver = T::Ledger::resolve(&first);
            ensure!(giver != T::Ledger::resolve(&receiver), Error::<T>::OwnKudos);
            let open = Open::<T>::get(giver);
            let (amount, change) =
                kudos::claim(&open, &key, T::Ledger::now()).map_err(Error::<T>::from)?;
            Self::write(&giver, change)?;
            // The hold is lifted; what the account still holds of it moves.
            // A frozen account pays nothing now: the claim waits, the
            // reservation stays.
            let paid = amount.min(T::Ledger::spendable(&giver));
            ensure!(!paid.is_zero(), Error::<T>::GiverCannotPay);
            T::Ledger::pay(giver, receiver, paid)?;
            Self::deposit_event(Event::Claimed {
                key,
                giver,
                receiver,
                amount,
                paid,
            });
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// The rules as the core takes them.
        fn rules() -> KudosRules {
            KudosRules {
                reserve_for: Duration::from_secs(T::ReserveFor::get()),
                max_open: T::MaxOpen::get(),
            }
        }

        /// Stores a giver's list and forgets the keys that left it.
        fn write(giver: &CoreId, change: Change) -> DispatchResult {
            for key in &change.gone {
                Givers::<T>::remove(key);
            }
            if change.open.is_empty() {
                Open::<T>::remove(giver);
            } else {
                let open: BoundedVec<_, T::MaxOpen> =
                    change.open.try_into().map_err(|_| Error::<T>::TooMany)?;
                Open::<T>::insert(giver, open);
            }
            Ok(())
        }

        /// What `account` holds back at `now`: its live reservations.
        pub fn held(account: &CoreId, now: Timestamp) -> Amount {
            // A sum beyond all money cannot be reserved: each one was free.
            kudos::held(&Open::<T>::get(account), now).unwrap_or(Amount::from_cents(u64::MAX))
        }

        /// `from` moved to the new key `to`: its reservations follow, as
        /// far as they fit.
        pub fn moved(from: &CoreId, to: &CoreId, now: Timestamp) {
            let old = Open::<T>::take(from);
            if old.is_empty() {
                return;
            }
            let change = kudos::merge(&Open::<T>::get(to), &old, now, T::MaxOpen::get());
            // Never more than MaxOpen: merge keeps at most that many.
            let _ = Self::write(to, change);
        }

        /// `account` was closed: its reservations end.
        pub fn closed(account: &CoreId) {
            for r in Open::<T>::take(account) {
                Givers::<T>::remove(r.key);
            }
        }

        /// The most [`Pallet::held`], [`Pallet::moved`] or
        /// [`Pallet::closed`] costs: two lists read and written, every key
        /// of one forgotten.
        pub fn weight() -> Weight {
            T::DbWeight::get().reads_writes(2, 2_u64.saturating_add(T::MaxOpen::get().into()))
        }

        /// Rounded up from what was measured on the runtime
        /// (`runtime/src/costs.rs`, ADR 0082): the key, the list and the
        /// ledger's view of the giver (account, balance, list again) read;
        /// the list, the key and every ended key written.
        pub fn reserve_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(8, 2_u64.saturating_add(T::MaxOpen::get().into()))
                .saturating_add(Weight::from_parts(450_000_000, 4_608))
        }

        /// Like [`Pallet::reserve_weight`]: one Ed25519
        /// signature checked (about 50 µs), the key, the list and the
        /// ledger's view read, list and keys written, then the payment.
        pub fn claim_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(9, 2_u64.saturating_add(T::MaxOpen::get().into()))
                .saturating_add(Weight::from_parts(450_000_000, 4_608))
                .saturating_add(T::Ledger::pay_weight())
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
        /// Every reservation's key names a giver whose account (or the one
        /// it moved to) keeps it, and no key names nobody's.
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut kept: u64 = 0;
            for (owner, open) in Open::<T>::iter() {
                if open.is_empty() {
                    return Err("an empty list is stored");
                }
                for r in open {
                    let giver = Givers::<T>::get(r.key).ok_or("a reservation without its key")?;
                    if T::Ledger::resolve(&giver) != owner {
                        return Err("a key names another giver than the list it is in");
                    }
                    kept = kept.saturating_add(1);
                }
            }
            if u64::try_from(Givers::<T>::iter().count()).unwrap_or(u64::MAX) != kept {
                return Err("a key whose reservation is gone");
            }
            Ok(())
        }
    }
}
