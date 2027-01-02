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
//! The account number of a child follows from the family and 16 random bytes
//! the parent's phone draws, the child's **mark** ([`child_account`]). So no
//! key can ever belong to it, nobody but the family can use a claim made out
//! to it, and nobody can guess it: an identity service binds each account it
//! is asked about to a person, and a known number could be taken before. A family is named after the first
//! account of the parent; when the parent moves to a new key, it follows
//! ([`Pallet::moved`]).
//!
//! Helpers and people who vouch (rule 41, ADR 0060, ADR 0195) are named the
//! same way, so that their duty follows them to a new phone. A person without
//! any document is taken in by a helper and by others who know them
//! ([`Pallet::vouch`]); only then a claim below the level of a document counts
//! for an account that is not a child's ([`Pallet::admit`]).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;

pub mod migrations;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;

use capita_core::types::Date;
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
    /// The date of birth the account counts by, if one was stated.
    fn born(who: &AccountId) -> Option<Date>;
    /// Whether the account is in normal operation: not locked by the move of
    /// a lost key, not frozen, not closed.
    fn active(who: &AccountId) -> bool;
    /// Whether the account is closed for good.
    fn closed(who: &AccountId) -> bool;
    /// The account the person of `who` has now: `who`, or the one it moved to.
    fn today(who: &AccountId) -> AccountId;
    /// Whether the account is open and a verified person stands behind it.
    fn lives(who: &AccountId) -> bool;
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

/// What tells the children of a family apart: 16 random bytes.
pub type Mark = [u8; 16];

/// The bytes a child's account number is the hash of.
fn child_bytes(family: &[u8; 32], mark: &Mark) -> Vec<u8> {
    let mut bytes = b"capita/child/v1".to_vec();
    bytes.extend_from_slice(family);
    bytes.extend_from_slice(mark);
    bytes
}

/// The account of the child `mark` of `family` (BLAKE2b-256, as the identity
/// service and the app compute it).
#[must_use]
pub fn child_account(family: &[u8; 32], mark: &Mark) -> [u8; 32] {
    sp_io::hashing::blake2_256(&child_bytes(family, mark))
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

    use super::{child_account, Ledger, Mark};

    /// The days a parent's new children are counted over, and the people
    /// somebody vouches for.
    const YEAR_DAYS: u32 = 365;

    /// Most words for one person that wait for the claim.
    pub type MaxWords = ConstU32<MAX_WORDS>;
    const MAX_WORDS: u32 = 16;

    /// Version 1: the role of a helper has an end (ADR 0195).
    pub const STORAGE_VERSION: StorageVersion = StorageVersion::new(1);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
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
        /// Of these, what a parent may do while their own account is locked:
        /// object to a move.
        type ObjectingCalls: Contains<<Self as Config>::RuntimeCall>;
        /// Who accredits helpers: in the alpha the owner (rule 41, O49).
        type AccreditorOrigin: EnsureOrigin<Self::RuntimeOrigin>;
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
        /// How long the role of a helper lasts, in seconds (`helpers.term`).
        #[pallet::constant]
        type HelperTerm: Get<u64>;
        /// Most people a helper takes in a day without a document
        /// (`helpers.vouched_per_day`).
        #[pallet::constant]
        type VouchedPerDay: Get<u32>;
        /// Whether people without a document are taken in (`vouching.on`).
        type VouchingOn: Get<bool>;
        /// How many besides the helper must know the person
        /// (`vouching.vouchers`).
        #[pallet::constant]
        type Vouchers: Get<u32>;
        /// Most people one member vouches for in 365 days
        /// (`vouching.per_year`).
        #[pallet::constant]
        type VouchPerYear: Get<u32>;
        /// How long a word for somebody waits for the others and for the
        /// claim, in seconds (`vouching.within`).
        #[pallet::constant]
        type VouchWithin: Get<u64>;
    }

    /// A word for somebody: who gave it (named like a family), when, and
    /// whether as the helper.
    #[derive(
        Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo, PartialEq, Eq, Debug,
    )]
    pub struct Word<AccountId> {
        pub by: AccountId,
        pub at: u64,
        pub helper: bool,
    }

    /// The family a parent leads: the first account the parent had.
    #[pallet::storage]
    pub type FamilyOf<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, T::AccountId>;

    /// The children of a family and their marks: what a new phone of the
    /// parent needs to renew their checks.
    #[pallet::storage]
    pub type OfFamily<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, T::AccountId, Blake2_128Concat, T::AccountId, Mark>;

    /// A child led by a family, and its date of birth.
    #[pallet::storage]
    pub type Children<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, (T::AccountId, Date)>;

    /// The days (since 1970) the last children of a family were added on, at
    /// most [`Config::MaxPerYear`].
    #[pallet::storage]
    pub type Added<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, BoundedVec<u32, T::MaxPerYear>, ValueQuery>;

    /// The accredited helpers (rule 41, ADR 0060), named like a family, so
    /// that the role follows its holder to a new phone; and the second their
    /// role ends.
    #[pallet::storage]
    pub type Helpers<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u64>;

    /// Whom a helper took in on the last day: the day (since 1970), how many.
    #[pallet::storage]
    pub type TakenIn<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, (u32, u32), ValueQuery>;

    /// The words given for an account that has no claim yet.
    #[pallet::storage]
    pub type Words<T: Config> = StorageMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        BoundedVec<Word<T::AccountId>, MaxWords>,
        ValueQuery,
    >;

    /// Who stands for a person without a document, as long as they have none:
    /// whom the board asks if the person is not real.
    #[pallet::storage]
    pub type Vouched<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, BoundedVec<Word<T::AccountId>, MaxWords>>;

    /// The days (since 1970) a member vouched for somebody on, in the last
    /// 365.
    #[pallet::storage]
    pub type VouchDays<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, BoundedVec<u32, T::VouchPerYear>, ValueQuery>;

    /// Who vouched for somebody who is not real, and never does again.
    #[pallet::storage]
    pub type Barred<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, ()>;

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
        /// Somebody may help others verify, or no longer.
        Helper { who: T::AccountId, accredited: bool },
        /// Somebody said that `who` is real and has no document.
        Word {
            who: T::AccountId,
            by: T::AccountId,
            helper: bool,
        },
        /// Somebody may vouch for others no longer, or again.
        Bar { who: T::AccountId, barred: bool },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The caller is not verified by a document of their own.
        ParentNotVerified,
        /// The claim is not made out to the child of this family with this
        /// mark.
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
        /// The rules take nobody in without a document.
        VouchingOff,
        /// The caller may not vouch for others any more.
        Barred,
        /// Not for oneself, a child, or somebody verified already.
        NothingToVouch,
        /// The caller gave their word already.
        AlreadyVouched,
        /// As many people as the rules allow a member a year, or a helper a
        /// day.
        TooManyVouched,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Open or renew the account of a child of the caller with a claim an
        /// identity service made out to it: the account the family and the
        /// child's `mark` make ([`child_account`]).
        ///
        /// `moving`: the child has an account elsewhere – with the other
        /// parent. It is asked for, not taken: the other parent can object,
        /// then the board decides (`credential.requestMove`).
        #[pallet::call_index(0)]
        #[pallet::weight(T::Ledger::weight().saturating_add(T::DbWeight::get().reads_writes(6, 4)))]
        pub fn add_child(
            origin: OriginFor<T>,
            mark: Mark,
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
            ensure!(
                child_account(&family.clone().into(), &mark) == claim.subject.0,
                Error::<T>::NotThisFamily
            );
            if Children::<T>::contains_key(&child) {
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
            // The brake is against made-up children; whom the accreditor
            // trusts to verify others is exempt (verification table C6).
            if !Self::in_office(&family) {
                Self::count_new(&family, today)?;
            }
            OfFamily::<T>::insert(&family, &child, mark);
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
                T::DbWeight::get()
                    .reads(5)
                    .saturating_add(Weight::from_parts(250_000_000, 4_736))
                    .saturating_add(inner.call_weight),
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
            // while the parent's own is locked. Objecting to a move stays
            // possible, as for the parent's own account: the most a thief
            // reaches with it is that the board decides.
            ensure!(
                T::Ledger::active(&parent)
                    || (!T::Ledger::closed(&parent) && T::ObjectingCalls::contains(&call)),
                Error::<T>::ParentLocked
            );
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

        /// Accredit `who` as a helper for [`Config::HelperTerm`], or end it
        /// (rule 41, ADR 0060). A helper is verified by a document of their
        /// own. Doing it again renews the role from today.
        #[pallet::call_index(2)]
        #[pallet::weight(T::DbWeight::get().reads_writes(7, 2))]
        pub fn accredit(
            origin: OriginFor<T>,
            who: T::AccountId,
            accredited: bool,
        ) -> DispatchResult {
            T::AccreditorOrigin::ensure_origin(origin)?;
            let who = T::Ledger::today(&who);
            let family = FamilyOf::<T>::get(&who).unwrap_or_else(|| who.clone());
            if accredited {
                ensure!(!Barred::<T>::contains_key(&family), Error::<T>::Barred);
                ensure!(
                    T::Ledger::level(&who) >= T::ParentLevel::get(),
                    Error::<T>::ParentNotVerified
                );
                FamilyOf::<T>::insert(&who, &family);
                Helpers::<T>::insert(
                    &family,
                    T::Ledger::now().saturating_add(T::HelperTerm::get()),
                );
            } else {
                Helpers::<T>::remove(&family);
            }
            Self::deposit_event(Event::Helper { who, accredited });
            Ok(())
        }

        /// Give one's word that the person behind `who` is real, known to the
        /// caller, and has no document (rule 41, owner O47 to O51, ADR 0195).
        /// An accredited helper and [`Config::Vouchers`] others, each verified
        /// by a document of their own, open the door to a claim without one.
        #[pallet::call_index(3)]
        #[pallet::weight(T::DbWeight::get()
            .reads_writes(u64::from(MAX_WORDS).saturating_add(12), 4)
            .saturating_add(Weight::from_parts(300_000_000, 0)))]
        pub fn vouch(origin: OriginFor<T>, who: T::AccountId) -> DispatchResult {
            let by = ensure_signed(origin)?;
            ensure!(T::VouchingOn::get(), Error::<T>::VouchingOff);
            ensure!(
                T::Ledger::level(&by) >= T::ParentLevel::get(),
                Error::<T>::ParentNotVerified
            );
            let name = FamilyOf::<T>::get(&by).unwrap_or_else(|| by.clone());
            ensure!(!Barred::<T>::contains_key(&name), Error::<T>::Barred);
            ensure!(
                who != by && !Children::<T>::contains_key(&who) && T::Ledger::level(&who) == 0,
                Error::<T>::NothingToVouch
            );
            let now = T::Ledger::now();
            let today = Self::today()?
                .day_number()
                .ok_or(DispatchError::Other("clock outside the calendar"))?;
            let helper = Words::<T>::try_mutate(&who, |words| {
                words.retain(|word| Self::counts(word, now));
                ensure!(
                    words.iter().all(|word| word.by != name),
                    Error::<T>::AlreadyVouched
                );
                let helper = Self::in_office(&name) && !words.iter().any(|word| word.helper);
                words
                    .try_push(Word {
                        by: name.clone(),
                        at: now,
                        helper,
                    })
                    .map_err(|_| Error::<T>::AlreadyVouched)?;
                Ok::<_, DispatchError>(helper)
            })?;
            if helper {
                TakenIn::<T>::try_mutate(&name, |(day, count)| {
                    if today > *day {
                        (*day, *count) = (today, 0);
                    }
                    ensure!(*count < T::VouchedPerDay::get(), Error::<T>::TooManyVouched);
                    *count = count.saturating_add(1);
                    Ok::<_, DispatchError>(())
                })?;
            } else {
                VouchDays::<T>::try_mutate(&name, |days| {
                    days.retain(|day| today.saturating_sub(*day) < YEAR_DAYS);
                    days.try_push(today).map_err(|_| Error::<T>::TooManyVouched)
                })?;
            }
            FamilyOf::<T>::insert(&by, &name);
            Self::deposit_event(Event::Word { who, by, helper });
            Ok(())
        }

        /// Whoever gave their word for somebody who is not real vouches for
        /// nobody any more, nor helps; or the board takes that back.
        #[pallet::call_index(4)]
        #[pallet::weight(T::DbWeight::get()
            .reads_writes(4, 3)
            .saturating_add(Weight::from_parts(120_000_000, 0)))]
        pub fn bar(origin: OriginFor<T>, who: T::AccountId, barred: bool) -> DispatchResult {
            T::AccreditorOrigin::ensure_origin(origin)?;
            let who = T::Ledger::today(&who);
            let name = FamilyOf::<T>::get(&who).unwrap_or_else(|| who.clone());
            if barred {
                Helpers::<T>::remove(&name);
                Barred::<T>::insert(&name, ());
                FamilyOf::<T>::insert(&who, name);
            } else {
                Barred::<T>::remove(&name);
            }
            Self::deposit_event(Event::Bar { who, barred });
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// Whether `who` is an accredited helper now: named by the
        /// accreditor, and verified by a document of their own.
        pub fn is_helper(who: &T::AccountId) -> bool {
            FamilyOf::<T>::get(who).is_some_and(|name| Self::in_office(&name))
                && T::Ledger::level(who) >= T::ParentLevel::get()
        }

        /// Whether the role of the helper `name` runs.
        fn in_office(name: &T::AccountId) -> bool {
            Helpers::<T>::get(name).is_some_and(|until| T::Ledger::now() < until)
        }

        /// Whether a word still waits for the others: given just now, by
        /// somebody not barred since, and a helper's only as long as the role
        /// runs.
        fn counts(word: &Word<T::AccountId>, now: u64) -> bool {
            now < word.at.saturating_add(T::VouchWithin::get())
                && !Barred::<T>::contains_key(&word.by)
                && (!word.helper || Self::in_office(&word.by))
        }

        /// The words that count for `who` now, if they are enough: a helper's
        /// and as many others' as the rules ask for.
        fn stood_for(who: &T::AccountId) -> Option<BoundedVec<Word<T::AccountId>, MaxWords>> {
            let now = T::Ledger::now();
            let mut words = Words::<T>::get(who);
            words.retain(|word| Self::counts(word, now));
            let others = words.iter().filter(|word| !word.helper).count();
            let enough = T::VouchingOn::get()
                && others < words.len()
                && u32::try_from(others).is_ok_and(|others| others >= T::Vouchers::get());
            enough.then_some(words)
        }

        /// Whether `claim` names the date of birth `who` counts by, or the
        /// first one. Without a document nobody corrects it: every new age
        /// would be another year of life to be paid.
        fn same_birth(who: &T::AccountId, claim: &Claim) -> bool {
            T::Ledger::born(who).is_none_or(|born| claim.born == Some(born))
        }

        /// Whether the chain takes `claim` for `who`. One that says less than
        /// a document counts for a child, for a person others stand for
        /// already, and for one a helper and enough others gave their word
        /// for just now; for the last two always with the same date of birth.
        /// With a document that proves that date nobody stands for the person
        /// any more.
        pub fn admit(who: &T::AccountId, claim: &Claim) -> bool {
            let vouched = Vouched::<T>::contains_key(who);
            if claim.level.0 >= T::ParentLevel::get() {
                if vouched && claim.born.is_none() {
                    return false;
                }
                Vouched::<T>::remove(who);
                Words::<T>::remove(who);
                return true;
            }
            if Children::<T>::contains_key(who) {
                return true;
            }
            if !Self::same_birth(who, claim) {
                return false;
            }
            if vouched {
                return true;
            }
            let words = Self::stood_for(who);
            if let Some(words) = &words {
                Words::<T>::remove(who);
                Vouched::<T>::insert(who, words);
            }
            words.is_some()
        }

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
        /// A6). Only from the age of the own check on and with the date of
        /// birth the chain knows; any other move waits and can be stopped.
        pub fn leaves_home(from: &T::AccountId, claim: &Claim) -> bool {
            let Some((_, born)) = Children::<T>::get(from) else {
                return false;
            };
            claim.level.0 >= T::ParentLevel::get()
                && claim.born == Some(born)
                && Self::today().is_ok_and(|d| born.age_on(d) >= T::OwnCheckFromAge::get())
        }

        /// Whether `claim` is enough to ask for the move of `from`: enough for
        /// the move ([`Pallet::may_go`]), and where others stand for the
        /// person, a helper and others gave their word for the new account
        /// too.
        pub fn may_ask(from: &T::AccountId, claim: &Claim) -> bool {
            Self::may_go(from, claim)
                && (claim.level.0 >= T::ParentLevel::get()
                    || !Vouched::<T>::contains_key(from)
                    || Self::stood_for(&T::AccountId::from(claim.subject.0)).is_some())
        }

        /// Whether the account `from` may move under `claim`, now and as long
        /// as the move waits. One that says less than a document moves the
        /// account of a person others stand for, with the same date of birth,
        /// and that of a child into the account of a child: on an account of
        /// its own it would count without anybody's word.
        pub fn may_go(from: &T::AccountId, claim: &Claim) -> bool {
            if Vouched::<T>::contains_key(from) {
                return if claim.level.0 >= T::ParentLevel::get() {
                    claim.born.is_some()
                } else {
                    Self::same_birth(from, claim)
                };
            }
            claim.level.0 >= T::ParentLevel::get()
                || (Children::<T>::contains_key(T::AccountId::from(claim.subject.0))
                    && (Children::<T>::contains_key(from)
                        || claim.born.is_some_and(|born| {
                            Self::today().is_ok_and(|d| born.age_on(d) < T::OwnCheckFromAge::get())
                        })))
        }

        /// Whether `parent` leads a child: then the account stays open. A
        /// child whose account was closed, or never came to them because the
        /// other parent kept it, holds nobody back.
        pub fn leads(parent: &T::AccountId) -> bool {
            FamilyOf::<T>::get(parent).is_some_and(|family| {
                OfFamily::<T>::iter_key_prefix(family).any(|child| T::Ledger::lives(&child))
            })
        }

        /// The account `from` moved to `to`. A parent's family follows; a
        /// child stops being led by the old parent.
        pub fn moved(from: &T::AccountId, to: &T::AccountId) {
            if let Some(family) = FamilyOf::<T>::take(from) {
                FamilyOf::<T>::insert(to, family);
            }
            if let Some(before) = Vouched::<T>::take(from) {
                // Who stood for the new account, then who did for the old
                // one, as many as find room. Moved with a document: nobody
                // stands for them any more.
                let mut words = Words::<T>::take(to);
                if T::Ledger::level(to) < T::ParentLevel::get() {
                    for word in before {
                        if words.iter().all(|new| new.by != word.by) {
                            let _ = words.try_push(word);
                        }
                    }
                    Vouched::<T>::insert(to, words);
                }
            }
            if let Some((family, _)) = Children::<T>::take(from) {
                OfFamily::<T>::remove(family, from);
                Self::deposit_event(Event::ChildLeft {
                    child: from.clone(),
                    to: to.clone(),
                });
            }
        }

        /// What [`Pallet::moved`], [`Pallet::leaves_home`],
        /// [`Pallet::may_ask`], [`Pallet::may_go`] and [`Pallet::admit`] cost
        /// a claim or a move: for every word whether its giver is barred, for
        /// the helper's whether the role runs.
        #[must_use]
        pub fn weight() -> Weight {
            T::DbWeight::get().reads_writes(u64::from(MAX_WORDS).saturating_add(12), 9)
        }
    }
}
