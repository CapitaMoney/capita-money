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

//! # pallet-capita-family
//!
//! Children (owner A′ 2026-12-13, `docs/adr/0052-children.md`).
//!
//! A child under `children.own_check_from_age` has an account, but no key: a
//! verified parent opens it with the claim an identity service made out to it
//! ([`Pallet::add_child`]) and leads it ([`Pallet::act_for`]) – only with the
//! calls the runtime lets through ([`Config::ChildCalls`]). From that age on
//! the child passes the check itself: its account moves to its own key at
//! once, whatever the parent says (`pallet-capita-credential`, through
//! [`Pallet::leaves_home`]).
//!
//! The account number of a child follows from the family and a running number
//! ([`child_account`]), so no key can ever belong to it and nobody but the
//! family can use a claim made out to it. A family is named after the first
//! account of the parent; when the parent moves to a new key, it follows
//! ([`Pallet::moved`]).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;

use capita_credential::types::{Claim, Signature};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;

/// The claims and accounts of the chain, as this pallet needs them:
/// `pallet-capita-credential` and `pallet-capita`.
pub trait Ledger<AccountId> {
    /// Block time in seconds since the Unix epoch.
    fn now() -> u64;
    /// The verification level the account has now.
    fn level(who: &AccountId) -> u8;
    /// Whether the account is in normal operation: not locked by the move of
    /// a lost key, not frozen, not closed.
    fn active(who: &AccountId) -> bool;
    /// Opens the account, if it is not open.
    fn open(who: &AccountId) -> DispatchResult;
    /// Presents `claim` for the account it is made out to.
    fn present(who: &AccountId, claim: Claim, signature: Signature) -> DispatchResult;
    /// Asks for the move of the account the person of `claim` holds to the
    /// account the claim is made out to.
    fn request_move(who: &AccountId, claim: Claim, signature: Signature) -> DispatchResult;
    /// The heavier of the last two, with the opening.
    fn weight() -> Weight;
}

/// The bytes a child's account number is the hash of.
fn child_bytes(family: &[u8; 32], number: u32) -> Vec<u8> {
    let mut bytes = b"capita/child/v1".to_vec();
    bytes.extend_from_slice(family);
    bytes.extend_from_slice(&number.to_le_bytes());
    bytes
}

/// The account of child `number` of `family` (BLAKE2b-256, as the identity
/// service and the app compute it).
#[must_use]
pub fn child_account(family: &[u8; 32], number: u32) -> [u8; 32] {
    sp_io::hashing::blake2_256(&child_bytes(family, number))
}

// A claim is large and the other call small: a call lives for one extrinsic.
#[allow(clippy::large_enum_variant)]
#[frame_support::pallet]
pub mod pallet {
    use alloc::boxed::Box;

    use capita_core::types::{Date, Timestamp};
    use capita_credential::types::{Claim, Signature};
    use frame_support::dispatch::{GetDispatchInfo, PostDispatchInfo};
    use frame_support::pallet_prelude::*;
    use frame_support::traits::Contains;
    use frame_system::pallet_prelude::*;
    use sp_runtime::traits::Dispatchable;

    use super::{child_account, Ledger};

    /// The days a parent's new children are counted over.
    const YEAR_DAYS: u32 = 365;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// The values of rule namespace `children` (`rules/alpha.toml`) and what
    /// the runtime supplies.
    #[pallet::config]
    pub trait Config:
        frame_system::Config<
        RuntimeEvent: From<Event<Self>>,
        AccountId: Into<[u8; 32]> + From<[u8; 32]>,
    >
    {
        /// The calls of the chain.
        type RuntimeCall: Parameter
            + Dispatchable<RuntimeOrigin = Self::RuntimeOrigin, PostInfo = PostDispatchInfo>
            + GetDispatchInfo;
        /// Claims and accounts.
        type Ledger: Ledger<Self::AccountId>;
        /// What a parent may do with a child's account.
        type ChildCalls: Contains<<Self as Config>::RuntimeCall>;
        /// Of these, what waits while the child's money is held
        /// ([`Config::HoldUntilAge`]): what spends it.
        type SpendingCalls: Contains<<Self as Config>::RuntimeCall>;
        /// The level a parent needs (`verification.document_level`).
        #[pallet::constant]
        type ParentLevel: Get<u8>;
        /// From this age on a child passes the check itself
        /// (`children.own_check_from_age`).
        #[pallet::constant]
        type OwnCheckFromAge: Get<u16>;
        /// Until this age a parent may renew the check of a child already
        /// theirs (`children.parent_check_until_age`).
        #[pallet::constant]
        type ParentCheckUntilAge: Get<u16>;
        /// Most children one parent may add in 365 days; 0 = no limit
        /// (`children.max_per_year`).
        #[pallet::constant]
        type MaxPerYear: Get<u32>;
        /// The money of a child waits until this age (`issuance.kids.
        /// hold_until_age`); 0: the parent leads it from the start.
        #[pallet::constant]
        type HoldUntilAge: Get<u16>;
    }

    /// The family a parent leads: the first account the parent had.
    #[pallet::storage]
    pub type FamilyOf<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, T::AccountId>;

    /// The number the next child of a family gets.
    #[pallet::storage]
    pub type NextChild<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u32, ValueQuery>;

    /// A child led by a family, and its date of birth.
    #[pallet::storage]
    pub type Children<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, (T::AccountId, Date)>;

    /// The days (since 1970) the last children of a family were added on, at
    /// most [`Config::MaxPerYear`].
    #[pallet::storage]
    pub type Added<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, BoundedVec<u32, T::MaxPerYear>, ValueQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A parent opened the account of a child.
        ChildAdded {
            parent: T::AccountId,
            child: T::AccountId,
        },
        /// A parent acted for a child.
        Acted {
            child: T::AccountId,
            result: DispatchResult,
        },
        /// The account of a child moved to another key: its own, or – after
        /// a decision of the board – another parent's.
        ChildLeft {
            child: T::AccountId,
            to: T::AccountId,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The caller is not verified by a document of their own.
        ParentNotVerified,
        /// The claim is not made out to the next child of this family, nor
        /// to one it leads.
        NotThisFamily,
        /// The claim names no date of birth.
        BornUnknown,
        /// Old enough to pass the check themselves.
        OwnCheckNeeded,
        /// The claim states more than a parent can vouch for.
        LevelTooHigh,
        /// As many new children this year as the rules allow.
        TooManyThisYear,
        /// The account of the caller is locked, frozen or closed.
        ParentLocked,
        /// The caller does not lead this child.
        NotYourChild,
        /// A parent cannot do this for a child.
        NotForChildren,
        /// The money of the child waits until it is older.
        HeldForChild,
        /// More children than numbers.
        TooManyChildren,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Open or renew the account of a child of the caller with a claim an
        /// identity service made out to it: the account of the next number of
        /// the family ([`child_account`]) for a new child, the child's own
        /// for one the caller leads already.
        ///
        /// `moving`: the child has an account elsewhere – with the other
        /// parent. It is asked for, not taken: the other parent can object,
        /// then the board decides (`credential.requestMove`).
        #[pallet::call_index(0)]
        #[pallet::weight(T::Ledger::weight().saturating_add(T::DbWeight::get().reads_writes(6, 4)))]
        pub fn add_child(
            origin: OriginFor<T>,
            claim: Claim,
            signature: Signature,
            moving: bool,
        ) -> DispatchResult {
            let parent = ensure_signed(origin)?;
            ensure!(
                T::Ledger::level(&parent) >= T::ParentLevel::get(),
                Error::<T>::ParentNotVerified
            );
            ensure!(
                claim.level.0 < T::ParentLevel::get(),
                Error::<T>::LevelTooHigh
            );
            let child = T::AccountId::from(claim.subject.0);
            let born = claim.born.ok_or(Error::<T>::BornUnknown)?;
            let today = Self::today()?;
            let age = born.age_on(today);
            let family = FamilyOf::<T>::get(&parent).unwrap_or_else(|| parent.clone());
            if let Some((leads, _)) = Children::<T>::get(&child) {
                ensure!(leads == family, Error::<T>::NotYourChild);
                ensure!(
                    age < T::ParentCheckUntilAge::get(),
                    Error::<T>::OwnCheckNeeded
                );
                Children::<T>::insert(&child, (family, born));
                return if moving {
                    T::Ledger::request_move(&child, claim, signature)
                } else {
                    T::Ledger::present(&child, claim, signature)
                };
            }
            ensure!(age < T::OwnCheckFromAge::get(), Error::<T>::OwnCheckNeeded);
            let number = NextChild::<T>::get(&family);
            ensure!(
                child_account(&family.clone().into(), number) == claim.subject.0,
                Error::<T>::NotThisFamily
            );
            Self::count_new(&family, today)?;
            NextChild::<T>::insert(
                &family,
                number.checked_add(1).ok_or(Error::<T>::TooManyChildren)?,
            );
            FamilyOf::<T>::insert(&parent, &family);
            Children::<T>::insert(&child, (family, born));
            T::Ledger::open(&child)?;
            if moving {
                T::Ledger::request_move(&child, claim, signature)?;
            } else {
                T::Ledger::present(&child, claim, signature)?;
            }
            Self::deposit_event(Event::ChildAdded { parent, child });
            Ok(())
        }

        /// Act for a child the caller leads. What a parent may do for a child
        /// is what [`Config::ChildCalls`] lets through: claim and pay, and
        /// object to a move. Never vote, sell, chat, vouch.
        #[pallet::call_index(1)]
        #[pallet::weight({
            let inner = call.get_dispatch_info();
            (
                T::DbWeight::get().reads(3).saturating_add(inner.call_weight),
                inner.class,
            )
        })]
        pub fn act_for(
            origin: OriginFor<T>,
            child: T::AccountId,
            call: Box<<T as Config>::RuntimeCall>,
        ) -> DispatchResult {
            let parent = ensure_signed(origin)?;
            let (family, born) = Children::<T>::get(&child).ok_or(Error::<T>::NotYourChild)?;
            ensure!(
                FamilyOf::<T>::get(&parent) == Some(family),
                Error::<T>::NotYourChild
            );
            // The holder of a lost phone must not get at the child's money
            // while the parent's own is locked.
            ensure!(T::Ledger::active(&parent), Error::<T>::ParentLocked);
            ensure!(T::ChildCalls::contains(&call), Error::<T>::NotForChildren);
            let held = born.age_on(Self::today()?) < T::HoldUntilAge::get();
            ensure!(
                !held || !T::SpendingCalls::contains(&call),
                Error::<T>::HeldForChild
            );
            let result = call
                .dispatch(frame_system::RawOrigin::Signed(child.clone()).into())
                .map(|_| ())
                .map_err(|e| e.error);
            Self::deposit_event(Event::Acted { child, result });
            result
        }
    }

    impl<T: Config> Pallet<T> {
        fn today() -> Result<Date, DispatchError> {
            Date::of(Timestamp::from_secs(T::Ledger::now()))
                .map_err(|_| DispatchError::Other("clock outside the calendar"))
        }

        /// Counts a new child of the family; refused beyond the brake.
        fn count_new(family: &T::AccountId, today: Date) -> DispatchResult {
            if T::MaxPerYear::get() == 0 {
                return Ok(());
            }
            let today = today
                .day_number()
                .ok_or(DispatchError::Other("clock outside the calendar"))?;
            Added::<T>::try_mutate(family, |days| {
                days.retain(|day| today.saturating_sub(*day) < YEAR_DAYS);
                days.try_push(today)
                    .map_err(|_| Error::<T>::TooManyThisYear.into())
            })
        }

        /// Whether the move of `from` under `claim` is a child passing its
        /// own check: then it happens at once and nobody can stop it (owner
        /// A6).
        pub fn leaves_home(from: &T::AccountId, claim: &Claim) -> bool {
            claim.level.0 >= T::ParentLevel::get() && Children::<T>::contains_key(from)
        }

        /// The account `from` moved to `to`. A parent's family follows; a
        /// child stops being led by the old parent.
        pub fn moved(from: &T::AccountId, to: &T::AccountId) {
            if let Some(family) = FamilyOf::<T>::take(from) {
                FamilyOf::<T>::insert(to, family);
            }
            if Children::<T>::take(from).is_some() {
                Self::deposit_event(Event::ChildLeft {
                    child: from.clone(),
                    to: to.clone(),
                });
            }
        }

        /// What [`Pallet::moved`] and [`Pallet::leaves_home`] cost a move.
        #[must_use]
        pub fn weight() -> Weight {
            T::DbWeight::get().reads_writes(3, 3)
        }
    }
}
