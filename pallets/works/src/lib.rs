// Capita Money – pallet-capita-works
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! The registry of works and the copyright ladder (rules 27 and 28,
//! `docs/adr/0058-registry-of-works.md`).
//!
//! A seller offers a file by its SHA-256 ([`Pallet::offer`]). The very same
//! file of another seller the ledger finds itself; whether a work is much
//! like another one a checking service says, with its signature
//! ([`Pallet::found`]). A held work goes on when its seller objects and the
//! decider agrees. The states are those of [`capita_goods::case`], the
//! ladder is [`capita_goods::sanction`].
//!
//! On the ledger stand hashes, sellers and times – no title, no text, no
//! buyer.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
// See `pallet-capita`: clippy looks into the code FRAME derives.
#![allow(clippy::clone_on_copy)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use capita_core::types::{AccountId as CoreId, Timestamp};
use frame_support::weights::Weight;

/// What the pallet needs to know about accounts.
pub trait Accounts {
    /// The time of the chain.
    fn now() -> Timestamp;
    /// The first key `account` ever had: its name in the registry, the same
    /// after every new key.
    fn first(account: &CoreId) -> CoreId;
    /// What `account` may sell: `None` if it is not in normal operation, or
    /// another ladder keeps it from selling.
    fn selling(account: &CoreId) -> Option<Selling>;
    /// The most one of them costs.
    fn weight() -> Weight;
}

/// How somebody may sell (rule 36).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selling {
    /// A verified person: whatever they like, at any price.
    Freely,
    /// Nobody has shown an ID: works of the 1-cent corner, and every work
    /// offered takes a place there (ADR 0153).
    InCorner,
}

/// Seconds of a day: what is due is sorted by day.
const DAY: u64 = 86_400;
/// Cases one block settles by itself.
pub const SETTLED_PER_BLOCK: u32 = 5;
/// Works one call can offer ([`Pallet::offer_many`]): as many as may wait at
/// once (`goods.open_offers`). More would be refused, and cost the ledger the
/// work all the same.
pub const MOST_AT_ONCE: u32 = 20;
/// Empty days one block looks through at most (after a standstill).
const DAYS_PER_BLOCK: u32 = 10;
/// The most works in one package ([`pallet::Pallet::pack`]). The ledger asks
/// for each of them at every sale and every payment of the package, and all
/// their keys have to fit into one sealed answer (`crates/capita-market`).
pub const MOST_IN_PACKAGE: u32 = 50;
/// What a package's name is made of, before the seller and the works.
const PACKAGE_TAG: &[u8] = b"capita/package/v1";

#[frame_support::pallet]
pub mod pallet {
    use super::{
        Accounts, Selling, DAY, DAYS_PER_BLOCK, MOST_AT_ONCE, MOST_IN_PACKAGE, PACKAGE_TAG,
        SETTLED_PER_BLOCK,
    };
    use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
    use capita_goods::case::{After, Case, Check, Finding, Stage, Step, Verdict};
    use capita_goods::corner::{CornerParams, Shop};
    use capita_goods::fingerprint::ContentHash;
    use capita_goods::sanction::{Action, Offence, Record, Sanction};
    use capita_goods::{GoodsError, GoodsParams};
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_system::pallet_prelude::*;
    use sp_runtime::traits::Zero;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>, AccountId: Into<[u8; 32]>>
    {
        /// The ledger: who somebody is.
        type Accounts: Accounts;
        /// Whether the chain stands still while an update converts its records
        /// (ADR 0170): then what falls due waits.
        type Paused: Get<bool>;
        /// Who decides objections and proven violations: the board of the
        /// Verein, later a jury (rule 27, Q4).
        type DeciderOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Who maintains the list of checking services.
        type RegistryOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// The values of rule namespace `goods` (`rules/alpha.toml`).
        type Rules: Get<GoodsParams>;
        /// The 1-cent corner (`market.corner.*`).
        type Corner: Get<CornerParams>;
        /// Priority of a finding in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
    }

    /// A work in the registry.
    #[derive(
        Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
    )]
    pub struct Work {
        /// Who registered it, by the first key of the account.
        pub seller: CoreId,
        /// When it was offered: the date that counts.
        pub registered: Timestamp,
        /// The hash of its prints; zero if a person decided without them.
        pub prints: [u8; 32],
        /// Found to be somebody else's: nobody sells it any more.
        pub stolen: bool,
    }

    /// Works sold together at one price (ADR 0152). Never changed and never
    /// taken away: a sale names it, and other works are another package.
    #[derive(
        Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
    )]
    pub struct Package {
        /// Whose, by the first key of the account.
        pub seller: CoreId,
        /// The works, in ascending order.
        pub works: BoundedVec<ContentHash, ConstU32<MOST_IN_PACKAGE>>,
    }

    /// The registry: works by the SHA-256 of their file.
    #[pallet::storage]
    pub type Works<T: Config> = StorageMap<_, Blake2_128Concat, ContentHash, Work>;

    /// Packages by their name ([`Pallet::package_name`]), which is the item
    /// a sale names.
    #[pallet::storage]
    pub type Packages<T: Config> = StorageMap<_, Blake2_128Concat, [u8; 32], Package>;

    /// Per seller (first key): how many packages they registered.
    #[pallet::storage]
    pub type PackagesOf<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, u32, ValueQuery>;

    /// Per seller (first key): their places in the 1-cent corner (ADR 0153).
    #[pallet::storage]
    pub type Shops<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Shop>;

    /// Per seller (first key) and work: its place there, from 1. It may cost
    /// so many steps at most.
    #[pallet::storage]
    pub type Places<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Blake2_128Concat, ContentHash, u16>;

    /// Per seller and buyer (first keys): who opened a place by buying,
    /// and with which sale. Ends
    /// where the ladder does.
    #[pallet::storage]
    pub type Buyers<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Blake2_128Concat, CoreId, u64>;

    /// Works on their way into it, by number.
    #[pallet::storage]
    pub type Cases<T: Config> = StorageMap<_, Twox64Concat, u64, Case>;

    /// The number of the next case.
    #[pallet::storage]
    pub type NextCase<T: Config> = StorageValue<_, u64, ValueQuery>;

    /// Per seller (first key) and file: the open case.
    #[pallet::storage]
    pub type CaseOf<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Blake2_128Concat, ContentHash, u64>;

    /// Works the decider took from a seller (first key): what was sold of
    /// them and is not paid yet goes back to the buyers.
    #[pallet::storage]
    pub type Taken<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, ContentHash, Blake2_128Concat, CoreId, ()>;

    /// Cases by the first day whose beginning is not before their due time.
    #[pallet::storage]
    pub type DueOn<T: Config> = StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, u64, ()>;

    /// The day the block hook works on.
    #[pallet::storage]
    pub type DueFrom<T: Config> = StorageValue<_, u32>;

    /// Per member (first key): the record on the copyright ladder.
    #[pallet::storage]
    pub type Records<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Record>;

    /// The checking services: number and Ed25519 key.
    #[pallet::storage]
    pub type Checkers<T: Config> = StorageMap<_, Twox64Concat, u32, [u8; 32]>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A work was offered, or its case entered a new stage.
        Case { number: u64, case: Case },
        /// The work is in the registry; its seller may sell it.
        Registered { item: ContentHash, seller: CoreId },
        /// The case ended without the work.
        Dropped { number: u64, item: ContentHash },
        /// What the seller answers is with the decider; this is its hash.
        Objection { number: u64, reason: [u8; 32] },
        /// A violation went on the record of a member. `reason`: the hash
        /// of what the decider writes, zero if a machine settled it.
        Sanctioned {
            member: CoreId,
            sanction: Sanction,
            reason: [u8; 32],
        },
        /// The decider took the last violation back.
        Forgiven { member: CoreId },
        /// A work was taken off the registry.
        TakenDown { item: ContentHash },
        /// One work of many was not offered; `why` is what [`Pallet::offer`]
        /// would have said.
        NotOffered {
            item: ContentHash,
            why: DispatchError,
        },
        /// Works are sold together from now on.
        Packed { package: [u8; 32], seller: CoreId },
        /// A work stands in the 1-cent corner, on this place.
        Entered {
            item: ContentHash,
            seller: CoreId,
            place: u16,
        },
        /// It does no longer, and its place is free.
        Left { item: ContentHash, seller: CoreId },
        /// Another verified person bought there: one more place is open.
        Grown { seller: CoreId, open: u16 },
        /// The list of checking services changed.
        Checker { service: u32, key: Option<[u8; 32]> },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Only a verified member who is not banned from selling offers.
        MayNotSell,
        /// The registry has it already, from this seller.
        AlreadyYours,
        /// This file was found to be somebody else's.
        FoundStolen,
        /// It is offered already.
        AlreadyOffered,
        /// Too many works of this seller wait already.
        TooMany,
        /// No such case.
        UnknownCase,
        /// Not the caller's case.
        NotYours,
        /// Not possible at this stage.
        WrongStage,
        /// The time to object is over.
        TooLate,
        /// The time for it has not come.
        TooEarly,
        /// No such service, or not its signature for this case and file.
        BadCheck,
        /// No such work.
        UnknownWork,
        /// No violation on record.
        NoRecord,
        /// A number or time beyond all bounds.
        Overflow,
        /// Not two works or more, or not each once in ascending order.
        NotAPackage,
        /// A work of the package is not the seller's to sell.
        NotYourWork,
        /// This seller registered as many packages as the rules allow.
        TooManyPackages,
        /// No place of the 1-cent corner is free: the next one opens when
        /// somebody else buys there.
        NoPlace,
        /// The work has a place there already.
        HasPlace,
        /// The work has no place there.
        NotInCorner,
    }

    impl<T> From<GoodsError> for Error<T> {
        fn from(e: GoodsError) -> Self {
            match e {
                GoodsError::WrongStage => Self::WrongStage,
                GoodsError::TooLate => Self::TooLate,
                _ => Self::Overflow,
            }
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// The seller offers a work: „I created this work or hold the right
        /// to sell it."
        #[pallet::call_index(0)]
        #[pallet::weight(Pallet::<T>::offer_weight())]
        pub fn offer(origin: OriginFor<T>, item: ContentHash) -> DispatchResult {
            let (seller, selling) = Self::seller(origin)?;
            Self::offer_one(seller, selling, item)
        }

        /// The finding of a checking service, on the strength of its
        /// signature. A transaction without signer: anybody may bring it.
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::found_weight())]
        pub fn found(origin: OriginFor<T>, check: Check, signature: [u8; 64]) -> DispatchResult {
            ensure_none(origin)?;
            let case = Self::checked(&check, &signature)?;
            // The same file came into the registry in the meantime. Offered
            // earlier than this one, it wins; else – also in the same block –
            // a person looks at it.
            let step = match Works::<T>::get(check.item) {
                Some(work) if work.registered < case.offered && !work.stolen => {
                    let held = Case::new(
                        case.seller,
                        case.item,
                        true,
                        false,
                        &T::Rules::get(),
                        T::Accounts::now(),
                    )
                    .map_err(Error::<T>::from)?;
                    let held = Case {
                        offered: case.offered,
                        ..held
                    };
                    return Self::write(check.case, Some(case), held);
                }
                Some(_) => Finding::Alike(check.item),
                None => check.finding,
            };
            Self::step(check.case, case, Step::Found(step), check.prints, [0; 32])
        }

        /// The seller of a held work objects. What they answer goes to the
        /// decider outside the ledger; `reason` is its hash.
        #[pallet::call_index(2)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn object(origin: OriginFor<T>, number: u64, reason: [u8; 32]) -> DispatchResult {
            let who = CoreId(ensure_signed(origin)?.into());
            let case = Cases::<T>::get(number).ok_or(Error::<T>::UnknownCase)?;
            ensure!(
                T::Accounts::first(&who) == case.seller,
                Error::<T>::NotYours
            );
            Self::step(number, case, Step::Object, [0; 32], [0; 32])?;
            Self::deposit_event(Event::Objection { number, reason });
            Ok(())
        }

        /// The decider ends a held case. `reason`: the hash of what the
        /// decider writes about it (every decision is published without
        /// names, rule 27).
        #[pallet::call_index(3)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn decide(
            origin: OriginFor<T>,
            number: u64,
            verdict: Verdict,
            reason: [u8; 32],
        ) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            let case = Cases::<T>::get(number).ok_or(Error::<T>::UnknownCase)?;
            Self::step(number, case, Step::Decide(verdict), [0; 32], reason)
        }

        /// The decider takes a registered work down, after a report. With
        /// `on_purpose` its seller goes on the ladder (rule 28).
        #[pallet::call_index(4)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn take_down(
            origin: OriginFor<T>,
            item: ContentHash,
            on_purpose: bool,
            reason: [u8; 32],
        ) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            let mut work = Works::<T>::get(item).ok_or(Error::<T>::UnknownWork)?;
            ensure!(!work.stolen, Error::<T>::FoundStolen);
            work.stolen = true;
            let seller = work.seller;
            Works::<T>::insert(item, work);
            Taken::<T>::insert(item, seller, ());
            Self::deposit_event(Event::TakenDown { item });
            if on_purpose {
                Self::punish(seller, Offence::StolenWork, reason)?;
            }
            Ok(())
        }

        /// The decider records a proven violation that is not about a work
        /// offered here: a bought copy that was shared.
        #[pallet::call_index(5)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn sanction(
            origin: OriginFor<T>,
            member: T::AccountId,
            offence: Offence,
            reason: [u8; 32],
        ) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            // Bad goods have a ladder of their own (`pallet-capita-market`).
            ensure!(offence != Offence::NotAsDescribed, Error::<T>::WrongStage);
            Self::punish(T::Accounts::first(&CoreId(member.into())), offence, reason)
        }

        /// The decider takes a member's last violation back.
        #[pallet::call_index(6)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn forgive(origin: OriginFor<T>, member: T::AccountId) -> DispatchResult {
            T::DeciderOrigin::ensure_origin(origin)?;
            let member = T::Accounts::first(&CoreId(member.into()));
            let record = Records::<T>::get(member).ok_or(Error::<T>::NoRecord)?;
            let record = record.forgiven();
            if record == Record::CLEAN {
                Records::<T>::remove(member);
            } else {
                Records::<T>::insert(member, record);
            }
            Self::deposit_event(Event::Forgiven { member });
            Ok(())
        }

        /// Settle a case whose time is over now, instead of waiting for the
        /// block hook of the next day. Anybody may.
        #[pallet::call_index(7)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn settle(origin: OriginFor<T>, number: u64) -> DispatchResult {
            ensure_signed(origin)?;
            Self::time_up(number)
        }

        /// Put a checking service on the list, change its key, or take it
        /// off (`None`).
        #[pallet::call_index(8)]
        #[pallet::weight(T::DbWeight::get().writes(2))]
        pub fn set_checker(
            origin: OriginFor<T>,
            service: u32,
            key: Option<[u8; 32]>,
        ) -> DispatchResult {
            T::RegistryOrigin::ensure_origin(origin)?;
            Checkers::<T>::set(service, key);
            Self::deposit_event(Event::Checker { service, key });
            Ok(())
        }

        /// The seller offers many works with one signature: each as
        /// [`Pallet::offer`] would. One that is refused is named in an event
        /// and stops none of the others.
        #[pallet::call_index(9)]
        #[pallet::weight(Pallet::<T>::offer_weight()
            .saturating_mul(u64::try_from(items.len()).unwrap_or(u64::MAX))
            .saturating_add(Pallet::<T>::offer_weight()))]
        pub fn offer_many(
            origin: OriginFor<T>,
            items: BoundedVec<ContentHash, ConstU32<MOST_AT_ONCE>>,
        ) -> DispatchResult {
            let (seller, selling) = Self::seller(origin)?;
            for item in items {
                if let Err(why) = with_storage_layer(|| Self::offer_one(seller, selling, item)) {
                    Self::deposit_event(Event::NotOffered { item, why });
                }
            }
            Ok(())
        }

        /// The seller sells works of theirs together: one item at the market,
        /// one price, one payment. All of them are registered as theirs; from
        /// then on the ledger asks for every one of them whenever the package
        /// is bought or paid. Each stays on sale alone.
        #[pallet::call_index(10)]
        #[pallet::weight(Pallet::<T>::pack_weight())]
        pub fn pack(
            origin: OriginFor<T>,
            works: BoundedVec<ContentHash, ConstU32<MOST_IN_PACKAGE>>,
        ) -> DispatchResult {
            let (seller, selling) = Self::seller(origin)?;
            ensure!(
                works.len() >= 2 && works.is_sorted_by(|a, b| a.0 < b.0),
                Error::<T>::NotAPackage
            );
            let package = Self::package_name(&seller, &works);
            ensure!(
                !Packages::<T>::contains_key(package),
                Error::<T>::AlreadyYours
            );
            let many = PackagesOf::<T>::get(seller);
            // They stay for good, and whoever has shown no ID can come again
            // under another address: no more packages than places.
            let most = match selling {
                Selling::Freely => u32::MAX,
                Selling::InCorner => Shops::<T>::get(seller)
                    .unwrap_or_default()
                    .open(&T::Corner::get())
                    .into(),
            };
            ensure!(
                many < T::Rules::get().packages.min(most),
                Error::<T>::TooManyPackages
            );
            ensure!(
                works.iter().all(|w| Self::registered_to(*w, &seller)),
                Error::<T>::NotYourWork
            );
            PackagesOf::<T>::insert(seller, many.checked_add(1).ok_or(Error::<T>::Overflow)?);
            Packages::<T>::insert(package, Package { seller, works });
            Self::deposit_event(Event::Packed { package, seller });
            Ok(())
        }

        /// The seller puts registered works into the 1-cent corner, each on
        /// the lowest free place: all of them or none. For who is verified;
        /// what others offer stands there from the start.
        #[pallet::call_index(11)]
        #[pallet::weight(Pallet::<T>::places_weight(works.len()))]
        pub fn enter(
            origin: OriginFor<T>,
            works: BoundedVec<ContentHash, ConstU32<MOST_AT_ONCE>>,
        ) -> DispatchResult {
            let (seller, _) = Self::seller(origin)?;
            for item in works {
                ensure!(Self::registered_to(item, &seller), Error::<T>::NotYourWork);
                ensure!(
                    !Places::<T>::contains_key(seller, item),
                    Error::<T>::HasPlace
                );
                Self::take_place(seller, item)?;
            }
            Ok(())
        }

        /// The seller takes works out of it again; their places are free.
        /// Only who is verified: for everybody else a place is what limits
        /// how many works they hand in.
        #[pallet::call_index(12)]
        #[pallet::weight(Pallet::<T>::places_weight(works.len()))]
        pub fn leave(
            origin: OriginFor<T>,
            works: BoundedVec<ContentHash, ConstU32<MOST_AT_ONCE>>,
        ) -> DispatchResult {
            let (seller, selling) = Self::seller(origin)?;
            ensure!(selling == Selling::Freely, Error::<T>::MayNotSell);
            for item in works {
                ensure!(
                    Places::<T>::contains_key(seller, item),
                    Error::<T>::NotInCorner
                );
                Self::free_place(seller, item);
            }
            Ok(())
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        /// A finding enters the pool if it would count: a service of the
        /// list, its signature, a case that waits for it. One per case.
        fn validate_unsigned(_: TransactionSource, call: &Self::Call) -> TransactionValidity {
            let Call::found { check, signature } = call else {
                return InvalidTransaction::Call.into();
            };
            match Self::checked(check, signature) {
                Ok(_) => ValidTransaction::with_tag_prefix("CapitaWorks")
                    .priority(T::UnsignedPriority::get())
                    .and_provides(check.case)
                    .longevity(64)
                    .propagate(true)
                    .build(),
                Err(Error::<T>::UnknownCase | Error::<T>::WrongStage) => {
                    InvalidTransaction::Stale.into()
                }
                Err(_) => InvalidTransaction::BadProof.into(),
            }
        }
    }

    impl<T: Config> Pallet<T> {
        /// What a finding for this chain is made out to: the hash of its
        /// first block.
        pub fn audience() -> [u8; 32] {
            let genesis = frame_system::Pallet::<T>::block_hash(BlockNumberFor::<T>::zero());
            let mut out = [0u8; 32];
            for (to, from) in out.iter_mut().zip(genesis.as_ref()) {
                *to = *from;
            }
            out
        }

        /// Who signed, by the first key, and how they may sell.
        fn seller(origin: OriginFor<T>) -> Result<(CoreId, Selling), DispatchError> {
            let who = CoreId(ensure_signed(origin)?.into());
            let seller = T::Accounts::first(&who);
            let selling = T::Accounts::selling(&who)
                .filter(|_| Self::allows(&seller, Action::Sell, T::Accounts::now()));
            Ok((seller, selling.ok_or(Error::<T>::MayNotSell)?))
        }

        /// The lowest free place of the corner for a work.
        fn take_place(seller: CoreId, item: ContentHash) -> DispatchResult {
            let mut shop = Shops::<T>::get(seller).unwrap_or_default();
            let place = shop.take(&T::Corner::get()).ok_or(Error::<T>::NoPlace)?;
            Shops::<T>::insert(seller, shop);
            Places::<T>::insert(seller, item, place);
            Self::deposit_event(Event::Entered {
                item,
                seller,
                place,
            });
            Ok(())
        }

        /// A work leaves its place, if it has one.
        fn free_place(seller: CoreId, item: ContentHash) {
            let Some(place) = Places::<T>::take(seller, item) else {
                return;
            };
            let mut shop = Shops::<T>::get(seller).unwrap_or_default();
            shop.give_back(place);
            Self::keep_shop(&seller, shop);
            Self::deposit_event(Event::Left { item, seller });
        }

        /// Opens the case of a work this seller (first key) offers.
        fn offer_one(seller: CoreId, selling: Selling, item: ContentHash) -> DispatchResult {
            let now = T::Accounts::now();
            ensure!(
                !CaseOf::<T>::contains_key(seller, item),
                Error::<T>::AlreadyOffered
            );
            let rules = T::Rules::get();
            let most = usize::try_from(rules.open_offers).unwrap_or(usize::MAX);
            ensure!(
                CaseOf::<T>::iter_key_prefix(seller).take(most).count() < most,
                Error::<T>::TooMany
            );
            let known = Works::<T>::get(item);
            if let Some(work) = known.as_ref().filter(|w| w.seller == seller) {
                return Err(if work.stolen {
                    Error::<T>::FoundStolen
                } else {
                    Error::<T>::AlreadyYours
                }
                .into());
            }
            let stolen = known.as_ref().is_some_and(|w| w.stolen);
            let case = Case::new(seller, item, known.is_some(), stolen, &rules, now)
                .map_err(Error::<T>::from)?;
            if selling == Selling::InCorner {
                // A place it has and is not registered: a violation took it
                // for good. Handed in once more it would come free again.
                ensure!(
                    !Places::<T>::contains_key(seller, item),
                    Error::<T>::HasPlace
                );
                Self::take_place(seller, item)?;
            }
            let number = NextCase::<T>::get();
            NextCase::<T>::put(number.checked_add(1).ok_or(Error::<T>::Overflow)?);
            CaseOf::<T>::insert(seller, item, number);
            Self::write(number, None, case)
        }

        /// The case a finding is about, if the finding counts.
        fn checked(check: &Check, signature: &[u8; 64]) -> Result<Case, Error<T>> {
            // What costs little first: anybody can send these.
            let case = Cases::<T>::get(check.case).ok_or(Error::<T>::UnknownCase)?;
            ensure!(case.stage == Stage::Checking, Error::<T>::WrongStage);
            ensure!(case.item == check.item, Error::<T>::BadCheck);
            let key = Checkers::<T>::get(check.service).ok_or(Error::<T>::BadCheck)?;
            ensure!(
                sp_io::crypto::ed25519_verify(
                    &sp_core::ed25519::Signature::from_raw(*signature),
                    &check.bytes(&Self::audience()),
                    &sp_core::ed25519::Public::from_raw(key),
                ),
                Error::<T>::BadCheck
            );
            Ok(case)
        }

        /// One step of a case. `prints`: of the file, when it registers.
        fn step(
            number: u64,
            case: Case,
            step: Step,
            prints: [u8; 32],
            reason: [u8; 32],
        ) -> DispatchResult {
            let after = case
                .after(step, &T::Rules::get(), T::Accounts::now())
                .map_err(Error::<T>::from)?;
            match after {
                After::Goes(next) => return Self::write(number, Some(case), next),
                After::Registered => {
                    if let Some(before) = Works::<T>::get(case.item) {
                        Taken::<T>::insert(case.item, before.seller, ());
                    }
                    Taken::<T>::remove(case.item, case.seller);
                    Works::<T>::insert(
                        case.item,
                        Work {
                            seller: case.seller,
                            registered: case.offered,
                            prints,
                            stolen: false,
                        },
                    );
                    Self::deposit_event(Event::Registered {
                        item: case.item,
                        seller: case.seller,
                    });
                }
                After::Dropped => {
                    // Nothing came of it, and nobody is to blame.
                    Self::free_place(case.seller, case.item);
                    Self::deposit_event(Event::Dropped {
                        number,
                        item: case.item,
                    });
                }
                // The place stays taken.
                After::Violation => {
                    Self::deposit_event(Event::Dropped {
                        number,
                        item: case.item,
                    });
                    Self::punish(case.seller, Offence::StolenWork, reason)?;
                }
            }
            Self::sort_out(number, &case)?;
            Cases::<T>::remove(number);
            CaseOf::<T>::remove(case.seller, case.item);
            Ok(())
        }

        /// Stores a case and sorts it under its due day.
        fn write(number: u64, old: Option<Case>, new: Case) -> DispatchResult {
            if let Some(old) = old {
                Self::sort_out(number, &old)?;
            }
            if let Some(due) = new.due {
                DueOn::<T>::insert(Self::day_after(due)?, number, ());
            }
            Cases::<T>::insert(number, new);
            Self::deposit_event(Event::Case { number, case: new });
            Ok(())
        }

        fn sort_out(number: u64, case: &Case) -> DispatchResult {
            if let Some(due) = case.due {
                DueOn::<T>::remove(Self::day_after(due)?, number);
            }
            Ok(())
        }

        /// The time of a case is over.
        fn time_up(number: u64) -> DispatchResult {
            let case = Cases::<T>::get(number).ok_or(Error::<T>::UnknownCase)?;
            ensure!(
                case.due.is_some_and(|due| due <= T::Accounts::now()),
                Error::<T>::TooEarly
            );
            // No sanction by time alone if the work is no longer somebody
            // else's: taken down as stolen meanwhile, perhaps from this very
            // seller.
            let theirs = Works::<T>::get(case.item)
                .is_some_and(|work| !work.stolen && work.seller != case.seller);
            let case = match case.stage {
                Stage::SameFile if !theirs => Case {
                    stage: Stage::Alike(case.item),
                    ..case
                },
                _ => case,
            };
            Self::step(number, case, Step::TimeUp, [0; 32], [0; 32])
        }

        /// Puts a violation on a record.
        fn punish(member: CoreId, offence: Offence, reason: [u8; 32]) -> DispatchResult {
            let mut record = Records::<T>::get(member).unwrap_or(Record::CLEAN);
            let sanction = record
                .apply(T::Rules::get().ladder(), offence, T::Accounts::now())
                .map_err(|_| Error::<T>::Overflow)?;
            Records::<T>::insert(member, record);
            Self::deposit_event(Event::Sanctioned {
                member,
                sanction,
                reason,
            });
            Ok(())
        }

        /// The first day that begins at `due` or later.
        fn day_after(due: Timestamp) -> Result<u32, Error<T>> {
            u32::try_from(due.secs().div_ceil(DAY)).map_err(|_| Error::<T>::Overflow)
        }

        /// Whether the copyright ladder allows a member (first key) to do
        /// `action` at `now`.
        pub fn allows(member: &CoreId, action: Action, now: Timestamp) -> bool {
            Records::<T>::get(member).is_none_or(|record| record.allows(action, now))
        }

        /// The name of a package of `seller` (first key): a hash over both,
        /// so that nobody has another one's, and no file has such a name (a
        /// file's is its SHA-256).
        pub fn package_name(seller: &CoreId, works: &[ContentHash]) -> [u8; 32] {
            let mut said = PACKAGE_TAG.to_vec();
            said.extend_from_slice(&seller.0);
            for work in works {
                said.extend_from_slice(&work.0);
            }
            sp_io::hashing::blake2_256(&said)
        }

        /// Whether the registry has `item` as this seller's (first key), and
        /// nothing is open about it.
        fn registered_to(item: ContentHash, seller: &CoreId) -> bool {
            !CaseOf::<T>::contains_key(seller, item)
                && Works::<T>::get(item).is_some_and(|w| w.seller == *seller && !w.stolen)
        }

        /// Whether `seller` (first key) can sell `item`: what the registry
        /// knows is theirs alone, and nothing that is held; a package only
        /// if that is so for every work in it. What it does not know is no
        /// file sold here.
        pub fn for_sale(item: &[u8; 32], seller: &CoreId) -> bool {
            if let Some(package) = Packages::<T>::get(item) {
                return package.seller == *seller
                    && package
                        .works
                        .iter()
                        .all(|w| Self::registered_to(*w, seller));
            }
            let item = ContentHash(*item);
            !CaseOf::<T>::contains_key(seller, item)
                && Works::<T>::get(item).is_none_or(|w| w.seller == *seller && !w.stolen)
        }

        /// Whether the decider took `item` from `seller` (first key), or one
        /// of the works in it: it was sold at one price, so all of it goes
        /// back (ADR 0152).
        pub fn taken(item: &[u8; 32], seller: &CoreId) -> bool {
            let taken = |work: &ContentHash| Taken::<T>::contains_key(work, seller);
            Packages::<T>::get(item).map_or_else(
                || taken(&ContentHash(*item)),
                |package| package.works.iter().any(taken),
            )
        }

        /// Until when the earnings of `item` are held (rule 28); those of a
        /// package as long as the ones of the newest work in it.
        pub fn free_from(item: &[u8; 32]) -> Option<Timestamp> {
            let since = |work: &ContentHash| Works::<T>::get(work).map(|w| w.registered);
            let newest = match Packages::<T>::get(item) {
                Some(package) => package.works.iter().filter_map(since).max(),
                None => since(&ContentHash(*item)),
            };
            newest?.checked_add(T::Rules::get().earnings_hold).ok()
        }

        /// The most `item` of `seller` (first key) may cost in the 1-cent
        /// corner; `None` if it does not stand there, or is not registered as
        /// theirs: a place outlasts the work that was taken from them. A
        /// package costs at most what its works may cost together, and stands
        /// there if all of them do.
        pub fn corner(item: &[u8; 32], seller: &CoreId) -> Option<Amount> {
            let rules = T::Corner::get();
            let price = |work: &ContentHash| Places::<T>::get(seller, work).map(|n| rules.price(n));
            match Packages::<T>::get(item) {
                Some(package) => package
                    .works
                    .iter()
                    .try_fold(Amount::ZERO, |sum, work| sum.checked_add(price(work)?).ok()),
                None => Some(ContentHash(*item))
                    .filter(|work| Self::registered_to(*work, seller))
                    .and_then(|work| price(&work)),
            }
        }

        /// `buyer`, a verified person, has `item` of `seller` (first keys)
        /// for `amount`, and it will not be cancelled any more. If it was a
        /// sale of the corner and the first one to this buyer, the seller's
        /// next place opens. `sale` is its number.
        pub fn bought(item: &[u8; 32], seller: &CoreId, buyer: &CoreId, amount: Amount, sale: u64) {
            let rules = T::Corner::get();
            let Some(shop) = Shops::<T>::get(seller).filter(|shop| shop.grows(&rules)) else {
                return;
            };
            if Buyers::<T>::contains_key(seller, buyer)
                || Self::corner(item, seller).is_none_or(|most| amount > most)
            {
                return;
            }
            let shop = Shop {
                buyers: shop.buyers.saturating_add(1),
                ..shop
            };
            Shops::<T>::insert(seller, shop);
            Buyers::<T>::insert(seller, buyer, sale);
            Self::deposit_event(Event::Grown {
                seller: *seller,
                open: shop.open(&rules),
            });
        }

        /// The buyer has the Capita of `sale` back after all: the place it
        /// opened closes. What stands on a higher place stays; the seller
        /// only gets no new one.
        pub fn returned(seller: &CoreId, buyer: &CoreId, sale: u64) {
            if Buyers::<T>::get(seller, buyer) != Some(sale) {
                return;
            }
            Buyers::<T>::remove(seller, buyer);
            let mut shop = Shops::<T>::get(seller).unwrap_or_default();
            shop.buyers = shop.buyers.saturating_sub(1);
            Self::keep_shop(seller, shop);
        }

        fn keep_shop(seller: &CoreId, shop: Shop) {
            if shop == Shop::default() {
                Shops::<T>::remove(seller);
            } else {
                Shops::<T>::insert(seller, shop);
            }
        }

        /// Whether `account` (first key) has a shop in the corner. Works,
        /// sales and packages name it by this key, so it cannot become the
        /// new key of another account.
        pub fn has_shop(account: &CoreId) -> bool {
            Shops::<T>::contains_key(account)
        }

        /// `account` (first key) has shown an ID: violations of the time
        /// before are the person's now, and their bans begin.
        pub fn known(account: &CoreId) {
            let Some(record) = Records::<T>::get(account) else {
                return;
            };
            let from = record.known_from(T::Rules::get().ladder(), T::Accounts::now());
            if let Ok(record) = from {
                Records::<T>::insert(account, record);
            }
        }

        /// The person behind `account` moves here from another one, `person`
        /// (first keys): one person, one record.
        pub fn joined(person: &CoreId, account: &CoreId) {
            Self::known(account);
            let Some(more) = Records::<T>::take(account) else {
                return;
            };
            let (ladder, now) = (T::Rules::get().ladder(), T::Accounts::now());
            Records::<T>::mutate(person, |record| {
                *record = Some(record.unwrap_or(Record::CLEAN).with(&more, ladder, now));
            });
        }

        /// The most [`Pallet::known`] or [`Pallet::joined`] costs.
        pub fn known_weight() -> Weight {
            T::DbWeight::get().reads_writes(3, 3)
        }

        /// What [`Pallet::bought`] costs beside [`Pallet::item_weight`].
        pub fn bought_weight() -> Weight {
            T::DbWeight::get().reads_writes(2, 2)
        }

        /// The seller asked for, and each work's registration and place.
        pub fn places_weight(works: usize) -> Weight {
            let works = u64::try_from(works).unwrap_or(u64::MAX);
            Self::step_weight().saturating_add(
                T::DbWeight::get()
                    .reads_writes(4, 2)
                    .saturating_add(Weight::from_parts(30_000_000, 0))
                    .saturating_mul(works),
            )
        }

        /// The most [`Pallet::allows`] costs.
        pub fn weight() -> Weight {
            T::DbWeight::get().reads(2)
        }

        /// The most [`Pallet::for_sale`] and [`Pallet::corner`] cost
        /// together, or [`Pallet::taken`], [`Pallet::free_from`] and
        /// [`Pallet::corner`]: a full package.
        pub fn item_weight() -> Weight {
            let each = u64::from(MOST_IN_PACKAGE).saturating_mul(3);
            T::DbWeight::get()
                .reads(each.saturating_add(4))
                .saturating_add(Weight::from_parts(1_900_000_000, 0))
        }

        /// A full package asked for, the name made and two entries written.
        pub fn pack_weight() -> Weight {
            Self::step_weight().saturating_add(Self::item_weight())
        }

        /// Rounded up from what was measured on the runtime
        /// (`runtime/src/costs.rs`, ADR 0082): the case, the work, the record
        /// and the number read, up to six entries written.
        pub fn step_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(10, 11)
                .saturating_add(T::Accounts::weight().saturating_mul(2))
                .saturating_add(Weight::from_parts(150_000_000, 3_648))
        }

        /// A step, and the open cases of the seller counted.
        pub fn offer_weight() -> Weight {
            Self::step_weight()
                .saturating_add(Weight::from_parts(300_000_000, 0))
                .saturating_add(T::DbWeight::get().reads(T::Rules::get().open_offers.into()))
        }

        /// A step, and one signature checked.
        pub fn found_weight() -> Weight {
            Self::step_weight()
                .saturating_add(T::DbWeight::get().reads(2))
                .saturating_add(Weight::from_parts(200_000_000, 0))
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        /// Settles what is due: at most [`SETTLED_PER_BLOCK`] cases.
        fn on_initialize(_: BlockNumberFor<T>) -> Weight {
            if T::Paused::get() {
                return T::DbWeight::get().reads(2);
            }
            let look = T::DbWeight::get().reads(2);
            let now = T::Accounts::now();
            let Ok(today) = u32::try_from(now.secs() / DAY) else {
                return look;
            };
            if today == 0 {
                return look; // no clock yet
            }
            let mut spent = look;
            let start = DueFrom::<T>::get();
            let mut day = start.unwrap_or(today);
            let (mut left, mut days) = (SETTLED_PER_BLOCK, DAYS_PER_BLOCK);
            while day <= today && left > 0 && days > 0 {
                spent = spent.saturating_add(T::DbWeight::get().reads(1));
                let Some(number) = DueOn::<T>::iter_key_prefix(day).next() else {
                    day = day.saturating_add(1);
                    days = days.saturating_sub(1);
                    continue;
                };
                left = left.saturating_sub(1);
                spent = spent.saturating_add(Self::step_weight());
                if with_storage_layer(|| Self::time_up(number)).is_err() {
                    // Cannot be; a case that does not end waits for the
                    // decider, and holds up no other.
                    DueOn::<T>::remove(day, number);
                }
            }
            if start != Some(day) {
                DueFrom::<T>::put(day);
                spent = spent.saturating_add(T::DbWeight::get().writes(1));
            }
            spent
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    impl<T: Config> Pallet<T> {
        /// Every place taken holds one work, and every buyer counted is
        /// known.
        fn try_places() -> Result<(), &'static str> {
            let mut shops = alloc::collections::BTreeMap::<CoreId, Shop>::new();
            for (seller, _, place) in Places::<T>::iter() {
                let shop = shops.entry(seller).or_default();
                if place == 0 || shop.has(place) {
                    return Err("two works on one place, or a work on none");
                }
                shop.taken |= 1_u128
                    .checked_shl(u32::from(place).saturating_sub(1))
                    .unwrap_or(0);
            }
            for (seller, _, _) in Buyers::<T>::iter() {
                let shop = shops.entry(seller).or_default();
                shop.buyers = shop.buyers.saturating_add(1);
            }
            if shops != Shops::<T>::iter().collect() {
                return Err("a shop with other places or buyers than it says");
            }
            Ok(())
        }

        /// Every case is sorted under its seller and file and under its due
        /// day, and nothing else is.
        pub fn do_try_state() -> Result<(), &'static str> {
            let (mut cases, mut due) = (0_usize, 0_usize);
            for (number, case) in Cases::<T>::iter() {
                cases = cases.saturating_add(1);
                if number >= NextCase::<T>::get() {
                    return Err("a case with a number still to come");
                }
                if CaseOf::<T>::get(case.seller, case.item) != Some(number) {
                    return Err("a case not found under its seller");
                }
                if let Some(at) = case.due {
                    due = due.saturating_add(1);
                    let day = Self::day_after(at).map_err(|_| "a due time beyond bounds")?;
                    if !DueOn::<T>::contains_key(day, number) {
                        return Err("a case not found under its due day");
                    }
                }
            }
            let mut packages = alloc::collections::BTreeMap::<CoreId, u32>::new();
            for (name, package) in Packages::<T>::iter() {
                if name != Self::package_name(&package.seller, &package.works) {
                    return Err("a package under another name");
                }
                let many = packages.entry(package.seller).or_default();
                *many = many.saturating_add(1);
            }
            if packages != PackagesOf::<T>::iter().collect() {
                return Err("a seller with another number of packages");
            }
            Self::try_places()?;
            if CaseOf::<T>::iter().count() != cases || DueOn::<T>::iter().count() != due {
                return Err("a seller or a due day without its case");
            }
            Ok(())
        }
    }
}
