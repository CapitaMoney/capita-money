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
//! The words of the parties are not here, only their hashes ([`Said`]), and
//! for everybody who takes part the keys words are sealed to ([`Desks`];
//! ADR 0196). Who gets them is read from the case: those who sit on it, or
//! the board.
//!
//! Times are counted in shifts of the writers (an hour on the alpha chain).
//! With [`Rules::on`] = false nothing can be opened, and the authority
//! decides everything itself, as before.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

pub mod migrations;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use alloc::vec;
use alloc::vec::Vec;
use capita_ballot::jury::{self, JuryContext, SecretAnswer, MOST_ANSWERS};
use capita_ballot::trustee::{verify_partials, Partial};
use capita_ballot::{Ciphertext, Point};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::dispatch::DispatchResult;
use frame_support::traits::{ConstU32, Get};
use frame_support::weights::Weight;
use frame_support::BoundedVec;
use pallet_capita_writers::{Chance, OnChance};
use scale_info::TypeInfo;

/// A shift of the writers (`pallet-session`).
pub type Shift = u32;

/// Most seats of a jury, and of the board.
pub const MOST_SEATS: u32 = 15;

/// Most accounts that are party to one case.
pub const MOST_PARTIES: u32 = 6;

/// Most words kept with one case: one of each party, and one of a member of
/// the board who opened it.
pub const MOST_WORDS: u32 = MOST_PARTIES + 1;

/// Most places looked at for one free seat: with one member in two unfit,
/// one draw in a million finds nobody.
const TRIES: u32 = 20;

/// Most trustees whose parts of a count are kept: more than a council has.
pub const MOST_TRUSTEES: u32 = 32;

/// Stands in [`Case::votes`] for the answer of a juror: that they answered,
/// not what. What they said lies sealed in [`Sealed::sum`].
pub const ANSWERED: u8 = u8::MAX;

/// What the proofs of one sealed answer, or of one trustee's part of the sum,
/// cost beside the storage: rounded up from what was measured on the runtime
/// (`runtime/src/costs.rs`) for three possible answers, to [`MOST_ANSWERS`].
const SEAL_WEIGHT: Weight = Weight::from_parts(40_000_000_000, 0);

/// Prefix of the bytes a lot is the hash of.
const LOT_DOMAIN: &[u8; 19] = b"capita/deciders/lot";

/// Where somebody who takes part in a case gets sealed words, and what they
/// sign those with that they hand on. Both keys are made on the phone for
/// this alone.
#[derive(
    Encode,
    Decode,
    DecodeWithMemTracking,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Debug,
    TypeInfo,
    MaxEncodedLen,
)]
pub struct Desk {
    /// Words are sealed to it (X25519).
    pub box_key: [u8; 32],
    /// Signs the sealed words (Ed25519), so that hosts take them from nobody
    /// else.
    pub sign_key: [u8; 32],
}

/// What is to be decided.
#[derive(
    Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
)]
pub enum Subject<AccountId> {
    /// The complaint about a sale, by its number on the ledger.
    Sale(u64),
    /// The objection about a work that is held, or the report about one that
    /// is registered, by the number of its case.
    Work(u64),
    /// The stopped move of an account to a new key, by the old account.
    Move(AccountId),
    /// A reported offer, by its hash. The ledger knows no offers: only the
    /// board opens such a case, and says whose offer it is.
    Offer([u8; 32]),
    /// The late objection of whoever was judged about a work without having
    /// been heard, by the number of the case (ADR 0192). Apart from
    /// [`Subject::Work`]: answers about the report say nothing about this.
    Late(u64),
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
    /// The most [`Subjects::look`] and [`Subjects::carry_out`] cost.
    fn weight() -> Weight;
}

/// The verified members, each at one place.
pub trait Members<AccountId> {
    /// How many there are: the places are `0..count`.
    fn count() -> u32;
    /// Who is at `place`, if they may decide now.
    fn at(place: u32) -> Option<AccountId>;
    /// The one name of a person, whatever key they use now: the first key
    /// their account ever had. Parties, seats and answers are noted under
    /// it, so that nobody gets around them with a new key.
    fn person(account: &AccountId) -> AccountId;
    /// Whether the key may speak for its person now: not while the account
    /// is locked or quarrelled about, when somebody else may have the key.
    fn speaks(account: &AccountId) -> bool;
}

/// The trustees who open the sum of a jury's answers, and nothing else: the
/// standing council of the secret ballot (ADR 0035, 0196).
pub trait Trustees<AccountId> {
    /// The hash of the chain's first block: part of every proof.
    fn chain() -> [u8; 32];
    /// The newest council that stands ready, and its election key.
    fn ready() -> Option<(u32, Point)>;
    /// How many of a council are needed; `None`: it opens nothing any more.
    fn needed(council: u32) -> Option<u16>;
    /// The number and the public share of a trustee, unless left out.
    fn trustee(council: u32, who: &AccountId) -> Option<(u16, Point)>;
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
    /// Shifts the trustees have to open the sum of a jury's answers.
    pub count_within: Shift,
    /// Rounds in which silent members are replaced.
    pub redraws: u8,
    /// Secrets that must have been opened in a shift for a lot.
    pub min_secrets: u32,
    /// Most cases a lot is drawn for in one shift.
    pub draws_per_shift: u32,
    /// Most open cases one person has opened; the board has no limit.
    pub open_per_person: u32,
}

impl Rules {
    /// Shifts after which every case is the board's at the latest.
    #[must_use]
    pub fn longest(&self) -> Shift {
        self.answer_within
            .max(1)
            .saturating_add(self.wait_for_lot.max(1))
            .saturating_mul(Shift::from(self.redraws).saturating_add(1))
    }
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
    /// Who sits on it, and whether they have answered ([`ANSWERED`]); or the
    /// members of the board who answered, and what they said.
    pub votes: BoundedVec<(AccountId, Option<u8>), S>,
    /// The shift since which a seat is free: only the chance of a later one
    /// fills it.
    pub free_since: Shift,
    /// The shift something happens in by itself. The board has no deadline:
    /// then the ledger only looks whether there is still something to decide.
    pub due: Shift,
    /// The shift in which the board takes over at the latest.
    pub last: Shift,
    /// Whose open cases it counts among; `None`: the board's.
    pub by: Option<AccountId>,
}

/// The sealed answers of a jury.
#[derive(Encode, Decode, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen)]
pub struct Sealed {
    /// The council whose trustees open the sum.
    pub council: u32,
    /// Its election key: answers are sealed to it.
    pub key: Point,
    /// The sum of the answers so far, one ciphertext per possible answer.
    pub sum: BoundedVec<Ciphertext, ConstU32<{ MOST_ANSWERS as u32 }>>,
}

/// The decision, as soon as no answer still to come can change it: the
/// strictest of `answers` answers that more than half of `seats` go along
/// with. Whoever says 2 also goes along with 1. Half is not enough: then the
/// milder one counts. More than half must have answered, also for the
/// mildest.
#[must_use]
pub fn tally(votes: &[u8], seats: usize, answers: u8) -> Option<u8> {
    if votes.len().saturating_mul(2) <= seats {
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
    use frame_system::pallet_prelude::*;

    /// A case of this ledger.
    pub type CaseOf<T> =
        Case<<T as frame_system::Config>::AccountId, ConstU32<MOST_PARTIES>, ConstU32<MOST_SEATS>>;
    /// A subject of this ledger.
    pub type SubjectOf<T> = Subject<<T as frame_system::Config>::AccountId>;

    /// The form of the stored records; [`crate::migrations`] brings older
    /// ones to it.
    pub const STORAGE_VERSION: StorageVersion = StorageVersion::new(2);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// The values of `deciders.*`.
        type Rules: Get<Rules>;
        /// What can be decided.
        type Subjects: Subjects<Self::AccountId>;
        /// Among whom lots are drawn.
        type Members: Members<Self::AccountId>;
        /// Who opens the sum of a jury's answers.
        type Trustees: Trustees<Self::AccountId>;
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

    /// Cases with a free seat, by the shift since which it is free: the one
    /// that waited longest comes first.
    #[pallet::storage]
    pub type Waiting<T: Config> =
        StorageDoubleMap<_, Twox64Concat, Shift, Blake2_128Concat, SubjectOf<T>, ()>;

    /// How many open cases a person opened.
    #[pallet::storage]
    pub type OpenedBy<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, u32, ValueQuery>;

    /// The open cases by the shift in which something happens by itself.
    #[pallet::storage]
    pub type DueOn<T: Config> =
        StorageDoubleMap<_, Twox64Concat, Shift, Blake2_128Concat, SubjectOf<T>, ()>;

    /// The first shift whose due cases were not all looked at yet.
    #[pallet::storage]
    pub type DueFrom<T: Config> = StorageValue<_, Shift, ValueQuery>;

    /// The case a member ([`Members::person`]) is asked to decide: one at a
    /// time.
    #[pallet::storage]
    pub type Sits<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, SubjectOf<T>>;

    /// The open cases a person ([`Members::person`]) is party to, so that
    /// their phone finds them.
    #[pallet::storage]
    pub type PartyTo<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, T::AccountId, Blake2_128Concat, SubjectOf<T>, ()>;

    /// The desk of a person ([`Members::person`]), from the first time they
    /// took part in a case.
    #[pallet::storage]
    pub type Desks<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, Desk>;

    /// The hashes of what was written about an open case, and by whom: once
    /// each, so that nobody changes their words after others have read them.
    #[pallet::storage]
    pub type Said<T: Config> = StorageMap<
        _,
        Blake2_128Concat,
        SubjectOf<T>,
        BoundedVec<(T::AccountId, [u8; 32]), ConstU32<MOST_WORDS>>,
        ValueQuery,
    >;

    /// What was decided about reported offers, for the hosts.
    #[pallet::storage]
    pub type Offers<T: Config> = StorageMap<_, Twox64Concat, [u8; 32], u8>;

    /// The sealed answers of each jury, from the opening of its case on.
    #[pallet::storage]
    pub type Ballots<T: Config> = StorageMap<_, Blake2_128Concat, SubjectOf<T>, Sealed>;

    /// What trustees have opened of the sum of a jury that has answered.
    #[pallet::storage]
    pub type Opened<T: Config> = StorageDoubleMap<
        _,
        Blake2_128Concat,
        SubjectOf<T>,
        Twox64Concat,
        u16,
        BoundedVec<Partial, ConstU32<{ MOST_ANSWERS as u32 }>>,
    >;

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
        /// Everybody on the jury has answered: the trustees may open the sum.
        ToCount { subject: SubjectOf<T>, council: u32 },
        /// One more side has written about it.
        Heard { subject: SubjectOf<T> },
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
        /// The same person stands on the list twice.
        Twice,
        /// You have as many open cases as one person may have.
        TooManyOpen,
        /// Say whose offer it is.
        NobodysOffer,
        /// The case still waits for a decision.
        StillOpen,
        /// You have said your word on this.
        SaidAlready,
        /// The answer of a jury is given sealed.
        OnlySealed,
        /// A sealed answer that does not hold.
        BadSeal,
        /// Not everybody on the jury has answered.
        NotYet,
        /// You are no trustee of this case's council.
        NotATrustee,
        /// What you opened does not hold.
        WrongCount,
        /// Words that are none.
        NoWords,
        /// The account is locked: its key may be in other hands.
        Locked,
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
            let mut members = members;
            for member in &mut members {
                *member = T::Members::person(member);
            }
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
            let rules = T::Rules::get();
            ensure!(rules.on, Error::<T>::Off);
            let who = Self::speaker(&ensure_signed(origin)?, &subject)?;
            if let Some(case) = Cases::<T>::get(&subject) {
                // The subject was settled and quarrelled about anew.
                ensure!(!Self::still(&subject, &case), Error::<T>::OpenAlready);
                Self::lapsed(&subject, &case);
            }
            let look = Self::look(&subject).ok_or(Error::<T>::NothingToDecide)?;
            let board = Board::<T>::get();
            let of_board = board.contains(&who);
            ensure!(
                of_board || (others.is_empty() && look.parties.contains(&who)),
                Error::<T>::NotYours
            );
            let places = T::Members::count();
            // A jury answers in secret or not at all: without trustees who
            // open the sum the board decides.
            let council = T::Trustees::ready().filter(|_| {
                !look.board_only
                    && places >= rules.jury_from
                    && (2..=MOST_ANSWERS).contains(&look.answers)
            });
            let jury = council.is_some();
            // the board stands behind every jury
            ensure!(!board.is_empty(), Error::<T>::NoDeciders);
            let mut parties = look.parties;
            parties.extend(others.iter().map(T::Members::person));
            ensure!(!parties.is_empty(), Error::<T>::NobodysOffer);
            let by = (!of_board).then(|| who.clone());
            if let Some(who) = &by {
                OpenedBy::<T>::try_mutate(who, |open| {
                    ensure!(*open < rules.open_per_person, Error::<T>::TooManyOpen);
                    *open = open.saturating_add(1);
                    Ok::<(), Error<T>>(())
                })?;
            }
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
                last: now.saturating_add(rules.longest()),
                by,
            };
            if DueFrom::<T>::get() == 0 {
                DueFrom::<T>::put(now);
            }
            DueOn::<T>::insert(case.due, &subject, ());
            for party in &case.parties {
                PartyTo::<T>::insert(party, &subject, ());
            }
            if let Some((council, key)) = council {
                Waiting::<T>::insert(now, &subject, ());
                let sum = BoundedVec::truncate_from(jury::empty(case.answers));
                Ballots::<T>::insert(&subject, Sealed { council, key, sum });
            }
            if file != [0; 32] {
                Said::<T>::insert(&subject, BoundedVec::truncate_from(vec![(who, file)]));
            }
            Cases::<T>::insert(&subject, case);
            Self::deposit_event(Event::Opened { subject, jury });
            Ok(())
        }

        /// Answer a case as a member of the board. Who was drawn answers
        /// sealed ([`Pallet::answer_sealed`]), and here only says `None`:
        /// you would rather not; somebody else is drawn.
        #[pallet::call_index(2)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn answer(
            origin: OriginFor<T>,
            subject: SubjectOf<T>,
            answer: Option<u8>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(T::Members::speaks(&who), Error::<T>::Locked);
            let who = T::Members::person(&who);
            let mut case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(
                answer.is_none_or(|a| a < case.answers),
                Error::<T>::NoSuchAnswer
            );
            let seat = case.votes.iter().position(|(member, _)| *member == who);
            if case.seats == 0 {
                let board = Board::<T>::get();
                ensure!(
                    board.contains(&who) && !case.parties.contains(&who),
                    Error::<T>::NotAsked
                );
                // A member of the board may think again while the case is
                // open; who left the board makes room.
                case.votes
                    .retain(|(member, _)| *member != who && board.contains(member));
                if answer.is_some() {
                    let _ = case.votes.try_push((who, answer));
                }
            } else {
                let seat = seat.ok_or(Error::<T>::NotAsked)?;
                let (_, said) = case.votes.get(seat).ok_or(Error::<T>::NotAsked)?;
                ensure!(said.is_none(), Error::<T>::AnsweredAlready);
                ensure!(answer.is_none(), Error::<T>::OnlySealed);
                case.votes.remove(seat);
                Sits::<T>::remove(&who);
                let now = T::ShiftNow::get();
                Self::seat_free(&subject, &mut case, now);
                let wait = T::Rules::get().wait_for_lot.max(1);
                let due = case.due.max(now.saturating_add(wait)).min(case.last);
                Self::due_in(&subject, &mut case, due);
            }
            Self::finish(subject, case)
        }

        /// Take a case off the ledger whose subject was settled in another
        /// way. Anybody may.
        #[pallet::call_index(3)]
        #[pallet::weight(Pallet::<T>::step_weight())]
        pub fn clear(origin: OriginFor<T>, subject: SubjectOf<T>) -> DispatchResult {
            ensure_signed(origin)?;
            let case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(!Self::still(&subject, &case), Error::<T>::StillOpen);
            Self::lapsed(&subject, &case);
            Ok(())
        }

        /// Put the hash of your words to an open case you are party to, once.
        /// The words go sealed to those who decide.
        #[pallet::call_index(4)]
        #[pallet::weight(T::DbWeight::get().reads_writes(12, 1))]
        pub fn say(origin: OriginFor<T>, subject: SubjectOf<T>, words: [u8; 32]) -> DispatchResult {
            let who = Self::speaker(&ensure_signed(origin)?, &subject)?;
            ensure!(words != [0; 32], Error::<T>::NoWords);
            let case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(case.parties.contains(&who), Error::<T>::NotYours);
            ensure!(Self::still(&subject, &case), Error::<T>::NothingToDecide);
            Said::<T>::try_mutate(&subject, |said| {
                ensure!(
                    !said.iter().any(|(by, _)| *by == who),
                    Error::<T>::SaidAlready
                );
                // one place for each party
                said.try_push((who, words))
                    .map_err(|_| Error::<T>::SaidAlready)
            })?;
            Self::deposit_event(Event::Heard { subject });
            Ok(())
        }

        /// Name the desk sealed words are sent to, or change it: with a new
        /// phone the keys are new ones. With the key of a locked account
        /// nobody turns the words another way; only who quarrels about that
        /// very account, and decides nothing, names one to send their own.
        #[pallet::call_index(5)]
        #[pallet::weight(T::DbWeight::get().reads_writes(12, 1))]
        pub fn set_desk(origin: OriginFor<T>, desk: Desk) -> DispatchResult {
            let key = ensure_signed(origin)?;
            ensure!(T::Rules::get().on, Error::<T>::Off);
            let who = T::Members::person(&key);
            let only_party = || {
                PartyTo::<T>::iter_key_prefix(&who).any(|s| matches!(s, Subject::Move(_)))
                    && !Sits::<T>::contains_key(&who)
                    && !Board::<T>::get().contains(&who)
            };
            ensure!(T::Members::speaks(&key) || only_party(), Error::<T>::Locked);
            Desks::<T>::insert(who, desk);
            Ok(())
        }

        /// Answer a case you were drawn for. Everybody sees that you
        /// answered; what, nobody does: only the sum of all answers is ever
        /// opened ([`Pallet::count`]).
        #[pallet::call_index(6)]
        #[pallet::weight(Pallet::<T>::step_weight().saturating_add(SEAL_WEIGHT))]
        pub fn answer_sealed(
            origin: OriginFor<T>,
            subject: SubjectOf<T>,
            answer: SecretAnswer,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(T::Members::speaks(&who), Error::<T>::Locked);
            let who = T::Members::person(&who);
            let mut case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(case.seats > 0, Error::<T>::NotAsked);
            let seat = case.votes.iter_mut().find(|(member, _)| *member == who);
            let (_, said) = seat.ok_or(Error::<T>::NotAsked)?;
            ensure!(said.is_none(), Error::<T>::AnsweredAlready);
            *said = Some(ANSWERED);
            let mut ballot = Ballots::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            let juror = who.encode();
            let context = JuryContext {
                scope: Self::scope(&subject, &case),
                key: ballot.key,
                answers: case.answers,
                juror: &juror,
            };
            answer.verify(&context).map_err(|_| Error::<T>::BadSeal)?;
            let sum = jury::add(&ballot.sum, &answer).map_err(|_| Error::<T>::BadSeal)?;
            ballot.sum = BoundedVec::truncate_from(sum);
            if Self::all_answered(&case) {
                let within = T::Rules::get().count_within.max(1);
                let due = T::ShiftNow::get().saturating_add(within);
                Self::due_in(&subject, &mut case, due);
                Self::deposit_event(Event::ToCount {
                    subject: subject.clone(),
                    council: ballot.council,
                });
            }
            Ballots::<T>::insert(&subject, ballot);
            Self::finish(subject, case)
        }

        /// A trustee opens their part of the sum of a jury's answers. With
        /// the last part that is needed the case is decided.
        #[pallet::call_index(7)]
        #[pallet::weight(Pallet::<T>::step_weight().saturating_add(SEAL_WEIGHT))]
        pub fn count(
            origin: OriginFor<T>,
            subject: SubjectOf<T>,
            partials: BoundedVec<Partial, ConstU32<{ MOST_ANSWERS as u32 }>>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let case = Cases::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            let ballot = Ballots::<T>::get(&subject).ok_or(Error::<T>::UnknownCase)?;
            ensure!(Self::all_answered(&case), Error::<T>::NotYet);
            let (number, share) =
                T::Trustees::trustee(ballot.council, &who).ok_or(Error::<T>::NotATrustee)?;
            let needed = T::Trustees::needed(ballot.council).ok_or(Error::<T>::NotATrustee)?;
            let scope = Self::scope(&subject, &case);
            verify_partials(&scope, number, &share, &ballot.sum, &partials)
                .map_err(|_| Error::<T>::WrongCount)?;
            Opened::<T>::insert(&subject, number, partials);
            let all: Vec<_> = Opened::<T>::iter_prefix(&subject).collect();
            if all.len() < usize::from(needed) {
                return Ok(());
            }
            if !Self::still(&subject, &case) {
                Self::lapsed(&subject, &case);
                return Ok(());
            }
            let by: Vec<_> = all
                .iter()
                .map(|(n, parts)| (*n, parts.as_slice()))
                .collect();
            let counts = jury::counts(&ballot.sum, &by, needed, case.seats)
                .map_err(|_| Error::<T>::WrongCount)?;
            let votes: Vec<u8> = (0..case.answers)
                .zip(counts)
                .flat_map(|(answer, n)| core::iter::repeat_n(answer, usize::from(n)))
                .collect();
            let seats = usize::from(case.seats);
            let answer = tally(&votes, seats, case.answers).ok_or(Error::<T>::WrongCount)?;
            Self::decided(subject, &case, answer, &votes, seats)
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
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut sitting = 0_usize;
            for (subject, case) in Cases::<T>::iter() {
                if !DueOn::<T>::contains_key(case.due, &subject) {
                    return Err("a case has no time noted");
                }
                for party in &case.parties {
                    if !PartyTo::<T>::contains_key(party, &subject) {
                        return Err("a party does not find its case");
                    }
                }
                let free = case.votes.len() < usize::from(case.seats);
                if free != Waiting::<T>::contains_key(case.free_since, &subject) {
                    return Err("a free seat is noted wrongly");
                }
                if Ballots::<T>::contains_key(&subject) != (case.seats > 0) {
                    return Err("a jury without a place for its answers, or the board with one");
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
            let count = |of: fn(&CaseOf<T>) -> bool| Cases::<T>::iter_values().filter(of).count();
            let opened: u32 = OpenedBy::<T>::iter_values().sum();
            let parties = |case: CaseOf<T>| {
                let all: alloc::collections::BTreeSet<_> =
                    case.parties.iter().map(Encode::encode).collect();
                all.len()
            };
            let party_to: usize = Cases::<T>::iter_values().map(parties).sum();
            if DueOn::<T>::iter_keys().count() != Cases::<T>::iter_keys().count()
                || PartyTo::<T>::iter_keys().count() != party_to
                || Sits::<T>::iter_keys().count() != sitting
                || Waiting::<T>::iter_keys().count()
                    != count(|case| case.votes.len() < usize::from(case.seats))
                || usize::try_from(opened).ok() != Some(count(|case| case.by.is_some()))
            {
                return Err("something points to a case that is gone");
            }
            if Ballots::<T>::iter_keys().any(|subject| !Cases::<T>::contains_key(subject)) {
                return Err("answers are kept about a case that is gone");
            }
            if Opened::<T>::iter_keys().any(|(subject, _)| {
                !Cases::<T>::get(subject).is_some_and(|case| Self::all_answered(&case))
            }) {
                return Err("a sum was opened before everybody had answered");
            }
            if Said::<T>::iter_keys().any(|subject| !Cases::<T>::contains_key(subject)) {
                return Err("words are kept about a case that is gone");
            }
            Ok(())
        }

        /// The case, as part of every proof about its answers.
        pub fn scope(subject: &SubjectOf<T>, case: &CaseOf<T>) -> [u8; 32] {
            jury::scope(&T::Trustees::chain(), &subject.encode(), case.opened)
        }

        /// A jury of which nobody is missing and nobody silent: only now the
        /// sum is opened. Opened twice, before and after one answer, it would
        /// show that answer.
        fn all_answered(case: &CaseOf<T>) -> bool {
            case.seats > 0
                && case.votes.len() >= usize::from(case.seats)
                && case.votes.iter().all(|(_, said)| said.is_some())
        }

        fn seats(rules: &Rules) -> u8 {
            // an odd number: a jury never stands half against half
            let most = u8::try_from(MOST_SEATS).unwrap_or(u8::MAX);
            rules.seats.clamp(1, most) | 1
        }

        /// What one call costs at most: the case, its times, each seat, and
        /// what is carried out. Counted by hand, and more than was measured
        /// on the runtime (`runtime/src/costs.rs`, ADR 0191).
        fn step_weight() -> Weight {
            T::DbWeight::get()
                .reads_writes(58, 52)
                .saturating_add(Weight::from_parts(400_000_000, 0))
                .saturating_add(T::Subjects::weight())
        }

        /// Who speaks with this key about the subject. In a quarrel about the
        /// account itself both keys are heard; else the key of a locked
        /// account says nothing.
        fn speaker(key: &T::AccountId, subject: &SubjectOf<T>) -> Result<T::AccountId, Error<T>> {
            ensure!(
                matches!(subject, Subject::Move(_)) || T::Members::speaks(key),
                Error::<T>::Locked
            );
            Ok(T::Members::person(key))
        }

        /// The subject, with its parties by their one name.
        fn look(subject: &SubjectOf<T>) -> Option<Look<T::AccountId>> {
            let mut look = T::Subjects::look(subject)?;
            for party in &mut look.parties {
                *party = T::Members::person(party);
            }
            Some(look)
        }

        /// Whether the subject still waits for the decision the case was
        /// opened for: a stopped move to another key is another quarrel.
        fn still(subject: &SubjectOf<T>, case: &CaseOf<T>) -> bool {
            Self::look(subject).is_some_and(|look| {
                look.answers == case.answers
                    && look.parties.iter().all(|who| case.parties.contains(who))
            })
        }

        fn lapsed(subject: &SubjectOf<T>, case: &CaseOf<T>) {
            Self::close(subject, case);
            Self::deposit_event(Event::Lapsed {
                subject: subject.clone(),
            });
        }

        /// A seat of the case is free since `now`.
        fn seat_free(subject: &SubjectOf<T>, case: &mut CaseOf<T>, now: Shift) {
            Waiting::<T>::remove(case.free_since, subject);
            case.free_since = now;
            Waiting::<T>::insert(now, subject, ());
        }

        fn due_in(subject: &SubjectOf<T>, case: &mut CaseOf<T>, due: Shift) {
            DueOn::<T>::remove(case.due, subject);
            case.due = due;
            DueOn::<T>::insert(due, subject, ());
        }

        /// Takes a case off the ledger, with everything that points to it.
        fn close(subject: &SubjectOf<T>, case: &CaseOf<T>) {
            Cases::<T>::remove(subject);
            Self::forget_answers(subject);
            Said::<T>::remove(subject);
            for party in &case.parties {
                PartyTo::<T>::remove(party, subject);
            }
            Waiting::<T>::remove(case.free_since, subject);
            DueOn::<T>::remove(case.due, subject);
            Self::free(case);
            if let Some(who) = &case.by {
                OpenedBy::<T>::mutate_exists(who, |open| {
                    *open = open.and_then(|n| n.checked_sub(1)).filter(|n| *n > 0);
                });
            }
        }

        fn forget_answers(subject: &SubjectOf<T>) {
            Ballots::<T>::remove(subject);
            // as many as there are trustees at most
            let _ = Opened::<T>::clear_prefix(subject, MOST_TRUSTEES, None);
        }

        /// The account of a person is gone for good, or has gone to another
        /// phone: whoever has the old one reads nothing with it any more.
        pub fn forget(who: &T::AccountId) {
            Desks::<T>::remove(T::Members::person(who));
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
        pub(crate) fn to_board(
            rules: &Rules,
            now: Shift,
            subject: SubjectOf<T>,
            mut case: CaseOf<T>,
        ) {
            Self::free(&case);
            Self::forget_answers(&subject);
            Waiting::<T>::remove(case.free_since, &subject);
            Self::look_again(rules, now, &subject, &mut case);
            case.seats = 0;
            case.votes = BoundedVec::new();
            Cases::<T>::insert(&subject, case);
            Self::deposit_event(Event::ToBoard { subject });
        }

        /// The board has all the time it needs; but a case whose subject was
        /// settled in another way goes, and the words about it with it.
        pub(crate) fn look_again(
            rules: &Rules,
            now: Shift,
            subject: &SubjectOf<T>,
            case: &mut CaseOf<T>,
        ) {
            Self::due_in(
                subject,
                case,
                now.saturating_add(rules.answer_within.max(1)),
            );
        }

        /// Carries the decision out if there is one; else keeps the case.
        fn finish(subject: SubjectOf<T>, case: CaseOf<T>) -> DispatchResult {
            if !Self::still(&subject, &case) {
                Self::lapsed(&subject, &case);
                return Ok(());
            }
            // who is party to it does not count, nor who left the board
            let board: Vec<_> = Board::<T>::get()
                .into_iter()
                .filter(|member| !case.parties.contains(member))
                .collect();
            let votes: Vec<u8> = case
                .votes
                .iter()
                .filter(|(member, _)| board.contains(member))
                .filter_map(|(_, said)| *said)
                .collect();
            // What a jury says shows when its trustees count.
            let answer = if case.seats > 0 {
                None
            } else {
                tally(&votes, board.len(), case.answers)
            };
            let Some(answer) = answer else {
                Cases::<T>::insert(&subject, case);
                return Ok(());
            };
            Self::decided(subject, &case, answer, &votes, board.len())
        }

        /// Carries the decision out; the case is over.
        fn decided(
            subject: SubjectOf<T>,
            case: &CaseOf<T>,
            answer: u8,
            votes: &[u8],
            seats: usize,
        ) -> DispatchResult {
            // Refused, for example while the ledger catches up after a halt:
            // the answer is not taken, and whoever gave it sends it again.
            T::Subjects::carry_out(&subject, answer, case.file)?;
            Self::close(&subject, case);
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
                jury: case.seats > 0,
            });
            Ok(())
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
            if !Self::still(&subject, &case) {
                Self::lapsed(&subject, &case);
                return;
            }
            if case.seats == 0 {
                Self::look_again(rules, now, &subject, &mut case);
                Cases::<T>::insert(&subject, case);
                return;
            }
            // Also when everybody answered and the trustees opened nothing.
            if Self::all_answered(&case)
                || case.votes.len() < usize::from(case.seats)
                || case.round >= rules.redraws
                || now >= case.last
            {
                Self::to_board(rules, now, subject, case);
                return;
            }
            case.round = case.round.saturating_add(1);
            case.votes.retain(|(member, said)| {
                if said.is_none() {
                    Sits::<T>::remove(member);
                }
                said.is_some()
            });
            Self::seat_free(&subject, &mut case, now);
            let due = now.saturating_add(rules.wait_for_lot.max(1)).min(case.last);
            Self::due_in(&subject, &mut case, due);
            Cases::<T>::insert(&subject, case);
        }

        /// Draws members for the free seats of a case.
        fn draw(rules: &Rules, now: Shift, chance: &Chance, since: Shift, subject: SubjectOf<T>) {
            let Some(mut case) = Cases::<T>::get(&subject) else {
                Waiting::<T>::remove(since, &subject);
                return;
            };
            if !Self::still(&subject, &case) {
                Self::lapsed(&subject, &case);
                return;
            }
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
                let member = T::Members::person(&member);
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
                Waiting::<T>::remove(case.free_since, &subject);
                let due = now
                    .saturating_add(rules.answer_within.max(1))
                    .min(case.last);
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
            // Oldest first. No seat waits longer than a case can last: then
            // the board has it.
            let mut left = usize::try_from(rules.draws_per_shift).unwrap_or(0);
            for since in chance.shift.saturating_sub(rules.longest())..chance.shift {
                if left == 0 {
                    break;
                }
                let waiting: Vec<_> = Waiting::<T>::iter_key_prefix(since).take(left).collect();
                left = left.saturating_sub(waiting.len());
                for subject in waiting {
                    Self::draw(&rules, now, chance, since, subject);
                }
            }
        }
    }
}
