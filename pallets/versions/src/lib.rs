// Capita Money – pallet-capita-versions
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

//! # pallet-capita-versions
//!
//! The number of the newest version of the programs (ADR 0172). Versions are
//! signed by several people and lie at places anybody can run; a place cannot
//! make a version, but it can keep quiet about one (ADR 0102). The chain
//! cannot: once the number stands here, every host with a node sees that
//! there is something its places do not offer.
//!
//! The same people who sign the list of a version sign its number and the
//! hash of the list ([`Newest::text`]). Anybody may bring that here, without
//! an account and without a fee ([`Call::announce`]): the signatures decide.
//! A lower number, or the same one again, is never taken.
//!
//! Nothing is installed because of it. A host still counts the signatures on
//! the list itself.
//!
//! **Off** while `release.signers` of the rules names nobody.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod tests;

/// Stands before what is signed (`capita_signers::release::NEWEST_TAG`).
pub const TAG: &str = "capita/newest/v1\n";
/// Most signatures of one announcement; the rules name no more signers.
pub const MOST: u32 = 15;

#[frame_support::pallet]
pub mod pallet {
    use super::{MOST, TAG};
    use alloc::format;
    use alloc::string::String;
    use core::fmt::Write as _;
    use frame_support::pallet_prelude::*;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// Ed25519 keys that sign versions (`release.signers`).
        type Signers: Get<&'static [[u8; 32]]>;
        /// How many different ones must have signed (`release.needed`).
        #[pallet::constant]
        type Needed: Get<u32>;
        /// The clock.
        type Time: UnixTime;
        /// Priority of an announcement in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
    }

    /// What the chain says about the newest version.
    #[derive(Encode, Decode, Clone, Copy, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen)]
    pub struct Newest {
        /// Its number: rises with every version.
        pub number: u64,
        /// SHA-256 of the text of its list.
        pub list: [u8; 32],
        /// Unix seconds: since when it stands here.
        pub since: u64,
    }

    impl Newest {
        /// What the people sign: plain text, for any Ed25519 program.
        #[must_use]
        pub fn text(number: u64, list: &[u8; 32]) -> String {
            let mut text = format!("{TAG}{number}\n");
            for byte in list {
                // Writing to a string cannot fail.
                let _ = write!(text, "{byte:02x}");
            }
            text
        }
    }

    /// The newest version; none: nobody has named one yet.
    ///
    /// Read by the hosting kit (`tools/host`), which knows its place and its
    /// form.
    #[pallet::storage]
    pub type Current<T: Config> = StorageValue<_, Newest>;

    /// Lists root took back, by their hash. Their signatures stay public for
    /// ever: without this anybody could name them again.
    #[pallet::storage]
    pub type TakenBack<T: Config> = StorageMap<_, Identity, [u8; 32], ()>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A newer version is out.
        Named {
            /// Its number.
            number: u64,
            /// SHA-256 of the text of its list.
            list: [u8; 32],
        },
        /// Root took the number back.
        Forgotten,
    }

    #[pallet::error]
    #[derive(PartialEq, Eq)]
    pub enum Error<T> {
        /// The rules name nobody who signs versions.
        Off,
        /// This number, or a higher one, stands here already.
        NotNewer,
        /// Too few signatures, one twice, not in order, of somebody the rules
        /// do not name, or not valid.
        BadSignatures,
        /// Root took this list back.
        TakenBack,
    }

    /// Keys with their signatures, in rising order of the keys.
    pub type Signatures = BoundedVec<([u8; 32], [u8; 64]), ConstU32<MOST>>;

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Names a newer version. Needs no account: `signatures` of
        /// `release.needed` people decide.
        ///
        /// The signatures are checked twice, once on the way into the block:
        /// 60 microseconds each time.
        #[pallet::call_index(0)]
        #[pallet::weight((
            T::DbWeight::get().reads_writes(4, 1).saturating_add(Weight::from_parts(
                120_000_000_u64.saturating_mul(signatures.len() as u64).saturating_add(30_000_000),
                2_000,
            )),
            DispatchClass::Normal,
            Pays::No,
        ))]
        pub fn announce(
            origin: OriginFor<T>,
            number: u64,
            list: [u8; 32],
            signatures: Signatures,
        ) -> DispatchResult {
            ensure_none(origin)?;
            Self::checked(number, &list, &signatures)?;
            Current::<T>::put(Newest {
                number,
                list,
                since: T::Time::now().as_secs(),
            });
            Self::deposit_event(Event::Named { number, list });
            Ok(())
        }

        /// Takes the number back: for a mistake of the signers, a number far
        /// too high above all, after which no version could be named. That
        /// list never counts again; the signers make another one.
        #[pallet::call_index(1)]
        #[pallet::weight(T::DbWeight::get().reads_writes(1, 2))]
        pub fn forget(origin: OriginFor<T>) -> DispatchResult {
            ensure_root(origin)?;
            if let Some(newest) = Current::<T>::take() {
                TakenBack::<T>::insert(newest.list, ());
            }
            Self::deposit_event(Event::Forgotten);
            Ok(())
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        /// Into the pool goes only what would count. One per number.
        fn validate_unsigned(_: TransactionSource, call: &Self::Call) -> TransactionValidity {
            let Call::announce {
                number,
                list,
                signatures,
            } = call
            else {
                return InvalidTransaction::Call.into();
            };
            match Self::checked(*number, list, signatures) {
                Ok(()) => ValidTransaction::with_tag_prefix("CapitaVersions")
                    .priority(T::UnsignedPriority::get())
                    .and_provides(number)
                    .longevity(64)
                    .propagate(true)
                    .build(),
                Err(Error::<T>::NotNewer | Error::<T>::TakenBack) => {
                    InvalidTransaction::Stale.into()
                }
                Err(_) => InvalidTransaction::BadProof.into(),
            }
        }
    }

    impl<T: Config> Pallet<T> {
        /// Whether an announcement counts. What costs little comes first:
        /// anybody can send these.
        fn checked(number: u64, list: &[u8; 32], signatures: &Signatures) -> Result<(), Error<T>> {
            let trusted = T::Signers::get();
            ensure!(!trusted.is_empty() && T::Needed::get() > 0, Error::<T>::Off);
            ensure!(
                Current::<T>::get().is_none_or(|have| number > have.number),
                Error::<T>::NotNewer
            );
            ensure!(!TakenBack::<T>::contains_key(list), Error::<T>::TakenBack);
            ensure!(
                signatures.len() as u64 >= u64::from(T::Needed::get())
                    && signatures.is_sorted_by(|(a, _), (b, _)| a < b)
                    && signatures.iter().all(|(key, _)| trusted.contains(key)),
                Error::<T>::BadSignatures
            );
            let text = Newest::text(number, list);
            ensure!(
                signatures.iter().all(|(key, signature)| {
                    sp_io::crypto::ed25519_verify(
                        &sp_core::ed25519::Signature::from_raw(*signature),
                        text.as_bytes(),
                        &sp_core::ed25519::Public::from_raw(*key),
                    )
                }),
                Error::<T>::BadSignatures
            );
            Ok(())
        }
    }
}
