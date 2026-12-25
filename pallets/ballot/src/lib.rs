// Capita Money – pallet-capita-ballot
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

//! # pallet-capita-ballot
//!
//! The secret ballot on the chain (`docs/adr/0035-secret-ballot.md`), stage
//! 2: non-binding polls on test chains. The cryptography is `capita-ballot`;
//! this pallet keeps the state and checks every step.
//!
//! 1. **Census** ([`Pallet::register`]): a verified person's phone sends the
//!    fingerprint of its voting secret. One leaf per person; a new one
//!    (new phone) empties the old leaf, once per `voting.join_again` at
//!    most. An emptied leaf is filled again as soon as nothing open rests on
//!    what it held. The tree is kept node by node.
//! 2. **Council** ([`Pallet::open_council`] → [`Pallet::join`] →
//!    [`Pallet::deal`] → [`Pallet::check`] → [`Pallet::answer`]):
//!    `voting.trustees` trustees make the election key together;
//!    `voting.threshold` of them are needed to count. A trustee who finds a
//!    bad share complains; the dealer must answer with that share in public,
//!    and the chain checks it against the dealer's commitments (the blame
//!    step). A wrong answer, or none, leaves the dealer out. Each step has
//!    `voting.council_step` seconds; whoever has not acted by then is left
//!    out ([`Pallet::close_step`]). The council stands with the trustees left
//!    in, as long as at least `threshold` remain, and records for good who was
//!    left out and why ([`Fault`]).
//! 3. **Poll** ([`Pallet::create_poll`]): question, options, closing time,
//!    census root and election key fixed at the opening (rules diary 22:
//!    never retroactive); with it, if given, the proposal and the research
//!    it rests on ([`PollText`]: the public vote history shows proposal,
//!    research basis, counts and result, never who voted – O102, O71).
//! 4. **Ballot** ([`Pallet::cast`]): a transaction without signer. All
//!    proofs are checked before the pool takes it. The next round of the
//!    same nullifier replaces the voter's ballot; the last one counts.
//! 5. **Re-encryption** ([`Pallet::reencrypt`]): an inherent of the block
//!    author, from a seed only its node knows: fresh ballots first, then
//!    random ones, each with a proof. The voter's randomness stops being a
//!    receipt.
//! 6. **Count** ([`Pallet::decrypt`]): after the closing, each trustee
//!    decrypts the encrypted sum with a proof; with `threshold` of them the
//!    claimed counts are checked and published. A decryption whose proof
//!    fails is proven cheating: the trustee is left out of its council.
//!
//! The pallet never learns who voted what, nor whether a given person voted:
//! a ballot carries no account, only a nullifier.
//!
//! Needs from other pallets go through [`Config`] (ADR 0034): who is a
//! person ([`Persons`]); the membership proof and the count method are
//! swappable parts, named in the rules file.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
pub mod migrations;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
pub mod weights;
pub use weights::WeightInfo;

/// Identifier of the inherent data a node gives for re-encryption: 32
/// random bytes, new for every block, never published.
pub const INHERENT_IDENTIFIER: sp_inherents::InherentIdentifier = *b"ballotrr";

/// Leaves of the census per storage page.
pub const PAGE: u32 = 256;

/// Most councils' and polls' text and keys: bounds of the storage, not
/// rules.
pub const MAX_KEY_LEN: u32 = 1024;

/// Most leaves of the census a block empties on its own (each costs about
/// half of a `register`).
const LEAVING_PER_BLOCK: usize = 2;

/// How many of the newest councils are looked at for one that is ready.
pub const COUNCILS_LOOKED_AT: u32 = 8;

/// Most polls open at a time.
pub const MAX_OPEN: u32 = 64;

/// Who stands behind an account: the runtime asks the identity pallets.
pub trait Persons<AccountId> {
    /// The verified person behind `who`, as 32 bytes; `None`: nobody.
    fn person(who: &AccountId) -> Option<[u8; 32]>;

    /// Until when `person` is a voter, in seconds (`u64::MAX`: no end);
    /// `None`: no longer.
    fn until(person: &[u8; 32]) -> Option<u64>;

    /// Makes `who` a verified person: for the benchmarks only.
    #[cfg(feature = "runtime-benchmarks")]
    fn make_person(who: &AccountId);
}

/// Why a ballot is not let into the pool, as `InvalidTransaction::Custom`.
pub mod refusal {
    /// The poll is not open (unknown, not yet, or closed).
    pub const NOT_OPEN: u8 = 40;
    /// Not the next round of this voter: an old or repeated ballot.
    pub const ROUND: u8 = 41;
    /// The voter changed the ballot as often as the rules allow.
    pub const REVOTES: u8 = 42;
    /// A proof does not hold.
    pub const PROOF: u8 = 43;
}

#[frame_support::pallet]
// create_poll takes eight arguments (question … basis); the lint fires on
// the code the pallet macro writes for it, so it is allowed here.
#[allow(clippy::too_many_arguments)]
pub mod pallet {
    use alloc::vec::Vec;

    use capita_ballot::ballot::{Ballot, PollContext};
    use capita_ballot::census;
    use capita_ballot::count::CountMethod;
    use capita_ballot::elgamal;
    use capita_ballot::proofs::{DleqProof, SchnorrProof};
    use capita_ballot::snark::MembershipProof;
    use capita_ballot::trustee::{self, Deal, Partial, ShareBox};
    use capita_ballot::wire::{Ciphertext, Field32, Point, Scalar32};
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;
    use sp_runtime::traits::Zero;

    use super::{
        refusal, Persons, WeightInfo, COUNCILS_LOOKED_AT, INHERENT_IDENTIFIER, MAX_KEY_LEN,
        MAX_OPEN, PAGE,
    };

    /// The form of the stored records; [`crate::migrations`] brings older
    /// ones up to it.
    pub const STORAGE_VERSION: StorageVersion = StorageVersion::new(2);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    /// What the runtime supplies. The numbers are rules of `voting.*`.
    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        /// Who is a verified person.
        type Persons: Persons<Self::AccountId>;
        /// The chain's clock.
        type Time: UnixTime;
        /// Whether the chain stands still while an update converts its records
        /// (ADR 0170): then what falls due waits.
        type Paused: Get<bool>;
        /// Who opens councils, polls, and sets the verifying key: the
        /// authority (root on the test chains). It cannot read ballots.
        type PollOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// The membership proof (`voting.proof_system`).
        type Membership: MembershipProof;
        /// The count method (`voting.count_method`).
        type Count: CountMethod;
        /// Depth of the census tree (`voting.census_depth`).
        #[pallet::constant]
        type CensusDepth: Get<u8>;
        /// Seconds after which a person in the census may join anew with
        /// another secret (`voting.join_again`).
        #[pallet::constant]
        type JoinAgain: Get<u64>;
        /// Trustees of a council (`voting.trustees`).
        #[pallet::constant]
        type Trustees: Get<u32>;
        /// Trustees needed to count (`voting.threshold`).
        #[pallet::constant]
        type Threshold: Get<u32>;
        /// Most options of a poll (`voting.max_options`).
        #[pallet::constant]
        type MaxOptions: Get<u32>;
        /// Shortest time a poll is open, in seconds (`voting.min_duration`).
        #[pallet::constant]
        type MinDuration: Get<u64>;
        /// Longest time a poll is open, in seconds (`voting.max_duration`).
        #[pallet::constant]
        type MaxDuration: Get<u64>;
        /// Seconds the trustees have to count (`voting.count_window`).
        #[pallet::constant]
        type CountWindow: Get<u64>;
        /// Changes of a ballot a voter may make (`voting.max_revotes`).
        #[pallet::constant]
        type MaxRevotes: Get<u8>;
        /// Ballots one block takes (`voting.ballots_per_block`).
        #[pallet::constant]
        type BallotsPerBlock: Get<u32>;
        /// Ballots re-encrypted per block (`voting.reencrypt_per_block`).
        #[pallet::constant]
        type ReencryptPerBlock: Get<u32>;
        /// Most bytes of question and options together, and of a proposal
        /// and of its research basis each (`voting.max_text`).
        #[pallet::constant]
        type MaxText: Get<u32>;
        /// Seconds each step of a council may take: joining, dealing,
        /// checking, answering (`voting.council_step`).
        #[pallet::constant]
        type CouncilStep: Get<u64>;
        /// Place of a ballot in the pool.
        #[pallet::constant]
        type UnsignedPriority: Get<TransactionPriority>;
        /// The weights of the calls, measured by the benchmarks.
        type WeightInfo: WeightInfo;
    }

    /// One leaf of the census.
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
    pub struct Leaf {
        /// The fingerprint of a voting secret.
        pub commitment: Field32,
        /// The census version that put it here.
        pub placed: u32,
        /// The census version that emptied this leaf (a new phone); `None`:
        /// in force.
        pub removed: Option<u32>,
    }

    impl Leaf {
        /// Whether the leaf was in force in that version of the census.
        #[must_use]
        pub fn in_force(&self, version: u32) -> bool {
            self.placed <= version && self.removed.is_none_or(|v| v > version)
        }
    }

    /// A person's place in the census.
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
    pub struct Place {
        /// The leaf.
        pub leaf: u32,
        /// When the person took it, in seconds of the chain's clock.
        pub since: u64,
    }

    /// Where a council stands.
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
    pub enum CouncilState {
        /// Trustees send their box keys.
        Joining,
        /// Trustees send their deals.
        Dealing,
        /// Trustees check the shares they got, and complain.
        Checking,
        /// The election key stands: polls may use it.
        Ready,
        /// Fewer than `threshold` trustees are left in: never used.
        Failed,
        /// Dealers answer the complaints against them.
        Answering,
    }

    /// Why a trustee was left out of its council: kept on the chain for
    /// good. The first two are absence; the others are cheating or count
    /// as such.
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
    pub enum Fault {
        /// Sent no box key in its step.
        NoBoxKey,
        /// Sent no deal in its step.
        NoDeal,
        /// Left a complaint against its deal unanswered: the complaint
        /// stands.
        NoAnswer,
        /// Answered a complaint with a share that is not on the polynomial
        /// it committed to: proven cheating.
        WrongAnswer,
        /// Sent a decryption of a poll's sum whose proof fails: proven
        /// cheating.
        WrongDecryption {
            /// The poll.
            poll: u32,
        },
    }

    /// A trustee's complaint against a dealer's share, and the dealer's
    /// public answer: the share itself.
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
    pub struct Complaint {
        /// The trustee who complained.
        pub by: u16,
        /// The dealer's answer, once given and found right.
        pub answer: Option<Scalar32>,
    }

    /// A council of trustees.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct Council<T: Config> {
        /// Trustee 1, 2, … in this order.
        pub trustees: BoundedVec<T::AccountId, T::Trustees>,
        /// Trustees needed to count.
        pub threshold: u16,
        /// Each trustee's box key, once joined.
        pub box_keys: BoundedVec<Option<Point>, T::Trustees>,
        /// Each trustee's deal is in.
        pub dealt: BoundedVec<bool, T::Trustees>,
        /// Each trustee checked its shares (and complained, perhaps).
        pub checked: BoundedVec<bool, T::Trustees>,
        /// Each trustee left out, and why: for good.
        pub out: BoundedVec<Option<Fault>, T::Trustees>,
        /// Where it stands.
        pub state: CouncilState,
        /// End of the present step, in seconds of the chain's clock.
        pub step_ends: u64,
        /// The election key, once ready.
        pub key: Option<Point>,
    }

    /// A trustee's published deal (the proof was checked and is not kept).
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct StoredDeal<T: Config> {
        /// `C_ik`.
        pub commitments: BoundedVec<Point, T::Threshold>,
        /// The sealed shares, trustee 1 first.
        pub boxes: BoundedVec<ShareBox, T::Trustees>,
    }

    /// A poll, fixed at its opening.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct Poll<T: Config> {
        /// The council whose key encrypts the ballots.
        pub council: u32,
        /// The question.
        pub question: BoundedVec<u8, T::MaxText>,
        /// The options.
        pub options: BoundedVec<BoundedVec<u8, T::MaxText>, T::MaxOptions>,
        /// Fewest options a ballot chooses.
        pub min: u8,
        /// Most options a ballot chooses.
        pub max: u8,
        /// Opening, in seconds of the chain's clock.
        pub opens: u64,
        /// Closing, in seconds.
        pub closes: u64,
        /// Census: root, number of leaves and version at the opening.
        pub root: Field32,
        /// Leaves of the census at the opening, the emptied ones too: how far
        /// a phone reads to rebuild the tree.
        pub census_size: u32,
        /// Version of the census at the opening.
        pub census_version: u32,
        /// What makes nullifiers differ between polls and chains.
        pub scope: Field32,
        /// The election key.
        pub key: Point,
        /// Voters with a ballot (the turnout; not who).
        pub voters: u32,
        /// The count, once published.
        pub result: Option<BoundedVec<u64, T::MaxOptions>>,
        /// Voters in the census at the opening: what the turnout is measured
        /// by.
        pub eligible: u32,
    }

    /// What a poll puts to the vote, fixed at its opening: the proposal
    /// (what would change, and why) and where the research lies that it
    /// rests on (rule 22: petition → research → proposal → vote). Kept for
    /// good: the vote history (O102) shows it beside the count.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct PollText<T: Config> {
        /// The proposal and its reasons.
        pub proposal: BoundedVec<u8, T::MaxText>,
        /// The research basis: a link, or the hash of a content package.
        pub basis: BoundedVec<u8, T::MaxText>,
    }

    /// The last ballot of one voter.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct StoredBallot<T: Config> {
        /// The encrypted choices, re-encrypted since perhaps.
        pub choices: BoundedVec<Ciphertext, T::MaxOptions>,
        /// The voter's round: how many ballots it sent.
        pub round: u8,
    }

    /// One re-encrypted ballot, as the block author's inherent carries it.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
    pub struct Reencryption {
        /// The poll.
        pub poll: u32,
        /// The voter's tag.
        pub nullifier: Field32,
        /// The new ciphertexts.
        pub choices: Vec<Ciphertext>,
        /// A proof per option: only zero was added.
        pub proofs: Vec<DleqProof>,
    }

    /// Leaves of the census, [`PAGE`] per page.
    #[pallet::storage]
    pub type Leaves<T: Config> =
        StorageMap<_, Twox64Concat, u32, BoundedVec<Leaf, ConstU32<PAGE>>, ValueQuery>;

    /// Number of leaves the census has, the emptied ones too.
    #[pallet::storage]
    pub type LeafCount<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// Leaves in force: the voters.
    #[pallet::storage]
    pub type Voters<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// Emptied leaves in the order they were emptied, each with the version
    /// of the census that did it.
    #[pallet::storage]
    pub type Emptied<T: Config> = StorageMap<_, Twox64Concat, u32, (u32, u32)>;

    /// The first number in [`Emptied`], and the one after the last.
    #[pallet::storage]
    pub type EmptiedEnds<T: Config> = StorageValue<_, (u32, u32), ValueQuery>;

    /// Versions of the census something open rests on, and until when
    /// (seconds): what they hold stays readable, for the phones rebuild the
    /// tree from it.
    #[pallet::storage]
    pub type InUse<T: Config> =
        StorageValue<_, BoundedVec<(u32, u64), ConstU32<MAX_OPEN>>, ValueQuery>;

    /// Version of the census: +1 at every change.
    #[pallet::storage]
    pub type CensusVersion<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The place of a person.
    #[pallet::storage]
    pub type LeafOf<T: Config> = StorageMap<_, Blake2_128Concat, [u8; 32], Place>;

    /// Persons who stopped being voters, and their leaf then: emptied by the
    /// next blocks, a few in each. `true`: whatever happens (the account
    /// moved, the secret lies on the old phone); `false`: unless the person
    /// is a voter again by then.
    #[pallet::storage]
    pub type Leaving<T: Config> = StorageMap<_, Blake2_128Concat, [u8; 32], (u32, bool)>;

    /// When to look again whether a person in the census is still a voter:
    /// a verification that ends says so to nobody. The time is stored with
    /// its highest byte first and as it is, so that the earliest comes first.
    #[pallet::storage]
    pub type LookAgain<T: Config> =
        StorageDoubleMap<_, Identity, [u8; 8], Blake2_128Concat, [u8; 32], ()>;

    /// The nodes of the census tree; missing = empty subtree.
    #[pallet::storage]
    pub type Nodes<T: Config> = StorageDoubleMap<_, Twox64Concat, u8, Twox64Concat, u32, Field32>;

    /// The roots of empty subtrees, level 0 up to the depth.
    #[pallet::storage]
    pub type Zeros<T: Config> = StorageValue<_, BoundedVec<Field32, ConstU32<33>>, ValueQuery>;

    /// Root of the census now.
    #[pallet::storage]
    pub type Root<T: Config> = StorageValue<_, Field32, ValueQuery>;

    /// The verifying key of the membership proof.
    #[pallet::storage]
    pub type VerifyingKey<T: Config> =
        StorageValue<_, BoundedVec<u8, ConstU32<MAX_KEY_LEN>>, ValueQuery>;

    /// The number of the next council.
    #[pallet::storage]
    pub type NextCouncil<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The councils.
    #[pallet::storage]
    pub type Councils<T: Config> = StorageMap<_, Twox64Concat, u32, Council<T>>;

    /// The deals of a council, by trustee (1-based).
    #[pallet::storage]
    pub type Deals<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, u16, StoredDeal<T>>;

    /// The complaints against each dealer of a council, with the answers.
    #[pallet::storage]
    pub type Complaints<T: Config> = StorageDoubleMap<
        _,
        Twox64Concat,
        u32,
        Twox64Concat,
        u16,
        BoundedVec<Complaint, T::Trustees>,
        ValueQuery,
    >;

    /// The public share of each trustee of a ready council.
    #[pallet::storage]
    pub type ShareKeys<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, u16, Point>;

    /// The number of the next poll.
    #[pallet::storage]
    pub type NextPoll<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The polls.
    #[pallet::storage]
    pub type Polls<T: Config> = StorageMap<_, Twox64Concat, u32, Poll<T>>;

    /// Proposal and research basis of a poll that has them. Apart from
    /// [`Polls`], so polls stored before keep their form.
    #[pallet::storage]
    pub type PollTexts<T: Config> = StorageMap<_, Twox64Concat, u32, PollText<T>>;

    /// Polls not yet closed, for the re-encryption.
    #[pallet::storage]
    pub type OpenPolls<T: Config> =
        StorageValue<_, BoundedVec<u32, ConstU32<MAX_OPEN>>, ValueQuery>;

    /// The last ballot of each voter, by nullifier.
    #[pallet::storage]
    pub type Ballots<T: Config> =
        StorageDoubleMap<_, Twox64Concat, u32, Blake2_128Concat, Field32, StoredBallot<T>>;

    /// The choices of each voter's last ballot as it was cast, before any
    /// re-encryption: what the proofs of the voter's next ballot refer to
    /// ("or the same as before", ADR 0054). The block keeps them anyway.
    #[pallet::storage]
    pub type LastCast<T: Config> = StorageDoubleMap<
        _,
        Twox64Concat,
        u32,
        Blake2_128Concat,
        Field32,
        BoundedVec<Ciphertext, T::MaxOptions>,
    >;

    /// The voters of a poll in the order of their first ballot: for the
    /// random choice of the re-encryption.
    #[pallet::storage]
    pub type Slots<T: Config> = StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, u32, Field32>;

    /// The encrypted sum of the last ballots of a poll.
    #[pallet::storage]
    pub type Tally<T: Config> =
        StorageMap<_, Twox64Concat, u32, BoundedVec<Ciphertext, T::MaxOptions>, ValueQuery>;

    /// The trustees' decryptions of a closed poll's sum.
    #[pallet::storage]
    pub type Partials<T: Config> = StorageDoubleMap<
        _,
        Twox64Concat,
        u32,
        Twox64Concat,
        u16,
        BoundedVec<Partial, T::MaxOptions>,
    >;

    /// Ballots changed lately, to be re-encrypted first.
    #[pallet::storage]
    pub type Fresh<T: Config> =
        StorageValue<_, BoundedVec<(u32, Field32), ConstU32<256>>, ValueQuery>;

    /// Ballots in the block of that number.
    #[pallet::storage]
    pub type BallotsInBlock<T: Config> = StorageValue<_, (BlockNumberFor<T>, u32), ValueQuery>;

    /// The last block that re-encrypted.
    #[pallet::storage]
    pub type LastReencryption<T: Config> = StorageValue<_, BlockNumberFor<T>, OptionQuery>;

    /// The verifying key of the chain's first block.
    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// The membership proof's verifying key (empty: none yet).
        pub verifying_key: Vec<u8>,
        #[serde(skip)]
        pub _config: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            let p = census::poseidon();
            let zeros = census::zeros(&p, T::CensusDepth::get());
            let wire: Vec<Field32> = zeros.iter().map(Field32::of).collect();
            if let Some(root) = wire.last() {
                Root::<T>::put(root);
            }
            Zeros::<T>::put(BoundedVec::truncate_from(wire));
            if !self.verifying_key.is_empty() {
                assert!(
                    T::Membership::check_key(&self.verifying_key).is_ok(),
                    "the verifying key of the genesis is broken"
                );
                VerifyingKey::<T>::put(BoundedVec::truncate_from(self.verifying_key.clone()));
            }
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// The census changed: so many leaves.
        CensusChanged {
            /// Leaves in force.
            voters: u32,
        },
        /// A council was opened.
        CouncilOpened {
            /// Its number.
            council: u32,
        },
        /// A council's election key stands.
        CouncilReady {
            /// Its number.
            council: u32,
        },
        /// Fewer than `threshold` trustees are left in: the council is never
        /// used (a new one is opened).
        CouncilFailed {
            /// Its number.
            council: u32,
        },
        /// A trustee complained about the shares of these dealers.
        Complained {
            /// The council.
            council: u32,
            /// The trustee.
            by: u16,
            /// The dealers.
            against: Vec<u16>,
        },
        /// A dealer answered a complaint with the right share: settled.
        ComplaintSettled {
            /// The council.
            council: u32,
            /// The dealer.
            dealer: u16,
            /// The trustee who complained.
            by: u16,
        },
        /// A trustee was left out of its council, for good.
        TrusteeLeftOut {
            /// The council.
            council: u32,
            /// Its number in the council.
            trustee: u16,
            /// Its account.
            account: T::AccountId,
            /// Why.
            fault: Fault,
        },
        /// A poll opened.
        PollCreated {
            /// Its number.
            poll: u32,
        },
        /// A ballot was cast or changed.
        BallotCast {
            /// The poll.
            poll: u32,
        },
        /// Ballots were re-encrypted.
        Reencrypted {
            /// How many.
            count: u32,
        },
        /// A trustee decrypted the sum of a poll.
        Decrypted {
            /// The poll.
            poll: u32,
            /// The trustee.
            trustee: u16,
        },
        /// The count of a poll.
        Counted {
            /// The poll.
            poll: u32,
            /// Per option.
            counts: Vec<u64>,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// No verified person stands behind the account.
        NotAPerson,
        /// Bytes that are no field element, point or proof.
        Encoding,
        /// The census is full.
        CensusFull,
        /// No verifying key is set.
        NoKey,
        /// The number of trustees does not match the rules, or one twice.
        Trustees,
        /// No such council.
        UnknownCouncil,
        /// The account is no trustee of the council.
        NotATrustee,
        /// The council is not at this step.
        WrongStep,
        /// The trustee did this step already.
        AlreadyDone,
        /// A trustee's proof does not hold.
        TrusteeProof,
        /// No such poll.
        UnknownPoll,
        /// Question or options out of bounds, or too few options.
        Text,
        /// The fewest and most options to choose do not fit.
        Choices,
        /// The duration is out of the bounds of the rules.
        Duration,
        /// The poll is not open.
        NotOpen,
        /// The poll is still open, or the time to count is over.
        NotCountable,
        /// Not the voter's next round.
        Round,
        /// The voter changed the ballot as often as allowed.
        Revotes,
        /// A proof of the ballot does not hold.
        BallotProof,
        /// The block has taken its ballots.
        BlockFull,
        /// The poll was counted already.
        Counted,
        /// Not enough trustees decrypted.
        TooFewTrustees,
        /// The claimed counts do not match.
        WrongCount,
        /// Re-encrypted twice in a block.
        Twice,
        /// Too many open polls.
        TooManyPolls,
        /// The step's time is not over yet.
        StepNotOver,
        /// A complaint against oneself, an unknown or left-out dealer, or
        /// twice the same.
        BadComplaint,
        /// No open complaint of that trustee against this dealer.
        NoComplaint,
        /// The trustee was left out of the council.
        LeftOut,
        /// The decryption names another sum than the poll's: made before
        /// the closing, perhaps. Not judged; decrypt the sum as it stands.
        StaleTally,
        /// The person joined less than `voting.join_again` ago.
        TooSoon,
    }

    /// A length as a component of a weight, at most `most`.
    fn part(len: usize, most: u32) -> u32 {
        u32::try_from(len).unwrap_or(u32::MAX).min(most)
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        /// Closed polls leave the list of the re-encryption, and who votes no
        /// longer the census.
        fn on_initialize(_n: BlockNumberFor<T>) -> Weight {
            if T::Paused::get() {
                return T::DbWeight::get().reads(2);
            }
            let now = Self::now();
            let mut open = OpenPolls::<T>::get();
            let before = open.len();
            open.retain(|poll| Polls::<T>::get(poll).is_some_and(|p| now < p.closes));
            if open.len() != before {
                OpenPolls::<T>::put(open);
            }
            let mut in_use = InUse::<T>::get();
            let used = in_use.len();
            in_use.retain(|(_, until)| now < *until);
            if in_use.len() != used {
                InUse::<T>::put(in_use);
            }
            T::WeightInfo::on_initialize(part(before, MAX_OPEN))
                .saturating_add(T::DbWeight::get().reads_writes(1, 1))
                .saturating_add(Self::look_again(now))
                .saturating_add(Self::empty_leaves())
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Puts the fingerprint of this person's voting secret into the
        /// census. A person has one leaf: a new one (new phone) empties the
        /// old one, `voting.join_again` after the last time at the earliest.
        /// Polls already open keep the census of their opening.
        #[pallet::call_index(0)]
        // The search for a free leaf is not in the benchmark yet.
        #[pallet::weight(T::WeightInfo::register()
            .saturating_add(Pallet::<T>::leaving_weight())
            .saturating_add(T::DbWeight::get().reads_writes(4, 4)))]
        pub fn register(origin: OriginFor<T>, commitment: Field32) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let person = T::Persons::person(&who).ok_or(Error::<T>::NotAPerson)?;
            let value = commitment.decode().map_err(|_| Error::<T>::Encoding)?;
            ensure!(commitment != Field32::default(), Error::<T>::Encoding);
            let now = Self::now();
            let version = CensusVersion::<T>::get().saturating_add(1);
            let p = census::poseidon();
            let zeros = Self::zeros();
            let old = LeafOf::<T>::get(person);
            if let Some(old) = old {
                // An account that moved leaves for good anyway: no waiting.
                let moved = Leaving::<T>::get(person).is_some_and(|(_, for_good)| for_good);
                ensure!(
                    moved || now >= old.since.saturating_add(T::JoinAgain::get()),
                    Error::<T>::TooSoon
                );
                Self::empty(&p, &zeros, old.leaf, version)?;
            }
            Leaving::<T>::remove(person);
            let index = Self::free_leaf()?;
            Self::fill(index, commitment, version)?;
            let root = Self::set_node_path(&p, &zeros, index, value)?;
            Root::<T>::put(Field32::of(&root));
            LeafOf::<T>::insert(
                person,
                Place {
                    leaf: index,
                    since: now,
                },
            );
            if let Some(until) = T::Persons::until(&person) {
                LookAgain::<T>::insert(until.to_be_bytes(), person, ());
            }
            let voters = Voters::<T>::mutate(|n| {
                *n = n.saturating_add(1);
                *n
            });
            CensusVersion::<T>::put(version);
            Self::deposit_event(Event::CensusChanged { voters });
            Ok(())
        }

        /// Sets the verifying key of the membership proof (a new setup).
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::set_verifying_key())]
        pub fn set_verifying_key(origin: OriginFor<T>, key: Vec<u8>) -> DispatchResult {
            T::PollOrigin::ensure_origin(origin)?;
            T::Membership::check_key(&key).map_err(|_| Error::<T>::Encoding)?;
            let key = BoundedVec::try_from(key).map_err(|_| Error::<T>::Encoding)?;
            VerifyingKey::<T>::put(key);
            Ok(())
        }

        /// Opens a council of `voting.trustees` trustees, in this order.
        /// Its first step, joining, ends after `voting.council_step`.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::open_council())]
        pub fn open_council(origin: OriginFor<T>, trustees: Vec<T::AccountId>) -> DispatchResult {
            T::PollOrigin::ensure_origin(origin)?;
            let n = T::Trustees::get();
            ensure!(
                u32::try_from(trustees.len()).ok() == Some(n),
                Error::<T>::Trustees
            );
            for (i, a) in trustees.iter().enumerate() {
                ensure!(
                    !trustees.iter().skip(i.saturating_add(1)).any(|b| a == b),
                    Error::<T>::Trustees
                );
            }
            let threshold = u16::try_from(T::Threshold::get()).map_err(|_| Error::<T>::Trustees)?;
            ensure!(
                threshold >= 1 && u32::from(threshold) <= n,
                Error::<T>::Trustees
            );
            let count = usize::try_from(n).map_err(|_| Error::<T>::Trustees)?;
            let council = Council::<T> {
                trustees: BoundedVec::try_from(trustees).map_err(|_| Error::<T>::Trustees)?,
                threshold,
                box_keys: BoundedVec::truncate_from(alloc::vec![None; count]),
                dealt: BoundedVec::truncate_from(alloc::vec![false; count]),
                checked: BoundedVec::truncate_from(alloc::vec![false; count]),
                out: BoundedVec::truncate_from(alloc::vec![None; count]),
                state: CouncilState::Joining,
                step_ends: Self::step_end(),
                key: None,
            };
            let id = NextCouncil::<T>::get();
            Councils::<T>::insert(id, council);
            NextCouncil::<T>::put(id.saturating_add(1));
            Self::deposit_event(Event::CouncilOpened { council: id });
            Ok(())
        }

        /// A trustee's box key: the other trustees seal its shares for it.
        /// When all joined, dealing begins.
        #[pallet::call_index(3)]
        #[pallet::weight(T::WeightInfo::join())]
        pub fn join(
            origin: OriginFor<T>,
            council: u32,
            box_key: Point,
            proof: SchnorrProof,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(c.state == CouncilState::Joining, Error::<T>::WrongStep);
            let (slot, j) = Self::trustee_index(&c, &who)?;
            let context = Self::council_context(council);
            trustee::verify_box_key(&context, j, &box_key, &proof)
                .map_err(|_| Error::<T>::TrusteeProof)?;
            let entry = c.box_keys.get_mut(slot).ok_or(Error::<T>::NotATrustee)?;
            ensure!(entry.is_none(), Error::<T>::AlreadyDone);
            *entry = Some(box_key);
            if c.box_keys.iter().all(Option::is_some) {
                c.state = CouncilState::Dealing;
                c.step_ends = Self::step_end();
            }
            Councils::<T>::insert(council, c);
            Ok(())
        }

        /// A trustee's deal: commitments, proof, sealed shares (the empty box
        /// for a trustee left out). When all trustees left in dealt,
        /// checking begins.
        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::deal())]
        pub fn deal(origin: OriginFor<T>, council: u32, deal: Deal) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(c.state == CouncilState::Dealing, Error::<T>::WrongStep);
            let (slot, j) = Self::trustee_in(&c, &who)?;
            ensure!(
                !c.dealt.get(slot).copied().unwrap_or(true),
                Error::<T>::AlreadyDone
            );
            let n = u16::try_from(c.trustees.len()).map_err(|_| Error::<T>::Trustees)?;
            trustee::verify_deal(&Self::council_context(council), j, c.threshold, n, &deal)
                .map_err(|_| Error::<T>::TrusteeProof)?;
            let stored = StoredDeal::<T> {
                commitments: BoundedVec::try_from(deal.commitments)
                    .map_err(|_| Error::<T>::Encoding)?,
                boxes: BoundedVec::try_from(deal.boxes).map_err(|_| Error::<T>::Encoding)?,
            };
            Deals::<T>::insert(council, j, stored);
            if let Some(d) = c.dealt.get_mut(slot) {
                *d = true;
            }
            if Self::all_in(&c, &c.dealt) {
                c.state = CouncilState::Checking;
                c.step_ends = Self::step_end();
            }
            Councils::<T>::insert(council, c);
            Ok(())
        }

        /// A trustee opened its boxes and checked every share against its
        /// dealer's commitments: `complaints` names the dealers whose share
        /// did not open or did not match (empty: all good). Once per
        /// trustee. When all trustees left in checked, the dealers accused
        /// must answer; without complaints the election key stands.
        #[pallet::call_index(5)]
        #[pallet::weight(
            T::WeightInfo::check(part(complaints.len(), T::Trustees::get()))
                .saturating_add(T::WeightInfo::finish())
        )]
        pub fn check(origin: OriginFor<T>, council: u32, complaints: Vec<u16>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(c.state == CouncilState::Checking, Error::<T>::WrongStep);
            let (slot, j) = Self::trustee_in(&c, &who)?;
            ensure!(
                !c.checked.get(slot).copied().unwrap_or(true),
                Error::<T>::AlreadyDone
            );
            for (k, dealer) in complaints.iter().enumerate() {
                let at = usize::from(*dealer).checked_sub(1);
                ensure!(
                    *dealer != j
                        && at.is_some_and(|at| at < c.trustees.len())
                        && at.is_some_and(|at| c.out.get(at).is_some_and(Option::is_none))
                        && !complaints.iter().take(k).any(|d| d == dealer),
                    Error::<T>::BadComplaint
                );
            }
            for dealer in &complaints {
                Complaints::<T>::try_mutate(council, dealer, |list| {
                    list.try_push(Complaint {
                        by: j,
                        answer: None,
                    })
                })
                .map_err(|_| Error::<T>::BadComplaint)?;
            }
            if let Some(entry) = c.checked.get_mut(slot) {
                *entry = true;
            }
            if !complaints.is_empty() {
                Self::deposit_event(Event::Complained {
                    council,
                    by: j,
                    against: complaints,
                });
            }
            if Self::all_in(&c, &c.checked) {
                Self::after_checks(council, &mut c)?;
            }
            Councils::<T>::insert(council, c);
            Ok(())
        }

        /// A dealer's answers to the complaints against it: for each
        /// complaining trustee, the share the dealer sealed for it, in
        /// public. The chain checks each against the dealer's commitments:
        /// a right one settles the complaint (the trustee takes the share
        /// from here), a wrong one leaves the dealer out for good. When no
        /// complaint is open any more, the election key stands.
        #[pallet::call_index(10)]
        #[pallet::weight(
            T::WeightInfo::answer(part(shares.len(), T::Trustees::get()))
                .saturating_add(T::WeightInfo::finish())
        )]
        pub fn answer(
            origin: OriginFor<T>,
            council: u32,
            shares: Vec<(u16, Scalar32)>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(c.state == CouncilState::Answering, Error::<T>::WrongStep);
            let (_, j) = Self::trustee_in(&c, &who)?;
            ensure!(
                !shares.is_empty()
                    && u32::try_from(shares.len()).is_ok_and(|n| n <= T::Trustees::get()),
                Error::<T>::NoComplaint
            );
            let deal = Deals::<T>::get(council, j).ok_or(Error::<T>::WrongStep)?;
            let mut list = Complaints::<T>::get(council, j);
            let mut right: Vec<(usize, u16, Scalar32)> = Vec::with_capacity(shares.len());
            for (by, share) in &shares {
                let at = list
                    .iter()
                    .position(|k| k.by == *by && k.answer.is_none())
                    .ok_or(Error::<T>::NoComplaint)?;
                ensure!(
                    !right.iter().any(|(a, _, _)| *a == at),
                    Error::<T>::NoComplaint
                );
                if trustee::verify_answer(&deal.commitments, *by, share).is_err() {
                    // Proven: the share it owed is not the one it committed
                    // to. Only this is kept of the call.
                    Self::leave_out(council, &mut c, j, Fault::WrongAnswer);
                    Self::finish_if_settled(council, &mut c)?;
                    Councils::<T>::insert(council, c);
                    return Ok(());
                }
                right.push((at, *by, *share));
            }
            for (at, by, share) in right {
                if let Some(k) = list.get_mut(at) {
                    k.answer = Some(share);
                }
                Self::deposit_event(Event::ComplaintSettled {
                    council,
                    dealer: j,
                    by,
                });
            }
            Complaints::<T>::insert(council, j, list);
            Self::finish_if_settled(council, &mut c)?;
            Councils::<T>::insert(council, c);
            Ok(())
        }

        /// Closes a council's step once its time is over: whoever has not
        /// acted is left out (no box key, no deal, no answer to a complaint;
        /// a trustee who did not check simply made no complaint). The
        /// council goes on with the trustees left in, or fails when fewer
        /// than `threshold` remain. Anyone may call it.
        #[pallet::call_index(11)]
        #[pallet::weight(T::WeightInfo::close_step().saturating_add(T::WeightInfo::finish()))]
        pub fn close_step(origin: OriginFor<T>, council: u32) -> DispatchResult {
            if ensure_signed(origin.clone()).is_err() {
                T::PollOrigin::ensure_origin(origin)?;
            }
            let mut c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(
                !matches!(c.state, CouncilState::Ready | CouncilState::Failed),
                Error::<T>::WrongStep
            );
            ensure!(Self::now() >= c.step_ends, Error::<T>::StepNotOver);
            match c.state {
                CouncilState::Joining => {
                    let late: Vec<u16> = Self::numbers(&c)
                        .filter(|(slot, _)| c.box_keys.get(*slot).is_some_and(Option::is_none))
                        .map(|(_, j)| j)
                        .collect();
                    for j in late {
                        Self::leave_out(council, &mut c, j, Fault::NoBoxKey);
                    }
                    if !Self::fail_if_few(council, &mut c) {
                        c.state = CouncilState::Dealing;
                        c.step_ends = Self::step_end();
                    }
                }
                CouncilState::Dealing => {
                    let late: Vec<u16> = Self::numbers(&c)
                        .filter(|(slot, _)| {
                            c.out.get(*slot).is_some_and(Option::is_none)
                                && !c.dealt.get(*slot).copied().unwrap_or(true)
                        })
                        .map(|(_, j)| j)
                        .collect();
                    for j in late {
                        Self::leave_out(council, &mut c, j, Fault::NoDeal);
                    }
                    if !Self::fail_if_few(council, &mut c) {
                        c.state = CouncilState::Checking;
                        c.step_ends = Self::step_end();
                    }
                }
                CouncilState::Checking => Self::after_checks(council, &mut c)?,
                CouncilState::Answering => {
                    let silent: Vec<u16> = Self::numbers(&c)
                        .filter(|(slot, j)| {
                            c.out.get(*slot).is_some_and(Option::is_none)
                                && Complaints::<T>::get(council, j)
                                    .iter()
                                    .any(|k| k.answer.is_none())
                        })
                        .map(|(_, j)| j)
                        .collect();
                    for j in silent {
                        Self::leave_out(council, &mut c, j, Fault::NoAnswer);
                    }
                    Self::finish(council, &mut c)?;
                }
                CouncilState::Ready | CouncilState::Failed => {
                    return Err(Error::<T>::WrongStep.into())
                }
            }
            Councils::<T>::insert(council, c);
            Ok(())
        }

        /// Opens a poll now, for `duration` seconds: question, options, how
        /// many to choose; census and election key as they stand now. The
        /// proposal and its research basis may be empty (a plain question);
        /// each holds at most `voting.max_text` bytes.
        #[pallet::call_index(6)]
        // The texts and the version in use are not in the benchmark yet.
        #[pallet::weight(T::WeightInfo::create_poll(part(options.len(), T::MaxOptions::get()))
            .saturating_add(T::DbWeight::get().reads_writes(2, 2)))]
        pub fn create_poll(
            origin: OriginFor<T>,
            council: u32,
            question: Vec<u8>,
            options: Vec<Vec<u8>>,
            min: u8,
            max: u8,
            duration: u64,
            proposal: Vec<u8>,
            basis: Vec<u8>,
        ) -> DispatchResult {
            T::PollOrigin::ensure_origin(origin)?;
            Self::open_poll(
                council, question, options, min, max, duration, proposal, basis,
            )
            .map(|_| ())
        }

        /// A ballot: no signer, no account. Taken when every proof holds and
        /// it is the voter's next round; it replaces the voter's ballot.
        #[pallet::call_index(7)]
        #[pallet::weight(T::WeightInfo::cast(part(ballot.choices.len(), T::MaxOptions::get())))]
        pub fn cast(origin: OriginFor<T>, poll: u32, ballot: Ballot) -> DispatchResult {
            ensure_none(origin)?;
            Self::block_has_room()?;
            let (mut p, old) = Self::check_cast(poll, &ballot)?;
            let choices: BoundedVec<Ciphertext, T::MaxOptions> =
                BoundedVec::try_from(ballot.choices.clone()).map_err(|_| Error::<T>::Encoding)?;
            let sum = T::Count::replace(
                &Tally::<T>::get(poll),
                old.as_ref().map(|o| o.choices.as_slice()),
                &choices,
            )
            .map_err(|_| Error::<T>::Encoding)?;
            Tally::<T>::insert(
                poll,
                BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(sum),
            );
            if old.is_none() {
                Slots::<T>::insert(poll, p.voters, ballot.nullifier);
                p.voters = p.voters.saturating_add(1);
                Polls::<T>::insert(poll, p);
            }
            LastCast::<T>::insert(poll, ballot.nullifier, &choices);
            Ballots::<T>::insert(
                poll,
                ballot.nullifier,
                StoredBallot::<T> {
                    choices,
                    round: ballot.round,
                },
            );
            Fresh::<T>::mutate(|fresh| {
                if !fresh
                    .iter()
                    .any(|(q, n)| *q == poll && *n == ballot.nullifier)
                {
                    let _ = fresh.try_push((poll, ballot.nullifier));
                }
            });
            let (block, count) = BallotsInBlock::<T>::get();
            let now = frame_system::Pallet::<T>::block_number();
            BallotsInBlock::<T>::put((
                now,
                if block == now {
                    count.saturating_add(1)
                } else {
                    1
                },
            ));
            Self::deposit_event(Event::BallotCast { poll });
            Ok(())
        }

        /// The block author's re-encryption of stored ballots, each with a
        /// proof that only zero was added. An inherent: once per block.
        #[pallet::call_index(8)]
        #[pallet::weight((
            T::WeightInfo::reencrypt(
                part(items.len(), T::ReencryptPerBlock::get()),
                part(
                    items.iter().map(|i| i.choices.len()).max().unwrap_or(0),
                    T::MaxOptions::get(),
                ),
            ),
            DispatchClass::Mandatory
        ))]
        pub fn reencrypt(origin: OriginFor<T>, items: Vec<Reencryption>) -> DispatchResult {
            ensure_none(origin)?;
            let now = frame_system::Pallet::<T>::block_number();
            ensure!(LastReencryption::<T>::get() != Some(now), Error::<T>::Twice);
            ensure!(
                u32::try_from(items.len()).is_ok_and(|n| n <= T::ReencryptPerBlock::get()),
                Error::<T>::BlockFull
            );
            let time = Self::now();
            for item in &items {
                let p = Polls::<T>::get(item.poll).ok_or(Error::<T>::UnknownPoll)?;
                ensure!(time < p.closes, Error::<T>::NotOpen);
                let mut stored =
                    Ballots::<T>::get(item.poll, item.nullifier).ok_or(Error::<T>::UnknownPoll)?;
                ensure!(
                    item.choices.len() == stored.choices.len()
                        && item.proofs.len() == stored.choices.len(),
                    Error::<T>::Encoding
                );
                let key = p.key.decode().map_err(|_| Error::<T>::Encoding)?;
                let context = Self::ballot_context(&p.scope, &item.nullifier);
                for (option, ((old, new), proof)) in stored
                    .choices
                    .iter()
                    .zip(&item.choices)
                    .zip(&item.proofs)
                    .enumerate()
                {
                    let option = u32::try_from(option).map_err(|_| Error::<T>::Encoding)?;
                    elgamal::verify_reencryption(&key, old, new, &context, option, proof)
                        .map_err(|_| Error::<T>::BallotProof)?;
                }
                let sum = T::Count::replace(
                    &Tally::<T>::get(item.poll),
                    Some(&stored.choices),
                    &item.choices,
                )
                .map_err(|_| Error::<T>::Encoding)?;
                Tally::<T>::insert(
                    item.poll,
                    BoundedVec::<Ciphertext, T::MaxOptions>::truncate_from(sum),
                );
                // A ballot cast before `LastCast` was kept (spec 26): from
                // here on it no longer holds what was cast.
                if !LastCast::<T>::contains_key(item.poll, item.nullifier) {
                    LastCast::<T>::insert(item.poll, item.nullifier, &stored.choices);
                }
                stored.choices = BoundedVec::truncate_from(item.choices.clone());
                Ballots::<T>::insert(item.poll, item.nullifier, stored);
            }
            Fresh::<T>::mutate(|fresh| {
                fresh.retain(|(q, n)| !items.iter().any(|i| i.poll == *q && i.nullifier == *n))
            });
            LastReencryption::<T>::put(now);
            Self::deposit_event(Event::Reencrypted {
                count: u32::try_from(items.len()).unwrap_or(u32::MAX),
            });
            Ok(())
        }

        /// A trustee's decryption of a closed poll's sum (`tally`: its
        /// fingerprint, [`trustee::tally_digest`]), with proofs, and – when
        /// enough trustees decrypted – the counts it found. The chain checks
        /// the counts; it publishes them once right. A decryption of the
        /// poll's sum whose proof fails is proven cheating: the trustee is
        /// left out of its council for good, and only that is kept.
        #[pallet::call_index(9)]
        #[pallet::weight(T::WeightInfo::decrypt(part(partials.len(), T::MaxOptions::get())))]
        pub fn decrypt(
            origin: OriginFor<T>,
            poll: u32,
            tally: [u8; 32],
            partials: Vec<Partial>,
            counts: Option<Vec<u64>>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let mut p = Polls::<T>::get(poll).ok_or(Error::<T>::UnknownPoll)?;
            ensure!(p.result.is_none(), Error::<T>::Counted);
            let now = Self::now();
            ensure!(
                now >= p.closes && now < p.closes.saturating_add(T::CountWindow::get()),
                Error::<T>::NotCountable
            );
            let mut c = Councils::<T>::get(p.council).ok_or(Error::<T>::UnknownCouncil)?;
            let (_, j) = Self::trustee_in(&c, &who)?;
            let sum = Tally::<T>::get(poll);
            ensure!(trustee::tally_digest(&sum) == tally, Error::<T>::StaleTally);
            let tally = sum;
            if tally.is_empty() {
                // nobody voted: nothing to decrypt
                let zeros = alloc::vec![0u64; p.options.len()];
                p.result = Some(BoundedVec::truncate_from(zeros.clone()));
                Polls::<T>::insert(poll, p);
                Self::deposit_event(Event::Counted {
                    poll,
                    counts: zeros,
                });
                return Ok(());
            }
            let share = ShareKeys::<T>::get(p.council, j).ok_or(Error::<T>::NotATrustee)?;
            if partials.len() != tally.len() {
                return Err(Error::<T>::Encoding.into());
            }
            if T::Count::check_partials(&p.scope.0, j, &share, &tally, &partials).is_err() {
                Self::leave_out(p.council, &mut c, j, Fault::WrongDecryption { poll });
                if c.state == CouncilState::Ready {
                    Self::fail_if_few(p.council, &mut c);
                }
                Councils::<T>::insert(p.council, c);
                return Ok(());
            }
            Partials::<T>::insert(
                poll,
                j,
                BoundedVec::<Partial, T::MaxOptions>::try_from(partials)
                    .map_err(|_| Error::<T>::Encoding)?,
            );
            Self::deposit_event(Event::Decrypted { poll, trustee: j });
            let Some(counts) = counts else {
                return Ok(());
            };
            let all: Vec<(u16, BoundedVec<Partial, T::MaxOptions>)> =
                Partials::<T>::iter_prefix(poll).collect();
            ensure!(
                all.len() >= usize::from(c.threshold),
                Error::<T>::TooFewTrustees
            );
            let by: Vec<(u16, &[Partial])> =
                all.iter().map(|(j, ps)| (*j, ps.as_slice())).collect();
            ensure!(
                counts.iter().all(|n| *n <= u64::from(p.voters)),
                Error::<T>::WrongCount
            );
            T::Count::check_result(&tally, &by, c.threshold, &counts)
                .map_err(|_| Error::<T>::WrongCount)?;
            p.result =
                Some(BoundedVec::try_from(counts.clone()).map_err(|_| Error::<T>::WrongCount)?);
            Polls::<T>::insert(poll, p);
            Self::deposit_event(Event::Counted { poll, counts });
            Ok(())
        }
    }

    #[pallet::validate_unsigned]
    impl<T: Config> ValidateUnsigned for Pallet<T> {
        type Call = Call<T>;

        /// A ballot enters the pool when every proof holds and it is the
        /// voter's next round. One per voter and round (`provides`).
        fn validate_unsigned(_source: TransactionSource, call: &Self::Call) -> TransactionValidity {
            let Call::cast { poll, ballot } = call else {
                return InvalidTransaction::Call.into();
            };
            match Self::check_cast(*poll, ballot) {
                Ok(_) => ValidTransaction::with_tag_prefix("CapitaBallot")
                    .priority(T::UnsignedPriority::get())
                    .and_provides((poll, ballot.nullifier, ballot.round))
                    .longevity(64)
                    .propagate(true)
                    .build(),
                Err(e) => Self::refusal(e).into(),
            }
        }

        /// Right before it runs: also the room in the block. A full block is
        /// no fault of the ballot: it waits for the next one.
        /// The block author's inherent is checked when it runs (every proof);
        /// it never comes through the pool ([`Self::validate_unsigned`]).
        fn pre_dispatch(call: &Self::Call) -> Result<(), TransactionValidityError> {
            let Call::cast { poll, ballot } = call else {
                return match call {
                    Call::reencrypt { .. } => Ok(()),
                    _ => Err(InvalidTransaction::Call.into()),
                };
            };
            if Self::block_has_room().is_err() {
                return Err(InvalidTransaction::ExhaustsResources.into());
            }
            Self::check_cast(*poll, ballot)
                .map(|_| ())
                .map_err(|e| Self::refusal(e).into())
        }
    }

    #[pallet::inherent]
    impl<T: Config> ProvideInherent for Pallet<T> {
        type Call = Call<T>;
        type Error = sp_inherents::MakeFatalError<()>;
        const INHERENT_IDENTIFIER: InherentIdentifier = INHERENT_IDENTIFIER;

        /// From the node's seed: fresh ballots first, then random ones of
        /// open polls. No seed (a node that does not re-encrypt) or nothing
        /// to do: no inherent.
        fn create_inherent(data: &InherentData) -> Option<Self::Call> {
            let seed: [u8; 32] = data.get_data(&INHERENT_IDENTIFIER).ok().flatten()?;
            let items = Self::plan_reencryption(&seed);
            if items.is_empty() {
                None
            } else {
                Some(Call::reencrypt { items })
            }
        }

        fn is_inherent(call: &Self::Call) -> bool {
            matches!(call, Call::reencrypt { .. })
        }
    }

    impl<T: Config> Pallet<T> {
        /// Seconds of the chain's clock.
        pub fn now() -> u64 {
            T::Time::now().as_secs()
        }

        /// The hash of the chain's first block: part of every scope and
        /// council context.
        pub fn chain() -> [u8; 32] {
            let genesis = frame_system::Pallet::<T>::block_hash(BlockNumberFor::<T>::zero());
            let mut out = [0u8; 32];
            for (to, from) in out.iter_mut().zip(genesis.as_ref()) {
                *to = *from;
            }
            out
        }

        /// The context of a council's proofs and boxes.
        pub fn council_context(council: u32) -> [u8; 32] {
            trustee::council_context(&Self::chain(), council)
        }

        /// The context of a ballot's re-encryption proofs.
        pub fn ballot_context(scope: &Field32, nullifier: &Field32) -> Vec<u8> {
            let mut out = scope.0.to_vec();
            out.extend_from_slice(&nullifier.0);
            out
        }

        /// What a phone needs to make a ballot for `poll`.
        pub fn context(poll: &Poll<T>) -> PollContext {
            PollContext {
                scope: poll.scope,
                key: poll.key,
                root: poll.root,
                options: u8::try_from(poll.options.len()).unwrap_or(u8::MAX),
                min: poll.min,
                max: poll.max,
            }
        }

        /// The leaves of a poll's census as they were at its opening, in
        /// order; emptied ones as zero. What a phone rebuilds the tree
        /// from.
        pub fn census_of(poll: &Poll<T>) -> Vec<Field32> {
            let mut out = Vec::new();
            let pages = poll.census_size.div_ceil(PAGE);
            for page in 0..pages {
                for leaf in Leaves::<T>::get(page) {
                    if u32::try_from(out.len()).is_ok_and(|n| n >= poll.census_size) {
                        break;
                    }
                    out.push(if leaf.in_force(poll.census_version) {
                        leaf.commitment
                    } else {
                        Field32::default()
                    });
                }
            }
            out
        }

        fn trustee_index(
            c: &Council<T>,
            who: &T::AccountId,
        ) -> Result<(usize, u16), DispatchError> {
            let slot = c
                .trustees
                .iter()
                .position(|t| t == who)
                .ok_or(Error::<T>::NotATrustee)?;
            let j = u16::try_from(slot.saturating_add(1)).map_err(|_| Error::<T>::NotATrustee)?;
            Ok((slot, j))
        }

        /// [`Self::trustee_index`] of a trustee not left out.
        fn trustee_in(c: &Council<T>, who: &T::AccountId) -> Result<(usize, u16), DispatchError> {
            let (slot, j) = Self::trustee_index(c, who)?;
            ensure!(
                c.out.get(slot).is_some_and(Option::is_none),
                Error::<T>::LeftOut
            );
            Ok((slot, j))
        }

        /// Slot (0-based) and number (1-based) of every trustee.
        fn numbers(c: &Council<T>) -> impl Iterator<Item = (usize, u16)> {
            (0..c.trustees.len()).filter_map(|slot| {
                u16::try_from(slot.saturating_add(1))
                    .ok()
                    .map(|j| (slot, j))
            })
        }

        /// The numbers of the trustees left in.
        pub fn left_in(c: &Council<T>) -> Vec<u16> {
            Self::numbers(c)
                .filter(|(slot, _)| c.out.get(*slot).is_some_and(Option::is_none))
                .map(|(_, j)| j)
                .collect()
        }

        /// Whether every trustee left in has done the step `done` marks.
        fn all_in(c: &Council<T>, done: &[bool]) -> bool {
            c.out
                .iter()
                .zip(done)
                .all(|(out, done)| out.is_some() || *done)
        }

        /// When the next step ends.
        fn step_end() -> u64 {
            Self::now().saturating_add(T::CouncilStep::get())
        }

        /// Leaves trustee `j` out of the council, for good, and says why.
        fn leave_out(council: u32, c: &mut Council<T>, j: u16, fault: Fault) {
            let Some(slot) = usize::from(j).checked_sub(1) else {
                return;
            };
            if let (Some(entry @ None), Some(account)) = (c.out.get_mut(slot), c.trustees.get(slot))
            {
                *entry = Some(fault);
                Self::deposit_event(Event::TrusteeLeftOut {
                    council,
                    trustee: j,
                    account: account.clone(),
                    fault,
                });
            }
        }

        /// Fails the council when fewer than `threshold` trustees are left
        /// in. Answers whether it did.
        fn fail_if_few(council: u32, c: &mut Council<T>) -> bool {
            if Self::left_in(c).len() < usize::from(c.threshold) {
                c.state = CouncilState::Failed;
                Self::deposit_event(Event::CouncilFailed { council });
                true
            } else {
                false
            }
        }

        /// After the checks: the accused dealers answer, or – no complaint
        /// open – the key stands.
        fn after_checks(council: u32, c: &mut Council<T>) -> DispatchResult {
            if Self::open_complaints(council, c) {
                c.state = CouncilState::Answering;
                c.step_ends = Self::step_end();
                Ok(())
            } else {
                Self::finish(council, c)
            }
        }

        /// Whether a dealer left in has a complaint without answer.
        fn open_complaints(council: u32, c: &Council<T>) -> bool {
            Self::left_in(c).iter().any(|i| {
                Complaints::<T>::get(council, i)
                    .iter()
                    .any(|k| k.answer.is_none())
            })
        }

        /// While answering: finishes once no complaint is open.
        fn finish_if_settled(council: u32, c: &mut Council<T>) -> DispatchResult {
            if Self::open_complaints(council, c) {
                Ok(())
            } else {
                Self::finish(council, c)
            }
        }

        /// The end of the key generation: the election key and the public
        /// shares from the deals of the trustees left in – or failure, when
        /// fewer than `threshold` are left.
        pub fn finish(council: u32, c: &mut Council<T>) -> DispatchResult {
            if Self::fail_if_few(council, c) {
                return Ok(());
            }
            let qual = Self::left_in(c);
            let deals: Vec<Vec<Point>> = qual
                .iter()
                .map(|i| {
                    Deals::<T>::get(council, i)
                        .map(|d| d.commitments.into_inner())
                        .unwrap_or_default()
                })
                .collect();
            let views: Vec<&[Point]> = deals.iter().map(Vec::as_slice).collect();
            let key = trustee::election_key(&views).map_err(|_| Error::<T>::Encoding)?;
            for j in &qual {
                let share = trustee::share_key(&views, *j).map_err(|_| Error::<T>::Encoding)?;
                ShareKeys::<T>::insert(council, j, share);
            }
            c.key = Some(key);
            c.state = CouncilState::Ready;
            Self::deposit_event(Event::CouncilReady { council });
            Ok(())
        }

        /// Takes the question of a poll away: it broke the law, or named
        /// somebody. No proof hangs on it; everything else stays.
        pub fn blank_question(poll: u32) {
            Polls::<T>::mutate(poll, |p| {
                if let Some(p) = p {
                    p.question = BoundedVec::new();
                }
            });
        }

        /// Opens a poll as [`Pallet::create_poll`] does, for whoever the
        /// runtime lets do it (a petition whose time has come).
        pub fn open_poll(
            council: u32,
            question: Vec<u8>,
            options: Vec<Vec<u8>>,
            min: u8,
            max: u8,
            duration: u64,
            proposal: Vec<u8>,
            basis: Vec<u8>,
        ) -> Result<u32, DispatchError> {
            let c = Councils::<T>::get(council).ok_or(Error::<T>::UnknownCouncil)?;
            ensure!(c.state == CouncilState::Ready, Error::<T>::WrongStep);
            let key = c.key.ok_or(Error::<T>::WrongStep)?;
            ensure!(!VerifyingKey::<T>::get().is_empty(), Error::<T>::NoKey);
            let text = options
                .iter()
                .fold(question.len(), |sum, o| sum.saturating_add(o.len()));
            ensure!(
                !question.is_empty()
                    && options.len() >= 2
                    && options.iter().all(|o| !o.is_empty())
                    && u32::try_from(text).is_ok_and(|t| t <= T::MaxText::get()),
                Error::<T>::Text
            );
            let texts = PollText::<T> {
                proposal: BoundedVec::try_from(proposal).map_err(|_| Error::<T>::Text)?,
                basis: BoundedVec::try_from(basis).map_err(|_| Error::<T>::Text)?,
            };
            let count = u8::try_from(options.len()).map_err(|_| Error::<T>::Text)?;
            ensure!(u32::from(count) <= T::MaxOptions::get(), Error::<T>::Text);
            ensure!(min >= 1 && min <= max && max <= count, Error::<T>::Choices);
            ensure!(
                duration >= T::MinDuration::get() && duration <= T::MaxDuration::get(),
                Error::<T>::Duration
            );
            let options: Vec<BoundedVec<u8, T::MaxText>> = options
                .into_iter()
                .map(|o| BoundedVec::try_from(o).map_err(|_| Error::<T>::Text))
                .collect::<Result<_, _>>()?;
            let id = NextPoll::<T>::get();
            let opens = Self::now();
            let poll = Poll::<T> {
                council,
                question: BoundedVec::try_from(question).map_err(|_| Error::<T>::Text)?,
                options: BoundedVec::try_from(options).map_err(|_| Error::<T>::Text)?,
                min,
                max,
                opens,
                closes: opens.saturating_add(duration),
                root: Root::<T>::get(),
                census_size: LeafCount::<T>::get(),
                census_version: CensusVersion::<T>::get(),
                scope: census::scope(&Self::chain(), id),
                key,
                voters: 0,
                result: None,
                eligible: Voters::<T>::get(),
            };
            Self::keep(poll.census_version, poll.closes)?;
            OpenPolls::<T>::try_mutate(|open| open.try_push(id))
                .map_err(|_| Error::<T>::TooManyPolls)?;
            Polls::<T>::insert(id, poll);
            if !texts.proposal.is_empty() || !texts.basis.is_empty() {
                PollTexts::<T>::insert(id, texts);
            }
            NextPoll::<T>::put(id.saturating_add(1));
            Self::deposit_event(Event::PollCreated { poll: id });
            Ok(id)
        }

        /// The newest council whose election key stands, among the last few.
        #[must_use]
        pub fn ready_council() -> Option<u32> {
            let next = NextCouncil::<T>::get();
            (next.saturating_sub(COUNCILS_LOOKED_AT)..next)
                .rev()
                .find(|c| Councils::<T>::get(c).is_some_and(|c| c.state == CouncilState::Ready))
        }

        /// The version of the census something open rests on until `until`
        /// (seconds) stays readable so long.
        pub fn keep(version: u32, until: u64) -> DispatchResult {
            InUse::<T>::try_mutate(|kept| {
                if let Some((_, end)) = kept.iter_mut().find(|(v, _)| *v == version) {
                    *end = until.max(*end);
                    return Ok(());
                }
                kept.try_push((version, until))
            })
            .map_err(|_| Error::<T>::TooManyPolls.into())
        }

        /// The leaf for a new voter: the one emptied longest ago, once
        /// nothing open rests on what it held; otherwise a new one.
        fn free_leaf() -> Result<u32, DispatchError> {
            let (first, end) = EmptiedEnds::<T>::get();
            if let Some((leaf, emptied)) = Emptied::<T>::get(first) {
                // Whoever was emptied later is held by the same versions.
                if InUse::<T>::get().iter().all(|(v, _)| *v >= emptied) {
                    Emptied::<T>::remove(first);
                    EmptiedEnds::<T>::put((first.wrapping_add(1), end));
                    return Ok(leaf);
                }
            }
            let index = LeafCount::<T>::get();
            let depth = T::CensusDepth::get();
            ensure!(
                depth >= 32 || u64::from(index) < (1u64 << depth),
                Error::<T>::CensusFull
            );
            LeafCount::<T>::put(index.saturating_add(1));
            Ok(index)
        }

        /// Puts a fingerprint into the free leaf `index`.
        fn fill(index: u32, commitment: Field32, version: u32) -> DispatchResult {
            let at = usize::try_from(index % PAGE).map_err(|_| Error::<T>::CensusFull)?;
            Leaves::<T>::try_mutate(index / PAGE, |leaves| {
                let leaf = Leaf {
                    commitment,
                    placed: version,
                    removed: None,
                };
                if let Some(held) = leaves.get_mut(at) {
                    ensure!(held.removed.is_some(), Error::<T>::CensusFull);
                    *held = leaf;
                    return Ok(());
                }
                ensure!(leaves.len() == at, Error::<T>::CensusFull);
                leaves
                    .try_push(leaf)
                    .map_err(|_| Error::<T>::CensusFull.into())
            })
        }

        /// Empties leaf `index` and answers the new root of the tree.
        fn empty(
            p: &census::Poseidon,
            zeros: &[census::Fr],
            index: u32,
            version: u32,
        ) -> Result<census::Fr, DispatchError> {
            let at = usize::try_from(index % PAGE).map_err(|_| Error::<T>::CensusFull)?;
            Leaves::<T>::mutate(index / PAGE, |leaves| {
                if let Some(leaf) = leaves.get_mut(at) {
                    leaf.removed = Some(version);
                }
            });
            EmptiedEnds::<T>::mutate(|(_, end)| {
                Emptied::<T>::insert(*end, (index, version));
                *end = end.wrapping_add(1);
            });
            Voters::<T>::mutate(|n| *n = n.saturating_sub(1));
            Self::set_node_path(p, zeros, index, census::empty())
        }

        fn zeros() -> Vec<census::Fr> {
            Zeros::<T>::get()
                .iter()
                .filter_map(|z| z.decode().ok())
                .collect()
        }

        /// `person` votes no longer and leaves the census with one of the
        /// next blocks: for good (`true`) when the account was moved to
        /// another key; otherwise – closed, or the verification ended or
        /// fell below what voters need – unless they are a voter again by
        /// then. Polls already open keep the census of their opening.
        pub fn leaves(person: [u8; 32], for_good: bool) {
            if let Some(Place { leaf, .. }) = LeafOf::<T>::get(person) {
                let for_good = for_good || Leaving::<T>::get(person).is_some_and(|(_, was)| was);
                Leaving::<T>::insert(person, (leaf, for_good));
            }
        }

        /// `person` is a voter until `until`: that is when to look again, if
        /// they are in the census.
        pub fn look_at(person: [u8; 32], until: u64) {
            if LeafOf::<T>::contains_key(person) {
                LookAgain::<T>::insert(until.to_be_bytes(), person, ());
            }
        }

        /// The person known as `before` is known as `now`: one place in the
        /// census, not a second one under the new name.
        pub fn renamed(before: [u8; 32], now: [u8; 32]) {
            let Some(leaf) = LeafOf::<T>::get(before) else {
                return;
            };
            if LeafOf::<T>::contains_key(now) {
                return Self::leaves(before, true);
            }
            LeafOf::<T>::remove(before);
            LeafOf::<T>::insert(now, leaf);
            if let Some(waits) = Leaving::<T>::take(before) {
                Leaving::<T>::insert(now, waits);
            }
            if let Some(until) = T::Persons::until(&now) {
                Self::look_at(now, until);
            }
        }

        /// What [`Pallet::leaves`] and [`Pallet::renamed`] cost together,
        /// with the look at the person (at most six reads).
        #[must_use]
        pub fn leaving_weight() -> Weight {
            T::DbWeight::get().reads_writes(12, 6)
        }

        /// Looks at the persons whose verification was to end by `now`, a
        /// few in each block: renewed, there is a later time to look; ended,
        /// they leave the census.
        fn look_again(now: u64) -> Weight {
            let due: Vec<_> = LookAgain::<T>::iter_keys()
                .take(crate::LEAVING_PER_BLOCK)
                .take_while(|(at, _)| u64::from_be_bytes(*at) <= now)
                .collect();
            let mut spent = T::DbWeight::get().reads(1);
            for (at, person) in due {
                spent = spent.saturating_add(Self::leaving_weight());
                LookAgain::<T>::remove(at, person);
                if !LeafOf::<T>::contains_key(person) {
                    continue;
                }
                match T::Persons::until(&person) {
                    Some(until) => LookAgain::<T>::insert(until.to_be_bytes(), person, ()),
                    None => Self::leaves(person, false),
                }
            }
            spent
        }

        /// Empties the leaves of at most [`LEAVING_PER_BLOCK`] persons.
        fn empty_leaves() -> Weight {
            let look = T::DbWeight::get().reads(1);
            let gone: Vec<_> = Leaving::<T>::iter()
                .take(crate::LEAVING_PER_BLOCK)
                .collect();
            if gone.is_empty() {
                return look;
            }
            let (p, zeros) = (census::poseidon(), Self::zeros());
            let version = CensusVersion::<T>::get().saturating_add(1);
            let mut spent = look;
            let mut changed = false;
            for (person, (leaf, for_good)) in gone {
                Leaving::<T>::remove(person);
                spent = spent.saturating_add(Self::leaving_weight());
                if !for_good && T::Persons::until(&person).is_some() {
                    continue; // renewed in time
                }
                // As much as joining anew costs, which empties one and fills one.
                spent = spent.saturating_add(T::WeightInfo::register());
                let emptied = with_storage_layer(|| Self::empty(&p, &zeros, leaf, version));
                if let Ok(root) = emptied {
                    LeafOf::<T>::remove(person);
                    Root::<T>::put(Field32::of(&root));
                    changed = true;
                }
            }
            if !changed {
                return spent;
            }
            CensusVersion::<T>::put(version);
            Self::deposit_event(Event::CensusChanged {
                voters: Voters::<T>::get(),
            });
            spent
        }

        fn set_node_path(
            p: &census::Poseidon,
            zeros: &[census::Fr],
            index: u32,
            value: census::Fr,
        ) -> Result<census::Fr, DispatchError> {
            census::update(
                p,
                zeros,
                T::CensusDepth::get(),
                index,
                value,
                |level, i| Nodes::<T>::get(level, i).and_then(|n| n.decode().ok()),
                |level, i, v| Nodes::<T>::insert(level, i, Field32::of(&v)),
            )
            .map_err(|_| Error::<T>::CensusFull.into())
        }

        fn block_has_room() -> DispatchResult {
            let (block, count) = BallotsInBlock::<T>::get();
            let full = block == frame_system::Pallet::<T>::block_number()
                && count >= T::BallotsPerBlock::get();
            ensure!(!full, Error::<T>::BlockFull);
            Ok(())
        }

        /// Everything that decides whether a ballot is taken, without
        /// changing anything: the poll and the voter's earlier ballot.
        /// Cheap checks first, the proofs last.
        #[allow(clippy::type_complexity)]
        pub fn check_cast(
            poll: u32,
            ballot: &Ballot,
        ) -> Result<(Poll<T>, Option<StoredBallot<T>>), DispatchError> {
            let p = Polls::<T>::get(poll).ok_or(Error::<T>::NotOpen)?;
            let now = Self::now();
            ensure!(now >= p.opens && now < p.closes, Error::<T>::NotOpen);
            let old = Ballots::<T>::get(poll, ballot.nullifier);
            let next = old.as_ref().map_or(1, |o| o.round.saturating_add(1));
            ensure!(ballot.round == next, Error::<T>::Round);
            ensure!(
                u16::from(ballot.round) <= u16::from(T::MaxRevotes::get()).saturating_add(1),
                Error::<T>::Revotes
            );
            let key = VerifyingKey::<T>::get();
            ensure!(!key.is_empty(), Error::<T>::NoKey);
            // A ballot from before `LastCast` was kept (spec 26) holds
            // what was cast until its next re-encryption, which notes it.
            let previous = old.as_ref().map(|o| {
                LastCast::<T>::get(poll, ballot.nullifier).unwrap_or_else(|| o.choices.clone())
            });
            ballot
                .verify::<T::Membership>(
                    &Self::context(&p),
                    previous.as_ref().map(|c| c.as_slice()),
                    &key,
                )
                .map_err(|_| Error::<T>::BallotProof)?;
            Ok((p, old))
        }

        fn refusal(error: DispatchError) -> InvalidTransaction {
            let code = if error == Error::<T>::NotOpen.into() {
                refusal::NOT_OPEN
            } else if error == Error::<T>::Round.into() {
                return InvalidTransaction::Stale;
            } else if error == Error::<T>::Revotes.into() {
                refusal::REVOTES
            } else {
                refusal::PROOF
            };
            InvalidTransaction::Custom(code)
        }

        /// The ballots the block author re-encrypts with `seed`: changed
        /// ones first, then random ones of open polls.
        pub fn plan_reencryption(seed: &[u8; 32]) -> Vec<Reencryption> {
            let most = usize::try_from(T::ReencryptPerBlock::get()).unwrap_or(0);
            let now = Self::now();
            let mut picked: Vec<(u32, Field32)> = Vec::new();
            for (poll, nullifier) in Fresh::<T>::get() {
                if picked.len() >= most {
                    break;
                }
                if Polls::<T>::get(poll).is_some_and(|p| now < p.closes) {
                    picked.push((poll, nullifier));
                }
            }
            let open = OpenPolls::<T>::get();
            let mut round: u32 = 0;
            while picked.len() < most
                && !open.is_empty()
                && round < T::ReencryptPerBlock::get().saturating_mul(2)
            {
                let draw =
                    sp_io::hashing::blake2_256(&(b"capita-ballot/pick", seed, round).encode());
                round = round.saturating_add(1);
                let number = u32::from_le_bytes([draw[0], draw[1], draw[2], draw[3]]);
                let slot_number = u32::from_le_bytes([draw[4], draw[5], draw[6], draw[7]]);
                let Some(poll) = open
                    .get(usize::try_from(number).unwrap_or(0) % open.len())
                    .copied()
                else {
                    continue;
                };
                let Some(p) = Polls::<T>::get(poll) else {
                    continue;
                };
                if p.voters == 0 || now >= p.closes {
                    continue;
                }
                let Some(nullifier) = Slots::<T>::get(poll, slot_number % p.voters) else {
                    continue;
                };
                if !picked.contains(&(poll, nullifier)) {
                    picked.push((poll, nullifier));
                }
            }
            picked
                .into_iter()
                .filter_map(|(poll, nullifier)| {
                    let p = Polls::<T>::get(poll)?;
                    let stored = Ballots::<T>::get(poll, nullifier)?;
                    let key = p.key.decode().ok()?;
                    let context = Self::ballot_context(&p.scope, &nullifier);
                    let mut choices = Vec::new();
                    let mut proofs = Vec::new();
                    for (option, old) in stored.choices.iter().enumerate() {
                        let (new, proof) = elgamal::reencrypt_from_seed(
                            &key,
                            old,
                            &context,
                            u32::try_from(option).ok()?,
                            seed,
                        )
                        .ok()?;
                        choices.push(new);
                        proofs.push(proof);
                    }
                    Some(Reencryption {
                        poll,
                        nullifier,
                        choices,
                        proofs,
                    })
                })
                .collect()
        }
    }
}
