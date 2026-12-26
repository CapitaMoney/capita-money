// Capita Money – pallet-capita-writers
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
//
// The idea of members who go online and offline and of a session manager
// that turns them into the writers of a later session follows Duniter's
// `pallet-authority-members` (AGPL-3.0, https://git.duniter.org/nodes/rust/duniter-v2s);
// the heartbeat follows `pallet-im-online` of the Polkadot SDK. The code
// here is new.

//! # pallet-capita-writers
//!
//! Who writes the blocks (rules diary 31, `docs/adr/0033-layered-node-network.md`).
//!
//! - **Candidates** are verified persons who registered a node with
//!   [`Pallet::join`]: the node's session keys and the proof that the node
//!   holds them, sent from the person's own account. One person, one seat:
//!   a candidate is kept under the person, not under a key.
//! - **Anchors** are a few nodes the authority keeps on a list (the alpha
//!   and beta nodes of rule 31). They write in every shift and carry the
//!   chain when too few persons are online.
//! - Every candidate node sends one **heartbeat** per shift (a transaction
//!   without signer from its offchain worker, signed with its block-writing
//!   key). Absent ones drop out of the choice until they send one again.
//! - Each heartbeat also **seals** a random number of the node and opens
//!   the one of the heartbeat before: together the opened ones are the
//!   [`Chance`] of the shift, with which lots are drawn (ADR 0191).
//! - A **shift** is a session of `pallet-session`. At each change the
//!   runtime asks [`Pallet::plan`] for the writers of the shift after next:
//!   all anchors with keys, plus up to [`Config::PerShift`] online
//!   candidates, taken in turn along a fixed ring on which nobody chooses
//!   their place ([`ring_of`], [`choose`]). Fewer than
//!   [`Config::MinPersons`] online candidates: the anchors alone. No
//!   anchors and too few candidates: the writers stay – never an empty list.
//! - The authority can **blacklist** a person (a node that signed two
//!   blocks or votes for the same place); a blacklisted person cannot join.
//! - **Equivocation reports** do the same without the authority (ADR 0049):
//!   two blocks of one writer for one slot ([`equivocation`], call
//!   [`Pallet::report_block_equivocation`]) or two GRANDPA votes (the GRANDPA
//!   pallet's report) reach `pallet-offences`, which calls this pallet as its
//!   handler: the person is barred, the node's keys are removed – an
//!   anchor's too.
//! - **Stall recovery** (ADR 0049): each block's writer notes the last final
//!   block its node saw ([`Pallet::note_finality`], an inherent). When a
//!   shift ends and most writers of its last [`Config::StallAfter`] blocks
//!   saw no final block for longer than that, the chain notes a stall
//!   ([`Stall`]): GRANDPA then forces the change to the next writers, which
//!   no longer waits for the old writers to finalize it.
//!
//! What the runtime provides: who is a person ([`Persons`]) and the session
//! keys ([`NodeKeys`]), so that the pallet stays free of `pallet-session`.
//!
//! Weights: measured by the benchmarks of every call and of [`Pallet::plan`]
//! (`benchmarking.rs`, `weights.rs`). A change of shift is charged a whole
//! block by `pallet-session`; [`WeightInfo::plan`] tells whether the most
//! candidates fit in it.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
pub mod equivocation;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
pub mod weights;
pub use equivocation::{BlockEquivocationProof, Slot, Stall};
pub use weights::WeightInfo;

use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::Parameter;
use scale_info::TypeInfo;
use sp_runtime::DispatchError;

/// The inherent of the finality reports: the number of the last block the
/// writer's node saw final.
pub const INHERENT_IDENTIFIER: sp_inherents::InherentIdentifier = *b"capfinal";

/// The runtime API of the reports (in a module: the macro writes the bound
/// of `AuthorityId` twice, which clippy flags).
mod api {
    #![allow(clippy::multiple_bound_locations)]
    use super::BlockEquivocationProof;
    use alloc::vec::Vec;

    sp_api::decl_runtime_apis! {
        /// For the node: reports of a writer that wrote two blocks for one slot
        /// (ADR 0049).
        pub trait BlockEquivocationApi<AuthorityId: codec::Codec> {
            /// The proof that `authority` writes in the shift of the block this
            /// is called at, encoded; none if it does not.
            fn generate_block_key_ownership_proof(authority: AuthorityId) -> Option<Vec<u8>>;
            /// Sends the report as a transaction without signer (in the node's
            /// own pool); none if the proof does not decode or the pool refused.
            fn submit_report_block_equivocation_unsigned_extrinsic(
                proof: BlockEquivocationProof<Block::Header, AuthorityId>,
                key_owner_proof: Vec<u8>,
            ) -> Option<()>;
        }
    }
}
pub use api::*;

/// Number of a shift: the session index of `pallet-session`.
pub type ShiftIndex = u32;

/// Place on the ring of candidates.
pub type Ring = [u8; 16];

/// What the runtime knows about persons.
pub trait Persons<AccountId, PersonId> {
    /// The verified person whose account is `who`, if there is one now.
    fn person_of(who: &AccountId) -> Option<PersonId>;
    /// Whether `person` still is a verified person under the account `who`.
    fn is_person(person: &PersonId, who: &AccountId) -> bool;
}

/// What the benchmarks need from the runtime (`benchmarking.rs`).
#[cfg(feature = "runtime-benchmarks")]
pub trait BenchmarkHelper<AccountId, PersonId, Keys> {
    /// Makes the holder of `who` a person, as [`Persons`] tells; answers
    /// the number of the person.
    fn person(who: &AccountId) -> PersonId;
    /// New node keys, held by the node the benchmarks run on (its
    /// keystore), and the proof that they sign for `who`.
    fn node_keys(who: &AccountId) -> (Keys, Vec<u8>);
}

/// The session keys of the nodes, kept by the runtime (`pallet-session`).
pub trait NodeKeys<AccountId, AuthorityId> {
    /// The keys a node holds: one for writing blocks, one for finality.
    type Keys: Parameter;
    /// Registers `keys` for the account `who` once `proof` shows that the
    /// holder of the keys signed `who`; answers the key that signs the
    /// heartbeats. Fails if the proof is wrong or another account holds one
    /// of the keys.
    fn register(
        who: &AccountId,
        keys: Self::Keys,
        proof: &[u8],
    ) -> Result<AuthorityId, DispatchError>;
    /// Removes the keys of `who`, if any.
    fn unregister(who: &AccountId);
    /// Whether keys are registered for `who`.
    fn has_keys(who: &AccountId) -> bool;
}

/// What a candidate node signs once per shift: "the node of `person` is
/// online in `shift`".
#[derive(
    Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
)]
pub struct Heartbeat<PersonId> {
    /// The person whose node sends it.
    pub person: PersonId,
    /// The shift it is sent in.
    pub shift: ShiftIndex,
    /// The secret whose seal the node's heartbeat of the shift before
    /// carried; `None`: there was no such heartbeat.
    pub opens: Option<Secret>,
    /// The seal ([`seal_of`]) of the secret it opens in the next shift.
    pub seals: [u8; 32],
}

/// A random number of a node, for the chance of a shift ([`Chance`]).
pub type Secret = [u8; 32];

/// Prefix of the bytes a seal is the hash of.
pub const SEAL_DOMAIN: &[u8; 19] = b"capita/writers/seal";

/// Prefix of the bytes a secret adds to the chance as the hash of.
pub const CHANCE_DOMAIN: &[u8; 21] = b"capita/writers/chance";

/// The seal of the secret a node sends in `shift` and opens in the next:
/// nobody reads the secret out of it, and nobody opens it with another.
pub fn seal_of<PersonId: Encode>(
    person: &PersonId,
    shift: ShiftIndex,
    secret: &Secret,
) -> [u8; 32] {
    sp_io::hashing::blake2_256(&(SEAL_DOMAIN, person, shift, secret).encode())
}

/// The chance of a shift (ADR 0191): what the secrets opened in it give
/// together. Every secret was sealed in the shift before, when nobody knew
/// another's. One honest node among them is enough that nobody can know the
/// outcome before it opened. What remains to a node that opens late: to keep
/// silent, which gives it one other outcome and counts as absent.
#[derive(Encode, Decode, Clone, Copy, PartialEq, Eq, Debug, Default, TypeInfo, MaxEncodedLen)]
pub struct Chance {
    /// The shift the secrets were opened in.
    pub shift: ShiftIndex,
    /// How many were opened.
    pub opened: u32,
    /// Their hashes, laid over each other (exclusive or): the order in
    /// which a block takes them says nothing.
    pub mix: [u8; 32],
}

impl Chance {
    /// The chance with one more secret opened.
    #[must_use]
    pub fn with<PersonId: Encode>(mut self, person: &PersonId, secret: &Secret) -> Self {
        let hash =
            sp_io::hashing::blake2_256(&(CHANCE_DOMAIN, person, self.shift, secret).encode());
        for (byte, more) in self.mix.iter_mut().zip(hash) {
            *byte ^= more;
        }
        self.opened = self.opened.saturating_add(1);
        self
    }
}

/// Who is told the chance of a shift that ended.
pub trait OnChance {
    /// The shift `chance.shift` is over; no more secrets are opened in it.
    /// Told at every change of shift, also when nobody opened one: what is
    /// drawn with it asks for the least number itself.
    fn on_chance(chance: &Chance);
}

impl OnChance for () {
    fn on_chance(_: &Chance) {}
}

/// Prefix of the bytes a node signs for a heartbeat.
pub const HEARTBEAT_DOMAIN: &[u8; 24] = b"capita/writers/heartbeat";

/// Prefix of the place on the ring.
pub const RING_SALT: &[u8; 14] = b"capita/writers";

/// The bytes a node signs for a heartbeat: a fixed prefix, so that the
/// signature means nothing else to anyone, then the heartbeat.
pub fn heartbeat_payload<PersonId: Encode>(heartbeat: &Heartbeat<PersonId>) -> Vec<u8> {
    (HEARTBEAT_DOMAIN, heartbeat).encode()
}

/// A registered node of a person.
#[derive(Encode, Decode, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen)]
pub struct Candidate<AccountId, AuthorityId> {
    /// The person's account that registered the node.
    pub account: AccountId,
    /// The node's key for writing blocks, which signs the heartbeats.
    pub key: AuthorityId,
    /// The person's place on the ring ([`ring_of`]).
    pub ring: Ring,
    /// The last shift in which the node sent a heartbeat.
    pub last_heartbeat: Option<ShiftIndex>,
}

/// The place of `person` on the ring: a hash of the person's number, which
/// the chain gives in order. Nobody chooses it, and no block writer can
/// move it – a choice seeded by a block hash could be ground by the writer
/// of that block.
pub fn ring_of<PersonId: Encode>(person: &PersonId) -> Ring {
    sp_io::hashing::blake2_128(&(RING_SALT, person).encode())
}

/// The next `count` of `online` (sorted by place on the ring) after the
/// place `cursor`, going round the ring: everybody online serves in turn.
pub fn choose<A: Clone>(
    online: &[(Ring, A)],
    cursor: Option<Ring>,
    count: usize,
) -> Vec<(Ring, A)> {
    let start = match cursor {
        Some(cursor) => online.partition_point(|(ring, _)| *ring <= cursor),
        None => 0,
    };
    online
        .iter()
        .skip(start)
        .chain(online.iter().take(start))
        .take(count)
        .cloned()
        .collect()
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use frame_support::pallet_prelude::*;
    use frame_support::traits::FindAuthor;
    use frame_system::offchain::{CreateBare, SubmitTransaction};
    use frame_system::pallet_prelude::*;
    use sp_runtime::offchain::storage::{StorageRetrievalError, StorageValueRef};
    use sp_runtime::traits::Saturating;
    use sp_runtime::RuntimeAppPublic;
    use sp_session::{GetSessionNumber, GetValidatorCount};
    use sp_staking::offence::OffenceReportSystem;

    /// Blocks an offchain worker waits for its heartbeat to arrive before it
    /// sends it again.
    pub const RESEND_AFTER: u32 = 10;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>> + CreateBare<Call<Self>>
    {
        /// Number of a person (Duniter's identity index).
        type PersonId: Parameter + MaxEncodedLen + Copy + Ord;
        /// Who is a person.
        type Persons: Persons<Self::AccountId, Self::PersonId>;
        /// The key a node writes blocks with; it signs the heartbeats.
        type AuthorityId: Member
            + Parameter
            + RuntimeAppPublic
            + Ord
            + MaybeSerializeDeserialize
            + MaxEncodedLen;
        /// The session keys of the nodes.
        type NodeKeys: NodeKeys<Self::AccountId, Self::AuthorityId>;
        /// Who keeps the anchors and the blacklist.
        ///
        /// Offene Frage: E1 – who governs; root on the test chains.
        type AuthorityOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Candidates who write in one shift, beside the anchors.
        #[pallet::constant]
        type PerShift: Get<u32>;
        /// Online candidates needed before any of them writes; with fewer,
        /// the anchors write alone.
        #[pallet::constant]
        type MinPersons: Get<u32>;
        /// Shifts a heartbeat still counts after the one it was sent in.
        #[pallet::constant]
        type Grace: Get<ShiftIndex>;
        /// Most anchors.
        #[pallet::constant]
        type MaxAnchors: Get<u32>;
        /// Most writers of a shift: at least `PerShift + MaxAnchors`.
        #[pallet::constant]
        type MaxWriters: Get<u32>;
        /// Most candidates.
        #[pallet::constant]
        type MaxCandidates: Get<u32>;
        /// Place of a heartbeat in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
        /// Blocks a heartbeat may wait in the pool.
        #[pallet::constant]
        type HeartbeatLongevity: Get<u64>;
        /// Who wrote the block now (from its digest): the writer whose
        /// finality report it carries.
        type FindAuthor: FindAuthor<Self::AccountId>;
        /// The slot of the block now.
        type SlotNow: Get<Slot>;
        /// The proof that a key wrote in a shift (`pallet-session`
        /// historical).
        type KeyOwnerProof: Parameter + GetSessionNumber + GetValidatorCount;
        /// Checks and hands on reports of two blocks of one writer for one
        /// slot ([`equivocation::EquivocationReportSystem`]).
        type EquivocationReportSystem: OffenceReportSystem<
            Option<Self::AccountId>,
            (
                BlockEquivocationProof<HeaderFor<Self>, Self::AuthorityId>,
                Self::KeyOwnerProof,
            ),
        >;
        /// Where a stall of finality goes (GRANDPA).
        type Stall: Stall<BlockNumberFor<Self>>;
        /// Blocks without a final one after which finality counts as
        /// standing still; only reports of the last as many blocks of a
        /// shift count.
        #[pallet::constant]
        type StallAfter: Get<BlockNumberFor<Self>>;
        /// Blocks after the start of a shift before its writers take over
        /// when finality stood still.
        #[pallet::constant]
        type StallDelay: Get<BlockNumberFor<Self>>;
        /// Shifts whose first slot stays known: as long as reports of them
        /// can be proven (`pallet-session` historical).
        #[pallet::constant]
        type KeepShifts: Get<ShiftIndex>;
        /// Who draws lots with the chance of a shift.
        type OnChance: OnChance;
        /// Weights of the calls and of [`Pallet::plan`], measured by the
        /// benchmarks.
        type WeightInfo: WeightInfo;
        /// Makes persons and node keys for the benchmarks.
        #[cfg(feature = "runtime-benchmarks")]
        type BenchmarkHelper: crate::BenchmarkHelper<
            Self::AccountId,
            Self::PersonId,
            <Self::NodeKeys as NodeKeys<Self::AccountId, Self::AuthorityId>>::Keys,
        >;
    }

    /// The registered nodes of persons, by person.
    #[pallet::storage]
    pub type Candidates<T: Config> = CountedStorageMap<
        _,
        Twox64Concat,
        T::PersonId,
        Candidate<T::AccountId, T::AuthorityId>,
        OptionQuery,
    >;

    /// Whose node writes with a key: for the offchain worker.
    #[pallet::storage]
    pub type KeyOwner<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AuthorityId, T::PersonId, OptionQuery>;

    /// The anchor nodes (rule 31 alpha and beta), kept by the authority.
    #[pallet::storage]
    pub type Anchors<T: Config> =
        StorageValue<_, BoundedVec<T::AccountId, T::MaxAnchors>, ValueQuery>;

    /// Persons who may not write.
    #[pallet::storage]
    pub type Blacklist<T: Config> = StorageMap<_, Twox64Concat, T::PersonId, (), OptionQuery>;

    /// The place on the ring of the last candidate chosen.
    #[pallet::storage]
    pub type Cursor<T: Config> = StorageValue<_, Ring, OptionQuery>;

    /// The shift now running.
    #[pallet::storage]
    pub type CurrentShift<T: Config> = StorageValue<_, ShiftIndex, ValueQuery>;

    /// The writers last planned.
    #[pallet::storage]
    pub type Planned<T: Config> =
        StorageValue<_, BoundedVec<T::AccountId, T::MaxWriters>, ValueQuery>;

    /// The first slot of each shift still provable: which shift a slot of
    /// an equivocation report belongs to – the slot after the block that
    /// started it, whose writer was of the shift before. Shift 0 starts at
    /// slot 0.
    #[pallet::storage]
    pub type ShiftStarts<T: Config> = StorageMap<_, Twox64Concat, ShiftIndex, Slot, OptionQuery>;

    /// The block the shift now started in: its change of writers is the
    /// one a stall can leave unfinished.
    #[pallet::storage]
    pub type ShiftBegan<T: Config> = StorageValue<_, BlockNumberFor<T>, ValueQuery>;

    /// Whether this block carries its finality report already: one per
    /// block.
    #[pallet::storage]
    pub type FinalityNoted<T: Config> = StorageValue<_, bool, ValueQuery>;

    /// The finality reports of the shift now: per writer, the block of its
    /// last report and the last final block its node saw then.
    #[pallet::storage]
    pub type FinalityReports<T: Config> = StorageValue<
        _,
        BoundedVec<(T::AccountId, BlockNumberFor<T>, BlockNumberFor<T>), T::MaxWriters>,
        ValueQuery,
    >;

    /// The seal of a person's last heartbeat and the shift it was sent in.
    /// It is opened in the next shift or never: who registers anew within a
    /// shift cannot seal and open in the same one, after the others opened.
    #[pallet::storage]
    pub type Seals<T: Config> =
        StorageMap<_, Twox64Concat, T::PersonId, (ShiftIndex, [u8; 32]), OptionQuery>;

    /// The secrets opened in the shift now.
    #[pallet::storage]
    pub type ChanceNow<T: Config> = StorageValue<_, Chance, ValueQuery>;

    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// The anchors of the first block. Their keys go in the genesis of
        /// `pallet-session`.
        pub anchors: Vec<T::AccountId>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            let anchors = BoundedVec::<T::AccountId, T::MaxAnchors>::try_from(self.anchors.clone())
                .unwrap_or_else(|_| panic!("more anchors than MaxAnchors"));
            Anchors::<T>::put(anchors);
            ShiftStarts::<T>::insert(0, Slot::from(0));
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A person registered a node.
        Joined { person: T::PersonId },
        /// A person registered new keys for their node.
        KeysChanged { person: T::PersonId },
        /// A person took their node back.
        Left { person: T::PersonId },
        /// A candidate is no longer a verified person, or has no keys, and
        /// was taken off.
        Dropped { person: T::PersonId },
        /// An anchor registered its keys.
        AnchorKeysSet { anchor: T::AccountId },
        /// An anchor took its keys back.
        AnchorLeft { anchor: T::AccountId },
        /// The authority added an anchor.
        AnchorAdded { anchor: T::AccountId },
        /// The authority removed an anchor.
        AnchorRemoved { anchor: T::AccountId },
        /// The authority barred a person from writing.
        Blacklisted { person: T::PersonId },
        /// The authority lifted the bar.
        Unblacklisted { person: T::PersonId },
        /// The writers of `shift` were chosen.
        ShiftPlanned {
            shift: ShiftIndex,
            anchors: u32,
            persons: u32,
        },
        /// A writer signed two blocks or two votes for one place: the
        /// person (if it is one) is barred, the node's keys are removed.
        Equivocated {
            writer: T::AccountId,
            person: Option<T::PersonId>,
        },
        /// Finality stood still in the shift that ended: the writers of the
        /// next shift take over without waiting for it, voting on from block
        /// `from`.
        StallNoted {
            from: BlockNumberFor<T>,
            writers: u32,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The account is no verified person.
        NotAPerson,
        /// The person may not write.
        Blacklisted,
        /// No room for another candidate.
        TooManyCandidates,
        /// The person has no node registered.
        NotACandidate,
        /// No room for another anchor.
        TooManyAnchors,
        /// The account is an anchor already.
        AlreadyAnAnchor,
        /// The account is no anchor.
        NotAnAnchor,
        /// The person is not on the blacklist.
        NotBlacklisted,
        /// The heartbeat is not for now, from nobody known, or wrongly signed.
        BadHeartbeat,
        /// The two headers are not two blocks of the offender for one slot.
        InvalidEquivocationProof,
        /// The key did not write in the shift of that slot.
        InvalidKeyOwnershipProof,
        /// The offence is known already.
        DuplicateOffenceReport,
        /// The block carries a finality report already.
        FinalityNotedTwice,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Register the node whose session keys are `keys`; `proof` = each
        /// key's signature of the sender's account (what the node's
        /// `author_rotateKeysWithOwner` answers). A verified person becomes
        /// a candidate (again: new keys, same seat); an anchor sets its keys.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::join())]
        pub fn join(
            origin: OriginFor<T>,
            keys: <T::NodeKeys as NodeKeys<T::AccountId, T::AuthorityId>>::Keys,
            proof: Vec<u8>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            if Anchors::<T>::get().contains(&who) {
                T::NodeKeys::register(&who, keys, &proof)?;
                Self::deposit_event(Event::AnchorKeysSet { anchor: who });
                return Ok(());
            }
            let person = T::Persons::person_of(&who).ok_or(Error::<T>::NotAPerson)?;
            ensure!(
                !Blacklist::<T>::contains_key(person),
                Error::<T>::Blacklisted
            );
            let old = Candidates::<T>::get(person);
            if old.is_none() {
                ensure!(
                    Candidates::<T>::count() < T::MaxCandidates::get(),
                    Error::<T>::TooManyCandidates
                );
            }
            let key = T::NodeKeys::register(&who, keys, &proof)?;
            if let Some(old) = &old {
                if old.key != key {
                    KeyOwner::<T>::remove(&old.key);
                }
                if old.account != who {
                    T::NodeKeys::unregister(&old.account);
                }
            }
            KeyOwner::<T>::insert(&key, person);
            Candidates::<T>::insert(
                person,
                Candidate {
                    account: who,
                    key,
                    ring: ring_of(&person),
                    // a new node shows first that it runs
                    last_heartbeat: None,
                },
            );
            Self::deposit_event(if old.is_some() {
                Event::KeysChanged { person }
            } else {
                Event::Joined { person }
            });
            Ok(())
        }

        /// Take the node back: the person is no candidate any more, the
        /// keys are removed; an anchor removes its keys.
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::leave())]
        pub fn leave(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            if Anchors::<T>::get().contains(&who) {
                T::NodeKeys::unregister(&who);
                Self::deposit_event(Event::AnchorLeft { anchor: who });
                return Ok(());
            }
            let person = T::Persons::person_of(&who).ok_or(Error::<T>::NotAPerson)?;
            let candidate = Candidates::<T>::get(person).ok_or(Error::<T>::NotACandidate)?;
            Self::remove_candidate(person, &candidate);
            Self::deposit_event(Event::Left { person });
            Ok(())
        }

        /// The node of a candidate is online in this shift. Sent without
        /// signer by the node's offchain worker; `signature` by the node's
        /// block-writing key over [`heartbeat_payload`].
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::heartbeat())]
        pub fn heartbeat(
            origin: OriginFor<T>,
            heartbeat: Heartbeat<T::PersonId>,
            signature: <T::AuthorityId as RuntimeAppPublic>::Signature,
        ) -> DispatchResult {
            ensure_none(origin)?;
            Self::check_heartbeat(&heartbeat, &signature).map_err(|_| Error::<T>::BadHeartbeat)?;
            let Heartbeat {
                person,
                shift,
                opens,
                seals,
            } = heartbeat;
            let due = Self::seal_due(&person, shift).is_some();
            Seals::<T>::insert(person, (shift, seals));
            if let Some(secret) = opens {
                ChanceNow::<T>::mutate(|chance| {
                    chance.shift = shift;
                    *chance = chance.with(&person, &secret);
                });
            }
            // Who keeps back a secret that was due counts as absent: a
            // silence that would steer the chance costs a turn.
            if opens.is_some() || !due {
                Candidates::<T>::mutate(person, |candidate| {
                    if let Some(candidate) = candidate {
                        candidate.last_heartbeat = Some(shift);
                    }
                });
            }
            Ok(())
        }

        /// Add an anchor. It writes from the shift after next once it has
        /// set its keys with [`Pallet::join`].
        #[pallet::call_index(3)]
        #[pallet::weight(T::WeightInfo::add_anchor())]
        pub fn add_anchor(origin: OriginFor<T>, anchor: T::AccountId) -> DispatchResult {
            T::AuthorityOrigin::ensure_origin(origin)?;
            Anchors::<T>::try_mutate(|anchors| {
                ensure!(!anchors.contains(&anchor), Error::<T>::AlreadyAnAnchor);
                anchors
                    .try_push(anchor.clone())
                    .map_err(|_| Error::<T>::TooManyAnchors)
            })?;
            Self::deposit_event(Event::AnchorAdded { anchor });
            Ok(())
        }

        /// Remove an anchor. It writes no more from the shift after next.
        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::remove_anchor())]
        pub fn remove_anchor(origin: OriginFor<T>, anchor: T::AccountId) -> DispatchResult {
            T::AuthorityOrigin::ensure_origin(origin)?;
            Anchors::<T>::try_mutate(|anchors| {
                let before = anchors.len();
                anchors.retain(|a| *a != anchor);
                ensure!(anchors.len() < before, Error::<T>::NotAnAnchor);
                Ok::<(), Error<T>>(())
            })?;
            Self::deposit_event(Event::AnchorRemoved { anchor });
            Ok(())
        }

        /// Bar a person from writing, e.g. after their node signed two
        /// blocks or votes for the same place. Takes their node off.
        ///
        /// Offene Frage: for good (until lifted) or for a time.
        #[pallet::call_index(5)]
        #[pallet::weight(T::WeightInfo::blacklist())]
        pub fn blacklist(origin: OriginFor<T>, person: T::PersonId) -> DispatchResult {
            T::AuthorityOrigin::ensure_origin(origin)?;
            Blacklist::<T>::insert(person, ());
            if let Some(candidate) = Candidates::<T>::get(person) {
                Self::remove_candidate(person, &candidate);
            }
            Self::deposit_event(Event::Blacklisted { person });
            Ok(())
        }

        /// Lift the bar.
        #[pallet::call_index(6)]
        #[pallet::weight(T::WeightInfo::unblacklist())]
        pub fn unblacklist(origin: OriginFor<T>, person: T::PersonId) -> DispatchResult {
            T::AuthorityOrigin::ensure_origin(origin)?;
            ensure!(
                Blacklist::<T>::take(person).is_some(),
                Error::<T>::NotBlacklisted
            );
            Self::deposit_event(Event::Unblacklisted { person });
            Ok(())
        }

        /// Report a writer that wrote two blocks for one slot. Sent without
        /// signer by a node that saw both; `key_owner_proof` shows that the
        /// key wrote in the shift of the slot.
        #[pallet::call_index(7)]
        #[pallet::weight(T::WeightInfo::report_block_equivocation())]
        pub fn report_block_equivocation(
            origin: OriginFor<T>,
            proof: alloc::boxed::Box<BlockEquivocationProof<HeaderFor<T>, T::AuthorityId>>,
            key_owner_proof: T::KeyOwnerProof,
        ) -> DispatchResultWithPostInfo {
            ensure_none(origin)?;
            T::EquivocationReportSystem::process_evidence(None, (*proof, key_owner_proof))?;
            // a valid report is free
            Ok(Pays::No.into())
        }

        /// The last final block the writer's node saw: an inherent of every
        /// block, put in by its writer.
        #[pallet::call_index(8)]
        #[pallet::weight((T::WeightInfo::note_finality(), DispatchClass::Mandatory))]
        pub fn note_finality(origin: OriginFor<T>, finalized: BlockNumberFor<T>) -> DispatchResult {
            ensure_none(origin)?;
            // a mandatory call costs its writer nothing: once per block
            ensure!(!FinalityNoted::<T>::get(), Error::<T>::FinalityNotedTwice);
            FinalityNoted::<T>::put(true);
            let digest = frame_system::Pallet::<T>::digest();
            let pre_runtime = digest
                .logs()
                .iter()
                .filter_map(|item| item.as_pre_runtime());
            let Some(writer) = T::FindAuthor::find_author(pre_runtime) else {
                return Ok(());
            };
            let now = frame_system::Pallet::<T>::block_number();
            // nobody saw a block final that is not written yet
            let finalized = finalized.min(now.saturating_sub(1u32.into()));
            FinalityReports::<T>::mutate(|reports| {
                match reports.iter_mut().find(|(who, _, _)| *who == writer) {
                    Some(report) => *report = (writer, now, finalized),
                    // full: more writers than a shift has – a stranger
                    None => {
                        let _ = reports.try_push((writer, now, finalized));
                    }
                }
            });
            Ok(())
        }
    }

    #[pallet::inherent]
    impl<T: Config> ProvideInherent for Pallet<T> {
        type Call = Call<T>;
        type Error = sp_inherents::MakeFatalError<()>;
        const INHERENT_IDENTIFIER: InherentIdentifier = INHERENT_IDENTIFIER;

        /// From the writer's node: its last final block. A node that gives
        /// none reports nothing; nobody can check another node's view, so
        /// the check is the majority in [`equivocation::stalled`].
        fn create_inherent(data: &InherentData) -> Option<Self::Call> {
            let finalized: BlockNumberFor<T> =
                data.get_data(&INHERENT_IDENTIFIER).ok().flatten()?;
            Some(Call::note_finality { finalized })
        }

        fn is_inherent(call: &Self::Call) -> bool {
            matches!(call, Call::note_finality { .. })
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        fn validate_unsigned(source: TransactionSource, call: &Self::Call) -> TransactionValidity {
            if let Call::report_block_equivocation {
                proof,
                key_owner_proof,
            } = call
            {
                // reports come from the node that saw the blocks, never
                // from the network (as the BABE and GRANDPA reports)
                if !matches!(
                    source,
                    TransactionSource::Local | TransactionSource::InBlock
                ) {
                    return InvalidTransaction::Call.into();
                }
                T::EquivocationReportSystem::check_evidence((
                    (**proof).clone(),
                    key_owner_proof.clone(),
                ))?;
                let longevity =
                    <T::EquivocationReportSystem as OffenceReportSystem<_, _>>::Longevity::get();
                return ValidTransaction::with_tag_prefix("CapitaWritersBlockEquivocation")
                    .priority(TransactionPriority::MAX)
                    .and_provides((proof.offender.clone(), *proof.slot))
                    .longevity(longevity)
                    .propagate(false)
                    .build();
            }
            let Call::heartbeat {
                heartbeat,
                signature,
            } = call
            else {
                return InvalidTransaction::Call.into();
            };
            Self::check_heartbeat(heartbeat, signature)?;
            ValidTransaction::with_tag_prefix("CapitaWritersHeartbeat")
                .priority(T::UnsignedPriority::get())
                .and_provides((heartbeat.person, heartbeat.shift))
                .longevity(T::HeartbeatLongevity::get())
                .propagate(true)
                .build()
        }

        /// In a block: the finality report is an inherent (no check, the
        /// writer put it in); everything else as in the pool.
        fn pre_dispatch(call: &Self::Call) -> Result<(), TransactionValidityError> {
            if matches!(call, Call::note_finality { .. }) {
                return Ok(());
            }
            Self::validate_unsigned(TransactionSource::InBlock, call).map(|_| ())
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(_now: BlockNumberFor<T>) -> Weight {
            // the flag of the finality report, taken off in on_finalize
            T::DbWeight::get().writes(1)
        }

        fn on_finalize(_now: BlockNumberFor<T>) {
            FinalityNoted::<T>::kill();
        }

        fn offchain_worker(now: BlockNumberFor<T>) {
            if sp_io::offchain::is_validator() {
                Self::send_heartbeats(now);
            }
        }

        fn integrity_test() {
            assert!(
                T::PerShift::get().saturating_add(T::MaxAnchors::get()) <= T::MaxWriters::get(),
                "MaxWriters must hold PerShift candidates and MaxAnchors anchors"
            );
            assert!(T::MinPersons::get() >= 1, "MinPersons is at least one");
        }
    }

    impl<T: Config> Pallet<T> {
        /// Whether `heartbeat` is one the chain takes now.
        pub fn check_heartbeat(
            heartbeat: &Heartbeat<T::PersonId>,
            signature: &<T::AuthorityId as RuntimeAppPublic>::Signature,
        ) -> Result<(), InvalidTransaction> {
            let current = CurrentShift::<T>::get();
            if heartbeat.shift < current {
                return Err(InvalidTransaction::Stale);
            }
            if heartbeat.shift > current {
                return Err(InvalidTransaction::Future);
            }
            let candidate =
                Candidates::<T>::get(heartbeat.person).ok_or(InvalidTransaction::BadSigner)?;
            if candidate
                .last_heartbeat
                .is_some_and(|last| last >= heartbeat.shift)
            {
                return Err(InvalidTransaction::Stale);
            }
            if !candidate
                .key
                .verify(&heartbeat_payload(heartbeat), signature)
            {
                return Err(InvalidTransaction::BadProof);
            }
            let sealed = Seals::<T>::get(heartbeat.person);
            // one per shift, also when the last one did not count
            if sealed.is_some_and(|(shift, _)| shift >= heartbeat.shift) {
                return Err(InvalidTransaction::Stale);
            }
            if let Some(secret) = &heartbeat.opens {
                let Some((shift, seal)) = Self::seal_due(&heartbeat.person, heartbeat.shift) else {
                    return Err(InvalidTransaction::BadProof);
                };
                if seal_of(&heartbeat.person, shift, secret) != seal {
                    return Err(InvalidTransaction::BadProof);
                }
            }
            Ok(())
        }

        /// The seal `person` has to open in `shift`: the one of the shift
        /// before. An older one is void.
        pub fn seal_due(person: &T::PersonId, shift: ShiftIndex) -> Option<(ShiftIndex, [u8; 32])> {
            Seals::<T>::get(person)
                .filter(|(sealed, _)| *sealed == shift.saturating_sub(1) && *sealed != shift)
        }

        /// The secret this node seals in `shift`, made once and kept in the
        /// node's own store, so that a heartbeat sent again is the same.
        fn secret_for(person: &T::PersonId, shift: ShiftIndex) -> Option<Secret> {
            let place = Self::secret_place(person, shift);
            let kept = StorageValueRef::persistent(&place).mutate(
                |kept: Result<Option<(ShiftIndex, Secret)>, StorageRetrievalError>| match kept {
                    Ok(Some((of, secret))) if of == shift => Ok::<_, ()>((of, secret)),
                    _ => Ok((shift, sp_io::offchain::random_seed())),
                },
            );
            kept.ok().map(|(_, secret)| secret)
        }

        /// The secret this node sealed in `shift`, if it still has it.
        fn secret_of(person: &T::PersonId, shift: ShiftIndex) -> Option<Secret> {
            StorageValueRef::persistent(&Self::secret_place(person, shift))
                .get::<(ShiftIndex, Secret)>()
                .ok()
                .flatten()
                .filter(|(of, _)| *of == shift)
                .map(|(_, secret)| secret)
        }

        /// Four places in turn: a secret is needed for one shift, and nothing
        /// has to be cleared away.
        fn secret_place(person: &T::PersonId, shift: ShiftIndex) -> Vec<u8> {
            (b"capita/writers/secret", person, shift % 4).encode()
        }

        /// The offchain worker of a node: one heartbeat per shift for each
        /// candidate whose key this node holds; again after
        /// [`RESEND_AFTER`] blocks if it did not arrive.
        pub fn send_heartbeats(now: BlockNumberFor<T>) {
            let shift = CurrentShift::<T>::get();
            for key in T::AuthorityId::all() {
                let Some(person) = KeyOwner::<T>::get(&key) else {
                    continue;
                };
                let Some(candidate) = Candidates::<T>::get(person) else {
                    continue;
                };
                if candidate.key != key
                    || candidate.last_heartbeat == Some(shift)
                    || Seals::<T>::get(person).is_some_and(|(sealed, _)| sealed == shift)
                {
                    continue;
                }
                let local = (b"capita/writers/sent", person).encode();
                let resend = BlockNumberFor::<T>::from(RESEND_AFTER);
                let due = StorageValueRef::persistent(&local).mutate(
                    |last: Result<
                        Option<(ShiftIndex, BlockNumberFor<T>)>,
                        StorageRetrievalError,
                    >| {
                        match last {
                            Ok(Some((sent, at)))
                                if sent == shift && now.saturating_sub(at) < resend =>
                            {
                                Err(())
                            }
                            _ => Ok((shift, now)),
                        }
                    },
                );
                if due.is_err() {
                    continue;
                }
                let Some(secret) = Self::secret_for(&person, shift) else {
                    continue;
                };
                let opens = Self::seal_due(&person, shift).and_then(|(sealed, seal)| {
                    Self::secret_of(&person, sealed)
                        .filter(|secret| seal_of(&person, sealed, secret) == seal)
                });
                let heartbeat = Heartbeat {
                    person,
                    shift,
                    opens,
                    seals: seal_of(&person, shift, &secret),
                };
                let Some(signature) = key.sign(&heartbeat_payload(&heartbeat)) else {
                    continue;
                };
                let call = Call::heartbeat {
                    heartbeat,
                    signature,
                };
                // refused by the pool: tried again after RESEND_AFTER blocks
                let _ = SubmitTransaction::<T, Call<T>>::submit_transaction(T::create_bare(
                    call.into(),
                ));
            }
        }

        /// The writers of shift `next`, for `pallet-session`'s
        /// `SessionManager::new_session`; `None` = the same as now. Called
        /// when shift `next - 1` starts, so the heartbeats of `next - 2` are
        /// the newest. Also takes off candidates who are no persons any more
        /// or whose keys are gone.
        pub fn plan(next: ShiftIndex) -> Option<Vec<T::AccountId>> {
            let ended = next.saturating_sub(2);
            let floor = ended.saturating_sub(T::Grace::get());
            let anchors = Anchors::<T>::get();
            let mut gone = Vec::new();
            let mut online = Vec::new();
            for (person, candidate) in Candidates::<T>::iter() {
                if !T::Persons::is_person(&person, &candidate.account)
                    || !T::NodeKeys::has_keys(&candidate.account)
                {
                    gone.push((person, candidate));
                    continue;
                }
                if anchors.contains(&candidate.account) {
                    continue;
                }
                if candidate.last_heartbeat.is_some_and(|last| last >= floor) {
                    online.push((candidate.ring, candidate.account));
                }
            }
            for (person, candidate) in gone {
                Self::remove_candidate(person, &candidate);
                Self::deposit_event(Event::Dropped { person });
            }
            online.sort();
            let min = usize::try_from(T::MinPersons::get()).unwrap_or(usize::MAX);
            let per_shift = usize::try_from(T::PerShift::get()).unwrap_or(0);
            let persons = if online.len() >= min {
                choose(&online, Cursor::<T>::get(), per_shift)
            } else {
                Vec::new()
            };
            if let Some((ring, _)) = persons.last() {
                Cursor::<T>::put(ring);
            }
            let mut writers: Vec<T::AccountId> =
                anchors.into_iter().filter(T::NodeKeys::has_keys).collect();
            let anchor_count = u32::try_from(writers.len()).unwrap_or(u32::MAX);
            let person_count = u32::try_from(persons.len()).unwrap_or(u32::MAX);
            writers.extend(persons.into_iter().map(|(_, account)| account));
            writers.sort();
            writers.dedup();
            if writers.is_empty() {
                // nobody to write: the writers stay (never an empty list)
                return None;
            }
            let writers = BoundedVec::<T::AccountId, T::MaxWriters>::truncate_from(writers);
            Self::deposit_event(Event::ShiftPlanned {
                shift: next,
                anchors: anchor_count,
                persons: person_count,
            });
            if writers == Planned::<T>::get() {
                return None;
            }
            Planned::<T>::put(&writers);
            Some(writers.into_inner())
        }

        /// The writers of the first two shifts: the anchors with keys.
        pub fn plan_genesis() -> Option<Vec<T::AccountId>> {
            let mut writers: Vec<T::AccountId> = Anchors::<T>::get()
                .into_iter()
                .filter(T::NodeKeys::has_keys)
                .collect();
            writers.sort();
            if writers.is_empty() {
                return None;
            }
            Planned::<T>::put(BoundedVec::truncate_from(writers.clone()));
            Some(writers)
        }

        /// Shift `shift` starts (`SessionManager::start_session`, before
        /// the session's handlers – GRANDPA among them – see the new
        /// writers): notes a stall of finality in the shift that ended,
        /// then remembers the shift's first slot.
        pub fn start(shift: ShiftIndex) {
            CurrentShift::<T>::put(shift);
            let mut chance = ChanceNow::<T>::take();
            chance.shift = shift.saturating_sub(1);
            T::OnChance::on_chance(&chance);
            let reports: Vec<_> = FinalityReports::<T>::take()
                .into_iter()
                .map(|(_, at, finalized)| (at, finalized))
                .collect();
            let now = frame_system::Pallet::<T>::block_number();
            let began = ShiftBegan::<T>::get();
            ShiftBegan::<T>::put(now);
            if let Some(seen) = equivocation::stalled(&reports, now, T::StallAfter::get()) {
                // below the block that changed the writers at the start of
                // the shift that ended: a forced change from it or above
                // would be refused by every node still waiting for that
                // change to become final (ADR 0049)
                let from = seen.min(began.saturating_sub(1u32.into()));
                T::Stall::note(T::StallDelay::get(), from, seen < began);
                let writers = reports
                    .iter()
                    .filter(|(at, _)| now.saturating_sub(*at) <= T::StallAfter::get())
                    .count();
                Self::deposit_event(Event::StallNoted {
                    from,
                    writers: u32::try_from(writers).unwrap_or(u32::MAX),
                });
            }
            // this block's writer was chosen from the writers before (Aura
            // takes the new list from the next block on): the shift's own
            // slots start after it
            let first = u64::from(T::SlotNow::get()).saturating_add(1);
            ShiftStarts::<T>::insert(shift, Slot::from(first));
            if let Some(old) = shift.checked_sub(T::KeepShifts::get()) {
                ShiftStarts::<T>::remove(old);
            }
        }

        /// Whether `slot` lies in shift `shift`: from its first slot to
        /// before the next shift's (shift 0 from slot 0, written at
        /// genesis); a shift no longer kept answers no.
        pub fn slot_in_shift(slot: Slot, shift: ShiftIndex) -> bool {
            let Some(start) = ShiftStarts::<T>::get(shift) else {
                return false;
            };
            let before_next = shift
                .checked_add(1)
                .and_then(ShiftStarts::<T>::get)
                .is_none_or(|next| slot < next);
            start <= slot && before_next
        }

        /// For the node's runtime API: send a report of two blocks of one
        /// writer for one slot.
        pub fn submit_unsigned_block_equivocation_report(
            proof: BlockEquivocationProof<HeaderFor<T>, T::AuthorityId>,
            key_owner_proof: T::KeyOwnerProof,
        ) -> Option<()> {
            T::EquivocationReportSystem::publish_evidence((proof, key_owner_proof)).ok()
        }

        /// A writer signed two blocks or two votes for one place: a person
        /// is barred and taken off, the keys of the node are removed (an
        /// anchor's too: it writes again once its operator set new keys).
        pub fn punish(writer: &T::AccountId) {
            let person = T::Persons::person_of(writer);
            if let Some(person) = person {
                Blacklist::<T>::insert(person, ());
                if let Some(candidate) = Candidates::<T>::get(person) {
                    Self::remove_candidate(person, &candidate);
                }
            }
            T::NodeKeys::unregister(writer);
            Self::deposit_event(Event::Equivocated {
                writer: writer.clone(),
                person,
            });
        }

        fn remove_candidate(
            person: T::PersonId,
            candidate: &Candidate<T::AccountId, T::AuthorityId>,
        ) {
            Candidates::<T>::remove(person);
            Seals::<T>::remove(person);
            KeyOwner::<T>::remove(&candidate.key);
            T::NodeKeys::unregister(&candidate.account);
        }
    }
}

/// The handler of `pallet-offences`: the new offender (signed two blocks or
/// two votes for one place) is punished ([`Pallet::punish`]); the share of
/// a stake is meaningless here, there is none. `pallet-offences` passes all
/// offenders of the same kind and time, the earlier ones first; both kinds
/// here have one offender each, so the new one is the last – the earlier
/// ones were punished when they were reported (and may have been pardoned
/// since).
impl<T: Config, Identification>
    sp_staking::offence::OnOffenceHandler<
        T::AccountId,
        (T::AccountId, Identification),
        frame_support::weights::Weight,
    > for Pallet<T>
{
    fn on_offence(
        offenders: &[sp_staking::offence::OffenceDetails<
            T::AccountId,
            (T::AccountId, Identification),
        >],
        _slash_fraction: &[sp_runtime::Perbill],
        _session: sp_staking::SessionIndex,
    ) -> frame_support::weights::Weight {
        match offenders.last() {
            Some(details) => {
                Self::punish(&details.offender.0);
                T::WeightInfo::punish()
            }
            None => frame_support::weights::Weight::zero(),
        }
    }
}
