// Capita Money – pallet-capita-holders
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

//! # pallet-capita-holders
//!
//! Several people instead of one key (rule 43, `docs/adr/0101-holders.md`).
//! What root may do – change rules, list services, bring a new program for
//! the chain – is decided by `needed` of a circle of holders together:
//!
//! 1. A holder [`Call::propose`]s a call. It stands on the chain in full,
//!    for everybody to read.
//! 2. Others [`Call::agree`], naming the call by its hash. Once `needed` agree, [`Config::Notice`]
//!    begins: time for everybody to see what comes. An agreement can be
//!    taken back meanwhile; with fewer than `needed` the notice ends.
//! 3. After the notice any holder [`Call::run`]s it, as root. If **all**
//!    holders agree there is no notice: repairs cannot wait.
//!
//! A new program is proposed by its hash (`system.authorize_upgrade`), so
//! holders sign what they can build and compare themselves.
//!
//! **Off** until root appoints a circle: with no holders none of this does
//! anything, and the sudo key decides as before. A circle counts only once
//! every one of its members has [`Call::accept`]ed with their key – nobody
//! is locked out by a key that was written down wrong. The sudo key goes for
//! good by [`Call::hand_over`], which needs a circle that counts.
//!
//! A plan holds for the program of the chain it was written for: after an
//! upgrade the same bytes could mean another call.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

/// The one key the circle replaces, and what it may have left behind.
pub trait MasterKey {
    /// Whether there is still one.
    fn exists() -> bool;
    /// Takes it away for good.
    fn retire();
    /// Forgets a new program that was let in but not brought yet: it was
    /// the word of whoever decided before.
    fn forget_upgrade();
}

#[frame_support::pallet]
pub mod pallet {
    use super::MasterKey;
    use alloc::boxed::Box;
    use alloc::vec::Vec;
    use frame_support::dispatch::{extract_actual_weight, GetDispatchInfo, PostDispatchInfo};
    use frame_support::pallet_prelude::*;
    use frame_support::traits::{Contains, UnixTime};
    use frame_system::pallet_prelude::*;
    use frame_system::RawOrigin;
    use sp_runtime::traits::Dispatchable;

    /// Open plans of one holder at a time: enough to work with, too few to
    /// fill the chain with.
    pub const PLANS_PER_HOLDER: u32 = 3;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// The values of rule namespace `holders` (`rules/alpha.toml`).
    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// What holders decide on.
        type Call: Parameter
            + Dispatchable<RuntimeOrigin = Self::RuntimeOrigin, PostInfo = PostDispatchInfo>
            + GetDispatchInfo
            + From<frame_system::Call<Self>>;
        /// The clock.
        type Time: UnixTime;
        /// The sudo key.
        type MasterKey: MasterKey;
        /// Calls no plan may hold: those that would bring the one key back
        /// or speak in the name of somebody else.
        type Never: Contains<<Self as Config>::Call>;
        /// Fewest holders of a circle (`holders.fewest`).
        #[pallet::constant]
        type Fewest: Get<u32>;
        /// Most holders of a circle.
        #[pallet::constant]
        type Most: Get<u32>;
        /// Longest call, in bytes. A new program is named by its hash.
        #[pallet::constant]
        type MaxCall: Get<u32>;
        /// Seconds between the last agreement needed and the act
        /// (`holders.notice`).
        #[pallet::constant]
        type Notice: Get<u64>;
        /// Seconds a plan stays open (`holders.plan_open`), at least twice
        /// the notice.
        #[pallet::constant]
        type PlanOpen: Get<u64>;
    }

    /// The people who decide together.
    #[derive(
        Encode,
        Decode,
        DecodeWithMemTracking,
        MaxEncodedLen,
        TypeInfo,
        CloneNoBound,
        PartialEqNoBound,
        EqNoBound,
        DebugNoBound,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct Circle<T: Config> {
        /// The holders' accounts, each once.
        pub people: BoundedVec<T::AccountId, T::Most>,
        /// How many of them must agree.
        pub needed: u32,
    }

    /// Something a holder wants done as root.
    #[derive(
        Encode,
        Decode,
        DecodeWithMemTracking,
        MaxEncodedLen,
        TypeInfo,
        CloneNoBound,
        PartialEqNoBound,
        EqNoBound,
        DebugNoBound,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct Plan<T: Config> {
        /// Who proposed it.
        pub by: T::AccountId,
        /// The call, as the chain encodes it: readable for everybody.
        pub call: BoundedVec<u8, T::MaxCall>,
        /// Who agrees.
        pub agreed: BoundedVec<T::AccountId, T::Most>,
        /// When enough agreed (seconds since 1970), while they do.
        pub enough_since: Option<u64>,
        /// When it lapses.
        pub until: u64,
        /// Version of the chain's program the call was written for. After
        /// an upgrade the same bytes may mean something else.
        pub version: u32,
    }

    /// The circle in office. None: the sudo key decides alone.
    #[pallet::storage]
    pub type Holders<T: Config> = StorageValue<_, Circle<T>>;

    /// A circle that is appointed, and who of it has accepted.
    #[pallet::storage]
    pub type Appointed<T: Config> = StorageValue<_, (Circle<T>, BoundedVec<T::AccountId, T::Most>)>;

    /// The open plans.
    #[pallet::storage]
    pub type Plans<T: Config> = CountedStorageMap<_, Twox64Concat, u32, Plan<T>>;

    /// Number of the next plan.
    #[pallet::storage]
    pub type NextPlan<T: Config> = StorageValue<_, u32, ValueQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A circle is appointed; it counts once all have accepted.
        CircleAppointed { people: u32, needed: u32 },
        /// Somebody accepted; `missing` have not yet.
        Accepted { who: T::AccountId, missing: u32 },
        /// The appointed circle is in office. Open plans of the one before
        /// are gone.
        CircleInOffice { people: u32, needed: u32 },
        /// A plan, open for agreement.
        Proposed {
            plan: u32,
            by: T::AccountId,
            until: u64,
        },
        /// Somebody agrees; `runs_from`: when it may run, if enough agree.
        Agreed {
            plan: u32,
            who: T::AccountId,
            runs_from: Option<u64>,
        },
        /// Somebody no longer agrees.
        TakenBack { plan: u32, who: T::AccountId },
        /// A plan ran, with this result.
        Ran { plan: u32, result: DispatchResult },
        /// The sudo key is gone; from now on the holders decide.
        HandedOver,
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Too few or too many people, or one named twice.
        NotACircle,
        /// More than half must be needed, but not all: a lost key would
        /// stop everything.
        WrongNumberNeeded,
        /// Only for the holders.
        NotAHolder,
        /// Only for somebody who is appointed.
        NotAppointed,
        /// Done already.
        Already,
        /// No such plan.
        UnknownPlan,
        /// The plan has lapsed.
        Lapsed,
        /// The call is too long; a new program is named by its hash.
        CallTooLong,
        /// This holder has as many plans open as one may have.
        TooManyPlans,
        /// Not enough agree.
        NotEnoughAgree,
        /// The notice has not passed.
        TooEarly,
        /// This is not the call of the plan.
        AnotherCall,
        /// There is no circle in office yet.
        NoCircle,
        /// The sudo key is gone already.
        NoMasterKey,
        /// The circle appointed is another one than was accepted.
        AnotherCircle,
        /// A call no plan may hold.
        Never,
        /// The chain has a new program since: propose it again.
        AnotherVersion,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn integrity_test() {
            assert!(T::Fewest::get() >= 3, "fewer than three is no circle");
            assert!(T::Fewest::get() <= T::Most::get());
            assert!(T::PlanOpen::get() >= T::Notice::get().saturating_mul(2));
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            let circle = Holders::<T>::get();
            for (_, plan) in Plans::<T>::iter() {
                let circle = circle.as_ref().ok_or("a plan without a circle")?;
                ensure!(
                    plan.agreed.iter().all(|a| circle.people.contains(a)),
                    "a stranger agrees"
                );
                ensure!(
                    plan.enough_since.is_some() == (plan.agreed.len() as u32 >= circle.needed),
                    "notice without enough, or enough without notice"
                );
            }
            Ok(())
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Root appoints a circle. Whoever decides now goes on deciding
        /// until all of the new one have accepted. A second appointment
        /// replaces the first.
        #[pallet::call_index(0)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn appoint(
            origin: OriginFor<T>,
            people: Vec<T::AccountId>,
            needed: u32,
        ) -> DispatchResult {
            ensure_root(origin)?;
            let people: BoundedVec<T::AccountId, T::Most> =
                people.try_into().map_err(|_| Error::<T>::NotACircle)?;
            let count = people.len() as u32;
            let mut once = people.to_vec();
            once.sort();
            once.dedup();
            ensure!(
                count >= T::Fewest::get() && once.len() == people.len(),
                Error::<T>::NotACircle
            );
            ensure!(
                needed.saturating_mul(2) > count && needed < count,
                Error::<T>::WrongNumberNeeded
            );
            Appointed::<T>::put((Circle { people, needed }, BoundedVec::default()));
            Self::deposit_event(Event::CircleAppointed {
                people: count,
                needed,
            });
            Ok(())
        }

        /// Somebody appointed says yes, with the key that will count.
        /// `circle_hash` (BLAKE2b-256 of the circle) names the people and
        /// the number they have read.
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::all_plans_weight())]
        pub fn accept(origin: OriginFor<T>, circle_hash: [u8; 32]) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let (circle, mut accepted) = Appointed::<T>::get().ok_or(Error::<T>::NotAppointed)?;
            ensure!(circle.people.contains(&who), Error::<T>::NotAppointed);
            ensure!(
                circle.using_encoded(sp_io::hashing::blake2_256) == circle_hash,
                Error::<T>::AnotherCircle
            );
            ensure!(!accepted.contains(&who), Error::<T>::Already);
            accepted
                .try_push(who.clone())
                .map_err(|_| Error::<T>::Already)?;
            let missing = (circle.people.len() as u32).saturating_sub(accepted.len() as u32);
            Self::deposit_event(Event::Accepted { who, missing });
            if missing > 0 {
                Appointed::<T>::put((circle, accepted));
                return Ok(());
            }
            Appointed::<T>::kill();
            // What the circle before agreed on is not this one's word.
            let _ = Plans::<T>::clear(u32::MAX, None);
            T::MasterKey::forget_upgrade();
            Self::deposit_event(Event::CircleInOffice {
                people: circle.people.len() as u32,
                needed: circle.needed,
            });
            Holders::<T>::put(circle);
            Ok(())
        }

        /// A holder wants `call` done as root, and agrees to it.
        #[pallet::call_index(2)]
        #[pallet::weight(Pallet::<T>::all_plans_weight())]
        pub fn propose(origin: OriginFor<T>, call: Box<<T as Config>::Call>) -> DispatchResult {
            let (who, circle) = Self::holder(origin)?;
            ensure!(!T::Never::contains(&*call), Error::<T>::Never);
            let call = call
                .encode()
                .try_into()
                .map_err(|_| Error::<T>::CallTooLong)?;
            let now = Self::now();
            let mut mine = 0u32;
            for (id, plan) in Plans::<T>::iter() {
                if plan.until <= now {
                    Plans::<T>::remove(id);
                } else if plan.by == who {
                    mine = mine.saturating_add(1);
                }
            }
            ensure!(mine < PLANS_PER_HOLDER, Error::<T>::TooManyPlans);
            let id = NextPlan::<T>::get();
            NextPlan::<T>::put(id.wrapping_add(1));
            let until = now.saturating_add(T::PlanOpen::get());
            Plans::<T>::insert(
                id,
                Plan {
                    by: who.clone(),
                    call,
                    agreed: BoundedVec::default(),
                    enough_since: None,
                    until,
                    version: Self::version(),
                },
            );
            Self::deposit_event(Event::Proposed {
                plan: id,
                by: who.clone(),
                until,
            });
            Self::add(id, who, &circle)
        }

        /// A holder agrees to a plan. `call_hash` (BLAKE2b-256 of the call)
        /// names what they have read: a node that shows another call under
        /// this number gets no agreement out of it.
        #[pallet::call_index(3)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn agree(origin: OriginFor<T>, plan: u32, call_hash: [u8; 32]) -> DispatchResult {
            let (who, circle) = Self::holder(origin)?;
            let it = Plans::<T>::get(plan).ok_or(Error::<T>::UnknownPlan)?;
            ensure!(
                sp_io::hashing::blake2_256(&it.call) == call_hash,
                Error::<T>::AnotherCall
            );
            Self::add(plan, who, &circle)
        }

        /// A holder no longer agrees. A plan nobody agrees to is gone.
        #[pallet::call_index(4)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn take_back(origin: OriginFor<T>, plan: u32) -> DispatchResult {
            let (who, circle) = Self::holder(origin)?;
            let mut it = Plans::<T>::get(plan).ok_or(Error::<T>::UnknownPlan)?;
            let before = it.agreed.len();
            it.agreed.retain(|a| a != &who);
            ensure!(it.agreed.len() < before, Error::<T>::Already);
            if (it.agreed.len() as u32) < circle.needed {
                it.enough_since = None;
            }
            if it.agreed.is_empty() {
                Plans::<T>::remove(plan);
            } else {
                Plans::<T>::insert(plan, it);
            }
            Self::deposit_event(Event::TakenBack { plan, who });
            Ok(())
        }

        /// A holder has an agreed plan done, once its notice has passed.
        /// `call` is the plan's call again: so its weight is known before.
        #[pallet::call_index(5)]
        #[pallet::weight({
            let info = call.get_dispatch_info();
            (Pallet::<T>::step_weight().saturating_add(info.call_weight), info.class)
        })]
        pub fn run(
            origin: OriginFor<T>,
            plan: u32,
            call: Box<<T as Config>::Call>,
        ) -> DispatchResultWithPostInfo {
            let (_, circle) = Self::holder(origin)?;
            let it = Plans::<T>::get(plan).ok_or(Error::<T>::UnknownPlan)?;
            let now = Self::now();
            ensure!(now < it.until, Error::<T>::Lapsed);
            ensure!(call.encode() == it.call.to_vec(), Error::<T>::AnotherCall);
            ensure!(it.version == Self::version(), Error::<T>::AnotherVersion);
            let since = it.enough_since.ok_or(Error::<T>::NotEnoughAgree)?;
            let all = it.agreed.len() == circle.people.len();
            ensure!(
                all || now >= since.saturating_add(T::Notice::get()),
                Error::<T>::TooEarly
            );
            // Gone before it runs: nothing runs twice.
            Plans::<T>::remove(plan);
            let info = call.get_dispatch_info();
            let result = call.dispatch(RawOrigin::Root.into());
            let spent = extract_actual_weight(&result, &info);
            Self::deposit_event(Event::Ran {
                plan,
                result: result.map(|_| ()).map_err(|e| e.error),
            });
            Ok(Some(Self::step_weight().saturating_add(spent)).into())
        }

        /// Root takes the sudo key away for good. Only with a circle in
        /// office: somebody must be able to decide afterwards.
        #[pallet::call_index(6)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn hand_over(origin: OriginFor<T>) -> DispatchResult {
            ensure_root(origin)?;
            ensure!(Holders::<T>::exists(), Error::<T>::NoCircle);
            ensure!(T::MasterKey::exists(), Error::<T>::NoMasterKey);
            T::MasterKey::retire();
            Self::deposit_event(Event::HandedOver);
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// Whether `who` is a holder, or appointed to be one: the calls of
        /// this pallet are open to them, also without an account of a person.
        #[must_use]
        pub fn is_known(who: &T::AccountId) -> bool {
            Holders::<T>::get().is_some_and(|c| c.people.contains(who))
                || Appointed::<T>::get().is_some_and(|(c, _)| c.people.contains(who))
        }

        fn holder(origin: OriginFor<T>) -> Result<(T::AccountId, Circle<T>), DispatchError> {
            let who = ensure_signed(origin)?;
            let circle = Holders::<T>::get().ok_or(Error::<T>::NotAHolder)?;
            ensure!(circle.people.contains(&who), Error::<T>::NotAHolder);
            Ok((who, circle))
        }

        fn version() -> u32 {
            frame_system::Pallet::<T>::runtime_version().spec_version
        }

        fn now() -> u64 {
            T::Time::now().as_secs()
        }

        fn add(id: u32, who: T::AccountId, circle: &Circle<T>) -> DispatchResult {
            let mut it = Plans::<T>::get(id).ok_or(Error::<T>::UnknownPlan)?;
            let now = Self::now();
            ensure!(now < it.until, Error::<T>::Lapsed);
            ensure!(!it.agreed.contains(&who), Error::<T>::Already);
            it.agreed
                .try_push(who.clone())
                .map_err(|_| Error::<T>::Already)?;
            let count = it.agreed.len() as u32;
            if count >= circle.needed && it.enough_since.is_none() {
                it.enough_since = Some(now);
                // The notice must fit in, however late the last one agreed.
                it.until = it
                    .until
                    .max(now.saturating_add(T::Notice::get().saturating_mul(2)));
            }
            let runs_from = it.enough_since.map(|since| {
                if count as usize == circle.people.len() {
                    now
                } else {
                    since.saturating_add(T::Notice::get())
                }
            });
            Plans::<T>::insert(id, it);
            Self::deposit_event(Event::Agreed {
                plan: id,
                who,
                runs_from,
            });
            Ok(())
        }

        /// One step: the circle, one plan, an event. Rounded up from what
        /// was measured on the runtime (`runtime/src/costs.rs`, ADR 0082).
        fn step_weight() -> Weight {
            Weight::from_parts(200_000_000, 20_000)
                .saturating_add(T::DbWeight::get().reads_writes(4, 4))
        }

        /// A step that looks at every open plan.
        fn all_plans_weight() -> Weight {
            let most = u64::from(T::Most::get().saturating_mul(PLANS_PER_HOLDER));
            Self::step_weight()
                .saturating_add(Weight::from_parts(
                    most.saturating_mul(10_000_000),
                    u64::from(T::MaxCall::get()).saturating_mul(most),
                ))
                .saturating_add(T::DbWeight::get().reads_writes(most, most))
        }
    }
}
