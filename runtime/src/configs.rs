// Capita Money – runtime of the test chain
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
// Derived from the solo-chain template of the Polkadot SDK (public domain).

//! Configuration of every pallet of the runtime.
//!
//! Numbers here are technical ones of a test chain. Rule values come from
//! the rules files, through `capita-rules` (`docs/adr/0012-rules-file.md`).

use frame_support::{
    derive_impl,
    dispatch::DispatchClass,
    parameter_types,
    traits::{ConstBool, ConstU32, ConstU64, ConstU8},
    weights::{
        constants::{ParityDbWeight, WEIGHT_REF_TIME_PER_SECOND},
        Weight,
    },
};
use frame_system::{
    limits::{BlockLength, BlockWeights},
    EnsureRoot,
};
use sp_consensus_aura::sr25519::AuthorityId as AuraId;
use sp_runtime::{traits::Verify, Perbill};
use sp_version::RuntimeVersion;

use super::ballot::VerifiedPersons;
use super::updates::{Allowed, Halt, OverBlocks, Paused, PerBlock};
use super::writers::{
    AuraSlot, DuniterPersons, GrandpaStall, Identified, NoDeposit, SessionNodeKeys, Shifts,
    KEEP_SHIFTS,
};
use super::{
    blocks,
    identity::{CapitaPurchases, CapitaRules, CredentialLink, DuniterIdentities},
    quota::{KeysGate, WhoSends},
    AccountId, Aura, Block, BlockNumber, Capita, Hash, Historical, Identity, IdtyIndex, Nonce,
    Offences, PalletInfo, Runtime, RuntimeCall, RuntimeEvent, RuntimeOrigin, RuntimeTask,
    SessionKeys, Signature, Timestamp, Updates, Writers, DAYS, HOURS, MINUTES, SLOT_DURATION,
    VERSION,
};

const NORMAL_DISPATCH_RATIO: Perbill = Perbill::from_percent(75);

parameter_types! {
    pub const BlockHashCount: BlockNumber = 2400;
    pub const Version: RuntimeVersion = VERSION;

    /// 2 seconds of computation per 6-second block.
    pub RuntimeBlockWeights: BlockWeights = BlockWeights::with_sensible_defaults(
        Weight::from_parts(2u64 * WEIGHT_REF_TIME_PER_SECOND, u64::MAX),
        NORMAL_DISPATCH_RATIO,
    );
    pub RuntimeBlockLength: BlockLength = BlockLength::builder()
        .max_length(5 * 1024 * 1024)
        .modify_max_length_for_class(DispatchClass::Normal, |m| *m = NORMAL_DISPATCH_RATIO * *m)
        .build();
    pub const SS58Prefix: u8 = 42;
}

#[derive_impl(frame_system::config_preludes::SolochainDefaultConfig)]
impl frame_system::Config for Runtime {
    type Block = Block;
    type BlockWeights = RuntimeBlockWeights;
    type BlockLength = RuntimeBlockLength;
    type AccountId = AccountId;
    type Nonce = Nonce;
    type Hash = Hash;
    type BlockHashCount = BlockHashCount;
    /// The node stores in ParityDB unless built with RocksDB.
    type DbWeight = ParityDbWeight;
    type Version = Version;
    /// Nothing: balances are kept by `pallet-capita`, not by the system pallet.
    type AccountData = ();
    /// 42 = generic address format. Offene Frage: an own prefix for Capita.
    type SS58Prefix = SS58Prefix;
    type MaxConsumers = ConstU32<16>;
    /// Every call but the session pallet's own: node keys are set through
    /// `writers.join` (ADR 0033). Few while an update converts records.
    type BaseCallFilter = Allowed;
    type MultiBlockMigrator = Updates;
}

/// Conversions that take more than one block (ADR 0170).
impl pallet_migrations::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type Migrations = OverBlocks;
    /// The key of the record converted last.
    type CursorMaxLen = ConstU32<{ pallet_capita::walk::KEY_LEN + 2 }>;
    type IdentifierMaxLen = ConstU32<32>;
    type MigrationStatusHandler = Halt;
    type FailedMigrationHandler = Halt;
    type MaxServiceWeight = PerBlock;
    type WeightInfo = pallet_migrations::weights::SubstrateWeight<Runtime>;
}

/// The writers come from the session pallet, shift by shift (ADR 0033).
impl pallet_aura::Config for Runtime {
    type AuthorityId = AuraId;
    type DisabledValidators = ();
    type MaxAuthorities = ConstU32<32>;
    type AllowMultipleBlocksPerSlot = ConstBool<false>;
    type SlotDuration = pallet_aura::MinimumPeriodTimesTwo<Runtime>;
}

/// What a report about two votes of one writer costs, measured with a real
/// proof and a full shift (`writers_two_votes` in `costs.rs`, ADR 0171). The
/// SDK's own number is far too small here: every key of the shift is read.
pub struct FinalityCost;
impl pallet_grandpa::WeightInfo for FinalityCost {
    fn report_equivocation(_: u32, _: u32) -> Weight {
        Weight::from_parts(3_000_000_000, 80_847)
            .saturating_add(<Runtime as frame_system::Config>::DbWeight::get().reads_writes(41, 10))
    }

    fn note_stalled() -> Weight {
        <() as pallet_grandpa::WeightInfo>::note_stalled()
    }
}

impl pallet_grandpa::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type WeightInfo = FinalityCost;
    type MaxAuthorities = ConstU32<32>;
    type MaxNominators = ConstU32<0>;
    /// Set ids of the shifts still provable: equivocation reports of
    /// GRANDPA votes (ADR 0049).
    type MaxSetIdSessionEntries = ConstU64<{ KEEP_SHIFTS as u64 }>;
    type KeyOwnerProof = sp_session::MembershipProof;
    type EquivocationReportSystem =
        pallet_grandpa::EquivocationReportSystem<Self, Offences, Historical, ReportLongevity>;
}

parameter_types! {
    /// Blocks an equivocation report may wait in the pool: one shift.
    pub const ReportLongevity: u64 = HOURS as u64;
}

/// Offences of block writers, each counted once; the writers pallet is the
/// handler: it bars the person and removes the node's keys (ADR 0049).
impl pallet_offences::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type IdentificationTuple = pallet_session::historical::IdentificationTuple<Self>;
    type OnOffenceHandler = Writers;
}

/// Who wrote the block: the writer of the slot, as the session's list
/// orders them.
impl pallet_authorship::Config for Runtime {
    type FindAuthor = pallet_session::FindAccountFromAuthorIndex<Self, Aura>;
    type EventHandler = ();
}

parameter_types! {
    /// Length of a shift of the block writers: one hour (ADR 0033).
    /// Offene Frage (owner): 1 hour?
    pub const ShiftBlocks: BlockNumber = HOURS;
    /// Shifts start at block 0.
    pub const ShiftOffset: BlockNumber = 0;
}

/// Shifts of the block writers = sessions (rules diary 31, ADR 0033). Keys
/// cost no deposit: there are no fees (diary 12, 32).
impl pallet_session::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type ValidatorId = AccountId;
    type ValidatorIdOf = sp_runtime::traits::ConvertInto;
    type ShouldEndSession = pallet_session::PeriodicSessions<ShiftBlocks, ShiftOffset>;
    type NextSessionRotation = pallet_session::PeriodicSessions<ShiftBlocks, ShiftOffset>;
    type SessionManager = pallet_session::historical::NoteHistoricalRoot<Runtime, Shifts>;
    type SessionHandler = <SessionKeys as sp_runtime::traits::OpaqueKeys>::KeyTypeIdProviders;
    type Keys = SessionKeys;
    type DisablingStrategy = ();
    type WeightInfo = ();
    type Currency = NoDeposit;
    type KeyDeposit = ConstU64<0>;
}

/// The writers of past shifts, kept as a root of their keys: proofs that a
/// key wrote in a shift (equivocation reports, ADR 0033 stage 1b). Pruned to
/// `writers::KEEP_SHIFTS`.
impl pallet_session::historical::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type FullIdentification = ();
    type FullIdentificationOf = Identified;
}

parameter_types! {
    /// Place of a heartbeat in the pool: below a redeeming voucher.
    pub const HeartbeatPriority: u64 = 1 << 19;
}

/// Who writes the blocks: verified persons in shifts beside the anchors
/// (rules diary 31, ADR 0033). The numbers are Claude defaults:
/// Offene Frage (owner): 21 persons per shift, at least 4 online?
impl pallet_capita_writers::Config for Runtime {
    type PersonId = IdtyIndex;
    type Persons = DuniterPersons;
    type AuthorityId = AuraId;
    type NodeKeys = SessionNodeKeys;
    /// Offene Frage: E1 – who governs; root on the test chains.
    type AuthorityOrigin = EnsureRoot<AccountId>;
    /// GRANDPA needs more than 2/3: 15 of 21 online, 6 may drop out.
    type PerShift = ConstU32<21>;
    /// With fewer online persons the anchors write alone (rule 31 plan).
    type MinPersons = ConstU32<4>;
    /// A heartbeat counts for the shift it was sent in and the next.
    type Grace = ConstU32<1>;
    type MaxAnchors = ConstU32<8>;
    /// The most Aura and GRANDPA take (`MaxAuthorities`).
    type MaxWriters = ConstU32<32>;
    type MaxCandidates = ConstU32<1000>;
    type UnsignedPriority = HeartbeatPriority;
    /// About one tenth of a shift.
    type HeartbeatLongevity = ConstU64<64>;
    type FindAuthor = pallet_session::FindAccountFromAuthorIndex<Self, Aura>;
    type SlotNow = AuraSlot;
    type KeyOwnerProof = sp_session::MembershipProof;
    type EquivocationReportSystem = pallet_capita_writers::equivocation::EquivocationReportSystem<
        Self,
        Offences,
        Historical,
        ReportLongevity,
    >;
    type Stall = GrandpaStall;
    /// Ten minutes without a final block, seen by most writers of the last
    /// ten minutes of a shift: finality stands still (ADR 0049).
    type StallAfter = ConstU32<{ 10 * MINUTES }>;
    /// The next writers take over one minute into the next shift.
    type StallDelay = ConstU32<{ MINUTES }>;
    type KeepShifts = ConstU32<KEEP_SHIFTS>;
    type OnChance = crate::deciders::Lots;
    type WeightInfo = pallet_capita_writers::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

impl pallet_timestamp::Config for Runtime {
    /// Milliseconds since the Unix epoch.
    type Moment = u64;
    /// Aura checks the slot; Capita closes the days the clock reached
    /// (ADR 0042), before any call of the block.
    type OnTimestampSet = (Aura, Capita);
    type MinimumPeriod = ConstU64<{ SLOT_DURATION / 2 }>;
    type WeightInfo = ();
}

impl pallet_sudo::Config for Runtime {
    type RuntimeEvent = RuntimeEvent;
    type RuntimeCall = RuntimeCall;
    type WeightInfo = pallet_sudo::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
    /// `holders.fewest` of `rules/alpha.toml`.
    pub const HoldersFewest: u32 = capita_rules::alpha::HOLDERS_FEWEST;
    /// Most people of a circle (`capita_rulefile::MOST_HOLDERS`).
    pub const HoldersMost: u32 = 15;
    /// Longest call holders propose; a new program is named by its hash.
    pub const HoldersMaxCall: u32 = 4096;
    /// `holders.notice`, in seconds.
    pub const HoldersNotice: u64 = capita_rules::alpha::HOLDERS_NOTICE.secs();
    /// `holders.plan_open`, in seconds.
    pub const HoldersPlanOpen: u64 = capita_rules::alpha::HOLDERS_PLAN_OPEN.secs();
}

parameter_types! {
    /// Like the other transactions without an account.
    pub const VersionsPriority: u64 = 1 << 20;
}

/// Who signs versions, as the rules this chain runs on name them.
pub struct VersionSigners;
impl frame_support::traits::Get<&'static [[u8; 32]]> for VersionSigners {
    fn get() -> &'static [[u8; 32]] {
        capita_rules::alpha::RELEASE_SIGNERS
    }
}

/// The number of the newest version of the programs (ADR 0172): off while the
/// rules name nobody who signs versions.
impl pallet_capita_versions::Config for Runtime {
    type Signers = VersionSigners;
    type Needed = ConstU32<{ capita_rules::alpha::RELEASE_NEEDED }>;
    type Time = Timestamp;
    type UnsignedPriority = VersionsPriority;
}

/// Several people instead of the sudo key (rule 43, ADR 0101): off until root
/// appoints a circle; both then act as root until the key is handed over.
impl pallet_capita_holders::Config for Runtime {
    type Call = RuntimeCall;
    type Time = Timestamp;
    type MasterKey = crate::holders::SudoKey;
    type Never = crate::holders::NotSudo;
    type Fewest = HoldersFewest;
    type Most = HoldersMost;
    type MaxCall = HoldersMaxCall;
    type Notice = HoldersNotice;
    type PlanOpen = HoldersPlanOpen;
}

parameter_types! {
    /// `accounts.closes_after_years` in days, zero while `accounts.closes` is
    /// off (ADR 0193). Kept in storage like `DecidersRules` (key
    /// `:CloseAfter:`), so that a test chain can try it.
    pub storage CloseAfter: u32 = capita_rules::alpha::ACCOUNTS_CLOSE_AFTER_DAYS;
}

/// The rules. Every authority is root, reached through the sudo key (or the
/// circle of holders above, once there is one): the
/// questions who governs, who attests and who sells Capita are not decided
/// (E1, F3, C1), and a test chain needs no answer. Persons are attested by
/// the credential pallet below; root can still do so by hand.
impl pallet_capita::Config for Runtime {
    type Time = Timestamp;
    type GovernanceOrigin = EnsureRoot<AccountId>;
    type IdentityOrigin = EnsureRoot<AccountId>;
    type PurchaseOrigin = EnsureRoot<AccountId>;
    type CreditOrigin = EnsureRoot<AccountId>;
    /// Paid sales between members by hand (ADR 0036); the market counts its
    /// own once `market.count_sales` is on (ADR 0057).
    type MarketOrigin = EnsureRoot<AccountId>;
    type TierGate = capita_core::ports::NoGate;
    /// The funnel notice counts payouts and payments (ADR 0046).
    type Watch = crate::funnel::Watchers;
    /// Reserved kudos (ADR 0048) and the price of running purchases (ADR
    /// 0057) are held back in the account of who promised them.
    type Holds = crate::kudos::Holders;
    type Dependants = crate::family::Dependants;
    type Moves = crate::identity::WaitingMoves;
    type CloseAfter = CloseAfter;
    type Paused = Paused;
    type WeightInfo = pallet_capita::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

/// Who is a person: claims of the identity services on the list, which root
/// maintains (F3 and E1 are not decided). Root also stands for the board
/// that decides a stopped move of an account (rules diary 15, ADR 0028).
impl pallet_capita_credential::Config for Runtime {
    type Time = Timestamp;
    type RegistryOrigin = EnsureRoot<AccountId>;
    type Memberships = DuniterIdentities;
    type Rules = CapitaRules;
    type Families = crate::family::Families;
    type MoveDelay = KeyMoveDelay;
    type BoardOrigin = EnsureRoot<AccountId>;
    type WeightInfo = pallet_capita_credential::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

/// The euro door: the list of doors kept by root (who may sell Capita is not
/// decided: E1, P04.3). A voucher mints through `pallet-capita`.
impl pallet_capita_door::Config for Runtime {
    type RegistryOrigin = EnsureRoot<AccountId>;
    type Rules = CapitaPurchases;
    type UnsignedPriority = DoorPriority;
    type WeightInfo = pallet_capita_door::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

parameter_types! {
    /// Priority of a redeeming transaction (no signer, no fee) in the pool.
    pub const DoorPriority: u64 = 1 << 20;
}

parameter_types! {
    /// `card.on` of `rules/alpha.toml`, in storage like [`MarketOpen`]: root
    /// can switch cards on on a test chain.
    pub storage CardOn: bool = capita_rules::alpha::CARD_ON;
    /// `card.daily_limit`, in cents.
    pub const CardDailyLimit: u64 = capita_rules::alpha::CARD_DAILY_LIMIT_CENTS;
    /// `card.signed_for`, in blocks.
    pub const CardSignedFor: u32 = blocks_of(capita_rules::alpha::CARD_SIGNED_FOR);
}

/// How many blocks `span` takes at the least, if every one comes.
const fn blocks_of(span: capita_core::types::Duration) -> u32 {
    let blocks = span.secs() * 1_000 / SLOT_DURATION;
    // The chain forgets older ones: nothing would count any more.
    assert!(blocks > 0 && blocks < 2_400);
    blocks as u32
}

impl pallet_capita_keys::Config for Runtime {
    type RuntimeCall = RuntimeCall;
    type PolicyOrigin = EnsureRoot<AccountId>;
    type Time = Timestamp;
    type MaxKeys = ConstU32<{ capita_rules::alpha::KEYS_MAX_KEYS }>;
    type HomeDelay = HomeDelay;
    type Gate = KeysGate;
    type Cards = crate::cards::Cards;
    type CardDailyLimit = CardDailyLimit;
    type CardSignedFor = CardSignedFor;
    type WeightInfo = pallet_capita_keys::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

/// No fees: the free quota of transactions (rules diary 32, ADR 0029).
impl pallet_capita_quota::Config for Runtime {
    type Time = Timestamp;
    type Senders = WhoSends;
    type PersonPerDay = PersonPerDay;
    type NewKeyPerDay = NewKeyPerDay;
    type NewKeysPerBlock = NewKeysPerBlock;
    type WeightInfo = pallet_capita_quota::weights::SubstrateWeight<Runtime>;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = crate::benchmarks::Bench;
}

parameter_types! {
    /// Transactions a verified person may send per day (rule
    /// `spam.person_per_day` of `rules/alpha.toml`). The three numbers of
    /// the quota are kept in storage like `KeyMoveDelay`, so that root can
    /// set others on a running chain (`system.setStorage`, key
    /// `:PersonPerDay:` hashed with twox_128) – under an attack there is no
    /// time for an upgrade.
    pub storage PersonPerDay: u32 = capita_rules::alpha::SPAM_PERSON_PER_DAY;
    /// Transactions a key without a person may send per day (rule
    /// `spam.new_key_per_day`).
    pub storage NewKeyPerDay: u32 = capita_rules::alpha::SPAM_NEW_KEY_PER_DAY;
    /// Transactions of keys without a person one block takes (rule
    /// `spam.new_keys_per_block`).
    pub storage NewKeysPerBlock: u32 = capita_rules::alpha::SPAM_NEW_KEYS_PER_BLOCK;
}

parameter_types! {
    /// How long a linked device waits before it becomes the home device, in
    /// seconds. A rule (`keys.home_delay` of `rules/alpha.toml`). Kept in
    /// storage like `KeyMoveDelay`, so that root can shorten it on a test
    /// chain (`system.setStorage`, key `:HomeDelay:` hashed with twox_128).
    pub storage HomeDelay: u64 = capita_rules::alpha::KEYS_HOME_DELAY.secs();
}

parameter_types! {
    /// How long the move of an account to a new key waits, in seconds. A
    /// rule (`identity.key_move_delay` of `rules/alpha.toml`). Kept in
    /// storage, so that whoever holds root can set another time on a
    /// running chain (`system.setStorage`, key `:KeyMoveDelay:` hashed with
    /// twox_128) – a test chain need not wait seven days.
    pub storage KeyMoveDelay: u64 = capita_rules::alpha::KEY_MOVE_DELAY.secs();
}

// Periods of Duniter's pallets, in blocks. The one that is a rule comes from
// the rules file; the others are never reached on this chain.
parameter_types! {
    /// Not reached: the credential pallet creates and confirms an identity
    /// in one step.
    pub const ConfirmPeriod: BlockNumber = 14 * DAYS;
    /// Not reached: a membership follows in the same step.
    pub const ValidationPeriod: BlockNumber = 60 * DAYS;
    /// In effect never: an identity without membership is not revoked by
    /// the passing of time. A revoked identity is final, and its account
    /// would stay frozen; a person who lets a claim lapse presents a new
    /// one. Revoking remains an act of the holder of the key, or of root.
    pub const AutorevocationPeriod: BlockNumber = 100 * 365 * DAYS;
    pub const DeletionPeriod: BlockNumber = 10 * 365 * DAYS;
    /// Not reached: identities do not move to another key.
    pub const ChangeOwnerKeyPeriod: BlockNumber = 180 * DAYS;
    /// None: the one creator of identities, the credential pallet, creates
    /// as many as claims are accepted.
    pub const IdtyCreationPeriod: BlockNumber = 0;
    /// How long a membership lasts before the holder renews it with the
    /// claim held (`credential.renew`) or presents a new one, in blocks. As
    /// long as the longest claim the rules allow (ADR 0051), so that the end
    /// of the claim decides, not this.
    pub const MembershipPeriod: BlockNumber =
        blocks(capita_rules::alpha::LONGEST_CLAIM.secs());
    /// Not used: Duniter's web of trust reads it, the pallets here do not.
    pub const MembershipRenewalPeriod: BlockNumber = 60 * DAYS;
}

/// Duniter's rule for the name of an identity.
pub struct IdtyNameValidatorImpl;
impl pallet_identity::traits::IdtyNameValidator for IdtyNameValidatorImpl {
    fn validate(idty_name: &pallet_identity::IdtyName) -> bool {
        duniter_primitives::validate_idty_name(&idty_name.0)
    }
}

/// Duniter's identities, created by the credential pallet alone
/// (`identity.rs`).
impl pallet_identity::Config for Runtime {
    type AccountId32 = AccountId;
    type AccountLinker = ();
    type AutorevocationPeriod = AutorevocationPeriod;
    type ChangeOwnerKeyPeriod = ChangeOwnerKeyPeriod;
    type CheckAccountWorthiness = ();
    type CheckIdtyCallAllowed = CredentialLink;
    type ConfirmPeriod = ConfirmPeriod;
    type DeletionPeriod = DeletionPeriod;
    type IdtyCreationPeriod = IdtyCreationPeriod;
    type IdtyData = ();
    type IdtyIndex = IdtyIndex;
    type IdtyNameValidator = IdtyNameValidatorImpl;
    type OnKeyChange = CredentialLink;
    type OnNewIdty = ();
    type OnRemoveIdty = CredentialLink;
    type Signature = Signature;
    type Signer = <Signature as Verify>::Signer;
    type ValidationPeriod = ValidationPeriod;
    type WeightInfo = ();
}

/// Duniter's memberships. The pallet has no calls: the credential pallet
/// grants, renews and ends them; they also end by expiry.
impl pallet_membership::Config for Runtime {
    type CheckMembershipOpAllowed = ();
    type IdtyAttr = Identity;
    type IdtyId = IdtyIndex;
    type MembershipPeriod = MembershipPeriod;
    type MembershipRenewalPeriod = MembershipRenewalPeriod;
    type OnNewMembership = CredentialLink;
    type OnRemoveMembership = CredentialLink;
    type WeightInfo = ();
}

/// The secret ballot (ADR 0035). Every number is a rule of `voting.*` in
/// `rules/alpha.toml`; the two swappable parts are the ones the rule file
/// names (checked when this is built, `crate::ballot`).
impl pallet_capita_ballot::Config for Runtime {
    type Persons = VerifiedPersons;
    type Time = Timestamp;
    type Paused = Paused;
    type PollOrigin = EnsureRoot<AccountId>;
    type Membership = capita_ballot::Groth16Poseidon;
    type Count = capita_ballot::HomomorphicElGamal;
    type CensusDepth = ConstU8<{ capita_rules::alpha::VOTING_CENSUS_DEPTH }>;
    type JoinAgain = ConstU64<{ capita_rules::alpha::VOTING_JOIN_AGAIN.secs() }>;
    type Trustees = ConstU32<{ capita_rules::alpha::VOTING_TRUSTEES as u32 }>;
    type Threshold = ConstU32<{ capita_rules::alpha::VOTING_THRESHOLD as u32 }>;
    type MaxOptions = ConstU32<{ capita_rules::alpha::VOTING_MAX_OPTIONS as u32 }>;
    type MinDuration = PollMinDuration;
    type MaxDuration = ConstU64<{ capita_rules::alpha::VOTING_MAX_DURATION.secs() }>;
    type CountWindow = ConstU64<{ capita_rules::alpha::VOTING_COUNT_WINDOW.secs() }>;
    type MaxRevotes = ConstU8<{ capita_rules::alpha::VOTING_MAX_REVOTES }>;
    type BallotsPerBlock = ConstU32<{ capita_rules::alpha::VOTING_BALLOTS_PER_BLOCK }>;
    type ReencryptPerBlock = ConstU32<{ capita_rules::alpha::VOTING_REENCRYPT_PER_BLOCK }>;
    type MaxText = ConstU32<{ capita_rules::alpha::VOTING_MAX_TEXT }>;
    type CouncilStep = CouncilStep;
    type UnsignedPriority = BallotPriority;
    type WeightInfo = pallet_capita_ballot::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
    /// Priority of a ballot (no signer, no fee) in the pool.
    pub const BallotPriority: u64 = 1 << 20;
    /// Shortest time a poll is open, in seconds. A rule
    /// (`voting.min_duration` of `rules/alpha.toml`). Kept in storage like
    /// `KeyMoveDelay`, so that root can shorten it on a test chain
    /// (`system.setStorage`, key `:PollMinDuration:` hashed with twox_128).
    pub storage PollMinDuration: u64 = capita_rules::alpha::VOTING_MIN_DURATION.secs();
    /// Time each step of a trustee council may take, in seconds. A rule
    /// (`voting.council_step`), kept in storage like `PollMinDuration`
    /// (key `:CouncilStep:`), so that a test chain can try the blame step
    /// without waiting days.
    pub storage CouncilStep: u64 = capita_rules::alpha::VOTING_COUNCIL_STEP.secs();
}

/// The petition door (rule 22, ADR 0131): the values of `petition.*`.
impl pallet_capita_petition::Config for Runtime {
    type Rules = PetitionRules;
    type Voting = crate::petition::SecretBallot;
    type Topics = crate::petition::Topics;
    type Members = crate::petition::Members;
    type Time = Timestamp;
    type Paused = Paused;
    type Authority = EnsureRoot<AccountId>;
    type MaxTitle = ConstU32<{ capita_rules::alpha::PETITION_MAX_TITLE }>;
    type MaxText = ConstU32<{ capita_rules::alpha::VOTING_MAX_TEXT }>;
    type UnsignedPriority = PetitionPriority;
}

parameter_types! {
    /// Below a ballot's: signatures never keep a vote out.
    pub const PetitionPriority: u64 = 1 << 19;
    /// The rules of `petition.*`. Kept in storage like `PollMinDuration`
    /// (key `:PetitionRules:`), so that a test chain can try the door, and
    /// without waiting months.
    pub storage PetitionRules: pallet_capita_petition::Rules = crate::petition::rules();
}

/// Who decides quarrels (ADR 0191): the values of `deciders.*`.
impl pallet_capita_deciders::Config for Runtime {
    type Rules = DecidersRules;
    type Subjects = crate::deciders::Quarrels;
    type Members = crate::deciders::Jurors;
    type Trustees = crate::deciders::SecretBallot;
    type ShiftNow = crate::deciders::ShiftNow;
    /// Offene Frage: E1 – who governs; root on the test chains.
    type AuthorityOrigin = EnsureRoot<AccountId>;
}

parameter_types! {
    /// The rules of `deciders.*`. Kept in storage like `PetitionRules` (key
    /// `:DecidersRules:`), so that a test chain can try them.
    pub storage DecidersRules: pallet_capita_deciders::Rules = crate::deciders::rules();
}

/// Ratings in the chat (ADR 0173): the values of `ratings.*`.
impl pallet_capita_ratings::Config for Runtime {
    type Rules = RatingsRules;
    type Census = crate::ratings::SecretBallot;
    type Time = Timestamp;
    type Paused = Paused;
    type UnsignedPriority = RatingsPriority;
}

parameter_types! {
    /// The last of all: reports can wait for weeks, and keep out neither a
    /// vote nor the first transaction of somebody new.
    pub const RatingsPriority: u64 = 0;
    /// The rules of `ratings.*`. Kept in storage like `PetitionRules` (key
    /// `:RatingsRules:`), so that a test chain can try them.
    pub storage RatingsRules: pallet_capita_ratings::Rules = crate::ratings::rules();
}

parameter_types! {
    /// `funnel.pass_share` of `rules/alpha.toml`, in parts per million.
    pub const FunnelPassShare: u32 = capita_rules::alpha::FUNNEL_PASS_SHARE_PPM;
    /// `funnel.pass_within` of `rules/alpha.toml`, in seconds.
    pub const FunnelPassWithin: u64 = capita_rules::alpha::FUNNEL_PASS_WITHIN.secs();
}

/// The funnel notice (owner H3, ADR 0046): the values of `funnel.*`.
impl pallet_capita_funnel::Config for Runtime {
    type PassShare = FunnelPassShare;
    type PassWithin = FunnelPassWithin;
}

parameter_types! {
    /// `kudos.reserve_for` of `rules/alpha.toml`, in seconds.
    pub const KudosReserveFor: u64 = capita_rules::alpha::KUDOS_RESERVE_FOR.secs();
    /// `kudos.max_open` of `rules/alpha.toml`.
    pub const KudosMaxOpen: u32 = capita_rules::alpha::KUDOS_MAX_OPEN;
}

/// Kudos reserved for somebody without an account (rule 38, ADR 0048): the
/// values of `kudos.*`.
impl pallet_capita_kudos::Config for Runtime {
    type Ledger = crate::kudos::Ledger;
    type ReserveFor = KudosReserveFor;
    type MaxOpen = KudosMaxOpen;
}

parameter_types! {
    /// `market.open` of `rules/alpha.toml`. Kept in storage like
    /// `KeyMoveDelay`, so that root can open the market of a test chain
    /// (`system.setStorage`, key `:MarketOpen:` hashed with twox_128).
    pub storage MarketOpen: bool = capita_rules::alpha::MARKET_OPEN;
    /// `market.count_sales` of `rules/alpha.toml`, in storage likewise.
    pub storage MarketCountSales: bool = capita_rules::alpha::MARKET_COUNT_SALES;
    /// `market.corner.without_id` of `rules/alpha.toml`, in storage
    /// likewise. On a real chain only after `safety.outside_sound`.
    pub storage MarketWithoutId: bool = capita_rules::alpha::MARKET_CORNER_WITHOUT_ID;
    /// The rest of `market.corner.*`.
    pub const MarketCorner: capita_goods::corner::CornerParams =
        capita_rules::alpha::MARKET_CORNER;
    pub const MarketShowIdWithin: capita_core::types::Duration =
        capita_rules::alpha::MARKET_CORNER.show_id_within;
    /// `market.escrow.*` of `rules/alpha.toml`.
    pub const MarketEscrow: capita_core::escrow::EscrowRules =
        capita_rules::alpha::MARKET_ESCROW;
    /// `market.seller.*` of `rules/alpha.toml`.
    pub const MarketSeller: capita_goods::sanction::Ladder = capita_rules::alpha::MARKET_SELLER;
}

/// Every sale held until the goods are there (rules 36 and 42, ADR 0057).
/// Root stands for the decider: the board of the Verein, later a jury of
/// members (rule 27, Q4).
impl pallet_capita_market::Config for Runtime {
    type Ledger = crate::market::Ledger;
    type Goods = crate::market::Goods;
    type DeciderOrigin = EnsureRoot<AccountId>;
    type Open = MarketOpen;
    type CountSales = MarketCountSales;
    type WithoutId = MarketWithoutId;
    type ShowIdWithin = MarketShowIdWithin;
    type Escrow = MarketEscrow;
    type Seller = MarketSeller;
}

parameter_types! {
    /// The goods rules (`[goods]` of `rules/alpha.toml`), checked when
    /// `capita-rules` was built. Kept in storage like `DecidersRules` (key
    /// `:GoodsRules:`), so that a test chain can try them.
    pub storage GoodsRules: capita_goods::GoodsParams =
        capita_rules::alpha::goods().expect("checked when capita-rules was built");
    pub const WorksPriority: u64 = 1 << 20;
}

/// Who registered which work first, held uploads, the copyright ladder
/// (rules 27 and 28, ADR 0058). Root stands for the decider, like in the
/// market.
impl pallet_capita_works::Config for Runtime {
    type Accounts = crate::market::Sellers;
    type Paused = Paused;
    type DeciderOrigin = EnsureRoot<AccountId>;
    type RegistryOrigin = EnsureRoot<AccountId>;
    type Rewards = crate::market::Finders;
    type Rules = GoodsRules;
    type Corner = MarketCorner;
    type UnsignedPriority = WorksPriority;
}

parameter_types! {
    /// `verification.document_level` of `rules/alpha.toml`.
    pub const DocumentLevel: u8 = capita_rules::alpha::DOCUMENT_LEVEL;
    /// `children.own_check_from_age`.
    pub const OwnCheckFromAge: u16 = capita_rules::alpha::OWN_CHECK_FROM_AGE;
    /// `children.parent_check_until_age`.
    pub const ParentCheckUntilAge: u16 = capita_rules::alpha::PARENT_CHECK_UNTIL_AGE;
    /// `children.max_per_year`.
    pub const ChildrenPerYear: u32 = capita_rules::alpha::CHILDREN_PER_YEAR;
    /// `issuance.kids.hold_until_age`.
    pub const KidsHoldUntilAge: u16 = capita_rules::alpha::KIDS_HOLD_UNTIL_AGE;
    /// `helpers.*` and `vouching.*` (ADR 0195).
    pub const HelperTerm: u64 = capita_rules::alpha::HELPER_TERM.secs();
    pub const VouchedPerDay: u32 = capita_rules::alpha::VOUCHED_PER_DAY;
    /// `vouching.on`, in storage like [`MarketOpen`].
    pub storage VouchingOn: bool = capita_rules::alpha::VOUCHING_ON;
    pub const Vouchers: u32 = capita_rules::alpha::VOUCHERS;
    pub const VouchPerYear: u32 = capita_rules::alpha::VOUCH_PER_YEAR;
    pub const VouchWithin: u64 = capita_rules::alpha::VOUCH_WITHIN.secs();
}

/// Children, led by a verified parent (ADR 0052): the values of `children.*`.
impl pallet_capita_family::Config for Runtime {
    type RuntimeCall = RuntimeCall;
    type Ledger = crate::family::Ledger;
    type ChildCalls = crate::family::ChildCalls;
    type SpendingCalls = crate::family::SpendingCalls;
    type ObjectingCalls = crate::family::ObjectingCalls;
    type AccreditorOrigin = EnsureRoot<AccountId>;
    type ParentLevel = DocumentLevel;
    type OwnCheckFromAge = OwnCheckFromAge;
    type ParentCheckUntilAge = ParentCheckUntilAge;
    type MaxPerYear = ChildrenPerYear;
    type HoldUntilAge = KidsHoldUntilAge;
    type HelperTerm = HelperTerm;
    type VouchedPerDay = VouchedPerDay;
    type VouchingOn = VouchingOn;
    type Vouchers = Vouchers;
    type VouchPerYear = VouchPerYear;
    type VouchWithin = VouchWithin;
}
