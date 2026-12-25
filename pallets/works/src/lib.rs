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
    /// Whether a verified person in normal operation stands behind
    /// `account`, and no other ladder keeps it from selling.
    fn may_sell(account: &CoreId) -> bool;
    /// The most one of them costs.
    fn weight() -> Weight;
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

#[frame_support::pallet]
pub mod pallet {
    use super::{Accounts, DAY, DAYS_PER_BLOCK, MOST_AT_ONCE, SETTLED_PER_BLOCK};
    use capita_core::types::{AccountId as CoreId, Timestamp};
    use capita_goods::case::{After, Case, Check, Finding, Stage, Step, Verdict};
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

    /// The registry: works by the SHA-256 of their file.
    #[pallet::storage]
    pub type Works<T: Config> = StorageMap<_, Blake2_128Concat, ContentHash, Work>;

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
            let seller = Self::seller(origin)?;
            Self::offer_one(seller, item)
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
            let seller = Self::seller(origin)?;
            for item in items {
                if let Err(why) = with_storage_layer(|| Self::offer_one(seller, item)) {
                    Self::deposit_event(Event::NotOffered { item, why });
                }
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

        /// Who signed, by the first key, if they may sell.
        fn seller(origin: OriginFor<T>) -> Result<CoreId, DispatchError> {
            let who = CoreId(ensure_signed(origin)?.into());
            let seller = T::Accounts::first(&who);
            ensure!(
                T::Accounts::may_sell(&who)
                    && Self::allows(&seller, Action::Sell, T::Accounts::now()),
                Error::<T>::MayNotSell
            );
            Ok(seller)
        }

        /// Opens the case of a work this seller (first key) offers.
        fn offer_one(seller: CoreId, item: ContentHash) -> DispatchResult {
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
                After::Dropped => Self::deposit_event(Event::Dropped {
                    number,
                    item: case.item,
                }),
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

        /// Whether `seller` (first key) can sell `item`: what the registry
        /// knows is theirs alone, and nothing that is held. What it does not
        /// know is no file sold here.
        pub fn for_sale(item: &[u8; 32], seller: &CoreId) -> bool {
            let item = ContentHash(*item);
            !CaseOf::<T>::contains_key(seller, item)
                && Works::<T>::get(item).is_none_or(|w| w.seller == *seller && !w.stolen)
        }

        /// Whether the decider took `item` from `seller` (first key).
        pub fn taken(item: &[u8; 32], seller: &CoreId) -> bool {
            Taken::<T>::contains_key(ContentHash(*item), seller)
        }

        /// Until when the earnings of `item` are held (rule 28).
        pub fn free_from(item: &[u8; 32]) -> Option<Timestamp> {
            let work = Works::<T>::get(ContentHash(*item))?;
            work.registered
                .checked_add(T::Rules::get().earnings_hold)
                .ok()
        }

        /// The most [`Pallet::allows`], [`Pallet::for_sale`] or
        /// [`Pallet::free_from`] costs.
        pub fn weight() -> Weight {
            T::DbWeight::get().reads(2)
        }

        /// Rounded up from what was measured on the runtime
        /// (`runtime/src/costs.rs`, ADR 0082): the case, the work, the record
        /// and the number read, up to six entries written.
        pub fn step_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(8, 9)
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
            if CaseOf::<T>::iter().count() != cases || DueOn::<T>::iter().count() != due {
                return Err("a seller or a due day without its case");
            }
            Ok(())
        }
    }
}
