// Capita Money – pallet-capita-ratings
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

//! # pallet-capita-ratings
//!
//! „Helpful", „bullying": what people say about messages they got in the
//! chat, added up without names (task 2.73, ADR 0173).
//!
//! The ratings themselves never come here. They stay on the phone of whoever
//! gave them. Once a month a phone hands in one [`Report`] – so many messages
//! read, so many of them rated how, for each group of writers – with the
//! proof of membership of the secret ballot (ADR 0035): somebody of the
//! census, and once. Neither who rated, nor who was rated, nor which message.
//!
//! 1. At the beginning of a month the census is frozen ([`Round`]). Until
//!    the month ends it takes reports about the month before.
//! 2. A report ([`Call::report`]) has no signer. Its tag says "this person's
//!    report of this month", its proof is bound to every number in it.
//! 3. The sums ([`Months`]) stay for good. The tags go when the month is over.
//!
//! Nothing follows from a sum by itself: it informs.
//!
//! **Off** while `ratings.on` of the rules is false.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

use capita_ballot::{Field32, MembershipPublic};
use capita_ratings::Limits;
use codec::{Decode, Encode, MaxEncodedLen};
use frame_support::pallet_prelude::{DispatchResult, Weight};
use scale_info::TypeInfo;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

/// The values of rule namespace `ratings` (`rules/alpha.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, TypeInfo)]
pub struct Rules {
    /// Whether reports are taken.
    pub on: bool,
    /// Seconds of a "month": its number is the time divided by them.
    pub period: u64,
    /// Fewest people in the census: among fewer a report hides nobody.
    pub fewest: u32,
    /// What a report may say.
    pub limits: Limits,
    /// Most reports in a block.
    pub per_block: u32,
}

/// The secret ballot's census, as reports need it.
pub trait Census {
    /// The hash of the chain's first block.
    fn chain() -> [u8; 32];
    /// Root, leaves (the emptied ones too), version and people now.
    fn now() -> (Field32, u32, u32, u32);
    /// Keeps what a version of the census holds readable until then.
    fn keep(version: u32, until: u64) -> DispatchResult;
    /// Whether a proof of membership holds.
    fn proves(proof: &[u8], public: &MembershipPublic) -> bool;
    /// What checking a proof costs.
    fn proof_weight() -> Weight;
}

/// Why a report is not let into the pool, as `InvalidTransaction::Custom`.
pub mod refusal {
    /// Reports of this month are not taken (any more, or yet).
    pub const NOT_OPEN: u8 = 60;
    /// This person handed in a report of this month already.
    pub const TWICE: u8 = 61;
    /// The proof does not hold.
    pub const PROOF: u8 = 62;
    /// The report says more than the rules allow.
    pub const NUMBERS: u8 = 63;
}

/// Tags of a month that is over which one block forgets.
const FORGOTTEN_PER_BLOCK: u32 = 50;
/// Months whose tags are being forgotten at the same time; with more, no new
/// one opens.
const MOST_LEAVING: u32 = 12;

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use alloc::vec::Vec;
    use capita_ballot::ratings;
    use capita_ratings::{Report, Sums};
    use frame_support::pallet_prelude::*;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// The values of the rules file.
        type Rules: Get<Rules>;
        /// The secret ballot's census.
        type Census: Census;
        /// The clock.
        type Time: UnixTime;
        /// Whether an update converts the records: then nothing falls due.
        type Paused: Get<bool>;
        /// Priority of a report in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
    }

    /// Which month reports are taken about now, and who may hand one in.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    pub struct Round {
        /// The month the reports are about.
        pub month: u32,
        /// Root of the census.
        pub root: Field32,
        /// Leaves of it, the emptied ones too: how far a phone reads.
        pub census_size: u32,
        /// Its version.
        pub census_version: u32,
        /// People on it.
        pub voters: u32,
        /// Unix seconds: reports are taken until then.
        pub until: u64,
    }

    /// The round of now. None: reports are off, or too few people are in the
    /// census.
    #[pallet::storage]
    pub type Current<T: Config> = StorageValue<_, Round>;

    /// The sums of every month.
    #[pallet::storage]
    pub type Months<T: Config> = StorageMap<_, Twox64Concat, u32, Sums, ValueQuery>;

    /// Tags of those who handed in a report, by month.
    #[pallet::storage]
    pub type Handed<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Blake2_128Concat, Field32, ()>;

    /// Months that are over and whose tags are being forgotten.
    #[pallet::storage]
    pub type Leaving<T: Config> =
        StorageValue<_, BoundedVec<u32, ConstU32<MOST_LEAVING>>, ValueQuery>;

    /// Reports taken in a block: its number, how many.
    #[pallet::storage]
    pub type InBlock<T: Config> = StorageValue<_, (BlockNumberFor<T>, u32), ValueQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// Reports about a month are taken from now on.
        Opened {
            /// The month.
            month: u32,
            /// How many people can hand one in.
            voters: u32,
        },
        /// Somebody handed in a report.
        Reported {
            /// The month it is about.
            month: u32,
        },
    }

    #[pallet::error]
    #[derive(PartialEq, Eq)]
    pub enum Error<T> {
        /// Reports about this month are not taken (any more, or yet).
        NotOpen,
        /// This person handed in a report of this month already.
        Twice,
        /// The proof does not hold.
        Proof,
        /// Not what the rules ask for ([`Report::check`]).
        Numbers,
        /// The block holds as many reports as it may.
        BlockFull,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(_: BlockNumberFor<T>) -> Weight {
            if T::Paused::get() {
                return T::DbWeight::get().reads(2);
            }
            Self::turn().saturating_add(Self::forget())
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            for (month, sums) in Months::<T>::iter() {
                for row in &sums.rows {
                    let rated = row
                        .rated
                        .iter()
                        .try_fold(0u64, |all, n| all.checked_add(*n));
                    ensure!(
                        rated.is_some_and(|all| all <= row.read),
                        "more ratings than messages"
                    );
                    ensure!(u64::from(row.raters) <= row.read, "people who read nothing");
                }
                // While its tags are all there.
                if Current::<T>::get().is_some_and(|round| round.month == month) {
                    let handed = Handed::<T>::iter_key_prefix(month).count() as u64;
                    ensure!(
                        sums.rows.iter().all(|r| u64::from(r.raters) <= handed),
                        "more people than reports"
                    );
                }
            }
            Ok(())
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Hands in the report of a month: no signer, no account. The proof
        /// says that somebody of the census has the tag `nullifier` and says
        /// exactly these numbers.
        #[pallet::call_index(0)]
        #[pallet::weight((
            T::Census::proof_weight()
                .saturating_mul(2)
                .saturating_add(T::DbWeight::get().reads_writes(7, 3)),
            DispatchClass::Normal,
            Pays::No,
        ))]
        pub fn report(
            origin: OriginFor<T>,
            month: u32,
            report: Report,
            nullifier: Field32,
            proof: Vec<u8>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            let rules = T::Rules::get();
            Self::block_has_room(&rules)?;
            Self::checked(&rules, month, &report, &nullifier, &proof)?;
            Handed::<T>::insert(month, nullifier, ());
            Months::<T>::mutate(month, |sums| sums.add(&report));
            let now = frame_system::Pallet::<T>::block_number();
            InBlock::<T>::mutate(|(block, count)| {
                *count = if *block == now {
                    count.saturating_add(1)
                } else {
                    1
                };
                *block = now;
            });
            Self::deposit_event(Event::Reported { month });
            Ok(())
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        fn validate_unsigned(_: TransactionSource, call: &Self::Call) -> TransactionValidity {
            let (month, tag) = Self::check_call(call)?;
            ValidTransaction::with_tag_prefix("CapitaRatings")
                .priority(T::UnsignedPriority::get())
                .and_provides((month, tag))
                .longevity(64)
                .propagate(true)
                .build()
        }

        fn pre_dispatch(call: &Self::Call) -> Result<(), TransactionValidityError> {
            if Self::block_has_room(&T::Rules::get()).is_err() {
                return Err(InvalidTransaction::ExhaustsResources.into());
            }
            Self::check_call(call).map(drop).map_err(Into::into)
        }
    }

    impl<T: Config> Pallet<T> {
        fn check_call(call: &Call<T>) -> Result<(u32, Field32), InvalidTransaction> {
            let Call::report {
                month,
                report,
                nullifier,
                proof,
            } = call
            else {
                return Err(InvalidTransaction::Call);
            };
            Self::checked(&T::Rules::get(), *month, report, nullifier, proof)
                .map(|()| (*month, *nullifier))
                .map_err(|e| {
                    InvalidTransaction::Custom(match e {
                        Error::Twice => refusal::TWICE,
                        Error::Proof => refusal::PROOF,
                        Error::Numbers => refusal::NUMBERS,
                        _ => refusal::NOT_OPEN,
                    })
                })
        }

        /// Whether a report counts. The proof comes last, it costs the most.
        fn checked(
            rules: &Rules,
            month: u32,
            report: &Report,
            nullifier: &Field32,
            proof: &[u8],
        ) -> Result<(), Error<T>> {
            ensure!(rules.on, Error::<T>::NotOpen);
            let round = Current::<T>::get()
                .filter(|r| r.month == month && T::Time::now().as_secs() < r.until)
                .ok_or(Error::<T>::NotOpen)?;
            ensure!(report.check(&rules.limits).is_ok(), Error::<T>::Numbers);
            ensure!(
                !Handed::<T>::contains_key(month, nullifier),
                Error::<T>::Twice
            );
            let scope = ratings::scope(&T::Census::chain(), month);
            let public = MembershipPublic {
                root: round.root,
                nullifier: *nullifier,
                scope,
                digest: ratings::digest(&scope, &report.to_bytes()),
            };
            ensure!(T::Census::proves(proof, &public), Error::<T>::Proof);
            Ok(())
        }

        fn block_has_room(rules: &Rules) -> Result<(), Error<T>> {
            let (block, count) = InBlock::<T>::get();
            ensure!(
                block != frame_system::Pallet::<T>::block_number() || count < rules.per_block,
                Error::<T>::BlockFull
            );
            Ok(())
        }

        /// Opens the round of a new month, and ends the one before. If the
        /// ballot cannot keep one more version of its census, or too few
        /// people are in it, the next block tries again.
        fn turn() -> Weight {
            let db = T::DbWeight::get();
            let rules = T::Rules::get();
            let round = Current::<T>::get();
            if !rules.on || rules.period == 0 {
                if let Some(round) = round {
                    Self::end(round.month);
                    return db.reads_writes(2, 2);
                }
                return db.reads(2);
            }
            let length = rules.period;
            let now = T::Time::now().as_secs();
            let this = now.checked_div(length).unwrap_or(0);
            let Some(month) = this.checked_sub(1).and_then(|m| u32::try_from(m).ok()) else {
                return db.reads(3);
            };
            if round.is_some_and(|round| round.month == month) {
                return db.reads(3);
            }
            if let Some(round) = round {
                Self::end(round.month);
            }
            let until = this.saturating_add(1).saturating_mul(length);
            let (root, census_size, census_version, voters) = T::Census::now();
            // Tags of an earlier round of the same month would be gone.
            let leaving = Leaving::<T>::get();
            let again = Months::<T>::contains_key(month) || leaving.contains(&month);
            if voters < rules.fewest.max(1)
                || again
                || leaving.is_full()
                || T::Census::keep(census_version, until).is_err()
            {
                return db.reads_writes(12, 2);
            }
            Current::<T>::put(Round {
                month,
                root,
                census_size,
                census_version,
                voters,
                until,
            });
            Self::deposit_event(Event::Opened { month, voters });
            db.reads_writes(12, 5)
        }

        fn end(month: u32) {
            Current::<T>::kill();
            // There is room: with none, the round would not have opened.
            let _ = Leaving::<T>::try_mutate(|months| months.try_push(month));
        }

        /// Forgets the tags of a month that is over, some with each block.
        fn forget() -> Weight {
            let db = T::DbWeight::get();
            let mut leaving = Leaving::<T>::get();
            let Some(month) = leaving.first().copied() else {
                return db.reads(1);
            };
            let gone = Handed::<T>::clear_prefix(month, FORGOTTEN_PER_BLOCK, None);
            if gone.maybe_cursor.is_none() {
                leaving.remove(0);
                Leaving::<T>::put(leaving);
            }
            let gone = u64::from(gone.loops);
            db.reads_writes(gone.saturating_add(2), gone.saturating_add(1))
        }
    }
}
