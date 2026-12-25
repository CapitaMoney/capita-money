// Capita Money – pallet-capita-petition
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

//! # pallet-capita-petition
//!
//! The petition door of rule 22 (`docs/adr/0131-petition-door.md`): the one
//! way a rule may come up for a vote.
//!
//! **petition → discussion → research → proposal → vote**
//!
//! 1. **Roll.** At the start of every `roll_every` the census of the secret
//!    ballot is frozen ([`Roll`]). Opening and signing rest on it, so a
//!    person has one voice in it, whatever phone they take up later.
//! 2. **Petition** ([`Pallet::open`], [`Pallet::sign`]): both without
//!    signer, with the ballot's proof of membership. The chain sees that
//!    *somebody* of the roll opened or signed, and that nobody did twice;
//!    never who. Petitions on one topic collect side by side for `collect`;
//!    then the one with the most signatures goes on, if it has enough.
//! 3. **Discussion**: nothing happens on the chain for `discussion`.
//! 4. **Research** ([`Pallet::report`]): the authority says whether the
//!    change is lawful and whether research supports it. The report is
//!    public for a time of its own.
//! 5. **Proposal** ([`Pallet::propose`]): the exact words of the vote.
//! 6. **Vote**: a secret poll of all members, opened by the chain.
//!
//! The end of it is a public record. **No petition changes a rule**: in the
//! alpha the owner decides (rule 22), and whether they followed the vote is
//! there for all to see.
//!
//! What a rule of its own needs comes from the rules file ([`Rules`]);
//! switched off (`petition.on`) the pallet does nothing at all.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;
use capita_ballot::{Field32, MembershipPublic};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::weights::Weight;
use scale_info::TypeInfo;
use sp_runtime::{DispatchError, DispatchResult};

/// Longest name of a topic, in bytes.
pub const MAX_TOPIC: u32 = 64;
/// Petitions of a topic whose place is kept while they collect.
pub const LEADERS: u32 = 5;
/// Petitions a block takes a step further.
pub const STEPS_PER_BLOCK: usize = 4;
/// Steps a petition can take at most.
pub const MAX_STEPS: u32 = 12;
/// When something could not be done yet, it is tried again so much later.
pub const TRY_AGAIN: u64 = 3_600;

/// The rules of `petition.*`. Times in seconds, shares in parts per million.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo)]
pub struct Rules {
    /// Whether the door is there at all.
    pub on: bool,
    /// How often the census is frozen into a roll.
    pub roll_every: u64,
    /// Signatures a petition needs, as a share of the verified members …
    pub share: u32,
    /// … and at least so many.
    pub fewest: u32,
    /// How long the petitions of a topic collect.
    pub collect: u64,
    /// How long after the first one others on the topic may join in.
    pub companions: u64,
    /// How long a topic rests once a petition on it got through.
    pub topic_pause: u64,
    /// Shortest discussion.
    pub discussion: u64,
    /// How long the report on a core rule is public before a proposal.
    pub report: u64,
    /// The same for an ordinary rule.
    pub report_ordinary: u64,
    /// How long the proposal is public before the vote.
    pub proposal: u64,
    /// How long the authority may take for its answer.
    pub answer_max: u64,
    /// How long the vote is open.
    pub vote: u64,
    /// Votes needed, as a share of the verified members …
    pub quorum_share: u32,
    /// … and at least so many. A core rule needs twice as many.
    pub quorum_fewest: u32,
    /// Share of the votes a change of a core rule needs. (An ordinary one:
    /// more yes than no.)
    pub core_majority: u32,
    /// Openings and signatures one block takes.
    pub per_block: u32,
}

/// A part of `whole`, rounded up.
fn part_of(whole: u64, ppm: u32) -> u32 {
    let part = whole.saturating_mul(u64::from(ppm)).div_ceil(1_000_000);
    u32::try_from(part).unwrap_or(u32::MAX)
}

impl Rules {
    /// Signatures needed where `members` are verified.
    #[must_use]
    pub fn needed(&self, members: u64) -> u32 {
        part_of(members, self.share).max(self.fewest)
    }

    /// Votes needed where `members` are verified.
    #[must_use]
    pub fn quorum(&self, members: u64, core: bool) -> u32 {
        let once = part_of(members, self.quorum_share).max(self.quorum_fewest);
        once.saturating_mul(if core { 2 } else { 1 })
    }

    /// Whether so many yes and no carry a change.
    #[must_use]
    pub fn carries(&self, yes: u64, no: u64, core: bool) -> bool {
        if core {
            u128::from(yes).saturating_mul(1_000_000)
                >= u128::from(yes)
                    .saturating_add(u128::from(no))
                    .saturating_mul(u128::from(self.core_majority))
                && yes > 0
        } else {
            yes > no
        }
    }
}

/// The census as it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Census {
    /// Root of the tree.
    pub root: Field32,
    /// Leaves, the emptied ones too.
    pub size: u32,
    /// Its version.
    pub version: u32,
    /// Leaves in force: persons who can sign.
    pub voters: u32,
}

/// How a poll stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    /// When it closes, and until when it can be counted.
    pub closes: u64,
    /// See `closes`.
    pub count_until: u64,
    /// Yes and no, once counted.
    pub counts: Option<(u64, u64)>,
}

/// The secret ballot, as petitions need it.
pub trait Voting {
    /// The hash of the chain's first block.
    fn chain() -> [u8; 32];
    /// The census now.
    fn census() -> Census;
    /// Keeps what a version of the census holds readable until then.
    fn keep(version: u32, until: u64) -> DispatchResult;
    /// Whether a proof of membership holds.
    fn proves(proof: &[u8], public: &MembershipPublic) -> bool;
    /// Opens a secret poll with yes and no; gives its number.
    fn open_poll(
        question: Vec<u8>,
        duration: u64,
        proposal: Vec<u8>,
        basis: Vec<u8>,
    ) -> Result<u32, DispatchError>;
    /// How a poll stands; `None`: there is no such poll.
    fn poll(poll: u32) -> Option<Standing>;
    /// Takes the question of a poll away; everything else about it stays.
    fn blank(poll: u32);
    /// What checking a proof costs.
    fn proof_weight() -> Weight;
    /// What opening a poll costs.
    fn poll_weight() -> Weight;
}

/// What a petition may be about.
pub trait Topics {
    /// Whether the topic is a core rule; `None`: there is no such topic.
    fn core(topic: &[u8]) -> Option<bool>;
}

/// Why an opening or a signature is not let into the pool, as
/// `InvalidTransaction::Custom`.
pub mod refusal {
    /// The door is shut, or not for this petition, topic or roll (any more).
    pub const NOT_OPEN: u8 = 50;
    /// This person opened or signed already.
    pub const TWICE: u8 = 51;
    /// The proof does not hold.
    pub const PROOF: u8 = 52;
    /// Words that are none, or too long.
    pub const WORDS: u8 = 53;
}

/// Where a petition stands. The number of each is part of the public record.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
)]
pub enum Stage {
    /// Members sign. Once its time is over and it did not go on, it had not
    /// enough signatures, or another on the same topic had more.
    Collecting,
    /// It got through: members discuss.
    Discussion,
    /// The authority looks into law and research.
    Research,
    /// The report is public.
    Report,
    /// The authority writes the proposal.
    Writing,
    /// The proposal is public: these words will be voted on.
    Proposal,
    /// The secret poll is open, or being counted.
    Vote {
        /// Its number.
        poll: u32,
    },
    /// The members want the change. The rule changes only when the authority
    /// changes it.
    Accepted,
    /// The members do not want it: nothing changes.
    Rejected,
    /// Too few voted: nothing changes.
    NoQuorum,
    /// The trustees did not count: nothing changes, the topic is free again.
    Uncounted,
    /// Not lawful, or a core rule and research does not support it.
    NotSupported,
    /// The authority did not answer in time: the topic is free again.
    Unanswered,
    /// The authority took it down ([`Pallet::take_down`]).
    TakenDown,
}

/// Why the authority takes a petition's words down.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
)]
pub enum Reason {
    /// The words themselves break the law.
    Law,
    /// The words name or show a private person.
    PrivatePerson,
}

/// The census frozen for a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
pub struct Roll {
    /// Root of the census.
    pub root: Field32,
    /// Leaves of it, the emptied ones too: how far a phone reads.
    pub census_size: u32,
    /// Its version.
    pub census_version: u32,
    /// Persons on it.
    pub voters: u32,
    /// Verified members at that moment: what the needed signatures are
    /// measured by.
    pub members: u64,
    /// From when, in seconds.
    pub from: u64,
    /// Until when petitions can be opened on it.
    pub until: u64,
    /// Until when the ballot keeps its census readable: no petition on it
    /// collects longer.
    pub kept_until: u64,
}

#[frame_support::pallet]
pub mod pallet {
    use super::{
        refusal, Field32, MembershipPublic, Reason, Roll, Rules, Stage, Standing, Topics, Voting,
        LEADERS, MAX_STEPS, MAX_TOPIC, STEPS_PER_BLOCK, TRY_AGAIN,
    };
    use alloc::vec::Vec;
    use capita_ballot::petition;
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;

    /// The form of the stored records.
    pub const STORAGE_VERSION: StorageVersion = StorageVersion::new(1);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    /// What the runtime supplies.
    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// The rules of `petition.*`.
        type Rules: Get<Rules>;
        /// The secret ballot.
        type Voting: Voting;
        /// What a petition may be about.
        type Topics: Topics;
        /// Verified members now.
        type Members: Get<u64>;
        /// The chain's clock.
        type Time: UnixTime;
        /// Whether the chain stands still while an update converts its records
        /// (ADR 0170): then what falls due waits.
        type Paused: Get<bool>;
        /// Who answers petitions: the authority.
        type Authority: EnsureOrigin<Self::RuntimeOrigin>;
        /// Longest title, in bytes (`petition.max_title`).
        #[pallet::constant]
        type MaxTitle: Get<u32>;
        /// Longest text of a petition, a report and a proposal
        /// (`voting.max_text`).
        #[pallet::constant]
        type MaxText: Get<u32>;
        /// Place of an opening or a signature in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
    }

    /// The name of a topic.
    pub type Topic = BoundedVec<u8, ConstU32<MAX_TOPIC>>;
    /// A text.
    pub type TextOf<T> = BoundedVec<u8, <T as Config>::MaxText>;

    /// A petition, without its words.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    pub struct Petition {
        /// What it is about.
        pub topic: Topic,
        /// Whether that is a core rule: by its topic, or because the report
        /// said so.
        pub core: bool,
        /// The roll it rests on.
        pub roll: u32,
        /// Signatures it needs: fixed at the opening.
        pub needed: u32,
        /// Signatures it has.
        pub signatures: u32,
        /// Where it stands.
        pub stage: Stage,
        /// End of the stage, in seconds: its shortest time, or the last day
        /// for the authority's answer. 0: it is over.
        pub until: u64,
        /// When the chain looks at it next.
        pub look: u64,
        /// Votes needed: fixed when the poll opens.
        pub quorum: u32,
        /// Yes and no, once counted.
        pub counts: Option<(u64, u64)>,
        /// Every stage and when it began.
        pub steps: BoundedVec<(Stage, u64), ConstU32<MAX_STEPS>>,
    }

    /// The words of a petition.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct Words<T: Config> {
        /// One line: what should change. The question of the vote.
        pub title: BoundedVec<u8, T::MaxTitle>,
        /// Why.
        pub text: TextOf<T>,
    }

    /// What the authority found.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct Report<T: Config> {
        /// The change is lawful.
        pub lawful: bool,
        /// Research supports it.
        pub supported: bool,
        /// The reasons, in short.
        pub text: TextOf<T>,
        /// Where the research lies: a link or the hash of a content package.
        pub basis: TextOf<T>,
    }

    /// Petitions of one topic that collect side by side.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    pub struct Round {
        /// When the first one was opened.
        pub from: u64,
        /// When all of them stop collecting.
        pub until: u64,
        /// How many there are, without those taken down.
        pub open: u32,
        /// Those that have as many signatures as they need, the most first; of two with as
        /// many, the one that had them first.
        pub leaders: BoundedVec<(u32, u32), ConstU32<LEADERS>>,
    }

    /// How a topic stands.
    #[derive(Clone, Debug, Default, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    pub struct TopicState {
        /// The petitions that collect now.
        pub round: Option<Round>,
        /// The petition that got through and is not over yet.
        pub running: Option<u32>,
        /// Until then no new petition, in seconds.
        pub rests_until: u64,
    }

    /// What falls due.
    #[derive(
        Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
    )]
    pub enum Due {
        /// The petitions of a topic stop collecting.
        Round(Topic),
        /// A petition's stage is over.
        Step(u32),
    }

    /// The number of the next roll.
    #[pallet::storage]
    pub type NextRoll<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The rolls; the last one is the one of now.
    #[pallet::storage]
    pub type Rolls<T: Config> = StorageMap<_, Twox64Concat, u32, Roll>;

    /// The number of the next petition.
    #[pallet::storage]
    pub type NextPetition<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The petitions: kept for good.
    #[pallet::storage]
    pub type Petitions<T: Config> = StorageMap<_, Twox64Concat, u32, Petition>;

    /// Their words.
    #[pallet::storage]
    pub type WordsOf<T: Config> = StorageMap<_, Twox64Concat, u32, Words<T>>;

    /// Why the words of a petition are gone.
    #[pallet::storage]
    pub type Removed<T: Config> = StorageMap<_, Twox64Concat, u32, (Reason, u64)>;

    /// The authority's reports.
    #[pallet::storage]
    pub type Reports<T: Config> = StorageMap<_, Twox64Concat, u32, Report<T>>;

    /// The words that are voted on.
    #[pallet::storage]
    pub type Proposals<T: Config> = StorageMap<_, Twox64Concat, u32, TextOf<T>>;

    /// The topics somebody ever opened a petition on.
    #[pallet::storage]
    pub type TopicStates<T: Config> =
        StorageMap<_, Blake2_128Concat, Topic, TopicState, ValueQuery>;

    /// Tags of the persons who opened a petition on a roll.
    #[pallet::storage]
    pub type Openers<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Blake2_128Concat, Field32, ()>;

    /// Tags of the persons who signed a petition.
    #[pallet::storage]
    pub type Signers<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Blake2_128Concat, Field32, ()>;

    /// What falls due, and when. The time is stored with its highest byte
    /// first and as it is, so that the earliest comes first.
    #[pallet::storage]
    pub type Dues<T: Config> = StorageDoubleMap<_, Identity, [u8; 8], Blake2_128Concat, Due, ()>;

    /// Openings and signatures in the block of that number.
    #[pallet::storage]
    pub type InBlock<T: Config> = StorageValue<_, (BlockNumberFor<T>, u32), ValueQuery>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// The census was frozen into a roll.
        RollMade {
            /// Its number.
            roll: u32,
        },
        /// Somebody opened a petition.
        Opened {
            /// Its number.
            petition: u32,
        },
        /// Somebody signed.
        Signed {
            /// The petition.
            petition: u32,
            /// Signatures now.
            signatures: u32,
        },
        /// A petition stands somewhere else.
        Moved {
            /// The petition.
            petition: u32,
            /// Where.
            stage: Stage,
        },
        /// The words of a petition were taken down.
        WordsRemoved {
            /// The petition.
            petition: u32,
            /// Why.
            reason: Reason,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The petition door is shut (`petition.on`).
        Shut,
        /// Not the roll of now, or it has ended.
        Roll,
        /// There is no such topic.
        UnknownTopic,
        /// A petition on this topic is on its way, or the round is too old
        /// to join.
        TopicBusy,
        /// The topic rests: a petition on it got through not long ago.
        TopicRests,
        /// No words, too many, or bytes that are none.
        Words,
        /// This person opened a petition on this roll already.
        OpenedAlready,
        /// This person signed already.
        SignedAlready,
        /// The proof of membership does not hold.
        Proof,
        /// There is no such petition.
        UnknownPetition,
        /// The petition is not at this stage.
        WrongStage,
        /// The block has taken its signatures.
        BlockFull,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(_n: BlockNumberFor<T>) -> Weight {
            if T::Paused::get() {
                return T::DbWeight::get().reads(2);
            }
            let look = T::DbWeight::get().reads(1);
            let rules = T::Rules::get();
            if !rules.on {
                return look.saturating_add(Self::end_roll());
            }
            let now = Self::now();
            look.saturating_add(Self::make_roll(&rules, now))
                .saturating_add(Self::what_falls_due(&rules, now))
        }

        #[cfg(feature = "try-runtime")]
        fn try_state(_: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Opens a petition: no signer, no account. `nullifier` is the tag of
        /// a person on the roll for openings; the proof is bound to every
        /// word. It has no signature yet: whoever opens it signs like
        /// everybody. (Weight: the proof is checked before the block takes
        /// the call, and once more in it.)
        #[pallet::call_index(0)]
        #[pallet::weight(T::Voting::proof_weight()
            .saturating_mul(2)
            .saturating_add(T::DbWeight::get().reads_writes(8, 8)))]
        pub fn open(
            origin: OriginFor<T>,
            roll: u32,
            topic: Topic,
            title: Vec<u8>,
            text: Vec<u8>,
            nullifier: Field32,
            proof: Vec<u8>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            let rules = T::Rules::get();
            Self::block_has_room(&rules)?;
            let (held, core) =
                Self::check_open(&rules, roll, &topic, &title, &text, &nullifier, &proof)?;
            let words = Words::<T> {
                title: BoundedVec::try_from(title).map_err(|_| Error::<T>::Words)?,
                text: BoundedVec::try_from(text).map_err(|_| Error::<T>::Words)?,
            };
            let now = Self::now();
            let id = NextPetition::<T>::get();
            let until = TopicStates::<T>::mutate(&topic, |state| {
                let round = state.round.get_or_insert_with(|| {
                    let until = now.saturating_add(rules.collect).min(held.kept_until);
                    Dues::<T>::insert(until.to_be_bytes(), Due::Round(topic.clone()), ());
                    Round {
                        from: now,
                        until,
                        open: 0,
                        leaders: BoundedVec::new(),
                    }
                });
                round.open = round.open.saturating_add(1);
                round.until
            });
            Petitions::<T>::insert(
                id,
                Petition {
                    topic,
                    core,
                    roll,
                    needed: rules.needed(held.members),
                    signatures: 0,
                    stage: Stage::Collecting,
                    until,
                    look: until,
                    quorum: 0,
                    counts: None,
                    steps: BoundedVec::truncate_from(alloc::vec![(Stage::Collecting, now)]),
                },
            );
            WordsOf::<T>::insert(id, words);
            Openers::<T>::insert(roll, nullifier, ());
            NextPetition::<T>::put(id.saturating_add(1));
            Self::one_more();
            Self::deposit_event(Event::Opened { petition: id });
            Ok(())
        }

        /// Signs a petition: no signer, no account; one per person.
        #[pallet::call_index(1)]
        #[pallet::weight(T::Voting::proof_weight()
            .saturating_mul(2)
            .saturating_add(T::DbWeight::get().reads_writes(6, 4)))]
        pub fn sign(
            origin: OriginFor<T>,
            petition: u32,
            nullifier: Field32,
            proof: Vec<u8>,
        ) -> DispatchResult {
            ensure_none(origin)?;
            let rules = T::Rules::get();
            Self::block_has_room(&rules)?;
            let mut p = Self::check_sign(&rules, petition, &nullifier, &proof)?;
            Signers::<T>::insert(petition, nullifier, ());
            p.signatures = p.signatures.saturating_add(1);
            let signatures = p.signatures;
            if signatures >= p.needed {
                TopicStates::<T>::mutate(&p.topic, |state| {
                    if let Some(round) = &mut state.round {
                        Self::place(&mut round.leaders, petition, signatures);
                    }
                });
            }
            Petitions::<T>::insert(petition, p);
            Self::one_more();
            Self::deposit_event(Event::Signed {
                petition,
                signatures,
            });
            Ok(())
        }

        /// The authority's report: is the change lawful, does research
        /// support it, and where is that research. A change that is not
        /// lawful ends here; so does one of a core rule that research does
        /// not support (the hurdles of core rules). `core`: the change
        /// touches a core rule, whatever topic was chosen for it; that
        /// raises the hurdles, and nothing lowers them.
        #[pallet::call_index(2)]
        #[pallet::weight(T::DbWeight::get().reads_writes(4, 6))]
        pub fn report(
            origin: OriginFor<T>,
            petition: u32,
            lawful: bool,
            supported: bool,
            core: bool,
            text: Vec<u8>,
            basis: Vec<u8>,
        ) -> DispatchResult {
            T::Authority::ensure_origin(origin)?;
            let mut p = Petitions::<T>::get(petition).ok_or(Error::<T>::UnknownPetition)?;
            ensure!(p.stage == Stage::Research, Error::<T>::WrongStage);
            let report = Report::<T> {
                lawful,
                supported,
                text: Self::text(text)?,
                basis: Self::text(basis)?,
            };
            Reports::<T>::insert(petition, report);
            p.core |= core;
            if lawful && (supported || !p.core) {
                let rules = T::Rules::get();
                let shown = if p.core {
                    rules.report
                } else {
                    rules.report_ordinary
                };
                Self::go_on(petition, &mut p, Stage::Report, shown);
            } else {
                Self::over(petition, &mut p, Stage::NotSupported, false);
            }
            Petitions::<T>::insert(petition, p);
            Ok(())
        }

        /// The authority's proposal: the exact words of the vote. The
        /// petition's own words stay beside them.
        #[pallet::call_index(3)]
        #[pallet::weight(T::DbWeight::get().reads_writes(3, 5))]
        pub fn propose(origin: OriginFor<T>, petition: u32, text: Vec<u8>) -> DispatchResult {
            T::Authority::ensure_origin(origin)?;
            let mut p = Petitions::<T>::get(petition).ok_or(Error::<T>::UnknownPetition)?;
            ensure!(p.stage == Stage::Writing, Error::<T>::WrongStage);
            Proposals::<T>::insert(petition, Self::text(text)?);
            Self::go_on(petition, &mut p, Stage::Proposal, T::Rules::get().proposal);
            Petitions::<T>::insert(petition, p);
            Ok(())
        }

        /// Takes the words of a petition out of the chain's records: whoever
        /// opened it did so without a name, and words that break the law or
        /// expose somebody must not stay, nor in the question of its poll. That it was done, when and why
        /// stays public. A petition not yet voted on ends with it, and its
        /// topic is free again. (Old blocks keep what they held.)
        #[pallet::call_index(4)]
        #[pallet::weight(T::DbWeight::get().reads_writes(6, 8))]
        pub fn take_down(origin: OriginFor<T>, petition: u32, reason: Reason) -> DispatchResult {
            T::Authority::ensure_origin(origin)?;
            let mut p = Petitions::<T>::get(petition).ok_or(Error::<T>::UnknownPetition)?;
            ensure!(WordsOf::<T>::contains_key(petition), Error::<T>::WrongStage);
            WordsOf::<T>::remove(petition);
            Removed::<T>::insert(petition, (reason, Self::now()));
            if let Some(poll) = p.steps.iter().find_map(|(stage, _)| match stage {
                Stage::Vote { poll } => Some(*poll),
                _ => None,
            }) {
                T::Voting::blank(poll);
            }
            Self::deposit_event(Event::WordsRemoved { petition, reason });
            match p.stage {
                Stage::Collecting => {
                    TopicStates::<T>::mutate(&p.topic, |state| {
                        // One of an earlier round has nothing to do with this one.
                        let Some(round) = state.round.as_mut().filter(|r| r.until == p.until)
                        else {
                            return;
                        };
                        round.leaders.retain(|(id, _)| *id != petition);
                        round.open = round.open.saturating_sub(1);
                        if round.open == 0 {
                            Dues::<T>::remove(
                                round.until.to_be_bytes(),
                                Due::Round(p.topic.clone()),
                            );
                            state.round = None;
                        }
                    });
                    Self::note(petition, &mut p, Stage::TakenDown, 0);
                }
                Stage::Discussion
                | Stage::Research
                | Stage::Report
                | Stage::Writing
                | Stage::Proposal => Self::over(petition, &mut p, Stage::TakenDown, true),
                _ => return Ok(()),
            }
            Petitions::<T>::insert(petition, p);
            Ok(())
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        fn validate_unsigned(_source: TransactionSource, call: &Self::Call) -> TransactionValidity {
            let provides = Self::check_call(call).map_err(Self::refusal)?;
            ValidTransaction::with_tag_prefix("CapitaPetition")
                .priority(T::UnsignedPriority::get())
                .and_provides(provides)
                .longevity(64)
                .propagate(true)
                .build()
        }

        fn pre_dispatch(call: &Self::Call) -> Result<(), TransactionValidityError> {
            if Self::block_has_room(&T::Rules::get()).is_err() {
                return Err(InvalidTransaction::ExhaustsResources.into());
            }
            Self::check_call(call)
                .map(|_| ())
                .map_err(|e| Self::refusal(e).into())
        }
    }

    impl<T: Config> Pallet<T> {
        /// The chain's clock, in seconds.
        pub fn now() -> u64 {
            T::Time::now().as_secs()
        }

        /// The roll of now, with its number.
        pub fn roll() -> Option<(u32, Roll)> {
            let id = NextRoll::<T>::get().checked_sub(1)?;
            Rolls::<T>::get(id).map(|roll| (id, roll))
        }

        fn text(bytes: Vec<u8>) -> Result<TextOf<T>, DispatchError> {
            ensure!(Self::readable(&bytes), Error::<T>::Words);
            BoundedVec::try_from(bytes).map_err(|_| Error::<T>::Words.into())
        }

        /// Words, and not only blanks.
        fn readable(bytes: &[u8]) -> bool {
            core::str::from_utf8(bytes).is_ok_and(|s| !s.trim().is_empty())
        }

        /// What an opening or a signature takes for itself in the pool; an
        /// error if the chain would refuse it.
        fn check_call(call: &Call<T>) -> Result<(u8, u32, Field32), Error<T>> {
            let rules = T::Rules::get();
            match call {
                Call::open {
                    roll,
                    topic,
                    title,
                    text,
                    nullifier,
                    proof,
                } => Self::check_open(&rules, *roll, topic, title, text, nullifier, proof)
                    .map(|_| (0, *roll, *nullifier)),
                Call::sign {
                    petition,
                    nullifier,
                    proof,
                } => Self::check_sign(&rules, *petition, nullifier, proof)
                    .map(|_| (1, *petition, *nullifier)),
                _ => Err(Error::<T>::WrongStage),
            }
        }

        fn refusal(e: Error<T>) -> InvalidTransaction {
            InvalidTransaction::Custom(match e {
                Error::OpenedAlready | Error::SignedAlready => refusal::TWICE,
                Error::Proof => refusal::PROOF,
                Error::Words => refusal::WORDS,
                _ => refusal::NOT_OPEN,
            })
        }

        /// Whether this opening would be taken: gives the roll, and whether the topic is a core rule. The proof comes last,
        /// it costs the most.
        fn check_open(
            rules: &Rules,
            roll: u32,
            topic: &Topic,
            title: &[u8],
            text: &[u8],
            nullifier: &Field32,
            proof: &[u8],
        ) -> Result<(Roll, bool), Error<T>> {
            ensure!(rules.on, Error::<T>::Shut);
            let now = Self::now();
            let (id, held) = Self::roll().ok_or(Error::<T>::Roll)?;
            ensure!(id == roll && now < held.until, Error::<T>::Roll);
            let core = T::Topics::core(topic).ok_or(Error::<T>::UnknownTopic)?;
            let state = TopicStates::<T>::get(topic);
            ensure!(state.running.is_none(), Error::<T>::TopicBusy);
            ensure!(now >= state.rests_until, Error::<T>::TopicRests);
            if let Some(round) = state.round {
                ensure!(
                    now < round.from.saturating_add(rules.companions)
                        && now < round.until
                        && round.until <= held.kept_until,
                    Error::<T>::TopicBusy
                );
            }
            ensure!(
                u32::try_from(title.len()).is_ok_and(|n| n <= T::MaxTitle::get())
                    && u32::try_from(text.len()).is_ok_and(|n| n <= T::MaxText::get())
                    && Self::readable(title)
                    && Self::readable(text),
                Error::<T>::Words
            );
            ensure!(
                !Openers::<T>::contains_key(roll, nullifier),
                Error::<T>::OpenedAlready
            );
            let scope = petition::opening_scope(&T::Voting::chain(), roll);
            let public = MembershipPublic {
                root: held.root,
                nullifier: *nullifier,
                scope,
                digest: petition::opening_digest(&scope, topic, title, text),
            };
            ensure!(T::Voting::proves(proof, &public), Error::<T>::Proof);
            Ok((held, core))
        }

        /// Whether this signature would be taken: gives the petition.
        fn check_sign(
            rules: &Rules,
            petition: u32,
            nullifier: &Field32,
            proof: &[u8],
        ) -> Result<Petition, Error<T>> {
            ensure!(rules.on, Error::<T>::Shut);
            let p = Petitions::<T>::get(petition).ok_or(Error::<T>::UnknownPetition)?;
            ensure!(
                p.stage == Stage::Collecting && Self::now() < p.until,
                Error::<T>::WrongStage
            );
            ensure!(
                !Signers::<T>::contains_key(petition, nullifier),
                Error::<T>::SignedAlready
            );
            let roll = Rolls::<T>::get(p.roll).ok_or(Error::<T>::Roll)?;
            let scope = petition::signing_scope(&T::Voting::chain(), petition);
            let public = MembershipPublic {
                root: roll.root,
                nullifier: *nullifier,
                scope,
                digest: petition::signing_digest(&scope),
            };
            ensure!(T::Voting::proves(proof, &public), Error::<T>::Proof);
            Ok(p)
        }

        fn block_has_room(rules: &Rules) -> Result<(), Error<T>> {
            let (block, count) = InBlock::<T>::get();
            ensure!(
                block != frame_system::Pallet::<T>::block_number() || count < rules.per_block,
                Error::<T>::BlockFull
            );
            Ok(())
        }

        fn one_more() {
            let now = frame_system::Pallet::<T>::block_number();
            InBlock::<T>::mutate(|(block, count)| {
                *count = if *block == now {
                    count.saturating_add(1)
                } else {
                    1
                };
                *block = now;
            });
        }

        /// Puts a petition with one more signature into its place.
        fn place(
            leaders: &mut BoundedVec<(u32, u32), ConstU32<LEADERS>>,
            petition: u32,
            signatures: u32,
        ) {
            leaders.retain(|(id, _)| *id != petition);
            let at = leaders
                .iter()
                .position(|(_, n)| *n < signatures)
                .unwrap_or(leaders.len());
            if leaders.len() == LEADERS as usize {
                if at == leaders.len() {
                    return;
                }
                leaders.pop();
            }
            let _ = leaders.try_insert(at, (petition, signatures));
        }

        /// Writes down where the petition stands now; nothing falls due.
        fn note(id: u32, p: &mut Petition, stage: Stage, until: u64) {
            p.stage = stage;
            p.until = until;
            p.look = until;
            let _ = p.steps.try_push((stage, Self::now()));
            Self::deposit_event(Event::Moved {
                petition: id,
                stage,
            });
        }

        /// The next stage, for `time`.
        fn go_on(id: u32, p: &mut Petition, stage: Stage, time: u64) {
            Dues::<T>::remove(p.look.to_be_bytes(), Due::Step(id));
            Self::note(id, p, stage, Self::now().saturating_add(time));
            Dues::<T>::insert(p.look.to_be_bytes(), Due::Step(id), ());
        }

        /// The end. `free`: the topic does not have to rest.
        fn over(id: u32, p: &mut Petition, stage: Stage, free: bool) {
            Dues::<T>::remove(p.look.to_be_bytes(), Due::Step(id));
            Self::note(id, p, stage, 0);
            TopicStates::<T>::mutate(&p.topic, |state| {
                state.running = None;
                if free {
                    state.rests_until = 0;
                }
            });
        }

        /// Looks at the petition again a little later.
        fn look_later(id: u32, p: &mut Petition, at: u64) {
            Dues::<T>::remove(p.look.to_be_bytes(), Due::Step(id));
            p.look = at;
            Dues::<T>::insert(at.to_be_bytes(), Due::Step(id), ());
        }

        /// Freezes the census when the roll of now has ended. If the ballot
        /// cannot keep one more version, the next block tries again. With
        /// fewer people than a petition needs signatures there is no roll:
        /// nothing could come of it, and a tag would hide nobody.
        fn make_roll(rules: &Rules, now: u64) -> Weight {
            let mut spent = T::DbWeight::get().reads(2);
            if Self::roll().is_some_and(|(_, roll)| now < roll.until) {
                return spent;
            }
            let census = T::Voting::census();
            spent = spent.saturating_add(T::DbWeight::get().reads(7));
            let members = T::Members::get();
            if census.voters < rules.needed(members).max(1) {
                return spent;
            }
            let until = now.saturating_add(rules.roll_every);
            let kept_until = until.saturating_add(rules.collect);
            if T::Voting::keep(census.version, kept_until).is_err() {
                return spent;
            }
            let id = NextRoll::<T>::get();
            Rolls::<T>::insert(
                id,
                Roll {
                    root: census.root,
                    census_size: census.size,
                    census_version: census.version,
                    voters: census.voters,
                    members,
                    from: now,
                    until,
                    kept_until,
                },
            );
            NextRoll::<T>::put(id.saturating_add(1));
            Self::deposit_event(Event::RollMade { roll: id });
            spent.saturating_add(T::DbWeight::get().reads_writes(2, 4))
        }

        /// The door is shut: the roll of now ends, so that phones see it.
        fn end_roll() -> Weight {
            let now = Self::now();
            match Self::roll() {
                Some((id, mut roll)) if now < roll.until => {
                    roll.until = now;
                    Rolls::<T>::insert(id, roll);
                    T::DbWeight::get().reads_writes(3, 1)
                }
                _ => T::DbWeight::get().reads(3),
            }
        }

        fn what_falls_due(rules: &Rules, now: u64) -> Weight {
            let due: Vec<_> = Dues::<T>::iter_keys()
                .take(STEPS_PER_BLOCK)
                .take_while(|(at, _)| u64::from_be_bytes(*at) <= now)
                .collect();
            let mut spent = T::DbWeight::get().reads(1);
            for (at, what) in due {
                Dues::<T>::remove(at, &what);
                spent = spent.saturating_add(T::DbWeight::get().reads_writes(4, 5));
                match what {
                    Due::Round(topic) => {
                        spent = spent.saturating_add(T::DbWeight::get().reads(u64::from(LEADERS)));
                        Self::close_round(rules, topic, now);
                    }
                    Due::Step(id) => {
                        spent = spent.saturating_add(Self::step(rules, id, now));
                    }
                }
            }
            spent
        }

        /// The petitions of a topic stop collecting: the one with the most
        /// signatures, if it has as many as it needs, goes on, and the topic
        /// rests from now on for the others.
        fn close_round(rules: &Rules, topic: Topic, now: u64) {
            let mut state = TopicStates::<T>::get(&topic);
            let Some(round) = state.round.take() else {
                return;
            };
            let first = round.leaders.iter().find_map(|(id, _)| {
                Petitions::<T>::get(id)
                    .filter(|p| p.stage == Stage::Collecting && p.signatures >= p.needed)
                    .map(|p| (*id, p))
            });
            if let Some((id, mut p)) = first {
                state.running = Some(id);
                state.rests_until = now.saturating_add(rules.topic_pause);
                Self::go_on(id, &mut p, Stage::Discussion, rules.discussion);
                Petitions::<T>::insert(id, p);
            }
            TopicStates::<T>::insert(topic, state);
        }

        /// A petition's stage is over.
        fn step(rules: &Rules, id: u32, now: u64) -> Weight {
            let none = Weight::zero();
            let Some(mut p) = Petitions::<T>::get(id) else {
                return none;
            };
            let mut spent = none;
            match p.stage {
                Stage::Discussion => {
                    Self::go_on(id, &mut p, Stage::Research, rules.answer_max);
                }
                Stage::Report => Self::go_on(id, &mut p, Stage::Writing, rules.answer_max),
                Stage::Research | Stage::Writing => {
                    Self::over(id, &mut p, Stage::Unanswered, true);
                }
                Stage::Proposal => {
                    spent = T::Voting::poll_weight();
                    match Self::open_vote(rules, id) {
                        Ok((poll, closes)) => {
                            p.quorum = rules.quorum(T::Members::get(), p.core);
                            Self::go_on(
                                id,
                                &mut p,
                                Stage::Vote { poll },
                                closes.saturating_sub(now),
                            );
                        }
                        // No council is ready, or too many polls are open.
                        Err(_) => {
                            Self::look_later(id, &mut p, now.saturating_add(TRY_AGAIN));
                        }
                    }
                }
                Stage::Vote { poll } => {
                    let standing = T::Voting::poll(poll);
                    match standing {
                        Some(Standing {
                            counts: Some((yes, no)),
                            ..
                        }) => {
                            p.counts = Some((yes, no));
                            let stage = if yes.saturating_add(no) < u64::from(p.quorum) {
                                Stage::NoQuorum
                            } else if rules.carries(yes, no, p.core) {
                                Stage::Accepted
                            } else {
                                Stage::Rejected
                            };
                            Self::over(id, &mut p, stage, false);
                        }
                        Some(s) if now < s.count_until => {
                            let at = now.saturating_add(TRY_AGAIN).min(s.count_until);
                            Self::look_later(id, &mut p, at);
                        }
                        _ => Self::over(id, &mut p, Stage::Uncounted, true),
                    }
                }
                _ => return none,
            }
            Petitions::<T>::insert(id, p);
            spent
        }

        /// Opens the secret poll on a proposal; gives its number and end.
        fn open_vote(rules: &Rules, id: u32) -> Result<(u32, u64), DispatchError> {
            let words = WordsOf::<T>::get(id).ok_or(Error::<T>::UnknownPetition)?;
            let proposal = Proposals::<T>::get(id).ok_or(Error::<T>::UnknownPetition)?;
            let basis = Reports::<T>::get(id).ok_or(Error::<T>::UnknownPetition)?;
            with_storage_layer(|| {
                let poll = T::Voting::open_poll(
                    words.title.into_inner(),
                    rules.vote,
                    proposal.into_inner(),
                    basis.basis.into_inner(),
                )?;
                let closes = T::Voting::poll(poll)
                    .ok_or(Error::<T>::UnknownPetition)?
                    .closes;
                Ok((poll, closes))
            })
        }

        /// What must hold after every block.
        #[cfg(any(test, feature = "try-runtime"))]
        pub fn do_try_state() -> Result<(), &'static str> {
            for (id, p) in Petitions::<T>::iter() {
                let signed = Signers::<T>::iter_key_prefix(id).count();
                ensure!(
                    u32::try_from(signed) == Ok(p.signatures),
                    "a petition counts other signatures than it has"
                );
                let state = TopicStates::<T>::get(&p.topic);
                let looks = Dues::<T>::contains_key(p.look.to_be_bytes(), Due::Step(id));
                let running = matches!(
                    p.stage,
                    Stage::Discussion
                        | Stage::Research
                        | Stage::Report
                        | Stage::Writing
                        | Stage::Proposal
                        | Stage::Vote { .. }
                );
                ensure!(
                    running == (state.running == Some(id)),
                    "a topic does not know the petition on its way"
                );
                ensure!(running == looks, "a petition on its way is never looked at");
                ensure!(
                    p.stage == Stage::TakenDown
                        || WordsOf::<T>::contains_key(id)
                        || Removed::<T>::contains_key(id),
                    "a petition without words, and nobody took them down"
                );
            }
            for (topic, state) in TopicStates::<T>::iter() {
                if let Some(round) = state.round {
                    ensure!(state.running.is_none(), "a topic collects while one runs");
                    ensure!(
                        Dues::<T>::contains_key(round.until.to_be_bytes(), Due::Round(topic)),
                        "a round never ends"
                    );
                    ensure!(
                        round.open > 0
                            && round.leaders.iter().all(|(id, n)| Petitions::<T>::get(id)
                                .is_some_and(
                                    |p| p.signatures == *n && p.stage == Stage::Collecting
                                )),
                        "a round counts other signatures than its petitions"
                    );
                }
            }
            Ok(())
        }
    }
}
