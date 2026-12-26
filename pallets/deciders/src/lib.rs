// Capita Money – pallet-capita-deciders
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

//! # pallet-capita-deciders
//!
//! Who decides when two sides do not agree (rules diary 15, 27, 28 and 42,
//! `docs/adr/0191-deciders-and-jury.md`): one engine for complaints about
//! sales, objections about works, reported offers and stopped key moves.
//!
//! - Until [`Rules::jury_from`] verified members a **board** decides, by the
//!   majority of its list. From then on a **jury**: [`Rules::seats`] verified
//!   members, drawn by chance for one case, who are not party to it.
//! - The lot is drawn with the chance of a shift
//!   ([`pallet_capita_writers::Chance`]) that began after the case was
//!   opened. Whoever opens a case cannot know who will decide it, and nobody
//!   who writes blocks can choose.
//! - Who does not answer in time, or declines, makes room for the next one
//!   drawn. After [`Rules::redraws`] rounds, or when no lot can be drawn, the
//!   board takes over, so no case waits for ever.
//! - Answers stand on a scale from the mildest to the strictest, and the
//!   **middle** one counts ([`tally`]): the strictest that more than half of
//!   the seats go along with. With two answers this is the majority.
//! - The pallet knows nothing of sales, works or keys. The runtime says what
//!   may be decided and carries the outcome out ([`Subjects`]).
//!
//! Times are counted in shifts of the writers (an hour on the alpha chain).
//! With [`Rules::on`] = false nothing can be opened, and the authority
//! decides everything itself, as before.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::dispatch::DispatchResult;
use frame_support::traits::Get;
use frame_support::BoundedVec;
use pallet_capita_writers::{Chance, OnChance};
use scale_info::TypeInfo;

/// A shift of the writers (`pallet-session`).
pub type Shift = u32;

/// Most seats of a jury, and of the board.
pub const MOST_SEATS: u32 = 15;

/// Most accounts that are party to one case.
pub const MOST_PARTIES: u32 = 6;

/// Most places looked at for one free seat: with one member in two unfit,
/// one draw in a million finds nobody.
const TRIES: u32 = 20;

/// Prefix of the bytes a lot is the hash of.
const LOT_DOMAIN: &[u8; 19] = b"capita/deciders/lot";

/// What is to be decided.
#[derive(
    Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
)]
pub enum Subject<AccountId> {
    /// The complaint about a sale, by its number on the ledger.
    Sale(u64),
    /// The objection about a work that is held, by the number of its case.
    Work(u64),
    /// The stopped move of an account to a new key, by the old account.
    Move(AccountId),
    /// A reported offer, by its hash. The ledger knows no offers: only the
    /// board opens such a case, and says whose offer it is.
    Offer([u8; 32]),
}

/// What the ledger knows of a subject that waits for a decision.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Look<AccountId> {
    /// Who is party to it: may open the case, and never sits on it.
    pub parties: Vec<AccountId>,
    /// How many answers there are, from 0 = the mildest.
    pub answers: u8,
    /// Whether only the board may decide it, whatever the number of members.
    pub board_only: bool,
}

/// What can be decided, and what follows.
pub trait Subjects<AccountId> {
    /// The subject, while it waits for a decision.
    fn look(subject: &Subject<AccountId>) -> Option<Look<AccountId>>;
    /// Carries the decision out.
    fn carry_out(subject: &Subject<AccountId>, answer: u8, file: [u8; 32]) -> DispatchResult;
}

/// The verified members, each at one place.
pub trait Members<AccountId> {
    /// How many there are: the places are `0..count`.
    fn count() -> u32;
    /// Who is at `place`, if they may decide now.
    fn at(place: u32) -> Option<AccountId>;
}

/// The values of `deciders.*`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Encode, Decode, TypeInfo)]
pub struct Rules {
    /// Whether cases can be opened at all.
    pub on: bool,
    /// Verified members from which a jury decides.
    pub jury_from: u32,
    /// Seats of a jury.
    pub seats: u8,
    /// Shifts a member drawn has to answer.
    pub answer_within: Shift,
    /// Shifts a free seat may wait for a lot before the board takes over.
    pub wait_for_lot: Shift,
    /// Rounds in which silent members are replaced.
    pub redraws: u8,
    /// Secrets that must have been opened in a shift for a lot.
    pub min_secrets: u32,
    /// Most cases a lot is drawn for in one shift.
    pub draws_per_shift: u32,
}

/// A case.
#[derive(Encode, Decode, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen)]
#[scale_info(skip_type_params(P, S))]
pub struct Case<AccountId, P: Get<u32>, S: Get<u32>> {
    /// The shift it was opened in.
    pub opened: Shift,
    /// Verified members then: lots are drawn among these places, so that who
    /// joins later moves no lot.
    pub places: u32,
    /// The hash of what the parties wrote. The words are not on the ledger.
    pub file: [u8; 32],
    /// Who never sits on it.
    pub parties: BoundedVec<AccountId, P>,
    /// How many answers there are.
    pub answers: u8,
    /// Seats of the jury; 0 = the board decides.
    pub seats: u8,
    /// Rounds in which silent members were replaced.
    pub round: u8,
    /// Who sits on it, or the members of the board who answered, and what
    /// they said.
    pub votes: BoundedVec<(AccountId, Option<u8>), S>,
    /// The shift since which a seat is free: only the chance of a later one
    /// fills it.
    pub free_since: Shift,
    /// The shift something happens in by itself.
    pub due: Shift,
}

/// The decision, as soon as no answer still to come can change it: the
/// strictest of `answers` answers that more than half of `seats` go along
/// with. Whoever says 2 also goes along with 1. Half is not enough: then the
/// milder one counts.
#[must_use]
pub fn tally(votes: &[u8], seats: usize, answers: u8) -> Option<u8> {
    if seats == 0 {
        return None;
    }
    let left = seats.saturating_sub(votes.len());
    for answer in (1..answers).rev() {
        let along = votes.iter().filter(|vote| **vote >= answer).count();
        if along.saturating_mul(2) > seats {
            return Some(answer);
        }
        if along.saturating_add(left).saturating_mul(2) > seats {
            return None;
        }
    }
    Some(0)
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_system::pallet_prelude::*;

    /// A case of this ledger.
    pub type CaseOf<T> =
        Case<<T as frame_system::Config>::AccountId, ConstU32<MOST_PARTIES>, ConstU32<MOST_SEATS>>;
    /// A subject of this ledger.
    pub type SubjectOf<T> = Subject<<T as frame_system::Config>::AccountId>;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// The values of `deciders.*`.
        type Rules: Get<Rules>;
        /// What can be decided.
        type Subjects: Subjects<Self::AccountId>;
        /// Among whom lots are drawn.
        type Members: Members<Self::AccountId>;
        /// The shift now.
        type ShiftNow: Get<Shift>;
        /// Who names the board.
        type AuthorityOrigin: EnsureOrigin<Self::RuntimeOrigin>;
    }

    /// The board. While it is empty, the authority decides by itself.
    #[pallet::storage]
    pub type Board<T: Config> =
        StorageValue<_, BoundedVec<T::AccountId, ConstU32<MOST_SEATS>>, ValueQuery>;

    /// The open cases.
    #[pallet::storage]
    pub type Cases<T: Config> = StorageMap<_, Blake2_128Concat, SubjectOf<T>, CaseOf<T>>;

    /// Cases with a free seat: the next lot is drawn for them.
    #[pallet::storage]
    pub type Waiting<T: Config> = StorageMap<_, Blake2_128Concat, SubjectOf<T>, ()>;

    /// The cases by the shift in which something happens by itself.
    #[pallet::storage]
    pub type DueOn<T: Config> =
        StorageDoubleMap<_, Twox64Concat, Shift, Blake2_128Concat, SubjectOf<T>, ()>;

    /// The first shift whose due cases were not all looked at yet.
    #[pallet::storage]
    pub type DueFrom<T: Config> = StorageValue<_, Shift, ValueQuery>;

    /// The case a member is asked to decide: one at a time.
    #[pallet::storage]
    pub type Sits<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, SubjectOf<T>>;

    /// What was decided about reported offers, for the hosts.
    #[pallet::storage]
    pub type Offers<T: Config> = StorageMap<_, Twox64Concat, [u8; 32], u8>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// The authority named the board.
        BoardSet { members: u32 },
        /// A case was opened, for a jury or for the board.
        Opened { subject: SubjectOf<T>, jury: bool },
        /// Members were drawn. They find the case themselves ([`Sits`]).
        Drawn { subject: SubjectOf<T>, members: u32 },
        /// No jury came together: the board decides.
        ToBoard { subject: SubjectOf<T> },
        /// It is decided. No names: `along` of `seats` went along with it.
        Decided {
            subject: SubjectOf<T>,
            answer: u8,
            along: u32,
            seats: u32,
            jury: bool,
        },
        /// The subject was settled in another way: nothing left to decide.
        Lapsed { subject: SubjectOf<T> },
        /// The decision could not be carried out; the case stays open for
        /// the board.
        NotCarriedOut {
            subject: SubjectOf<T>,
            error: DispatchError,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Cases cannot be opened yet.
        Off,
        /// There is nothing to decide here.
        NothingToDecide,
        /// The case is open already.
        OpenAlready,
        /// Only a party or the board opens a case.
        NotYours,
        /// There is no such case.
        UnknownCase,
        /// You are not asked to decide this.
        NotAsked,
        /// You answered already.
        AnsweredAlready,
        /// There is no such answer.
        NoSuchAnswer,
        /// Nobody would decide: the board is empty and there is no jury.
        NoDeciders,
        /// The same account stands on the list twice.
        Twice,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Name the board. Its open cases go on with the new list; what
        /// members said who are no longer on it does not count.
        #[pallet::call_index(0)]
        #[pallet::weight(T::DbWeight::get().reads_writes(1, 2))]
        pub fn set_board(
            origin: OriginFor<T>,
            members: BoundedVec<T::AccountId, ConstU32<MOST_SEATS>>,
        ) -> DispatchResult {
            T::AuthorityOrigin::ensure_origin(origin)?;
            for (at, member) in members.iter().enumerate() {
                ensure!(
                    !members
                        .iter()
                        .skip(at.saturating_add(1))
                        .any(|m| m == member),
                    Error::<T>::Twice
                );
            }
            Self::deposit_event(Event::BoardSet {
                members: u32::try_from(members.len()).unwrap_or(u32::MAX),
            });
            Board::<T>::put(members);
            Ok(())
        }

        /// Open a case: a party to it, or a member of the board. `file`: the
        /// hash of what was written about it. `others`: who else must not
        /// decide; only the board may say so.
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn open(
            origin: OriginFor<T>,
            subject: SubjectOf<T>,
            file: [u8; 32],
            others: BoundedVec<T::AccountId, ConstU32<2>>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let rules = T::Rules::get();
            ensure!(rules.on, Error::<T>::Off);
            ensure!(!Cases::<T>::contains_key(&subject), Error::<T>::OpenAlready);
            let look = T::Subjects::look(&subject).ok_or(Error::<T>::NothingToDecide)?;
            let board = Board::<T>::get();
            let of_board = board.contains(&who);
            ensure!(
                of_board || (others.is_empty() && look.parties.contains(&who)),
                Error::<T>::NotYours
            );
            let places = T::Members::count();
            let jury = !look.board_only && places >= rules.jury_from;
            // the board stands behind every jury
            ensure!(!board.is_empty(), Error::<T>::NoDeciders);
            let mut parties = look.parties;
            parties.extend(others);
            let now = T::ShiftNow::get();
            let case = Case {
                opened: now,
                places,
                file,
                parties: BoundedVec::truncate_from(parties),
                answers: look.answers,
                seats: if jury { Self::seats(&rules) } else { 0 },
                round: 0,
                votes: BoundedVec::new(),
                free_since: now,
                due: now.saturating_add(rules.wait_for_lot.max(1)),
            };
            if DueFrom::<T>::get() == 0 {
                DueFrom::<T>::put(now);
            }
            DueOn::<T>::insert(case.due, &subject, ());
            if jury {
                Waiting::<T>::insert(&subject, ());
            }
            Cases::<T>::insert(&subject, case);
            Self::deposit_event(Event::Opened { subject, jury });
            Ok(())
        }

        /// Answer a case you were drawn for, or as a member of the board.
        /// `None`: you would rather not; somebody else is drawn.
        #[pallet::call_index(2)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn answer(
            origin: OriginFor<T>,
            subject: SubjectOf<T>,
            answer: Option<u8>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(
                answer.is_none_or(|a| a < case.answers),
                Error::<T>::NoSuchAnswer
            );
            let seat = case.votes.iter().position(|(member, _)| *member == who);
            if case.seats == 0 {
                ensure!(
                    Board::<T>::get().contains(&who) && !case.parties.contains(&who),
                    Error::<T>::NotAsked
                );
                // a member of the board may think again while the case is open
                if let Some(seat) = seat {
                    case.votes.remove(seat);
                }
                if answer.is_some() {
                    let _ = case.votes.try_push((who, answer));
                }
            } else {
                let seat = seat.ok_or(Error::<T>::NotAsked)?;
                let (_, said) = case.votes.get_mut(seat).ok_or(Error::<T>::NotAsked)?;
                ensure!(said.is_none(), Error::<T>::AnsweredAlready);
                if answer.is_some() {
                    *said = answer;
                } else {
                    case.votes.remove(seat);
                    case.free_since = T::ShiftNow::get();
                    Sits::<T>::remove(&who);
                    Waiting::<T>::insert(&subject, ());
                    let wait = T::Rules::get().wait_for_lot.max(1);
                    let due = case.due.max(T::ShiftNow::get().saturating_add(wait));
                    Self::due_in(&subject, &mut case, due);
                }
            }
            Self::finish(subject, case);
            Ok(())
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        #[cfg(feature = "try-runtime")]
        fn try_state(_n: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    impl<T: Config> Pallet<T> {
        /// Everything that points to a case, and back.
        #[cfg(any(test, feature = "try-runtime"))]
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut sitting = 0_usize;
            for (subject, case) in Cases::<T>::iter() {
                if !DueOn::<T>::contains_key(case.due, &subject) {
                    return Err("a case has no time noted");
                }
                let free = case.votes.len() < usize::from(case.seats);
                if free != Waiting::<T>::contains_key(&subject) {
                    return Err("a free seat is noted wrongly");
                }
                if case.seats > 0 {
                    for (member, _) in &case.votes {
                        sitting = sitting.saturating_add(1);
                        if Sits::<T>::get(member).as_ref() != Some(&subject) {
                            return Err("a member does not know the case");
                        }
                        if case.parties.contains(member) {
                            return Err("a party sits on its own case");
                        }
                    }
                }
            }
            let cases = Cases::<T>::iter_keys().count();
            if DueOn::<T>::iter_keys().count() != cases
                || Sits::<T>::iter_keys().count() != sitting
                || Waiting::<T>::iter_keys().any(|subject| !Cases::<T>::contains_key(subject))
            {
                return Err("something points to a case that is gone");
            }
            Ok(())
        }

        fn seats(rules: &Rules) -> u8 {
            // an odd number: a jury never stands half against half
            let most = u8::try_from(MOST_SEATS).unwrap_or(u8::MAX);
            rules.seats.clamp(1, most) | 1
        }

        /// What one call costs at most: the case, its times, each seat, and
        /// what is carried out. Counted by hand (ADR 0191).
        fn step_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(45, 45)
                .saturating_add(Weight::from_parts(400_000_000, 0))
        }

        fn due_in(subject: &SubjectOf<T>, case: &mut CaseOf<T>, due: Shift) {
            DueOn::<T>::remove(case.due, subject);
            case.due = due;
            DueOn::<T>::insert(due, subject, ());
        }

        /// Takes a case off the ledger, with everything that points to it.
        fn close(subject: &SubjectOf<T>, case: &CaseOf<T>) {
            Cases::<T>::remove(subject);
            Waiting::<T>::remove(subject);
            DueOn::<T>::remove(case.due, subject);
            Self::free(case);
        }

        /// The members of its jury may be drawn again.
        fn free(case: &CaseOf<T>) {
            if case.seats > 0 {
                for (member, _) in &case.votes {
                    Sits::<T>::remove(member);
                }
            }
        }

        /// The board decides from here on, anew.
        fn to_board(subject: SubjectOf<T>, mut case: CaseOf<T>, wait: Shift) {
            Self::free(&case);
            Waiting::<T>::remove(&subject);
            case.seats = 0;
            case.votes = BoundedVec::new();
            Self::due_in(&subject, &mut case, T::ShiftNow::get().saturating_add(wait));
            Cases::<T>::insert(&subject, case);
            Self::deposit_event(Event::ToBoard { subject });
        }

        /// Carries the decision out if there is one; else keeps the case.
        fn finish(subject: SubjectOf<T>, case: CaseOf<T>) {
            if T::Subjects::look(&subject).is_none() {
                Self::close(&subject, &case);
                Self::deposit_event(Event::Lapsed { subject });
                return;
            }
            let jury = case.seats > 0;
            let (votes, seats): (Vec<u8>, usize) = if jury {
                (
                    case.votes.iter().filter_map(|(_, said)| *said).collect(),
                    usize::from(case.seats),
                )
            } else {
                // who is party to it does not count, nor who left the board
                let board: Vec<_> = Board::<T>::get()
                    .into_iter()
                    .filter(|member| !case.parties.contains(member))
                    .collect();
                let votes = case
                    .votes
                    .iter()
                    .filter(|(member, _)| board.contains(member))
                    .filter_map(|(_, said)| *said)
                    .collect();
                (votes, board.len())
            };
            let Some(answer) = tally(&votes, seats, case.answers) else {
                Cases::<T>::insert(&subject, case);
                return;
            };
            if let Err(error) =
                with_storage_layer(|| T::Subjects::carry_out(&subject, answer, case.file))
            {
                Self::deposit_event(Event::NotCarriedOut {
                    subject: subject.clone(),
                    error,
                });
                Self::to_board(subject, case, T::Rules::get().wait_for_lot.max(1));
                return;
            }
            Self::close(&subject, &case);
            if let Subject::Offer(hash) = &subject {
                Offers::<T>::insert(hash, answer);
            }
            // With the mildest answer: those who wanted nothing stricter.
            let along = votes
                .iter()
                .filter(|vote| {
                    if answer == 0 {
                        **vote == 0
                    } else {
                        **vote >= answer
                    }
                })
                .count();
            Self::deposit_event(Event::Decided {
                subject,
                answer,
                along: u32::try_from(along).unwrap_or(u32::MAX),
                seats: u32::try_from(seats).unwrap_or(u32::MAX),
                jury,
            });
        }

        /// What is due by the shift now, at most `most` cases.
        fn look_at_due(rules: &Rules, now: Shift, most: u32) {
            let mut left = most;
            let mut from = DueFrom::<T>::get();
            if DueOn::<T>::iter_keys().next().is_none() {
                DueFrom::<T>::put(now);
                return;
            }
            while from <= now {
                let subjects: Vec<_> = DueOn::<T>::iter_key_prefix(from)
                    .take(usize::try_from(left).unwrap_or(0))
                    .collect();
                for subject in subjects {
                    left = left.saturating_sub(1);
                    Self::time_up(rules, now, subject, from);
                }
                if left == 0 {
                    break;
                }
                from = from.saturating_add(1);
            }
            DueFrom::<T>::put(from);
        }

        fn time_up(rules: &Rules, now: Shift, subject: SubjectOf<T>, due: Shift) {
            let Some(mut case) = Cases::<T>::get(&subject) else {
                DueOn::<T>::remove(due, &subject);
                return;
            };
            if T::Subjects::look(&subject).is_none() {
                Self::close(&subject, &case);
                Self::deposit_event(Event::Lapsed { subject });
                return;
            }
            let wait = rules.wait_for_lot.max(1);
            if case.seats == 0 {
                // the board has no deadline; look again whether the subject
                // is still open
                Self::due_in(&subject, &mut case, now.saturating_add(wait));
                Cases::<T>::insert(&subject, case);
                return;
            }
            if case.votes.len() < usize::from(case.seats) || case.round >= rules.redraws {
                Self::to_board(subject, case, wait);
                return;
            }
            case.round = case.round.saturating_add(1);
            case.free_since = now;
            case.votes.retain(|(member, said)| {
                if said.is_none() {
                    Sits::<T>::remove(member);
                }
                said.is_some()
            });
            Waiting::<T>::insert(&subject, ());
            Self::due_in(&subject, &mut case, now.saturating_add(wait));
            Cases::<T>::insert(&subject, case);
        }

        /// Draws members for the free seats of a case.
        fn draw(rules: &Rules, now: Shift, chance: &Chance, subject: SubjectOf<T>) {
            let Some(mut case) = Cases::<T>::get(&subject) else {
                Waiting::<T>::remove(&subject);
                return;
            };
            // Of a shift that was running when the seat became free, part of
            // the chance was known: who opened the case, or gave the seat
            // up, could have chosen the moment.
            if case.free_since >= chance.shift || case.places == 0 {
                return;
            }
            let free = usize::from(case.seats).saturating_sub(case.votes.len());
            let tries = TRIES.saturating_mul(u32::try_from(free).unwrap_or(0));
            let mut drawn: u32 = 0;
            for n in 0..tries {
                if case.votes.len() >= usize::from(case.seats) {
                    break;
                }
                let place = lot(chance, &subject, n, case.places);
                let Some(member) = T::Members::at(place) else {
                    continue;
                };
                if case.parties.contains(&member) || Sits::<T>::contains_key(&member) {
                    continue;
                }
                Sits::<T>::insert(&member, &subject);
                if case.votes.try_push((member, None)).is_err() {
                    break;
                }
                drawn = drawn.saturating_add(1);
            }
            if case.votes.len() >= usize::from(case.seats) {
                Waiting::<T>::remove(&subject);
                let due = now.saturating_add(rules.answer_within.max(1));
                Self::due_in(&subject, &mut case, due);
            }
            Cases::<T>::insert(&subject, case);
            if drawn > 0 {
                Self::deposit_event(Event::Drawn {
                    subject,
                    members: drawn,
                });
            }
        }
    }

    /// The place of the `n`th lot for a case.
    fn lot<AccountId: Encode>(
        chance: &Chance,
        subject: &Subject<AccountId>,
        n: u32,
        places: u32,
    ) -> u32 {
        let hash = sp_io::hashing::blake2_128(&(LOT_DOMAIN, chance, subject, n).encode());
        // 128 bits against 32: no place is favoured by more than one part
        // in 2^96
        let lot = u128::from_le_bytes(hash)
            .checked_rem(u128::from(places))
            .unwrap_or(0);
        u32::try_from(lot).unwrap_or(0)
    }

    impl<T: Config> OnChance for Pallet<T> {
        fn on_chance(chance: &Chance) {
            let rules = T::Rules::get();
            let now = chance.shift.saturating_add(1);
            // Open cases go on also after the switch was turned off.
            Self::look_at_due(&rules, now, rules.draws_per_shift.max(1));
            if chance.opened < rules.min_secrets.max(1) {
                return;
            }
            let waiting: Vec<_> = Waiting::<T>::iter_keys()
                .take(usize::try_from(rules.draws_per_shift).unwrap_or(0))
                .collect();
            for subject in waiting {
                Self::draw(&rules, now, chance, subject);
            }
        }
    }
}
