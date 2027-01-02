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

//! Runtime of the Capita Money test chain.
//!
//! The rules live in `capita-core`, their chain form in `pallet-capita`. This
//! crate only composes: consensus (Aura, GRANDPA, writers in shifts by
//! `pallet-capita-writers` and `pallet-session`, ADR 0033), time, a sudo key that
//! stands in for governance, the rules, Duniter's identity and membership
//! pallets, and the credential pallet that decides who is a person. Design:
//! `docs/adr/0010-test-chain.md`, `docs/adr/0011-identity-by-credentials.md`.

#![cfg_attr(not(feature = "std"), no_std)]
// The macro that puts the pallets together nests once per pallet.
#![recursion_limit = "256"]

#[cfg(feature = "std")]
include!(concat!(env!("OUT_DIR"), "/wasm_binary.rs"));

extern crate alloc;

pub mod apis;
pub mod ballot;
#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarks;
pub mod cards;
#[cfg(test)]
mod chaos;
pub mod configs;
#[cfg(feature = "runtime-benchmarks")]
pub mod costs;
pub mod deciders;
#[cfg(test)]
mod economy;
pub mod family;
pub mod funnel;
pub mod genesis_config_presets;
pub mod holders;
pub mod identity;
pub mod kudos;
pub mod market;
#[cfg(test)]
mod measured;
pub mod nonce;
pub mod petition;
pub mod quota;
pub mod ratings;
#[cfg(test)]
mod tests;
pub mod updates;
#[cfg(all(test, feature = "try-runtime"))]
mod upgrade;
pub mod writers;

use alloc::vec::Vec;
use sp_runtime::{
    generic, impl_opaque_keys,
    traits::{BlakeTwo256, IdentifyAccount, Verify},
    MultiAddress, MultiSignature,
};
#[cfg(feature = "std")]
use sp_version::NativeVersion;
use sp_version::RuntimeVersion;

pub use frame_system::Call as SystemCall;
pub use pallet_capita::Call as CapitaCall;
pub use pallet_capita_credential::Call as CredentialCall;
pub use pallet_capita_door::Call as DoorCall;
pub use pallet_timestamp::Call as TimestampCall;
#[cfg(any(feature = "std", test))]
pub use sp_runtime::BuildStorage;

/// Types the node handles without knowing the runtime: blocks whose
/// transactions stay opaque bytes.
pub mod opaque {
    use super::*;
    use sp_runtime::{
        generic,
        traits::{BlakeTwo256, Hash as HashT},
    };

    pub use sp_runtime::OpaqueExtrinsic as UncheckedExtrinsic;

    /// Opaque block header type.
    pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
    /// Opaque block type.
    pub type Block = generic::Block<Header, UncheckedExtrinsic>;
    /// Opaque block identifier type.
    pub type BlockId = generic::BlockId<Block>;
    /// Opaque block hash type.
    pub type Hash = <BlakeTwo256 as HashT>::Output;
}

impl_opaque_keys! {
    /// The keys a block author holds.
    pub struct SessionKeys {
        /// Block production.
        pub aura: Aura,
        /// Finality.
        pub grandpa: Grandpa,
    }
}

/// Where `costs.rs` measures.
#[cfg(feature = "runtime-benchmarks")]
pub type Costs = costs::Pallet<Runtime>;

/// The pallets with benchmarks (`scripts/benchmark-pallet.sh`). The names
/// are resolved where `list_benchmarks!` and `add_benchmarks!` are used
/// (`apis.rs`, with the crate's items in scope).
#[cfg(feature = "runtime-benchmarks")]
mod benches {
    frame_benchmarking::define_benchmarks!(
        [pallet_capita, Capita]
        [pallet_capita_ballot, Ballot]
        [pallet_capita_credential, Credential]
        [pallet_capita_door, Door]
        [pallet_capita_keys, Keys]
        [pallet_capita_quota, Quota]
        [pallet_capita_writers, Writers]
        [costs, Costs]
    );
}
/// Name and version of this runtime. `spec_version` rises with every change
/// of the rules of the chain, `transaction_version` with every change of the
/// form of a transaction.
#[sp_version::runtime_version]
pub const VERSION: RuntimeVersion = RuntimeVersion {
    spec_name: alloc::borrow::Cow::Borrowed("capita-test"),
    impl_name: alloc::borrow::Cow::Borrowed("capita-test"),
    authoring_version: 1,
    spec_version: 48,
    impl_version: 1,
    apis: apis::RUNTIME_API_VERSIONS,
    transaction_version: 7,
    system_version: 1,
};

/// Target time between two blocks, in milliseconds. It cannot change once the
/// chain runs: block production derives its slots from it.
pub const MILLI_SECS_PER_BLOCK: u64 = 6000;
/// Length of a slot of block production, in milliseconds.
pub const SLOT_DURATION: u64 = MILLI_SECS_PER_BLOCK;

/// Blocks per minute.
pub const MINUTES: BlockNumber = 60_000 / (MILLI_SECS_PER_BLOCK as BlockNumber);
/// Blocks per hour.
pub const HOURS: BlockNumber = MINUTES * 60;
/// Blocks per day.
pub const DAYS: BlockNumber = HOURS * 24;

/// A span of `secs` seconds in blocks, rounded down; the highest block
/// number if it does not fit.
pub const fn blocks(secs: u64) -> BlockNumber {
    let blocks = secs.saturating_mul(1000) / MILLI_SECS_PER_BLOCK;
    if blocks > BlockNumber::MAX as u64 {
        BlockNumber::MAX
    } else {
        blocks as BlockNumber
    }
}

/// The version information used to identify this runtime when compiled natively.
#[cfg(feature = "std")]
pub fn native_version() -> NativeVersion {
    NativeVersion {
        runtime_version: VERSION,
        can_author_with: Default::default(),
    }
}

/// Signature of a transaction: sr25519, ed25519 or ECDSA.
pub type Signature = MultiSignature;

/// An account is its public key: 32 bytes, the form `capita-core` uses.
pub type AccountId = <<Signature as Verify>::Signer as IdentifyAccount>::AccountId;

/// Number of transactions an account has sent.
pub type Nonce = u32;

/// A hash of some data used by the chain.
pub type Hash = sp_core::H256;

/// Number of a block.
pub type BlockNumber = u32;

/// Number of an identity (Duniter's identity pallet).
pub type IdtyIndex = u32;

/// The address format for describing accounts.
pub type Address = MultiAddress<AccountId, ()>;

/// Block header type as expected by this runtime.
pub type Header = generic::Header<BlockNumber, BlakeTwo256>;

/// Block type as expected by this runtime.
pub type Block = generic::Block<Header, UncheckedExtrinsic>;

/// A block signed with a justification.
pub type SignedBlock = generic::SignedBlock<Block>;

/// BlockId type as expected by this runtime.
pub type BlockId = generic::BlockId<Block>;

/// What every transaction is checked against before it runs. No entry charges
/// a fee: the chain has none (rules diary 12). In its place the nonce check
/// counts the free transactions of the sender (`nonce`, ADR 0029).
pub type TxExtension = (
    frame_system::AuthorizeCall<Runtime>,
    frame_system::CheckNonZeroSender<Runtime>,
    frame_system::CheckSpecVersion<Runtime>,
    frame_system::CheckTxVersion<Runtime>,
    frame_system::CheckGenesis<Runtime>,
    frame_system::CheckEra<Runtime>,
    nonce::CheckNonce<Runtime>,
    frame_system::CheckWeight<Runtime>,
    frame_system::WeightReclaim<Runtime>,
);

/// Unchecked extrinsic type as expected by this runtime.
pub type UncheckedExtrinsic =
    generic::UncheckedExtrinsic<Address, RuntimeCall, Signature, TxExtension>;

/// The payload being signed in transactions.
pub type SignedPayload = generic::SignedPayload<RuntimeCall, TxExtension>;

/// Executive: handles dispatch to the various modules.
pub type Executive = frame_executive::Executive<
    Runtime,
    Block,
    frame_system::ChainContext<Runtime>,
    Runtime,
    AllPalletsWithSystem,
    Migrations,
>;

/// What an update does with the records of the runtimes before it, in its
/// first block (ADR 0082). [`updates::OverBlocks`] follow over several.
pub type Migrations = (
    pallet_capita::migrations::Migrations<Runtime>,
    pallet_capita_ballot::migrations::Migrations<Runtime>,
    pallet_capita_family::migrations::Migrations<Runtime>,
    pallet_capita_deciders::migrations::Migrations<Runtime>,
);

/// The pallets of the chain. An index never changes once a chain runs; the
/// gaps leave room.
#[frame_support::runtime]
mod runtime {
    #[runtime::runtime]
    #[runtime::derive(
        RuntimeCall,
        RuntimeEvent,
        RuntimeError,
        RuntimeOrigin,
        RuntimeFreezeReason,
        RuntimeHoldReason,
        RuntimeSlashReason,
        RuntimeLockId,
        RuntimeTask,
        RuntimeViewFunction
    )]
    pub struct Runtime;

    #[runtime::pallet_index(0)]
    pub type System = frame_system;

    #[runtime::pallet_index(1)]
    pub type Timestamp = pallet_timestamp;

    #[runtime::pallet_index(2)]
    pub type Aura = pallet_aura;

    #[runtime::pallet_index(3)]
    pub type Grandpa = pallet_grandpa;

    #[runtime::pallet_index(4)]
    pub type Sudo = pallet_sudo;

    // before the session pallet: its genesis asks for the first writers
    #[runtime::pallet_index(5)]
    pub type Writers = pallet_capita_writers;

    #[runtime::pallet_index(6)]
    pub type Session = pallet_session;

    #[runtime::pallet_index(7)]
    pub type Historical = pallet_session::historical;

    /// Offences of block writers (two blocks or two votes for one place),
    /// each counted once; the writers pallet bars the offender (ADR 0049).
    #[runtime::pallet_index(8)]
    pub type Offences = pallet_offences;

    /// Who wrote the block now: the reporter of GRANDPA's equivocation
    /// reports.
    #[runtime::pallet_index(9)]
    pub type Authorship = pallet_authorship;

    /// Conversions of records that take more than one block (ADR 0170).
    #[runtime::pallet_index(11)]
    pub type Updates = pallet_migrations;

    /// The rules of Capita Money.
    #[runtime::pallet_index(10)]
    pub type Capita = pallet_capita;

    /// Duniter: one identity per person.
    #[runtime::pallet_index(20)]
    pub type Identity = pallet_identity;

    /// Duniter: which identities currently count as members.
    #[runtime::pallet_index(21)]
    pub type Membership = pallet_membership;

    /// Who is a person: trusted identity services and their claims.
    #[runtime::pallet_index(22)]
    pub type Credential = pallet_capita_credential;

    /// The euro door: doors that take payments in euro, and the vouchers
    /// they sign. Its index is part of the form of the redeeming
    /// transaction (`capita_door::encoding::redeem_call`).
    #[runtime::pallet_index(23)]
    pub type Door = pallet_capita_door;

    /// The keys of a person's devices: passkeys and device keys, up to
    /// `keys.max_keys` per account, actions without signer and fee
    /// (ADR 0020). Its index is part of the bytes the app writes
    /// (`app/chain/keys.js`, `KEYS.pallet`).
    #[runtime::pallet_index(24)]
    pub type Keys = pallet_capita_keys;

    /// What stands in for the fee: a free number of transactions per
    /// verified person and day; keys without a person may only open an
    /// account and present their claim (rules diary 32, ADR 0029).
    #[runtime::pallet_index(25)]
    pub type Quota = pallet_capita_quota;

    /// The secret ballot (ADR 0035): census of verified persons, trustee
    /// councils, polls, ballots without signer, re-encryption by the block
    /// author, the count. Test chains, non-binding polls. Its index is part
    /// of the bytes the app writes (`app/features/voting/chain.js`).
    #[runtime::pallet_index(26)]
    pub type Ballot = pallet_capita_ballot;

    /// The funnel notice (owner H3, ADR 0046): one record per sender, one
    /// number per receiver; each sender's app reads them
    /// (`app/features/funnel/`). No calls.
    #[runtime::pallet_index(27)]
    pub type Funnel = pallet_capita_funnel;

    /// Kudos reserved for somebody without an account (rule 38, ADR 0048):
    /// held in the giver's account under a one-time key, claimed with its
    /// signature. Its index is part of the bytes the app writes
    /// (`app/features/kudos/chain.js`).
    #[runtime::pallet_index(28)]
    pub type Kudos = pallet_capita_kudos;

    /// Children: accounts without a key, led by a verified parent (ADR
    /// 0052). Its index will be part of the bytes the app writes.
    #[runtime::pallet_index(29)]
    pub type Family = pallet_capita_family;

    /// The market (rules 36 and 42, ADR 0057): every sale held in the
    /// buyer's account until the goods are there, complaints, the ladder of
    /// sellers. Closed (`market.open`) until the app has a market.
    #[runtime::pallet_index(30)]
    pub type Market = pallet_capita_market;

    /// The registry of works (rules 27 and 28, ADR 0058): who registered
    /// which file first, uploads held for a look, the copyright ladder. Its
    /// index is part of the bytes the checking service writes
    /// (`services/works/src/chain.rs`).
    #[runtime::pallet_index(31)]
    pub type Works = pallet_capita_works;

    /// The petition door (rule 22, ADR 0131): petitions opened and signed
    /// without a name, then discussion, research, proposal, secret vote.
    /// After the ballot, whose census and polls it uses. Its index is part
    /// of the bytes the app writes (`app/features/voting/petition.js`).
    #[runtime::pallet_index(32)]
    pub type Petition = pallet_capita_petition;

    /// Several people instead of the sudo key (rule 43, ADR 0101): off until
    /// root appoints a circle. Its index is part of the bytes the holders'
    /// tool writes (`tools/holder`).
    #[runtime::pallet_index(40)]
    pub type Holders = pallet_capita_holders;

    /// The number of the newest version of the programs, named by the people
    /// who sign versions (ADR 0172): off until the rules name them. Its name
    /// and index are part of what the hosting kit asks and the holders' tool
    /// writes (`tools/host`, `tools/holder`).
    #[runtime::pallet_index(41)]
    pub type Versions = pallet_capita_versions;

    /// Ratings in the chat (task 2.73, ADR 0173): anonymous reports of a
    /// month, added up. Off (`ratings.on`). After the ballot, whose census
    /// it uses. Its name and index are part of the bytes the app reads and
    /// writes (`app/features/statistics/chain.js`, `capita-ballot-wasm`).
    #[runtime::pallet_index(42)]
    pub type Ratings = pallet_capita_ratings;

    /// Who decides quarrels (task 7.7, ADR 0191): a board, later a jury drawn
    /// by chance. Off (`deciders.on`). After everything it can decide about.
    #[runtime::pallet_index(43)]
    pub type Deciders = pallet_capita_deciders;
}
