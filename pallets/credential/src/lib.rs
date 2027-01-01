// Capita Money – pallet-capita-credential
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

//! # pallet-capita-credential
//!
//! Who is a person, on chain. The pallet keeps the public list of trusted
//! identity services (issuers) and accepts the claims they sign about the
//! holders of accounts. Design: `docs/adr/0011-identity-by-credentials.md`.
//!
//! The pallet decides nothing about a claim itself: `capita-credential`
//! checks it – the same code a service host runs. What the pallet adds is
//! what a host has to supply:
//! - **storage**: the issuer list, the claim that currently counts for each
//!   account, and every claim number seen (presented or taken back);
//! - **cryptography**: signature checks and the hash function of the node;
//! - **time**: the block timestamp;
//! - **authority**: who maintains the issuer list – an origin chosen by the
//!   runtime;
//! - **two neighbours**, each behind a trait: the identities of the chain
//!   ([`Memberships`]; on the test chain Duniter's identity and membership
//!   pallets) and the monetary rules ([`Rules`]; `pallet-capita`).
//!
//! A person presents a claim once ([`Pallet::present`]). From then on the
//! account is a member identity and carries the verification level of the
//! claim, until the claim expires, the issuer takes it back
//! ([`Pallet::revoke`]) or the issuer itself is struck off the list.
//!
//! A lost key: the person verifies again with a new account under a new
//! key and asks for the move ([`Pallet::request_move`]). The move waits
//! (`Config::MoveDelay`, a rule value); meanwhile the old key can stop it
//! ([`Pallet::stop_move`]) – then the account is locked for both sides
//! until the second check decides ([`Pallet::decide_move`], rules diary 15,
//! ADR 0028). Unstopped, anybody completes it
//! ([`Pallet::complete_move`]): person, money and membership go to the new
//! account, the old one is closed (`capita_core::recovery`).
//!
//! No personal data reaches the chain: a claim holds a person key (a keyed
//! hash, `docs/adr/0013-person-key.md`), a level, a country and numbered
//! attributes.
//!
//! Weights: measured by the benchmarks of every call (`benchmarking.rs`,
//! `weights.rs`), the dearest issuer and claim, the neighbours of the
//! runtime included.

#![cfg_attr(not(feature = "std"), no_std)]
// FRAME derives `Clone` for events and calls field by field. Clippy versions
// after 1.97 look into that generated code and report every `Copy` field.
#![allow(clippy::clone_on_copy)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarking;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
pub mod weights;
pub use weights::WeightInfo;

use capita_core::account::AccountStatus;
use capita_core::attributes::Attestation;
use capita_core::issuance::years::StepKind;
use capita_core::types::PersonId;
use capita_credential::check::Crypto;
use capita_credential::types::{PublicKey, Signature};
use frame_support::pallet_prelude::DispatchResult;

/// The identities of the chain, as far as this pallet needs them.
///
/// On the test chain Duniter's identity and membership pallets stand behind
/// it (`runtime/src/identity.rs`); any other identity pallet can.
pub trait Memberships<AccountId> {
    /// Makes the holder of `who` a member: creates the identity if there is
    /// none – under `name`, or a name derived from the account – and starts
    /// or renews the membership.
    fn grant(who: &AccountId, name: Option<&[u8]>) -> DispatchResult;
    /// Ends the membership of `who`, if there is one.
    fn withdraw(who: &AccountId);
    /// Ends the identity of `who` for good, without blame: its person
    /// moved to another account. Nothing follows for the account itself.
    fn retire(who: &AccountId);
}

/// The monetary rules, as far as this pallet needs them: `pallet-capita`.
pub trait Rules<AccountId> {
    /// Records what an identity service states about the holder of `who`.
    /// `None`: nothing counts any longer.
    fn attest(who: &AccountId, attestation: Option<Attestation>) -> DispatchResult;
    /// The life-cycle state of the account `who`, if it is open.
    fn status(who: &AccountId) -> Option<AccountStatus>;
    /// Whether an account can move to `who`: open, in normal operation, and
    /// nobody's yet.
    fn can_take(who: &AccountId) -> bool;
    /// Changes the life-cycle state of the account: locked when its
    /// identity was revoked or its move was stopped, and back.
    fn set_status(who: &AccountId, status: AccountStatus) -> DispatchResult;
    /// The account `person` holds, if any.
    fn holder(person: &PersonId) -> Option<AccountId>;
    /// Whether the account closed by itself after years without a
    /// verification (rule 20): its person comes back at once, also under a
    /// new key, for there is nothing in it a thief could want.
    fn rested(who: &AccountId) -> bool;
    /// Moves the account `from` to the account `to`, which the same person
    /// opened with a new key: person, money and everything accrued. `from`
    /// is closed. `attestation` is what an identity service now states
    /// about the holder of `to`.
    fn move_account(from: &AccountId, to: &AccountId, attestation: &Attestation) -> DispatchResult;
    /// Records that the holder of `who` proved a verification step (ADR
    /// 0120).
    fn prove(who: &AccountId, step: StepKind) -> DispatchResult;
    /// What [`Rules::prove`] costs.
    fn prove_weight() -> frame_support::weights::Weight;
    /// What the runtime does besides when a statement is recorded or an
    /// account moves (the census of voters).
    fn weight() -> frame_support::weights::Weight;
}

/// Accounts of children, led by a parent (ADR 0052): `pallet-capita-family`.
/// `()`: there are none.
pub trait Families<AccountId> {
    /// Whether the move of `from` under `claim` is a child passing the check
    /// itself. Such a move happens at once: the old key – the parent's –
    /// cannot stop it.
    fn leaves_home(from: &AccountId, claim: &capita_credential::types::Claim) -> bool;
    /// Whether `claim` is enough to ask for the move of `from` to the account
    /// it is made out to: the check of a child by a parent, made without a
    /// face, moves a child only into an account of a child.
    fn may_ask(from: &AccountId, claim: &capita_credential::types::Claim) -> bool;
    /// Whether the move of `from` that waits under `claim` may still happen,
    /// after `from` took a claim of its own.
    fn may_go(from: &AccountId, claim: &capita_credential::types::Claim) -> bool;
    /// The account `from` moved to `to`.
    fn moved(from: &AccountId, to: &AccountId);
    /// Whether the chain takes `claim` for `who`: one that says less than a
    /// document does counts only for a child, and for somebody others
    /// vouched for (ADR 0195). Asked right before the claim is recorded.
    fn admits(who: &AccountId, claim: &capita_credential::types::Claim) -> bool;
    /// What these cost a claim or a move.
    fn weight() -> frame_support::weights::Weight;
}

impl<AccountId> Families<AccountId> for () {
    fn leaves_home(_: &AccountId, _: &capita_credential::types::Claim) -> bool {
        false
    }
    fn may_ask(_: &AccountId, _: &capita_credential::types::Claim) -> bool {
        true
    }
    fn may_go(_: &AccountId, _: &capita_credential::types::Claim) -> bool {
        true
    }
    fn moved(_: &AccountId, _: &AccountId) {}
    fn admits(_: &AccountId, _: &capita_credential::types::Claim) -> bool {
        true
    }
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

/// What the benchmarks need from the runtime (`benchmarking.rs`).
#[cfg(feature = "runtime-benchmarks")]
pub trait BenchmarkHelper<AccountId> {
    /// Opens the account `who` with the monetary rules, so that
    /// [`Rules::attest`] can record a claim on it.
    fn open(who: &AccountId);
    /// Sets the clock of the chain to `secs` seconds.
    fn set_time(secs: u64);
}

/// Signature checks and hashing of the node the runtime runs on.
pub struct HostCrypto;

impl Crypto for HostCrypto {
    fn verify(key: &PublicKey, message: &[u8], signature: &Signature) -> bool {
        match (key, signature) {
            (PublicKey::Ed25519(key), Signature::Ed25519(signature)) => {
                sp_io::crypto::ed25519_verify(
                    &sp_core::ed25519::Signature::from_raw(*signature),
                    message,
                    &sp_core::ed25519::Public::from_raw(*key),
                )
            }
            (PublicKey::Sr25519(key), Signature::Sr25519(signature)) => {
                sp_io::crypto::sr25519_verify(
                    &sp_core::sr25519::Signature::from_raw(*signature),
                    message,
                    &sp_core::sr25519::Public::from_raw(*key),
                )
            }
            _ => false,
        }
    }

    fn hash(data: &[u8]) -> [u8; 32] {
        sp_io::hashing::blake2_256(data)
    }
}

#[frame_support::pallet]
pub mod pallet {
    use alloc::vec::Vec;

    use capita_core::account::AccountStatus;
    use capita_core::attributes::VerificationLevel;
    use capita_core::issuance::years::{step_stated, StepKind};
    use capita_core::types::{PersonId, Timestamp};
    use capita_credential::check::{attestation, check_claim, check_revocation, still_counts};
    use capita_credential::errors::CredentialError;
    use capita_credential::types::{
        Audience, Claim, Issuer, IssuerId, IssuerStatus, Revocation, Serial, Signature,
    };
    use frame_support::pallet_prelude::*;
    use frame_support::storage::with_storage_layer;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;
    use sp_runtime::traits::Zero;

    use super::{Families, HostCrypto, Memberships, Rules, WeightInfo};

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// What the runtime supplies. Account identifiers must be 32 bytes, the
    /// form a claim names its subject in.
    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>, AccountId: Into<[u8; 32]>>
    {
        /// The clock: block time (`pallet-timestamp`).
        type Time: UnixTime;
        /// Who maintains the list of trusted identity services.
        ///
        /// Offene Frage: F3 – identity providers; E1 – who decides.
        type RegistryOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// The identities of the chain.
        type Memberships: Memberships<Self::AccountId>;
        /// The monetary rules.
        type Rules: Rules<Self::AccountId>;
        /// The accounts of children.
        type Families: Families<Self::AccountId>;
        /// How long the move of an account to a new key waits, in seconds,
        /// so that the old key can stop it (`identity.key_move_delay` of
        /// the rules file). Zero: a move happens at once.
        ///
        /// Offene Frage: 2discuss M.
        #[pallet::constant]
        type MoveDelay: Get<u64>;
        /// Who decides a move the old key stopped: the second check of
        /// rules diary 15 – in the alpha the board of the Verein, later a
        /// second independent identity service.
        ///
        /// Offene Frage: ADR 0028 – who that is on the chain, and by when
        /// the decision must be made.
        type BoardOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Weights of the calls, measured by the benchmarks.
        type WeightInfo: WeightInfo;
        /// Readies accounts and the clock for the benchmarks.
        #[cfg(feature = "runtime-benchmarks")]
        type BenchmarkHelper: crate::BenchmarkHelper<Self::AccountId>;
    }

    /// A move the old key stopped: the account is locked for both sides
    /// until the second check decides.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
    pub struct Dispute {
        /// When the old key stopped the move.
        pub since: Timestamp,
        /// The state of the account before: it returns there if the move
        /// is refused or withdrawn.
        pub before: AccountStatus,
    }

    /// A move that waits: the account of a person is to go to another one,
    /// under a new key.
    #[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo)]
    pub struct PendingMove<AccountId> {
        /// The account the person opened with the new key.
        pub to: AccountId,
        /// What an identity service states about the holder of `to`.
        pub claim: Claim,
        /// The name the new identity is to carry, if one was chosen.
        pub name: Option<Vec<u8>>,
        /// When the move was asked for.
        pub requested_at: Timestamp,
        /// From when it can be completed.
        pub executable_at: Timestamp,
        /// Set once the old key stopped it: nothing completes the move but
        /// the second check.
        pub disputed: Option<Dispute>,
    }

    /// Why a move that waited did not happen.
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
    pub enum StopReason {
        /// The old key objected to the move of an account that could not
        /// have moved anyway (closed).
        ByOldKey,
        /// Whoever asked for it withdrew.
        Withdrawn,
        /// Its claim counts no longer: expired, taken back, or its issuer
        /// struck off the list.
        Lapsed,
        /// The old key objected, and the second check refused the move.
        Refused,
        /// The account it was to leave, or the one it was to go to, was
        /// closed.
        Closed,
        /// The account it was to leave was shown a document, and the move
        /// had been asked for without one.
        Outdone,
    }

    /// What became of a claim number.
    #[derive(
        Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
    )]
    pub enum SerialState<AccountId> {
        /// Presented by this account. A claim is presented once.
        Presented(AccountId),
        /// Taken back by its issuer.
        Revoked,
    }

    /// Why a claim stopped counting.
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
    pub enum DropReason {
        /// Its issuer took it back.
        Revoked,
        /// It expired, or its issuer was struck off the list.
        Invalid,
        /// The identity of the account was revoked.
        IdentityRevoked,
    }

    /// The trusted identity services.
    #[pallet::storage]
    #[pallet::unbounded]
    pub type Issuers<T: Config> = StorageMap<_, Twox64Concat, IssuerId, Issuer>;

    /// The number the next issuer gets.
    #[pallet::storage]
    pub type NextIssuer<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The claim that currently counts for an account.
    #[pallet::storage]
    #[pallet::unbounded]
    pub type Credentials<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, Claim>;

    /// Every claim number seen, per issuer: presented or taken back.
    #[pallet::storage]
    pub type Serials<T: Config> = StorageDoubleMap<
        _,
        Twox64Concat,
        IssuerId,
        Blake2_128Concat,
        Serial,
        SerialState<T::AccountId>,
    >;

    /// Moves that wait, by the account to be moved.
    #[pallet::storage]
    #[pallet::unbounded]
    pub type Moves<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, PendingMove<T::AccountId>>;

    /// The same moves, by the account to move to.
    #[pallet::storage]
    pub type MoveOf<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, T::AccountId>;

    /// Which account an e-mail address, a face, a bank account or a home
    /// address stands for, by verification step and the key the identity
    /// service derives from it (ADR 0120): none proves a step for a second
    /// account. Kept when the account closes.
    #[pallet::storage]
    pub type StepHolders<T: Config> =
        StorageDoubleMap<_, Twox64Concat, StepKind, Blake2_128Concat, PersonId, T::AccountId>;

    /// The same by account: what goes with the person to a new key.
    #[pallet::storage]
    pub type StepsOf<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, T::AccountId, Twox64Concat, StepKind, PersonId>;

    /// Accounts whose holder had locked them before a move or a freeze by
    /// the authority: that lock is there again when these end. Kept apart
    /// from the status, which they replace.
    #[pallet::storage]
    pub type OwnLock<T: Config> = StorageMap<_, Blake2_128Concat, T::AccountId, ()>;

    /// The identity services the chain trusts from its first block.
    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// Numbered from zero in this order.
        pub issuers: Vec<Issuer>,
        #[serde(skip)]
        pub _config: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            for issuer in &self.issuers {
                assert!(issuer.validate().is_ok(), "invalid genesis issuer");
                let id = NextIssuer::<T>::get();
                Issuers::<T>::insert(IssuerId(id), issuer);
                NextIssuer::<T>::put(id.checked_add(1).expect("fewer than 2^32 issuers"));
            }
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// An identity service was put on the list.
        IssuerRegistered {
            /// Its number.
            id: IssuerId,
        },
        /// The entry of an identity service was changed.
        IssuerUpdated {
            /// Its number.
            id: IssuerId,
            /// Whether it is trusted now.
            status: IssuerStatus,
        },
        /// An account presented a claim; it counts from now on.
        Presented {
            /// The account.
            account: T::AccountId,
            /// Who stated it.
            issuer: IssuerId,
            /// Number of the claim at the issuer.
            serial: Serial,
            /// Verification level stated.
            level: VerificationLevel,
            /// End of validity, if any.
            expires_at: Option<Timestamp>,
        },
        /// The holder of an account proved a verification step.
        StepProven {
            /// The account.
            account: T::AccountId,
            /// The step.
            step: StepKind,
            /// Who stated it.
            issuer: IssuerId,
            /// Number of the claim at the issuer.
            serial: Serial,
        },
        /// An account renewed its membership with the claim it holds.
        Renewed {
            /// The account.
            account: T::AccountId,
        },
        /// An issuer took a claim back.
        Revoked {
            /// The issuer.
            issuer: IssuerId,
            /// Number of the claim.
            serial: Serial,
        },
        /// The claim of an account stopped counting.
        Dropped {
            /// The account.
            account: T::AccountId,
            /// Why.
            reason: DropReason,
        },
        /// A person verified again with a new key and asks for the account
        /// to move there. The old key can stop it until `executable_at`
        /// and after, as long as the move is not completed.
        MoveRequested {
            /// The account to be moved.
            from: T::AccountId,
            /// The account under the new key.
            to: T::AccountId,
            /// From when the move can be completed.
            executable_at: Timestamp,
        },
        /// The old key stopped a move ("this was not me"). The account is
        /// locked for both sides until the second check decides.
        MoveDisputed {
            /// The account that was to be moved; locked now.
            from: T::AccountId,
            /// The account it was to move to.
            to: T::AccountId,
        },
        /// The second check decided a stopped move.
        MoveDecided {
            /// The account that was to be moved.
            from: T::AccountId,
            /// The account it was to move to.
            to: T::AccountId,
            /// Whether the account moved (`Moved` follows) or stays with
            /// the old key (`MoveStopped` follows).
            granted: bool,
        },
        /// A move that waited will not happen.
        MoveStopped {
            /// The account that was to be moved.
            from: T::AccountId,
            /// The account it was to move to.
            to: T::AccountId,
            /// Why.
            reason: StopReason,
        },
        /// An account moved to a new key. The old account is closed.
        Moved {
            /// The old account.
            from: T::AccountId,
            /// The account of the person from now on.
            to: T::AccountId,
        },
    }

    /// Errors of the pallet itself, followed by the reasons for which a
    /// claim is refused (`capita_credential::errors::CredentialError`, one
    /// variant each).
    #[pallet::error]
    pub enum Error<T> {
        /// No identity service has this number.
        UnknownIssuer,
        /// More identity services than numbers.
        TooManyIssuers,
        /// The realm of an identity service cannot change: the persons it
        /// named would become other persons.
        RealmFixed,
        /// The claim is made out to another account.
        NotSubject,
        /// The claim was presented before.
        AlreadyPresented,
        /// The issuer took the claim back.
        ClaimRevoked,
        /// The account holds a claim issued later than this one.
        OlderThanCurrent,
        /// The account holds no claim.
        NoCredential,
        /// The claim of the account has expired, or its issuer was struck
        /// off the list.
        NoLongerCounts,
        /// The claim of the account still counts.
        StillCounts,
        /// The claim was taken back before.
        AlreadyRevoked,
        /// The person of the claim holds no account that could move.
        NothingToMove,
        /// The person of the claim holds this very account: present the
        /// claim instead.
        AlreadyHolder,
        /// A check without a face does not move the account of an adult.
        LevelTooLow,
        /// A move of this account, or to this account, waits already.
        MovePending,
        /// No move waits for this account.
        NoMove,
        /// The waiting time of the move is not over.
        MoveNotDue,
        /// The account of the person was frozen by the authority, or is
        /// closed: it does not move to a new key.
        AccountFrozen,
        /// The old key stopped the move: it waits for the second check.
        MoveDisputed,
        /// The move was not stopped: there is nothing to decide.
        NotDisputed,
        /// The claim behind the move counts no longer: the move cannot be
        /// granted. Refuse it; the person verifies again.
        ClaimLapsed,
        /// The account to move to holds a claim of its own.
        TargetHoldsClaim,
        /// The issuer is suspended or revoked.
        IssuerNotActive,
        /// The claim names another issuer.
        WrongIssuer,
        /// No key of the issuer made this signature over this claim for
        /// this chain.
        BadSignature,
        /// The claim is dated in the future.
        NotYetValid,
        /// The claim has expired.
        Expired,
        /// The claim ends before it begins.
        ExpiryBeforeIssue,
        /// The claim holds longer than the issuer may state.
        ValidityTooLong,
        /// Level zero, or a level above what the issuer may state.
        LevelNotAllowed,
        /// The issuer may not state a residence.
        ResidenceNotAllowed,
        /// The residence was proven after the claim was issued.
        ResidenceFromFuture,
        /// The date of birth lies after the day the claim was issued.
        BornAfterIssue,
        /// The issuer may not state this attribute.
        AttributeNotAllowed,
        /// More attributes than a claim may carry.
        TooManyAttributes,
        /// Not a decentralised identifier.
        InvalidDid,
        /// A `did:key` identifier that does not belong to the key.
        DidKeyMismatch,
        /// An issuer without a key, or with too many.
        InvalidKeys,
        /// More attribute keys than an issuer entry may hold.
        TooManyAttributeKeys,
        /// The account to move to is not open, locked, or somebody's already.
        TargetNotReady,
        /// The claim states no verification step, or more than one.
        NoStep,
        /// The same e-mail address, face, bank account or home address
        /// proved this step for another account.
        StepUsedElsewhere,
        /// The claim proves no document, and nobody vouched for the person
        /// (ADR 0195).
        NotVouched,
    }

    impl<T> From<CredentialError> for Error<T> {
        fn from(error: CredentialError) -> Self {
            match error {
                CredentialError::IssuerNotActive => Self::IssuerNotActive,
                CredentialError::WrongIssuer => Self::WrongIssuer,
                CredentialError::BadSignature => Self::BadSignature,
                CredentialError::NotYetValid => Self::NotYetValid,
                CredentialError::Expired => Self::Expired,
                CredentialError::ExpiryBeforeIssue => Self::ExpiryBeforeIssue,
                CredentialError::ValidityTooLong => Self::ValidityTooLong,
                CredentialError::LevelNotAllowed => Self::LevelNotAllowed,
                CredentialError::ResidenceNotAllowed => Self::ResidenceNotAllowed,
                CredentialError::ResidenceFromFuture => Self::ResidenceFromFuture,
                CredentialError::BornAfterIssue => Self::BornAfterIssue,
                CredentialError::AttributeNotAllowed => Self::AttributeNotAllowed,
                CredentialError::TooManyAttributes => Self::TooManyAttributes,
                CredentialError::InvalidDid => Self::InvalidDid,
                CredentialError::DidKeyMismatch => Self::DidKeyMismatch,
                CredentialError::InvalidKeys => Self::InvalidKeys,
                CredentialError::TooManyAttributeKeys => Self::TooManyAttributeKeys,
            }
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        #[cfg(feature = "try-runtime")]
        fn try_state(_n: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Present a claim an identity service made out to the caller. The
        /// account becomes a member identity – named `name` if it had no
        /// identity, or after its key if no name is given – and carries the
        /// verification level of the claim. A claim presented later
        /// replaces the one held.
        ///
        /// The account must be open (`capita.open`).
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::present()
            .max(T::WeightInfo::complete_move()
                .saturating_add(Pallet::<T>::steps_weight()))
            .saturating_add(T::WeightInfo::stop_move())
            .saturating_add(T::Families::weight())
            .saturating_add(T::Rules::weight()))]
        pub fn present(
            origin: OriginFor<T>,
            claim: Claim,
            signature: Signature,
            name: Option<Vec<u8>>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(
                who.clone().into() == claim.subject.0,
                Error::<T>::NotSubject
            );
            // An account waiting to take over another one stays nobody's: with
            // a person of its own the move could not happen, and the old
            // account would stay locked.
            ensure!(!MoveOf::<T>::contains_key(&who), Error::<T>::MovePending);
            let issuer = Issuers::<T>::get(claim.issuer).ok_or(Error::<T>::UnknownIssuer)?;
            match Serials::<T>::get(claim.issuer, claim.serial) {
                Some(SerialState::Presented(_)) => return Err(Error::<T>::AlreadyPresented.into()),
                Some(SerialState::Revoked) => return Err(Error::<T>::ClaimRevoked.into()),
                None => {}
            }
            if let Some(held) = Credentials::<T>::get(&who) {
                ensure!(
                    claim.issued_at >= held.issued_at,
                    Error::<T>::OlderThanCurrent
                );
            }
            let stated = check_claim::<HostCrypto>(
                &claim,
                &signature,
                claim.issuer,
                &issuer,
                &Self::audience(),
                Self::now(),
            )
            .map_err(Self::refused)?;
            if let Some(from) = Self::rested_holder(&stated).filter(|from| *from != who) {
                return Self::come_back(&from, who, claim, name);
            }
            ensure!(T::Families::admits(&who, &claim), Error::<T>::NotVouched);
            T::Rules::attest(&who, Some(stated))?;
            // A document where others only stood for the person: a move asked
            // for without one is not enough for this account any more.
            if Moves::<T>::get(&who).is_some_and(|waits| !T::Families::may_go(&who, &waits.claim)) {
                Self::drop_move(&who, StopReason::Outdone);
            }
            T::Memberships::grant(&who, name.as_deref())?;
            Serials::<T>::insert(
                claim.issuer,
                claim.serial,
                SerialState::Presented(who.clone()),
            );
            Self::deposit_event(Event::Presented {
                account: who.clone(),
                issuer: claim.issuer,
                serial: claim.serial,
                level: claim.level,
                expires_at: claim.expires_at,
            });
            Credentials::<T>::insert(who, claim);
            Ok(())
        }

        /// Prove one verification step with a claim made out to the caller
        /// (ADR 0120): the next years of life of the account are claimed.
        /// Such a claim states the step and nothing about the person; the
        /// claim the account holds stays as it is.
        #[pallet::call_index(8)]
        #[pallet::weight(T::WeightInfo::present()
            .saturating_add(T::Rules::prove_weight())
            .saturating_add(T::DbWeight::get().reads_writes(2, 3)))]
        pub fn prove(origin: OriginFor<T>, claim: Claim, signature: Signature) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(
                who.clone().into() == claim.subject.0,
                Error::<T>::NotSubject
            );
            ensure!(!MoveOf::<T>::contains_key(&who), Error::<T>::MovePending);
            let issuer = Issuers::<T>::get(claim.issuer).ok_or(Error::<T>::UnknownIssuer)?;
            match Serials::<T>::get(claim.issuer, claim.serial) {
                Some(SerialState::Presented(_)) => return Err(Error::<T>::AlreadyPresented.into()),
                Some(SerialState::Revoked) => return Err(Error::<T>::ClaimRevoked.into()),
                None => {}
            }
            let stated = check_claim::<HostCrypto>(
                &claim,
                &signature,
                claim.issuer,
                &issuer,
                &Self::audience(),
                Self::now(),
            )
            .map_err(Self::refused)?;
            // A date of birth comes with the document, which `present` takes.
            let step = step_stated(&stated.attributes)
                .ok()
                .flatten()
                .filter(|step| *step != StepKind::Document && stated.born.is_none())
                .ok_or(Error::<T>::NoStep)?;
            ensure!(
                StepHolders::<T>::get(step, stated.person).is_none_or(|holder| holder == who),
                Error::<T>::StepUsedElsewhere
            );
            T::Rules::prove(&who, step)?;
            Self::hold_step(&who, step, stated.person);
            Serials::<T>::insert(
                claim.issuer,
                claim.serial,
                SerialState::Presented(who.clone()),
            );
            Self::deposit_event(Event::StepProven {
                account: who,
                step,
                issuer: claim.issuer,
                serial: claim.serial,
            });
            Ok(())
        }

        /// Renew the membership of the caller with the claim the account
        /// holds, as long as that claim counts. Needed when a membership
        /// ran out before the claim did.
        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::renew().saturating_add(T::Rules::weight()))]
        pub fn renew(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let claim = Credentials::<T>::get(&who).ok_or(Error::<T>::NoCredential)?;
            let issuer = Issuers::<T>::get(claim.issuer).ok_or(Error::<T>::UnknownIssuer)?;
            ensure!(
                still_counts(&claim, &issuer, Self::now()),
                Error::<T>::NoLongerCounts
            );
            let stated = attestation::<HostCrypto>(&claim, issuer.realm);
            T::Rules::attest(&who, Some(stated))?;
            T::Memberships::grant(&who, None)?;
            Self::deposit_event(Event::Renewed { account: who });
            Ok(())
        }

        /// Take a claim back, with the signature of its issuer. Anybody may
        /// hand the revocation in. If the claim is the one an account holds,
        /// the account loses its membership and its verification level; a
        /// claim not yet presented can no longer be.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::revoke().saturating_add(T::Rules::weight()))]
        pub fn revoke(
            origin: OriginFor<T>,
            revocation: Revocation,
            signature: Signature,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let Revocation { issuer: id, serial } = revocation;
            let issuer = Issuers::<T>::get(id).ok_or(Error::<T>::UnknownIssuer)?;
            check_revocation::<HostCrypto>(&revocation, &signature, id, &issuer, &Self::audience())
                .map_err(Self::refused)?;
            let holder = match Serials::<T>::get(id, serial) {
                Some(SerialState::Revoked) => return Err(Error::<T>::AlreadyRevoked.into()),
                Some(SerialState::Presented(account)) => Some(account),
                None => None,
            };
            Serials::<T>::insert(id, serial, SerialState::Revoked);
            Self::deposit_event(Event::Revoked { issuer: id, serial });
            if let Some(account) = holder {
                let holds = Credentials::<T>::get(&account)
                    .is_some_and(|held| held.issuer == id && held.serial == serial);
                if holds {
                    Self::drop_credential(&account, DropReason::Revoked);
                }
                // A move that waits on this claim will not happen.
                if let Some(from) = MoveOf::<T>::get(&account) {
                    let waits = Moves::<T>::get(&from)
                        .is_some_and(|m| m.claim.issuer == id && m.claim.serial == serial);
                    if waits {
                        Self::drop_move(&from, StopReason::Lapsed);
                    }
                }
            }
            Ok(())
        }

        /// Clear away the claim of `account` once it counts no longer – it
        /// expired, or its issuer was struck off the list. Anybody may call
        /// this; the account loses its membership.
        #[pallet::call_index(3)]
        #[pallet::weight(T::WeightInfo::drop_invalid().saturating_add(T::Rules::weight()))]
        pub fn drop_invalid(origin: OriginFor<T>, account: T::AccountId) -> DispatchResult {
            ensure_signed(origin)?;
            let claim = Credentials::<T>::get(&account).ok_or(Error::<T>::NoCredential)?;
            let counts = Issuers::<T>::get(claim.issuer)
                .is_some_and(|issuer| still_counts(&claim, &issuer, Self::now()));
            ensure!(!counts, Error::<T>::StillCounts);
            Self::drop_credential(&account, DropReason::Invalid);
            Ok(())
        }

        /// A lost key: ask for the account of the person a claim names to
        /// move to the caller, the account the claim is made out to. The
        /// caller opened it with a new key (`capita.open`) and was verified
        /// again by an identity service.
        ///
        /// The move waits for the time the rules name; until it is
        /// completed the old key can stop it (`stop_move`). With a waiting
        /// time of zero it happens at once. `name`: see `present`.
        #[pallet::call_index(4)]
        // The lock at the request (owner O52) is the status change that
        // `stop_move` measures as well; counted until benchmarked anew.
        // A child leaving home moves at once (ADR 0052): the move too.
        #[pallet::weight(
            T::WeightInfo::request_move()
                .saturating_add(T::WeightInfo::stop_move())
                .saturating_add(T::WeightInfo::complete_move())
                .saturating_add(Pallet::<T>::steps_weight())
                .saturating_add(T::Families::weight())
                .saturating_add(T::Rules::weight())
        )]
        pub fn request_move(
            origin: OriginFor<T>,
            claim: Claim,
            signature: Signature,
            name: Option<Vec<u8>>,
        ) -> DispatchResult {
            let who = ensure_signed(origin)?;
            ensure!(
                who.clone().into() == claim.subject.0,
                Error::<T>::NotSubject
            );
            let issuer = Issuers::<T>::get(claim.issuer).ok_or(Error::<T>::UnknownIssuer)?;
            match Serials::<T>::get(claim.issuer, claim.serial) {
                Some(SerialState::Presented(_)) => return Err(Error::<T>::AlreadyPresented.into()),
                Some(SerialState::Revoked) => return Err(Error::<T>::ClaimRevoked.into()),
                None => {}
            }
            let now = Self::now();
            let stated = check_claim::<HostCrypto>(
                &claim,
                &signature,
                claim.issuer,
                &issuer,
                &Self::audience(),
                now,
            )
            .map_err(Self::refused)?;
            let from = T::Rules::holder(&stated.person)
                .or_else(|| stated.replaces.as_ref().and_then(T::Rules::holder))
                .ok_or(Error::<T>::NothingToMove)?;
            ensure!(from != who, Error::<T>::AlreadyHolder);
            if T::Rules::rested(&from) {
                return Self::come_back(&from, who, claim, name);
            }
            ensure!(T::Families::may_ask(&from, &claim), Error::<T>::LevelTooLow);
            // A child that passed the check itself takes its account at once
            // (ADR 0052): a move somebody else asked for, or a dispute between
            // parents, ends with it.
            let leaves_home = T::Families::leaves_home(&from, &claim);
            if leaves_home {
                Self::drop_move(&from, StopReason::Withdrawn);
            }
            // Locked by its own holder it moves; frozen by the authority
            // it does not – a freeze is not escaped by a new key.
            ensure!(
                T::Rules::status(&from).is_some_and(AccountStatus::may_move),
                Error::<T>::AccountFrozen
            );
            ensure!(
                !Credentials::<T>::contains_key(&who),
                Error::<T>::TargetHoldsClaim
            );
            // Else the old account would be locked for a move that cannot
            // happen.
            ensure!(T::Rules::can_take(&who), Error::<T>::TargetNotReady);
            ensure!(
                !Moves::<T>::contains_key(&from) && !MoveOf::<T>::contains_key(&who),
                Error::<T>::MovePending
            );
            Serials::<T>::insert(
                claim.issuer,
                claim.serial,
                SerialState::Presented(who.clone()),
            );
            let delay = capita_core::types::Duration::from_secs(if leaves_home {
                0
            } else {
                T::MoveDelay::get()
            });
            let executable_at = now.checked_add(delay).map_err(|_| Error::<T>::MoveNotDue)?;
            let pending = PendingMove {
                to: who.clone(),
                claim,
                name,
                requested_at: now,
                executable_at,
                disputed: None,
            };
            Self::deposit_event(Event::MoveRequested {
                from: from.clone(),
                to: who.clone(),
                executable_at,
            });
            if delay.is_zero() {
                return Self::execute_move(&from, pending, false);
            }
            // Locked at once (owner O52): from now on nobody spends – a thief
            // holding the old key neither; the move completes at
            // `executable_at` unless the old key stops it.
            let before = T::Rules::status(&from).ok_or(Error::<T>::NothingToMove)?;
            let was_locked = before == AccountStatus::HolderFrozen;
            if was_locked {
                OwnLock::<T>::insert(&from, ());
            }
            T::Rules::set_status(
                &from,
                AccountStatus::Moving {
                    until: executable_at,
                    was_locked,
                },
            )?;
            MoveOf::<T>::insert(&who, &from);
            Moves::<T>::insert(from, pending);
            Ok(())
        }

        /// Stop a move that waits.
        ///
        /// As the holder of the account that is to be moved (the old key –
        /// "this was not me"): the move is not cancelled – a thief holding
        /// the old key could block the owner forever. The account is locked
        /// for both sides, nobody can spend, until the second check decides
        /// (`decide_move`, rules diary 15).
        ///
        /// As the one who asked for the move: it is withdrawn, also out of
        /// a dispute; the account returns to the old key as it was.
        #[pallet::call_index(5)]
        #[pallet::weight(T::WeightInfo::stop_move())]
        pub fn stop_move(origin: OriginFor<T>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let Some(mut pending) = Moves::<T>::get(&who) else {
                let from = MoveOf::<T>::get(&who).ok_or(Error::<T>::NoMove)?;
                Self::drop_move(&from, StopReason::Withdrawn);
                return Ok(());
            };
            ensure!(pending.disputed.is_none(), Error::<T>::MoveDisputed);
            let before = match T::Rules::status(&who).ok_or(Error::<T>::NothingToMove)? {
                // Frozen by the authority meanwhile: that freeze stays what
                // it is, and once it ends the dispute locks the account –
                // else the old key could clear the move away under it.
                AccountStatus::Frozen => AccountStatus::Active,
                AccountStatus::Closed => {
                    Self::drop_move(&who, StopReason::ByOldKey);
                    return Ok(());
                }
                status => {
                    T::Rules::set_status(&who, AccountStatus::Disputed)?;
                    status.before_move()
                }
            };
            pending.disputed = Some(Dispute {
                since: Self::now(),
                before,
            });
            let to = pending.to.clone();
            Moves::<T>::insert(&who, pending);
            Self::deposit_event(Event::MoveDisputed { from: who, to });
            Ok(())
        }

        /// Complete the move of `from` once its waiting time is over.
        /// Anybody may call this. If the claim behind the move counts no
        /// longer, the move is cleared away instead.
        #[pallet::call_index(6)]
        #[pallet::weight(T::WeightInfo::complete_move()
            .saturating_add(Pallet::<T>::steps_weight())
            .saturating_add(T::Families::weight())
            .saturating_add(T::Rules::weight()))]
        pub fn complete_move(origin: OriginFor<T>, from: T::AccountId) -> DispatchResult {
            ensure_signed(origin)?;
            let pending = Moves::<T>::get(&from).ok_or(Error::<T>::NoMove)?;
            ensure!(pending.disputed.is_none(), Error::<T>::MoveDisputed);
            ensure!(Self::now() >= pending.executable_at, Error::<T>::MoveNotDue);
            let counts = Issuers::<T>::get(pending.claim.issuer)
                .is_some_and(|issuer| still_counts(&pending.claim, &issuer, Self::now()));
            if !counts {
                Self::drop_move(&from, StopReason::Lapsed);
                return Ok(());
            }
            Self::execute_move(&from, pending, true)
        }

        /// The second check decides a move the old key stopped (rules
        /// diary 15): `grant` – the account moves to the new key, at once;
        /// otherwise it stays with the old key, as it was before the stop.
        ///
        /// An account the authority froze meanwhile does not move, and is
        /// not reopened by a refusal either.
        #[pallet::call_index(7)]
        #[pallet::weight(T::WeightInfo::decide_move()
            .saturating_add(Pallet::<T>::steps_weight())
            .saturating_add(T::Families::weight())
            .saturating_add(T::Rules::weight()))]
        pub fn decide_move(
            origin: OriginFor<T>,
            from: T::AccountId,
            grant: bool,
        ) -> DispatchResult {
            T::BoardOrigin::ensure_origin(origin)?;
            let pending = Moves::<T>::get(&from).ok_or(Error::<T>::NoMove)?;
            ensure!(pending.disputed.is_some(), Error::<T>::NotDisputed);
            let to = pending.to.clone();
            Self::deposit_event(Event::MoveDecided {
                from: from.clone(),
                to,
                granted: grant,
            });
            if !grant {
                Self::drop_move(&from, StopReason::Refused);
                return Ok(());
            }
            let counts = Issuers::<T>::get(pending.claim.issuer)
                .is_some_and(|issuer| still_counts(&pending.claim, &issuer, Self::now()));
            ensure!(counts, Error::<T>::ClaimLapsed);
            Self::execute_move(&from, pending, true)
        }

        /// Put an identity service on the list. Its number is the next
        /// free one.
        #[pallet::call_index(10)]
        #[pallet::weight(T::WeightInfo::register_issuer())]
        pub fn register_issuer(origin: OriginFor<T>, issuer: Issuer) -> DispatchResult {
            T::RegistryOrigin::ensure_origin(origin)?;
            issuer.validate().map_err(Self::refused)?;
            let id = NextIssuer::<T>::get();
            let next = id.checked_add(1).ok_or(Error::<T>::TooManyIssuers)?;
            NextIssuer::<T>::put(next);
            Issuers::<T>::insert(IssuerId(id), issuer);
            Self::deposit_event(Event::IssuerRegistered { id: IssuerId(id) });
            Ok(())
        }

        /// Replace the entry of an identity service: other keys, other
        /// limits, suspended, revoked or active again. Its realm stays.
        ///
        /// Limits apply to claims presented from now on. Striking an issuer
        /// off (`Revoked`) ends what it stated: `drop_invalid` clears each
        /// claim away.
        #[pallet::call_index(11)]
        #[pallet::weight(T::WeightInfo::update_issuer())]
        pub fn update_issuer(origin: OriginFor<T>, id: IssuerId, issuer: Issuer) -> DispatchResult {
            T::RegistryOrigin::ensure_origin(origin)?;
            let previous = Issuers::<T>::get(id).ok_or(Error::<T>::UnknownIssuer)?;
            ensure!(previous.realm == issuer.realm, Error::<T>::RealmFixed);
            issuer.validate().map_err(Self::refused)?;
            let status = issuer.status;
            Issuers::<T>::insert(id, issuer);
            Self::deposit_event(Event::IssuerUpdated { id, status });
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// Block time in whole seconds.
        pub fn now() -> Timestamp {
            Timestamp::from_secs(T::Time::now().as_secs())
        }

        /// What claims for this chain are made out to: the hash of its
        /// first block.
        pub fn audience() -> Audience {
            let genesis = frame_system::Pallet::<T>::block_hash(BlockNumberFor::<T>::zero());
            let mut out = [0u8; 32];
            for (to, from) in out.iter_mut().zip(genesis.as_ref()) {
                *to = *from;
            }
            Audience(out)
        }

        /// `who` proved `step` with `person`. What proved it before – the
        /// new key's own, before the account moved there – counts for nobody
        /// any more: its year was given back.
        fn hold_step(who: &T::AccountId, step: StepKind, person: PersonId) {
            if let Some(before) = StepsOf::<T>::get(who, step) {
                StepHolders::<T>::remove(step, before);
            }
            StepHolders::<T>::insert(step, person, who);
            StepsOf::<T>::insert(who, step, person);
        }

        /// For the identity pallets of the runtime: the membership of `who`
        /// ended. The account counts as unverified until a claim is
        /// presented or the membership renewed.
        pub fn membership_ended(who: &T::AccountId) {
            // Called from hooks, where nothing rolls back on its own.
            let _ = with_storage_layer(|| T::Rules::attest(who, None));
        }

        /// For the identity pallets of the runtime: the identity of `who`
        /// was revoked. The claim stops counting and the account is locked
        /// as by its own holder: it can move to a new key after a new
        /// verification (rules diary 15). A freeze by the authority is
        /// `capita.set_status`.
        pub fn identity_revoked(who: &T::AccountId) {
            if Credentials::<T>::take(who).is_some() {
                Self::deposit_event(Event::Dropped {
                    account: who.clone(),
                    reason: DropReason::IdentityRevoked,
                });
            }
            // Only out of normal operation: a freeze by the authority, a
            // dispute over a move and a closed account stay what they are.
            // A waiting move goes on; should it end without moving, the
            // account is locked as by its holder.
            if Moves::<T>::contains_key(who) || T::Rules::status(who) == Some(AccountStatus::Frozen)
            {
                OwnLock::<T>::insert(who, ());
            }
            let locked = match T::Rules::status(who) {
                Some(AccountStatus::Active) => Some(AccountStatus::HolderFrozen),
                Some(AccountStatus::Moving { until, .. }) => Some(AccountStatus::Moving {
                    until,
                    was_locked: true,
                }),
                _ => None,
            };
            if let Some(locked) = locked {
                let _ = with_storage_layer(|| T::Rules::set_status(who, locked));
            }
        }

        /// An account is about to be reopened, or locked as by its holder
        /// (`own_lock`): the state a waiting move from `who` keeps it in
        /// instead. The holder's own lock counts again when the move ends.
        /// Without a move that lock is what a freeze by the authority leaves
        /// behind; reopened once more, the account is open.
        pub fn relock(who: &T::AccountId, own_lock: bool) -> Option<AccountStatus> {
            let Some(pending) = Moves::<T>::get(who) else {
                return OwnLock::<T>::take(who).map(|()| AccountStatus::HolderFrozen);
            };
            if own_lock {
                OwnLock::<T>::insert(who, ());
            }
            Some(match pending.disputed {
                Some(_) => AccountStatus::Disputed,
                None => AccountStatus::Moving {
                    until: pending.executable_at,
                    was_locked: OwnLock::<T>::contains_key(who),
                },
            })
        }

        /// The authority freezes `who`, whose holder had locked it.
        pub fn keep_lock(who: &T::AccountId) {
            OwnLock::<T>::insert(who, ());
        }

        /// `who` was closed: nothing moves from it or to it any more.
        pub fn account_closed(who: &T::AccountId) {
            Self::drop_move(who, StopReason::Closed);
            OwnLock::<T>::remove(who);
            if let Some(from) = MoveOf::<T>::get(who) {
                Self::drop_move(&from, StopReason::Closed);
            }
        }

        /// Clears a waiting move away. An account locked by that move (or
        /// by its stop) returns to the state it had before – unless
        /// something else changed its state meanwhile (a freeze by the
        /// authority).
        fn drop_move(from: &T::AccountId, reason: StopReason) {
            if let Some(pending) = Moves::<T>::take(from) {
                MoveOf::<T>::remove(&pending.to);
                let back = match (pending.disputed, T::Rules::status(from)) {
                    (Some(dispute), Some(AccountStatus::Disputed)) => Some(dispute.before),
                    (None, Some(moving @ AccountStatus::Moving { .. })) => {
                        Some(moving.before_move())
                    }
                    _ => None,
                };
                if let Some(back) = back {
                    // Under a freeze the lock waits for its end (`relock`).
                    let back = if OwnLock::<T>::take(from).is_some() {
                        AccountStatus::HolderFrozen
                    } else {
                        back
                    };
                    // Called from hooks too, where nothing rolls back on its own.
                    let _ = with_storage_layer(|| T::Rules::set_status(from, back));
                }
                Self::deposit_event(Event::MoveStopped {
                    from: from.clone(),
                    to: pending.to,
                    reason,
                });
            }
        }

        /// The account of the person `stated` names, if it closed by itself.
        fn rested_holder(stated: &capita_core::attributes::Attestation) -> Option<T::AccountId> {
            T::Rules::holder(&stated.person)
                .or_else(|| stated.replaces.as_ref().and_then(T::Rules::holder))
                .filter(T::Rules::rested)
        }

        /// The person of an account that closed by itself comes back with
        /// `who`: a move without waiting. What the ledger remembers of the
        /// person – the years of life paid, bans, steps – comes along.
        fn come_back(
            from: &T::AccountId,
            who: T::AccountId,
            claim: Claim,
            name: Option<Vec<u8>>,
        ) -> DispatchResult {
            ensure!(T::Families::may_ask(from, &claim), Error::<T>::LevelTooLow);
            ensure!(
                !Credentials::<T>::contains_key(&who),
                Error::<T>::TargetHoldsClaim
            );
            ensure!(T::Rules::can_take(&who), Error::<T>::TargetNotReady);
            // Else the account that moves there would stay locked.
            ensure!(!MoveOf::<T>::contains_key(&who), Error::<T>::MovePending);
            Serials::<T>::insert(
                claim.issuer,
                claim.serial,
                SerialState::Presented(who.clone()),
            );
            let now = Self::now();
            let pending = PendingMove {
                to: who,
                claim,
                name,
                requested_at: now,
                executable_at: now,
                disputed: None,
            };
            Self::execute_move(from, pending, false)
        }

        /// The move itself: the old account loses claim and identity, the
        /// rules move person and money, the new account becomes a member
        /// identity with the claim. `waited`: the person asked for it earlier
        /// and cannot choose another name now.
        fn execute_move(
            from: &T::AccountId,
            pending: PendingMove<T::AccountId>,
            waited: bool,
        ) -> DispatchResult {
            let PendingMove {
                to, claim, name, ..
            } = pending;
            let issuer = Issuers::<T>::get(claim.issuer).ok_or(Error::<T>::UnknownIssuer)?;
            let stated = attestation::<HostCrypto>(&claim, issuer.realm);
            Moves::<T>::remove(from);
            OwnLock::<T>::remove(from);
            MoveOf::<T>::remove(&to);
            Credentials::<T>::remove(from);
            T::Memberships::retire(from);
            T::Rules::move_account(from, &to, &stated)?;
            // At most one entry per step.
            for (step, person) in StepsOf::<T>::drain_prefix(from) {
                Self::hold_step(&to, step, person);
            }
            // A name taken meanwhile, or the person's own from before, does
            // not hold the account up: the chain then derives one.
            with_storage_layer(|| T::Memberships::grant(&to, name.as_deref())).or_else(
                |refused| match waited {
                    true => T::Memberships::grant(&to, None),
                    false => Err(refused),
                },
            )?;
            T::Families::moved(from, &to);
            Self::deposit_event(Event::Presented {
                account: to.clone(),
                issuer: claim.issuer,
                serial: claim.serial,
                level: claim.level,
                expires_at: claim.expires_at,
            });
            Self::deposit_event(Event::Moved {
                from: from.clone(),
                to: to.clone(),
            });
            Credentials::<T>::insert(to, claim);
            Ok(())
        }

        /// What it costs that the proven steps go along with a move.
        fn steps_weight() -> Weight {
            let steps = StepKind::ALL.len() as u64;
            let reads = steps.saturating_mul(2).saturating_add(1);
            T::DbWeight::get().reads_writes(reads, steps.saturating_mul(4))
        }

        fn refused(error: CredentialError) -> DispatchError {
            Error::<T>::from(error).into()
        }

        /// The claim of `account` stops counting: no membership, no level.
        fn drop_credential(account: &T::AccountId, reason: DropReason) {
            Credentials::<T>::remove(account);
            T::Memberships::withdraw(account);
            // The runtime reports the end of a membership as well; said here
            // too, the result does not depend on how it is wired.
            Self::membership_ended(account);
            Self::deposit_event(Event::Dropped {
                account: account.clone(),
                reason,
            });
        }

        /// The invariants of the state. Run after every block by
        /// `try-runtime`, and by the tests.
        #[cfg(any(test, feature = "try-runtime"))]
        pub fn do_try_state() -> Result<(), &'static str> {
            let mut highest = None;
            for (id, issuer) in Issuers::<T>::iter() {
                if issuer.validate().is_err() {
                    return Err("invalid issuer on the list");
                }
                highest = highest.max(Some(id.0));
            }
            if highest.is_some_and(|id| id >= NextIssuer::<T>::get()) {
                return Err("issuer numbered beyond the counter");
            }
            for (account, claim) in Credentials::<T>::iter() {
                if account.clone().into() != claim.subject.0 {
                    return Err("claim held by an account it is not made out to");
                }
                if !Issuers::<T>::contains_key(claim.issuer) {
                    return Err("claim of an unknown issuer");
                }
                if Serials::<T>::get(claim.issuer, claim.serial)
                    != Some(SerialState::Presented(account))
                {
                    return Err("claim held without its number being recorded");
                }
            }
            for (account, step, person) in StepsOf::<T>::iter() {
                if StepHolders::<T>::get(step, person) != Some(account) {
                    return Err("a step of an account held by another");
                }
            }
            if StepHolders::<T>::iter().count() != StepsOf::<T>::iter().count() {
                return Err("a proven step nobody has");
            }
            let mut targets: u32 = 0;
            for (from, pending) in Moves::<T>::iter() {
                if MoveOf::<T>::get(&pending.to) != Some(from.clone()) {
                    return Err("waiting move not indexed by its target");
                }
                if pending.to.clone().into() != pending.claim.subject.0 {
                    return Err("waiting move to an account its claim is not made out to");
                }
                if Serials::<T>::get(pending.claim.issuer, pending.claim.serial)
                    != Some(SerialState::Presented(pending.to))
                {
                    return Err("waiting move without its claim number being recorded");
                }
                // Locked while it waits (owner O52): moving, in dispute, or
                // frozen by the authority meanwhile.
                match T::Rules::status(&from) {
                    Some(AccountStatus::Moving { until, .. })
                        if pending.disputed.is_none() && until == pending.executable_at => {}
                    Some(AccountStatus::Disputed) if pending.disputed.is_some() => {}
                    Some(AccountStatus::Frozen) => {}
                    _ => return Err("waiting move of an account that is not locked for it"),
                }
                targets = targets.saturating_add(1);
            }
            if MoveOf::<T>::iter().count() != targets as usize {
                return Err("index of waiting moves out of step");
            }
            Ok(())
        }
    }
}
