// Capita Money – pallet-capita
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

//! # pallet-capita
//!
//! The monetary rules of [Capita Money](https://capitamoney.com) inside a
//! Substrate runtime. The pallet decides nothing itself: every call loads
//! state, asks `capita-core` for a plan and applies it – the same rules and
//! the same code as on a service host (`docs/architecture.md`).
//!
//! What the pallet adds is what a host has to supply:
//! - **storage**: account states, the versions of the rules (each call
//!   loads only those it needs, [`history`], ADR 0043), the public totals, and the live numbers of the payout schedule, counted every day
//!   (ADR 0036, [`days`]);
//! - **the ledger**: a balance per account that may go below zero down to
//!   the credit line (which is why `pallet-balances` is not used, see
//!   `docs/adr/0009`);
//! - **time**: the block timestamp, never a device clock;
//! - **authority**: who may change rules, attest persons, grant credit
//!   lines and mint purchased money – each an origin chosen by the runtime;
//!   bought money also arrives through the euro door (`pallet-capita-door`,
//!   [`Pallet::do_purchase`]);
//! - **consent**: a loan needs an offer of the lender and the acceptance of
//!   the borrower.
//!
//! A call is applied as a whole or not at all (FRAME calls are storage
//! transactions).
//!
//! Weights come from the benchmarks (`benchmarking.rs`, `weights.rs`). Days
//! close when the clock of the chain moves, before any call of the block
//! ([`days`], ADR 0042): at most [`DAYS_PER_BLOCK`] per block, weighed in
//! the block, so no call ever closes a day or pays for one. There are no
//! transaction fees – protection against spam is a matter for the runtime.

#![cfg_attr(not(feature = "std"), no_std)]
// FRAME derives `Clone` for events and calls field by field. Clippy versions
// after 1.97 look into that generated code and report every `Copy` field.
#![allow(clippy::clone_on_copy)]
#![forbid(unsafe_code)]

extern crate alloc;

pub use pallet::*;

#[cfg(feature = "runtime-benchmarks")]
pub mod benchmarking;
pub mod days;
pub use days::DAYS_PER_BLOCK;
pub mod history;
pub mod migrations;
pub mod walk;
pub mod weights;
pub use weights::WeightInfo;

/// What other pallets of the runtime learn of the money that moves – for
/// the funnel notice (`pallet-capita-funnel`, owner H3, ADR 0046): every
/// payout, every payment and every account that is gone. They only count;
/// nothing they do can stop a payment.
pub trait Watch {
    /// `account` received a payout of `amount` (minted by its claim).
    fn paid_out(
        account: &capita_core::types::AccountId,
        amount: capita_core::types::Amount,
        now: capita_core::types::Timestamp,
    );
    /// `from` paid `amount` to `to` (the account a moved one moved to).
    fn paid(
        from: &capita_core::types::AccountId,
        to: &capita_core::types::AccountId,
        amount: capita_core::types::Amount,
        now: capita_core::types::Timestamp,
    );
    /// `account` is gone: moved to a new key, or closed.
    fn gone(account: &capita_core::types::AccountId);
    /// The most one of the three costs.
    fn weight() -> frame_support::weights::Weight;
}

/// Nobody watches.
impl Watch for () {
    fn paid_out(
        _: &capita_core::types::AccountId,
        _: capita_core::types::Amount,
        _: capita_core::types::Timestamp,
    ) {
    }
    fn paid(
        _: &capita_core::types::AccountId,
        _: &capita_core::types::AccountId,
        _: capita_core::types::Amount,
        _: capita_core::types::Timestamp,
    ) {
    }
    fn gone(_: &capita_core::types::AccountId) {}
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

/// The accounts that depend on another one: the children a parent leads
/// (ADR 0052). `()`: nobody.
pub trait Dependants {
    /// Whether anybody depends on `who`.
    fn any(who: &capita_core::types::AccountId) -> bool;
    /// What that costs at most.
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

impl Dependants for () {
    fn any(_: &capita_core::types::AccountId) -> bool {
        false
    }
}

/// The moves of accounts to a new key that wait (`pallet-capita-credential`,
/// owner O52). `()`: none.
pub trait Moves {
    /// The state a waiting move, a dispute about it or the holder's own lock
    /// from before a freeze keeps `who` in; `was_locked`: the holder's own
    /// lock is what was asked for.
    fn lock(
        who: &capita_core::types::AccountId,
        was_locked: bool,
    ) -> Option<capita_core::account::AccountStatus>;
    /// The authority freezes `who`, whose holder had locked it: that lock
    /// is there again when the freeze ends.
    fn keep_lock(who: &capita_core::types::AccountId);
    /// `who` was closed: a move from it or to it ends.
    fn closed(who: &capita_core::types::AccountId);
    /// The most one of them costs.
    fn weight() -> frame_support::weights::Weight;
}

impl Moves for () {
    fn lock(
        _: &capita_core::types::AccountId,
        _: bool,
    ) -> Option<capita_core::account::AccountStatus> {
        None
    }
    fn keep_lock(_: &capita_core::types::AccountId) {}
    fn closed(_: &capita_core::types::AccountId) {}
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

/// Capita other pallets of the runtime hold back in an account: the
/// account keeps them, but its key cannot spend them (kudos reserved for
/// somebody without an account, `pallet-capita-kudos`, ADR 0048). Every
/// payment, loan and repayment the key makes counts only the rest; the
/// holder moves held Capita through [`Pallet::do_pay`]. Demurrage, closing
/// and a move to a new key are not stopped by a hold.
pub trait Holds {
    /// What is held back in `account` at `now`.
    fn held(
        account: &capita_core::types::AccountId,
        now: capita_core::types::Timestamp,
    ) -> capita_core::types::Amount;
    /// `from` moved to a new key, `to`: the holds follow.
    fn moved(
        from: &capita_core::types::AccountId,
        to: &capita_core::types::AccountId,
        now: capita_core::types::Timestamp,
    );
    /// `account` was closed: its holds end.
    fn closed(account: &capita_core::types::AccountId);
    /// Whether a hold in `account` is promised to somebody who may have
    /// delivered already (a purchase): its key cannot close the account
    /// under them.
    fn promised(_: &capita_core::types::AccountId) -> bool {
        false
    }
    /// Whether a full ban keeps `account` from sending and receiving Capita
    /// (rule 27). What it claims by age, repays or owes for a purchase goes
    /// on.
    fn barred(_: &capita_core::types::AccountId, _: capita_core::types::Timestamp) -> bool {
        false
    }
    /// The most one of them costs.
    fn weight() -> frame_support::weights::Weight;
}

/// Nothing is held.
impl Holds for () {
    fn held(
        _: &capita_core::types::AccountId,
        _: capita_core::types::Timestamp,
    ) -> capita_core::types::Amount {
        capita_core::types::Amount::ZERO
    }
    fn moved(
        _: &capita_core::types::AccountId,
        _: &capita_core::types::AccountId,
        _: capita_core::types::Timestamp,
    ) {
    }
    fn closed(_: &capita_core::types::AccountId) {}
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

/// What the benchmarks need from the runtime (`benchmarking.rs`).
#[cfg(feature = "runtime-benchmarks")]
pub trait BenchmarkHelper {
    /// Sets the clock of the chain, in seconds since the Unix epoch.
    fn set_time(secs: u64);
}
#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

#[frame_support::pallet]
pub mod pallet {
    use alloc::boxed::Box;

    use capita_core::account::{AccountState, AccountStatus};
    use capita_core::attributes::Attestation;
    use capita_core::errors::{ArithmeticError, CoreError};
    use capita_core::history::MAX_PENDING_VERSIONS;
    use capita_core::issuance::dose::{DoseStep, Signal, UseCounts, UseRecord};
    use capita_core::issuance::schedule::{BaselineChange, LiveNumbers};
    use capita_core::issuance::years::{self, StepKind};
    use capita_core::params::{in_force_at, Params, MAX_HOLD_DAYS};
    use capita_core::plan::Plan;
    use capita_core::ports::{Event as RuleEvent, LedgerOp, MintKind, TierGate};
    use capita_core::totals::Totals;
    use capita_core::types::{
        AccountId as CoreId, Amount, Balance, Date, PersonId, TierId, Timestamp, WeightedYears,
    };

    use crate::days::ChainDays;
    use crate::{Holds, Watch, WeightInfo};
    use capita_core::{demurrage, issuance, lifecycle, loans, recovery};
    use frame_support::pallet_prelude::*;
    use frame_support::traits::UnixTime;
    use frame_system::pallet_prelude::*;

    /// The form of the stored records; [`crate::migrations`] brings older
    /// ones up to it.
    pub const STORAGE_VERSION: StorageVersion = StorageVersion::new(6);

    #[pallet::pallet]
    #[pallet::storage_version(STORAGE_VERSION)]
    pub struct Pallet<T>(_);

    /// What the runtime supplies. Account identifiers must be 32 bytes, the
    /// form the rules use.
    #[pallet::config]
    pub trait Config:
        frame_system::Config<RuntimeEvent: From<Event<Self>>, AccountId: Into<[u8; 32]>>
    {
        /// The clock: block time (`pallet-timestamp`).
        type Time: UnixTime;
        /// Who may put a new version of the rules into force.
        ///
        /// Offene Frage: E1 – who changes the rules.
        type GovernanceOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Who may attest persons and freeze or close accounts: the identity
        /// adapter (a credential pallet, a committee, …).
        ///
        /// Offene Frage: F3 – identity provider; B5 – who freezes and closes.
        type IdentityOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Who may mint purchased money after a payment in ordinary money
        /// has been confirmed outside the chain.
        type PurchaseOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Who may grant and change credit lines.
        ///
        /// Offene Frage: C1 – who grants credit lines.
        type CreditOrigin: EnsureOrigin<Self::RuntimeOrigin>;

        /// Who may record a paid sale between members (the market revenue
        /// of the payout schedule, ADR 0036). Until the market with escrow
        /// exists (2discuss AF), an origin; a market pallet of the same
        /// runtime calls [`Pallet::do_record_sale`].
        type MarketOrigin: EnsureOrigin<Self::RuntimeOrigin>;
        /// Whether a step of the ladder is unlocked.
        ///
        /// Offene Frage: B3 – default `capita_core::ports::NoGate`.
        type TierGate: TierGate + Default;
        /// Who learns of payouts, payments and accounts that are gone (the
        /// funnel notice, ADR 0046); `()` for nobody.
        type Watch: crate::Watch;
        /// Who holds Capita back in accounts: reserved kudos (ADR 0048);
        /// `()` for nobody.
        type Holds: crate::Holds;
        /// Who depends on an account: it does not close under them.
        type Dependants: crate::Dependants;
        /// The moves to a new key that wait.
        type Moves: crate::Moves;
        /// Days without a verification after which an account closes by
        /// itself (rule 20); zero: never.
        type CloseAfter: Get<u32>;
        /// Whether the chain stands still while an update converts its records
        /// (ADR 0170): then the close of a day waits.
        type Paused: Get<bool>;
        /// Weights of the calls, measured by the benchmarks.
        type WeightInfo: crate::WeightInfo;
        /// Readies the chain for the benchmarks.
        #[cfg(feature = "runtime-benchmarks")]
        type BenchmarkHelper: crate::BenchmarkHelper;
    }

    /// State of every account, as the rules keep it.
    #[pallet::storage]
    pub type Accounts<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, AccountState>;

    /// The ledger: balance per account in cents. Negative = drawn credit
    /// line.
    #[pallet::storage]
    pub type Balances<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Balance, ValueQuery>;

    /// Money in circulation in cents, counted by the ledger: everything
    /// minted minus everything burnt. Must equal the supply of
    /// [`PublicTotals`], which is counted from the events.
    #[pallet::storage]
    pub type TotalSupply<T: Config> = StorageValue<_, u128, ValueQuery>;

    /// How many versions of the rules have been enacted: they are kept
    /// under the positions 0 … count − 1 of [`ParamsVersions`].
    #[pallet::storage]
    pub type ParamsCount<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// Every version of the rules by its position, the first 0. Kept for
    /// good: a claim or a demurrage settlement may reach back across many
    /// versions. A call loads only those its accounts reach back to
    /// ([`crate::history`], ADR 0043).
    #[pallet::storage]
    #[pallet::unbounded]
    pub type ParamsVersions<T: Config> = StorageMap<_, Twox64Concat, u32, Params>;

    /// The account each verified person holds: one person, one account.
    #[pallet::storage]
    pub type PersonAccount<T: Config> = StorageMap<_, Blake2_128Concat, PersonId, CoreId>;

    /// Accounts that moved to a new key: the closed account, and the
    /// account of its person now. What is paid to the first reaches the
    /// second.
    #[pallet::storage]
    pub type MovedTo<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, CoreId>;

    /// Public sums over all events (transparency).
    #[pallet::storage]
    pub type PublicTotals<T: Config> = StorageValue<_, Totals, ValueQuery>;

    // ------------------------------------------- the live numbers (ADR 0036)
    // What the chain counts for the payout schedule. Nobody sets them; the
    // names are those of `rules/alpha.toml` and the spec.

    /// Verified members: people with a date of birth whose verification
    /// holds. When it runs out they are no longer counted, until they
    /// verify again.
    #[pallet::storage]
    pub type VerifiedMembers<T: Config> = StorageValue<_, u64, ValueQuery>;

    /// The verified members one after another, from place 0 without a gap:
    /// whoever draws lots among them draws a place (ADR 0191). The place of
    /// one who leaves goes to the last one.
    #[pallet::storage]
    pub type PlaceAt<T: Config> = StorageMap<_, Twox64Concat, u32, CoreId>;

    /// The place of each verified member in [`PlaceAt`].
    #[pallet::storage]
    pub type PlaceOf<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, u32>;

    /// How many places there are.
    #[pallet::storage]
    pub type Places<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// Per counted member whose verification ends by itself: the first day
    /// that begins without it.
    #[pallet::storage]
    pub type EndsAt<T: Config> = StorageMap<_, Twox64Concat, CoreId, u32>;

    /// [`EndsAt`] by day: whom that day does not count any more. They leave
    /// in the course of the day before.
    #[pallet::storage]
    pub type EndsOn<T: Config> = StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, CoreId, ()>;

    /// The day up to which [`EndsOn`] was worked off.
    #[pallet::storage]
    pub type EndsFrom<T: Config> = StorageValue<_, u32>;

    /// Members whose verification ran out: open accounts, not counted. With
    /// the first day without it, from which the years until the account
    /// closes by itself are counted (rule 20).
    #[pallet::storage]
    pub type LapsedMembers<T: Config> = StorageMap<_, Twox64Concat, CoreId, u32>;

    /// [`LapsedMembers`] by day.
    #[pallet::storage]
    pub type LapsedOn<T: Config> = StorageDoubleMap<_, Twox64Concat, u32, Twox64Concat, CoreId, ()>;

    /// The day up to which [`LapsedOn`] was worked off.
    #[pallet::storage]
    pub type LapsedFrom<T: Config> = StorageValue<_, u32>;

    /// Accounts that closed by themselves, with the day. Only their persons
    /// may come back: the account opens again, or moves to a new key.
    #[pallet::storage]
    pub type Rested<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, u32>;

    /// Unverified accounts that joined in the last 12 months.
    #[pallet::storage]
    pub type ExpectedNewMembers<T: Config> = StorageValue<_, u64, ValueQuery>;

    /// Paid sales between members, rolling 365 days (recounted daily).
    #[pallet::storage]
    pub type MarketRevenueLast365Days<T: Config> = StorageValue<_, Amount, ValueQuery>;

    /// All issued Capita on the last closed day (incl. seeds and bought
    /// Capita, minus what was burnt).
    #[pallet::storage]
    pub type CapitaInCirculation<T: Config> = StorageValue<_, Amount, ValueQuery>;

    /// How many new Capita may come: max(0, revenue ÷ backing target −
    /// circulation), on the last closed day.
    #[pallet::storage]
    pub type UncoveredRoom<T: Config> = StorageValue<_, Amount, ValueQuery>;

    /// Age weights of the members plus the expected new members at the
    /// average weight, on the last closed day.
    #[pallet::storage]
    pub type TotalAgeWeight<T: Config> = StorageValue<_, WeightedYears, ValueQuery>;

    /// What the market could pay per weighted year of age today.
    #[pallet::storage]
    pub type DistributionBaseline<T: Config> = StorageValue<_, Amount, ValueQuery>;

    /// The most anyone may get per weighted year of age today.
    #[pallet::storage]
    pub type PayoutCeiling<T: Config> = StorageValue<_, Amount, ValueQuery>;

    /// Rise or fall of the baseline since the day before (▲ ▼).
    #[pallet::storage]
    pub type DistributionBaselineChange<T: Config> = StorageValue<_, BaselineChange, ValueQuery>;

    // --------------------------------------------- what they are counted from

    /// The last day closed, in days since 1970-01-01.
    #[pallet::storage]
    pub type ClosedUntil<T: Config> = StorageValue<_, u32>;

    /// The position of the version of the rules in force at the start of
    /// the last closed day: a close looks only at the versions after it.
    #[pallet::storage]
    pub type DayRules<T: Config> = StorageValue<_, u32, ValueQuery>;

    /// The live numbers of every closed day: birthdays and welcome gifts
    /// are paid with the numbers of their own day; the history behind the
    /// dashboard.
    #[pallet::storage]
    pub type DayRecords<T: Config> = StorageMap<_, Twox64Concat, u32, LiveNumbers>;

    /// The baselines of the last closed days, oldest first: the payout
    /// ceiling is the lowest of the last `hold_days` of them.
    #[pallet::storage]
    pub type RecentBaselines<T: Config> =
        StorageValue<_, BoundedVec<Amount, ConstU32<{ MAX_HOLD_DAYS as u32 }>>, ValueQuery>;

    /// Counted sales per day.
    #[pallet::storage]
    pub type SalesOn<T: Config> = StorageMap<_, Twox64Concat, u32, Amount, ValueQuery>;

    /// Sales counted, once per buyer, seller and item (counting limits C13).
    #[pallet::storage]
    pub type CountedSales<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, (CoreId, CoreId), Blake2_128Concat, [u8; 32], ()>;

    /// Accounts opened per day that are not members yet (expected new
    /// members, while within 12 months).
    #[pallet::storage]
    pub type OpenedOn<T: Config> = StorageMap<_, Twox64Concat, u32, u32, ValueQuery>;

    /// The members and the date of birth they are counted with.
    #[pallet::storage]
    pub type Members<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Date>;

    /// Members by birthday: (month, day) → year of birth → how many. A day
    /// close reads only the cohort of its own date.
    #[pallet::storage]
    pub type BirthdayCohorts<T: Config> =
        StorageDoubleMap<_, Twox64Concat, (u8, u8), Twox64Concat, u16, u32, ValueQuery>;

    /// Members by their age on the last closed day: age → how many. A day
    /// close moves the cohort of its date one year up and sums the weights
    /// of these ages under its own rules – a few hundred entries at most,
    /// however many members, whatever the rules changed.
    #[pallet::storage]
    pub type AgeCounts<T: Config> = StorageMap<_, Twox64Concat, u16, u32, ValueQuery>;

    /// Sum of the age weights of the members, counted at the close of the
    /// last closed day (who became a member since counts from the next).
    #[pallet::storage]
    pub type WeightOfVerifiedMembers<T: Config> = StorageValue<_, WeightedYears, ValueQuery>;

    // ------------------------------------------ the age ladder (ADR 0050)

    /// What each member does with the last birthday payout. Counted
    /// whatever payout formula is in force.
    #[pallet::storage]
    pub type UseOf<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, UseRecord>;

    /// The sums of [`UseOf`] by the day of the last payout: the two use
    /// signals add up the days of their window.
    #[pallet::storage]
    pub type UseOn<T: Config> = StorageMap<_, Twox64Concat, u32, UseCounts, ValueQuery>;

    /// The step of the age ladder, once it has been in force.
    #[pallet::storage]
    pub type CurrentDoseStep<T: Config> = StorageValue<_, DoseStep>;

    /// Capita bought with ordinary money that reached each account, in
    /// total: a record, not a second kind of money. Spent or not, bought
    /// Capita is Capita like any other; the record keeps open a later rule
    /// on how sellers could redeem bought Capita (rules diary, 2discuss D).
    /// Never shown to anybody (diary 16). Follows an account that moves to
    /// a new key.
    #[pallet::storage]
    pub type Backed<T: Config> = StorageMap<_, Blake2_128Concat, CoreId, Amount, ValueQuery>;

    /// Loans offered and not yet accepted: lender, borrower, amount.
    #[pallet::storage]
    pub type LoanOffers<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, CoreId, Blake2_128Concat, CoreId, Amount>;

    /// The rules the chain starts with.
    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// First version of the rules. Without it nothing works until
        /// governance enacts one.
        pub params: Option<Params>,
        #[serde(skip)]
        pub _config: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            if let Some(params) = &self.params {
                assert!(params.validate().is_ok(), "invalid genesis parameters");
                ParamsVersions::<T>::insert(0, params.clone());
                ParamsCount::<T>::put(1);
            }
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        /// A fact from the rules, exactly as `capita-core` records it.
        Rule(RuleEvent),
        /// A lender offered a loan.
        LoanOffered {
            /// Who offers.
            lender: CoreId,
            /// To whom.
            borrower: CoreId,
            /// How much.
            amount: Amount,
        },
        /// A lender withdrew an offer.
        LoanOfferWithdrawn {
            /// Who had offered.
            lender: CoreId,
            /// To whom.
            borrower: CoreId,
        },
        /// A day was closed: its live numbers (ADR 0036).
        DayClosed {
            /// Days since 1970-01-01.
            day: u32,
            /// The numbers of the day.
            numbers: LiveNumbers,
        },
        /// The step of the age ladder was decided (ADR 0050).
        DoseDecided {
            /// Days since 1970-01-01.
            day: u32,
            /// The use of the payouts of the window.
            used: UseCounts,
            /// What it says.
            signal: Signal,
            /// The step from this day on, Capita per year of age.
            step: Amount,
        },
        /// A person became a member: counted in the verified members and
        /// the age weights.
        MemberCounted {
            /// The account.
            account: CoreId,
        },
        /// A paid sale between members was recorded.
        SaleRecorded {
            /// Who bought.
            buyer: CoreId,
            /// Who sold.
            seller: CoreId,
            /// What, as the market names it.
            item: [u8; 32],
            /// For how much.
            amount: Amount,
            /// Whether it counts for the market revenue (an item counts once
            /// per buyer and seller).
            counted: bool,
        },
        /// An account closed by itself, long after the last verification of
        /// its person ran out (rule 20). Verified again, the person comes back.
        ClosedByItself {
            /// The account.
            account: CoreId,
        },
        /// The verification of a member ends before tomorrow begins, and no
        /// new one is there: tomorrow counts without them. Comes in the course
        /// of the last day.
        MemberLapsed {
            /// The account.
            account: CoreId,
        },
    }

    /// Errors of the pallet itself, followed by the errors of the rules
    /// (`capita_core::errors::CoreError`, one variant each).
    #[pallet::error]
    pub enum Error<T> {
        /// No version of the rules has been enacted yet.
        NoParams,
        /// The account has not been opened.
        NoAccount,
        /// The account has been opened before.
        AccountExists,
        /// A day the payout schedule needs has not been closed: after a halt
        /// the clock closes the days missed over the next blocks.
        DayNotClosed,
        /// Buyer and seller of a recorded sale must both be members.
        NotAMember,
        /// There is no loan offer from this lender.
        NoLoanOffer,
        /// A calculation left the range of its integer type.
        Overflow,
        /// A calculation fell below the range of its integer type.
        Underflow,
        /// Division by zero.
        DivisionByZero,
        /// The time is earlier than one already seen for the account.
        ClockWentBackwards,
        /// A value violates its documented range.
        OutOfRange,
        /// The parameters break a structural rule.
        InvalidParams,
        /// No parameter version covers the requested time.
        NoParamsInForce,
        /// The stored account state contradicts itself.
        InvalidState,
        /// The account is frozen or closed.
        AccountNotActive,
        /// Children depend on the account: hand them over first.
        LeadsChildren,
        /// An amount of zero where money has to move.
        ZeroAmount,
        /// Both sides are the same account.
        SameAccount,
        /// The balance would fall below minus the credit line.
        InsufficientFunds,
        /// Demurrage has not been settled.
        DemurrageNotSettled,
        /// The step is not on the ladder.
        UnknownTier,
        /// The verification level does not reach the step.
        LevelTooLow,
        /// The verification step is not offered, or brings nothing here.
        StepNotOpen,
        /// The verification step was proven before: each counts once.
        StepProven,
        /// The next year of life is not over yet.
        YearNotOver,
        /// The step is not unlocked yet.
        TierGated,
        /// The attestation belongs to another person than the account.
        PersonMismatch,
        /// The person already holds another account.
        DuplicatePerson,
        /// The attestation is not valid at this time.
        AttestationNotValid,
        /// The account to move is not the account of the person named.
        NotAccountOfPerson,
        /// The account to move to belongs to a person already.
        MoveTargetBound,
        /// An account with a credit line or recorded debt cannot move.
        MoveWithDebt,
        /// The credit line exceeds the maximum.
        CreditLineTooHigh,
        /// The loan would exceed the maximum recorded debt.
        DebtLimitExceeded,
        /// The account already owes money to another lender.
        OtherLenderOutstanding,
        /// More would be repaid than is owed.
        RepaymentExceedsDebt,
        /// A sponsor filter uses an attribute key that is not published.
        UnknownSponsorKey,
        /// The claim would have to be split into too many pieces.
        TooManySegments,
        /// The verification has run out: nothing leaves the account until
        /// it is verified again.
        VerificationLapsed,
        /// A state that only the move of an account to a new key sets
        /// (`credential.request_move`, `stop_move`; ADR 0028).
        StatusOfAMove,
        /// An account of the call reaches back across more versions of the
        /// rules than one call loads: it catches up first (`catch_up`,
        /// ADR 0043).
        TooManyVersions,
        /// The catch-up named another version than the one in force when
        /// the account last settled.
        NotTheVersionThen,
        /// Too many versions of the rules are enacted ahead of time.
        TooManyPendingVersions,
        /// The account is in its new-member hold: nothing is created for
        /// it before the hold ends (ADR 0044).
        OnHold,
        /// Something bought is still held in the account: first the sale ends.
        OpenPurchases,
        /// One of the two is under a full ban: no Capita sent or received
        /// (rule 27).
        Barred,
    }

    impl<T> From<CoreError> for Error<T> {
        fn from(error: CoreError) -> Self {
            match error {
                CoreError::Arithmetic(ArithmeticError::Overflow) => Self::Overflow,
                CoreError::Arithmetic(ArithmeticError::Underflow) => Self::Underflow,
                CoreError::Arithmetic(ArithmeticError::DivisionByZero) => Self::DivisionByZero,
                CoreError::ClockWentBackwards { .. } => Self::ClockWentBackwards,
                CoreError::OutOfRange(_) => Self::OutOfRange,
                CoreError::InvalidParams(_) => Self::InvalidParams,
                CoreError::NoParamsInForce => Self::NoParamsInForce,
                CoreError::InvalidState(_) => Self::InvalidState,
                CoreError::AccountNotActive(_) => Self::AccountNotActive,
                CoreError::VerificationLapsed => Self::VerificationLapsed,
                CoreError::ZeroAmount => Self::ZeroAmount,
                CoreError::SameAccount => Self::SameAccount,
                CoreError::InsufficientFunds => Self::InsufficientFunds,
                CoreError::DemurrageNotSettled => Self::DemurrageNotSettled,
                CoreError::UnknownTier => Self::UnknownTier,
                CoreError::LevelTooLow => Self::LevelTooLow,
                CoreError::StepNotOpen => Self::StepNotOpen,
                CoreError::StepProven => Self::StepProven,
                CoreError::YearNotOver => Self::YearNotOver,
                CoreError::TierGated => Self::TierGated,
                CoreError::PersonMismatch => Self::PersonMismatch,
                CoreError::DuplicatePerson => Self::DuplicatePerson,
                CoreError::AttestationNotValid => Self::AttestationNotValid,
                CoreError::NotAccountOfPerson => Self::NotAccountOfPerson,
                CoreError::MoveTargetBound => Self::MoveTargetBound,
                CoreError::MoveWithDebt => Self::MoveWithDebt,
                CoreError::CreditLineTooHigh => Self::CreditLineTooHigh,
                CoreError::DebtLimitExceeded => Self::DebtLimitExceeded,
                CoreError::OtherLenderOutstanding => Self::OtherLenderOutstanding,
                CoreError::RepaymentExceedsDebt => Self::RepaymentExceedsDebt,
                CoreError::DayNotClosed => Self::DayNotClosed,
                CoreError::UnknownSponsorKey => Self::UnknownSponsorKey,
                CoreError::TooManySegments => Self::TooManySegments,
                CoreError::OnHold => Self::OnHold,
            }
        }
    }

    /// Most keys one person can lose in a row before payments to the
    /// oldest account stop being forwarded.
    pub(crate) const MAX_MOVES: u32 = 64;

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        #[cfg(feature = "try-runtime")]
        fn try_state(_n: BlockNumberFor<T>) -> Result<(), sp_runtime::TryRuntimeError> {
            Self::do_try_state().map_err(Into::into)
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Open an account for the caller: lowest step of the ladder, no
        /// Capita before the first verification (ADR 0036). It counts as an
        /// expected new member for 12 months.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::open())]
        pub fn open(origin: OriginFor<T>) -> DispatchResult {
            let account = ensure_signed(origin)?;
            let who = Self::id(account.clone());
            ensure!(!Accounts::<T>::contains_key(who), Error::<T>::AccountExists);
            let (now, list) = Self::context(&[], &[])?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            let plan = lifecycle::plan_open(who, params, now).map_err(Self::rule)?;
            Self::count_opened(&plan.state);
            Self::apply(plan)?;
            // For the rest of the chain a key exists once the system pallet
            // counts a provider for it; other pallets ask there (Duniter's
            // identity pallet before it creates an identity). The Capita
            // account is that provider. Its record is never deleted, so
            // the reference stays.
            frame_system::Pallet::<T>::inc_providers(&account);
            Ok(())
        }

        /// Claim the per-capita money that fell due since the last claim:
        /// the birthdays of the holder, each at the numbers of its own day
        /// (ADR 0036), and what accrued by rate. While debt is recorded, a share of it goes on to the
        /// lender.
        #[pallet::call_index(1)]
        #[pallet::weight(Pallet::<T>::claim_weight())]
        pub fn claim(origin: OriginFor<T>) -> DispatchResult {
            let who = Self::id(ensure_signed(origin)?);
            let (now, list) = Self::context(&[who], &Self::lender_of(who))?;
            Self::do_claim(&who, &list, now)
        }

        /// Pay `amount` to another account. If that account moved to a new
        /// key, the payment reaches the account it moved to.
        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::transfer()
            .saturating_add(T::Watch::weight())
            .saturating_add(T::Holds::weight()))]
        pub fn transfer(origin: OriginFor<T>, to: T::AccountId, amount: Amount) -> DispatchResult {
            let (who, to) = (Self::id(ensure_signed(origin)?), Self::id(to));
            Self::ensure_free(&who)?;
            Self::ensure_free(&to)?;
            Self::do_pay(who, to, amount)
        }

        /// Move the caller to another step of the incentive ladder.
        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::set_tier().saturating_add(Pallet::<T>::years_weight()))]
        pub fn set_tier(origin: OriginFor<T>, tier: TierId) -> DispatchResult {
            let who = Self::id(ensure_signed(origin)?);
            let (now, list) = Self::context(&[who], &[])?;
            let state = Self::account(&who)?;
            let gate = T::TierGate::default();
            let days = ChainDays::<T>::default();
            let plan = lifecycle::plan_set_tier(&state, &list, &days, &gate, tier, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Offer an interest-free loan to `borrower`. Nothing moves until
        /// the borrower accepts; a new offer replaces an earlier one.
        #[pallet::call_index(5)]
        #[pallet::weight(T::WeightInfo::offer_loan())]
        pub fn offer_loan(
            origin: OriginFor<T>,
            borrower: T::AccountId,
            amount: Amount,
        ) -> DispatchResult {
            let (lender, borrower) = (Self::id(ensure_signed(origin)?), Self::id(borrower));
            ensure!(lender != borrower, Error::<T>::SameAccount);
            ensure!(!amount.is_zero(), Error::<T>::ZeroAmount);
            Self::account(&lender)?;
            Self::account(&borrower)?;
            LoanOffers::<T>::insert(lender, borrower, amount);
            Self::deposit_event(Event::LoanOffered {
                lender,
                borrower,
                amount,
            });
            Ok(())
        }

        /// Withdraw an offer that has not been accepted.
        #[pallet::call_index(6)]
        #[pallet::weight(T::WeightInfo::withdraw_loan_offer())]
        pub fn withdraw_loan_offer(origin: OriginFor<T>, borrower: T::AccountId) -> DispatchResult {
            let (lender, borrower) = (Self::id(ensure_signed(origin)?), Self::id(borrower));
            LoanOffers::<T>::take(lender, borrower).ok_or(Error::<T>::NoLoanOffer)?;
            Self::deposit_event(Event::LoanOfferWithdrawn { lender, borrower });
            Ok(())
        }

        /// Accept the loan `lender` offered to the caller. The money moves,
        /// the debt is recorded and repaid from a share of each claim.
        #[pallet::call_index(7)]
        #[pallet::weight(T::WeightInfo::accept_loan().saturating_add(T::Holds::weight()))]
        pub fn accept_loan(origin: OriginFor<T>, lender: T::AccountId) -> DispatchResult {
            let (who, lender) = (Self::id(ensure_signed(origin)?), Self::id(lender));
            Self::ensure_free(&who)?;
            Self::ensure_free(&lender)?;
            let amount = LoanOffers::<T>::take(lender, who).ok_or(Error::<T>::NoLoanOffer)?;
            let (now, list) = Self::context(&[], &[who, lender])?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            Self::settle(&who, &list, now)?;
            Self::settle(&lender, &list, now)?;
            let (borrower, giver) = (Self::account(&who)?, Self::account(&lender)?);
            let funds = Self::free(&lender, now)?;
            let plan = loans::plan_lend(&borrower, &giver, funds, amount, params, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Repay recorded debt voluntarily, on top of what claims repay.
        #[pallet::call_index(8)]
        #[pallet::weight(T::WeightInfo::repay().saturating_add(T::Holds::weight()))]
        pub fn repay(origin: OriginFor<T>, amount: Amount) -> DispatchResult {
            let who = Self::id(ensure_signed(origin)?);
            let mut settled = Self::lender_of(who);
            settled.push(who);
            let (now, list) = Self::context(&[], &settled)?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            Self::settle(&who, &list, now)?;
            let state = Self::account(&who)?;
            if let Some(lender) = state.loan.lender {
                Self::settle(&lender, &list, now)?;
            }
            let balance = Self::free(&who, now)?;
            let plan = loans::plan_repay(&state, balance, amount, params, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Close the account of the caller for good (exit).
        #[pallet::call_index(9)]
        #[pallet::weight(T::WeightInfo::close()
            .saturating_add(Pallet::<T>::years_weight())
            .saturating_add(T::Holds::weight())
            .saturating_add(<T::Moves as crate::Moves>::weight()))]
        pub fn close(origin: OriginFor<T>) -> DispatchResult {
            let who = Self::id(ensure_signed(origin)?);
            // A locked account is not the key's to end: whose it is, a new
            // verification or the second check says (rules diary 15). Nor a
            // frozen one: the Capita in it would be gone for good, and the
            // person with them.
            ensure!(
                Self::account(&who)?.status == AccountStatus::Active,
                Error::<T>::AccountNotActive
            );
            ensure!(
                !<T::Dependants as crate::Dependants>::any(&who),
                Error::<T>::LeadsChildren
            );
            ensure!(
                !<T::Holds as crate::Holds>::promised(&who),
                Error::<T>::OpenPurchases
            );
            Self::do_set_status(who, AccountStatus::Closed)
        }

        /// Lock the account of the caller ("my key was stolen"): from now
        /// on nobody can spend or claim – whoever holds the key. The key
        /// cannot open it again: the account moves to a new key after a
        /// new verification (rules diary 15), or the authority reopens it.
        /// What the person is entitled to keeps accruing meanwhile.
        #[pallet::call_index(10)]
        #[pallet::weight(T::WeightInfo::freeze_own().saturating_add(Pallet::<T>::years_weight()))]
        pub fn freeze_own(origin: OriginFor<T>) -> DispatchResult {
            let who = Self::id(ensure_signed(origin)?);
            ensure!(
                Self::account(&who)?.status == AccountStatus::Active,
                Error::<T>::AccountNotActive
            );
            Self::do_set_status(who, AccountStatus::HolderFrozen)
        }

        /// Grant or change the credit line of an account.
        #[pallet::call_index(20)]
        #[pallet::weight(T::WeightInfo::set_credit_line())]
        pub fn set_credit_line(
            origin: OriginFor<T>,
            account: T::AccountId,
            limit: Amount,
        ) -> DispatchResult {
            T::CreditOrigin::ensure_origin(origin)?;
            let account = Self::id(account);
            let (now, list) = Self::context(&[], &[])?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            let state = Self::account(&account)?;
            let balance = Balances::<T>::get(account);
            let plan = loans::plan_set_credit_line(&state, balance, limit, params, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Mint money bought with ordinary money, after the payment has been
        /// confirmed outside the chain. There is no call for the way back.
        #[pallet::call_index(21)]
        #[pallet::weight(T::WeightInfo::purchase())]
        pub fn purchase(
            origin: OriginFor<T>,
            account: T::AccountId,
            amount: Amount,
        ) -> DispatchResult {
            T::PurchaseOrigin::ensure_origin(origin)?;
            Self::do_purchase(Self::id(account), amount)
        }

        /// Record what the identity provider states about the holder of an
        /// account. `None`: the verification was revoked.
        #[pallet::call_index(22)]
        #[pallet::weight(T::WeightInfo::attest()
            .saturating_add(T::WeightInfo::set_tier())
            .saturating_add(Pallet::<T>::years_weight()))]
        pub fn attest(
            origin: OriginFor<T>,
            account: T::AccountId,
            attestation: Option<Attestation>,
        ) -> DispatchResult {
            T::IdentityOrigin::ensure_origin(origin)?;
            Self::do_attest(Self::id(account), attestation)
        }

        /// Freeze, reopen or close an account. While a move to a new key
        /// waits, an account reopened goes back to the lock of that move: a
        /// freeze that ends must not open it to the old key.
        #[pallet::call_index(23)]
        #[pallet::weight(T::WeightInfo::set_status()
            .saturating_add(Pallet::<T>::years_weight())
            .saturating_add(T::Holds::weight())
            .saturating_add(<T::Moves as crate::Moves>::weight()))]
        pub fn set_status(
            origin: OriginFor<T>,
            account: T::AccountId,
            status: AccountStatus,
        ) -> DispatchResult {
            T::IdentityOrigin::ensure_origin(origin)?;
            ensure!(
                !matches!(
                    status,
                    AccountStatus::Moving { .. } | AccountStatus::Disputed
                ),
                Error::<T>::StatusOfAMove
            );
            let account = Self::id(account);
            let status = match status {
                AccountStatus::Active | AccountStatus::HolderFrozen => {
                    let own_lock = status == AccountStatus::HolderFrozen;
                    <T::Moves as crate::Moves>::lock(&account, own_lock).unwrap_or(status)
                }
                kept => {
                    if Self::account(&account)?.status == AccountStatus::HolderFrozen {
                        <T::Moves as crate::Moves>::keep_lock(&account);
                    }
                    kept
                }
            };
            Self::do_set_status(account, status)
        }

        /// Record a paid sale between two members for the market revenue
        /// of the payout schedule (ADR 0036). It moves no money: the market
        /// does. Each item counts once per buyer and seller.
        #[pallet::call_index(24)]
        #[pallet::weight(T::WeightInfo::record_sale())]
        pub fn record_sale(
            origin: OriginFor<T>,
            buyer: T::AccountId,
            seller: T::AccountId,
            item: [u8; 32],
            amount: Amount,
        ) -> DispatchResult {
            T::MarketOrigin::ensure_origin(origin)?;
            Self::do_record_sale(Self::id(buyer), Self::id(seller), item, amount).map(|_| ())
        }

        /// Bring an account that slept across many versions of the rules
        /// forward, so that its calls load no more versions than one call
        /// may (ADR 0043): demurrage settled and entitlement set aside up to
        /// the start of a later version, exactly as one call now would
        /// account that time. It changes nothing the account is entitled to
        /// or owes, so anyone may do it for any account. `from`: the
        /// position of the version in force when the account last settled.
        #[pallet::call_index(11)]
        #[pallet::weight(T::WeightInfo::catch_up().saturating_add(Pallet::<T>::years_weight()))]
        pub fn catch_up(origin: OriginFor<T>, account: T::AccountId, from: u32) -> DispatchResult {
            ensure_signed(origin)?;
            Self::do_catch_up(Self::id(account), from)
        }

        /// Put a new version of the rules into force from
        /// `params.valid_from`: valid in itself, a higher version, a start
        /// that is not in the past. Rules never change retroactively.
        /// (Boxed: the rules are by far the largest call argument; the
        /// encoding is that of `Params`.)
        #[pallet::call_index(30)]
        #[pallet::weight(T::WeightInfo::enact_params())]
        pub fn enact_params(origin: OriginFor<T>, params: Box<Params>) -> DispatchResult {
            let params = *params;
            T::GovernanceOrigin::ensure_origin(origin)?;
            let now = Self::now();
            let count = ParamsCount::<T>::get();
            let previous = count.checked_sub(1).and_then(ParamsVersions::<T>::get);
            match &previous {
                Some(previous) => params.validate_successor(previous, now),
                None => params.validate(),
            }
            .map_err(Self::rule)?;
            // Every call reads the versions not in force yet on its way to
            // the one in force: only a few may wait.
            let waiting = Self::pending(now).saturating_add(u32::from(params.valid_from > now));
            ensure!(
                waiting <= MAX_PENDING_VERSIONS,
                Error::<T>::TooManyPendingVersions
            );
            let event = RuleEvent::ParamsEnacted {
                version: params.version,
                valid_from: params.valid_from,
            };
            ParamsVersions::<T>::insert(count, params);
            ParamsCount::<T>::put(count.checked_add(1).ok_or(Error::<T>::Overflow)?);
            Self::deposit_event(Event::Rule(event));
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        /// The account identifier of the rules for an account of the chain.
        pub fn id(who: T::AccountId) -> CoreId {
            CoreId(who.into())
        }

        /// Block time in whole seconds.
        pub fn now() -> Timestamp {
            Timestamp::from_secs(T::Time::now().as_secs())
        }

        /// Mints money bought with ordinary money, after the payment has
        /// been confirmed: for the euro door of the same runtime, which
        /// checks the voucher of a door service; the call `purchase` does
        /// the same for an origin.
        pub fn do_purchase(account: CoreId, amount: Amount) -> DispatchResult {
            let (now, list) = Self::context(&[], &[account])?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            Self::settle(&account, &list, now)?;
            let state = Self::account(&account)?;
            let plan = issuance::plan_purchase(&state, params, amount, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Whether `account` can receive bought money now: opened and
        /// active. Lets a transaction that would fail be refused before it
        /// reaches a block.
        pub fn can_buy(account: &CoreId) -> bool {
            Accounts::<T>::get(account).is_some_and(|state| state.status == AccountStatus::Active)
        }

        /// Records a statement of the identity provider. For identity
        /// pallets of the same runtime; the call `attest` does the same for
        /// an origin.
        ///
        /// A first verification with a date of birth makes the person a
        /// member and pays the welcome gift at once (ADR 0036) – or, with a
        /// new-member hold, starts the hold: both wait for its release
        /// (ADR 0044).
        pub fn do_attest(account: CoreId, attestation: Option<Attestation>) -> DispatchResult {
            // The welcome gift is claimed at once: that settles the lender.
            let (now, list) = Self::context(&[account], &Self::lender_of(account))?;
            if attestation.is_some() {
                Self::reopen(account, &list, now)?;
            }
            let state = Self::account(&account)?;
            let attestation = attestation.as_ref();
            // Known under another identifier before: that account is theirs,
            // and moves here (`do_move`); a second one it does not become.
            let held = attestation.and_then(|a| {
                Self::holder_of(&a.person).or_else(|| a.replaces.as_ref().and_then(Self::holder_of))
            });
            let days = ChainDays::<T>::default();
            let plan = lifecycle::plan_attest(&state, &list, &days, attestation, held, now);
            let plan = plan.map_err(Self::rule)?;
            if let Some(attestation) = attestation {
                PersonAccount::<T>::insert(attestation.person, account);
            }
            // With the years of life on: what the document step claims.
            let welcome = plan.state.welcome_gift_made && !state.welcome_gift_made;
            if let Some(born) = Self::member_born(&plan.state) {
                Self::count_member(&plan.state, born, now)?;
            }
            Self::apply(plan)?;
            Self::step_up(&account, &list, now)?;
            Self::pay_first(&account, welcome, &list, now)
        }

        /// The most a payout costs.
        pub fn claim_weight() -> Weight {
            T::WeightInfo::claim()
                .saturating_add(T::Watch::weight())
                .saturating_add(Self::years_weight())
        }

        /// What accounting costs besides the measured: the past years of
        /// life that flow in (ADR 0120), each by the numbers of its own day;
        /// noting when the verification of a member ends (ADR 0036), and the
        /// days until an account closes by itself (ADR 0193).
        pub fn years_weight() -> Weight {
            let reads = u64::from(years::MAX_YEARS_AT_ONCE).saturating_add(8);
            T::DbWeight::get().reads_writes(reads, 9)
        }

        /// Records that `account` proved a verification step (ADR 0120): the
        /// next years of life are claimed, and created at once unless the
        /// new-member hold keeps them. For identity pallets of the same
        /// runtime, which check the statement.
        pub fn do_prove(account: CoreId, step: StepKind) -> DispatchResult {
            let (now, list) = Self::context(&[account], &Self::lender_of(account))?;
            let state = Self::account(&account)?;
            let days = ChainDays::<T>::default();
            let plan = years::plan_prove(&state, &list, &days, step, now).map_err(Self::rule)?;
            let waits = plan.state.held_until.is_some() || plan.state.issuance.carried.is_zero();
            Self::apply(plan)?;
            if waits {
                return Ok(());
            }
            Self::do_claim(&account, &list, now)
        }

        /// A verified account goes to the highest step it reaches by itself
        /// (register `step-by-verification`, ADR 0060): nobody has to send
        /// a second call to be paid what the first one earned.
        fn step_up(account: &CoreId, list: &[Params], now: Timestamp) -> DispatchResult {
            let state = Self::account(account)?;
            let gate = T::TierGate::default();
            let params = in_force_at(list, now).map_err(Self::rule)?;
            let Some(to) = lifecycle::step_reached(&state, params, &gate, now) else {
                return Ok(());
            };
            let days = ChainDays::<T>::default();
            let plan = lifecycle::plan_set_tier(&state, list, &days, &gate, to, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// The account a person holds, if any: one person, one account. An
        /// identifier the person was known under before names the same
        /// account.
        pub fn holder_of(person: &PersonId) -> Option<CoreId> {
            PersonAccount::<T>::get(person).map(Self::resolve)
        }

        /// Where an account is now: itself, or – if it moved to a new key,
        /// perhaps more than once – the account at the end of that chain.
        pub fn resolve(mut id: CoreId) -> CoreId {
            // Bounded: one step per lost key of one person.
            for _ in 0..MAX_MOVES {
                match MovedTo::<T>::get(id) {
                    Some(next) => id = next,
                    None => break,
                }
            }
            id
        }

        /// Moves the account `from` to the account `to`, which its person
        /// opened with a new key, on the strength of a new statement of an
        /// identity service (`capita_core::recovery`). For identity pallets
        /// of the same runtime: they decide whether and when.
        pub fn do_move(from: CoreId, to: CoreId, attestation: &Attestation) -> DispatchResult {
            let (now, list) = Self::context(&[from, to], &[])?;
            Self::reopen(from, &list, now)?;
            Self::settle(&from, &list, now)?;
            Self::settle(&to, &list, now)?;
            let (old, new) = (Self::account(&from)?, Self::account(&to)?);
            // One person, one account: whoever the statement names may
            // hold no third account.
            ensure!(
                Self::holder_of(&attestation.person).is_none_or(|holder| holder == from),
                Error::<T>::DuplicatePerson
            );
            let balance = Balances::<T>::get(from);
            let days = ChainDays::<T>::default();
            let plan = recovery::plan_move(&old, balance, &new, &list, &days, attestation, now)
                .map_err(Self::rule)?;
            let welcome =
                plan.to.welcome_gift_made && !(old.welcome_gift_made || new.welcome_gift_made);
            // The count follows the person; the new key is no longer an
            // expected new member.
            Self::move_member(from, to);
            Self::forget_opened(&new);
            // Taken back or moved: the old key's record ends (ADR 0046).
            T::Watch::gone(&from);
            T::Holds::moved(&from, &to, now);
            Self::move_use(from, to)?;
            if let Some(born) = Self::member_born(&plan.to) {
                Self::count_member(&plan.to, born, now)?;
            }
            ensure!(
                old.revision.checked_add(1) == Some(plan.from.revision)
                    && new.revision.checked_add(1) == Some(plan.to.revision),
                Error::<T>::InvalidState
            );
            for op in &plan.ops {
                Self::apply_op(op)?;
            }
            let mut totals = PublicTotals::<T>::get();
            for event in &plan.events {
                totals.record(event).map_err(|e| Self::rule(e.into()))?;
            }
            PublicTotals::<T>::put(totals);
            Accounts::<T>::insert(from, &plan.from);
            Accounts::<T>::insert(to, &plan.to);
            PersonAccount::<T>::insert(attestation.person, to);
            MovedTo::<T>::insert(from, to);
            let backed = Backed::<T>::take(from);
            if !backed.is_zero() {
                let sum = Backed::<T>::get(to)
                    .checked_add(backed)
                    .map_err(|e| Self::rule(e.into()))?;
                Backed::<T>::insert(to, sum);
            }
            for event in plan.events {
                Self::deposit_event(Event::Rule(event));
            }
            Self::pay_first(&to, welcome, &list, now)
        }

        /// Pays `amount` from `who` to `to` (or the account it moved to): the
        /// payment of [`Pallet::transfer`], for the key of `who` or for a
        /// pallet of the same runtime that moves what it held back (ADR
        /// 0048) – such a pallet lifts its hold first. Only Capita no hold
        /// keeps back can leave.
        pub fn do_pay(who: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
            let to = Self::resolve(to);
            let (now, list) = Self::context(&[], &[who, to])?;
            let params = in_force_at(&list, now).map_err(Self::rule)?;
            let dose = params.issuance.dose;
            Self::settle(&who, &list, now)?;
            Self::settle(&to, &list, now)?;
            let (payer, payee) = (Self::account(&who)?, Self::account(&to)?);
            let balance = Self::free(&who, now)?;
            let plan = loans::plan_payment(&payer, balance, &payee, amount, params, now);
            Self::apply(plan.map_err(Self::rule)?)?;
            Self::use_moved(&dose, who, true)?;
            Self::use_moved(&dose, to, false)?;
            T::Watch::paid(&who, &to, amount, now);
            Ok(())
        }

        /// Refuses who is under a full ban (rule 27), under whatever key.
        fn ensure_free(account: &CoreId) -> DispatchResult {
            let barred = T::Holds::barred(&Self::resolve(*account), Self::now());
            ensure!(!barred, Error::<T>::Barred);
            Ok(())
        }

        /// The balance of `account` less what is held back in it at `now` –
        /// and less the years of life claimed before it was known who the
        /// person is (ADR 0120): what its key may spend (with its credit
        /// line).
        pub fn free(account: &CoreId, now: Timestamp) -> Result<Balance, DispatchError> {
            let locked =
                Accounts::<T>::get(account).map_or(Amount::ZERO, |state| state.locked_years());
            Balances::<T>::get(account)
                .checked_debit(T::Holds::held(account, now))
                .and_then(|rest| rest.checked_debit(locked))
                .map_err(|e| Self::rule(e.into()))
        }

        /// What `account` could give away now without credit: its free
        /// balance, if positive, the account active and not barred, and the
        /// verification of its person not run out; else nothing.
        pub fn spendable(account: &CoreId) -> Amount {
            let now = Self::now();
            let may = Accounts::<T>::get(account).is_some_and(|s| {
                s.status == AccountStatus::Active
                    && s.held_until.is_none()
                    && (s.person.is_none() || issuance::level_at(&s, now).0 > 0)
            }) && !T::Holds::barred(account, now);
            match (may, Self::free(account, now)) {
                (true, Ok(free)) => free.positive_part(),
                _ => Amount::ZERO,
            }
        }

        /// Whether a verified person stands behind the account: the basis
        /// of its free quota of transactions (rules diary 32).
        pub fn has_person(account: &CoreId) -> bool {
            Accounts::<T>::get(account).is_some_and(|state| state.person.is_some())
        }

        /// The verified person behind the account, if one stands behind it:
        /// one person, one account (rules diary 29). For the census of the
        /// secret ballot (`pallet-capita-ballot`).
        /// A person in the new-member hold is not in the census yet: they
        /// count from its release (ADR 0044).
        pub fn person_of(account: &CoreId) -> Option<capita_core::types::PersonId> {
            Accounts::<T>::get(account)
                .filter(|state| state.held_until.is_none())
                .and_then(|state| state.person)
        }

        /// The person an account belongs to, in the new-member hold or not.
        pub fn known_person(account: &CoreId) -> Option<capita_core::types::PersonId> {
            Accounts::<T>::get(account).and_then(|state| state.person)
        }

        /// The date of birth an account counts as a member with: a person
        /// welcomed, not in the new-member hold (ADR 0044).
        fn member_born(state: &AccountState) -> Option<Date> {
            state
                .born
                .filter(|_| state.welcome_gift_made && state.held_until.is_none())
        }

        /// The verification level an account has now, zero once its
        /// verification ran out. For other pallets of the same runtime.
        pub fn level_of(account: &CoreId) -> capita_core::attributes::VerificationLevel {
            Accounts::<T>::get(account)
                .map_or(capita_core::attributes::VerificationLevel(0), |state| {
                    capita_core::issuance::level_at(&state, Self::now())
                })
        }

        /// When the verification of an account ends, if it does by itself.
        pub fn level_until(account: &CoreId) -> Option<Timestamp> {
            Accounts::<T>::get(account).and_then(|state| state.level_until)
        }

        /// The life-cycle state of an account, if it is open. For identity
        /// pallets of the same runtime.
        pub fn status_of(account: &CoreId) -> Option<AccountStatus> {
            Accounts::<T>::get(account).map(|state| state.status)
        }

        /// Changes the life-cycle state of an account. For identity pallets
        /// of the same runtime.
        pub fn do_set_status(account: CoreId, status: AccountStatus) -> DispatchResult {
            let (now, list) = Self::context(&[account], &[])?;
            Self::settle(&account, &list, now)?;
            let state = Self::account(&account)?;
            let balance = Balances::<T>::get(account);
            let days = ChainDays::<T>::default();
            let plan = lifecycle::plan_set_status(&state, balance, &list, &days, status, now);
            let plan = plan.map_err(Self::rule)?;
            let closed =
                plan.state.status == AccountStatus::Closed && state.status != AccountStatus::Closed;
            if closed {
                // Closed for good: no member, no longer expected.
                if Self::was_member(&account) {
                    Self::uncount_member(account)?;
                } else {
                    Self::forget_opened(&state);
                }
                Self::end_use(account)?;
                T::Watch::gone(&account);
                T::Holds::closed(&account);
            }
            Self::apply(plan)?;
            if closed {
                <T::Moves as crate::Moves>::closed(&account);
            }
            Ok(())
        }

        /// Mints what fell due for `account` since its last claim. The first
        /// claim after a new-member hold releases it: the person becomes a
        /// member now (ADR 0044).
        fn do_claim(account: &CoreId, list: &[Params], now: Timestamp) -> DispatchResult {
            Self::settle(account, list, now)?;
            let state = Self::account(account)?;
            if let Some(lender) = state.loan.lender {
                Self::settle(&lender, list, now)?;
            }
            let days = ChainDays::<T>::default();
            let plan = issuance::plan_claim(&state, list, &days, now).map_err(Self::rule)?;
            if state.held_until.is_some() {
                if let Some(born) = Self::member_born(&plan.state) {
                    Self::count_member(&plan.state, born, now)?;
                }
            }
            // The payout: what the claim creates for the account itself.
            let mut payout = Amount::from_cents(0);
            for op in &plan.ops {
                if let LedgerOp::Mint {
                    to,
                    amount,
                    kind: MintKind::Issued,
                    ..
                } = *op
                {
                    if to == *account {
                        payout = payout
                            .checked_add(amount)
                            .map_err(|e| Self::rule(e.into()))?;
                    }
                }
            }
            Self::apply(plan)?;
            if !payout.is_zero() {
                let params = in_force_at(list, now).map_err(Self::rule)?;
                Self::use_paid(&params.issuance.dose, *account, payout, now)?;
            }
            T::Watch::paid_out(account, payout, now);
            Ok(())
        }

        /// Pays the welcome gift of a first verification at once, if a
        /// statement just set it aside (`welcome`): the person need not
        /// claim it. A frozen account receives it with its first claim
        /// after it is reopened.
        fn pay_first(
            account: &CoreId,
            welcome: bool,
            list: &[Params],
            now: Timestamp,
        ) -> DispatchResult {
            // Not during a new-member hold: its release pays (ADR 0044).
            let active = Accounts::<T>::get(account).is_some_and(|state| {
                state.status == AccountStatus::Active && state.held_until.is_none()
            });
            if welcome && active {
                Self::do_claim(account, list, now)?;
            }
            Ok(())
        }

        fn account(id: &CoreId) -> Result<AccountState, DispatchError> {
            Accounts::<T>::get(id).ok_or_else(|| Error::<T>::NoAccount.into())
        }

        pub(crate) fn rule(error: CoreError) -> DispatchError {
            Error::<T>::from(error).into()
        }

        /// Settles demurrage on an account before money moves on it. Does
        /// nothing while demurrage is switched off.
        fn settle(id: &CoreId, list: &[Params], now: Timestamp) -> DispatchResult {
            let params = in_force_at(list, now).map_err(Self::rule)?;
            if params.demurrage.rate.is_zero() {
                return Ok(());
            }
            let Some(state) = Accounts::<T>::get(id) else {
                return Ok(());
            };
            if state.status == AccountStatus::Closed || state.demurrage_settled_at == now {
                return Ok(());
            }
            let balance = Balances::<T>::get(id);
            let plan = demurrage::plan_demurrage(&state, balance, list, now);
            Self::apply(plan.map_err(Self::rule)?)
        }

        /// Applies a plan: ledger operations, public totals, account state,
        /// events.
        pub(crate) fn apply(plan: Plan) -> DispatchResult {
            let stored = Accounts::<T>::get(plan.state.id).map_or(0, |s| s.revision);
            ensure!(
                stored.checked_add(1) == Some(plan.state.revision),
                Error::<T>::InvalidState
            );
            for op in &plan.ops {
                Self::apply_op(op)?;
            }
            let mut totals = PublicTotals::<T>::get();
            for event in &plan.events {
                totals.record(event).map_err(|e| Self::rule(e.into()))?;
            }
            PublicTotals::<T>::put(totals);
            Accounts::<T>::insert(plan.state.id, &plan.state);
            for event in plan.events {
                Self::deposit_event(Event::Rule(event));
            }
            Ok(())
        }

        fn apply_op(op: &LedgerOp) -> DispatchResult {
            match *op {
                LedgerOp::Mint {
                    to, amount, kind, ..
                } => {
                    Self::credit(&to, amount)?;
                    if kind == MintKind::Purchased {
                        let to = Self::resolve(to);
                        let sum = Backed::<T>::get(to)
                            .checked_add(amount)
                            .map_err(|e| Self::rule(e.into()))?;
                        Backed::<T>::insert(to, sum);
                    }
                    let supply = TotalSupply::<T>::get()
                        .checked_add(u128::from(amount.cents()))
                        .ok_or(Error::<T>::Overflow)?;
                    TotalSupply::<T>::put(supply);
                }
                LedgerOp::Burn { from, amount, .. } => {
                    Self::debit(&from, amount)?;
                    let supply = TotalSupply::<T>::get()
                        .checked_sub(u128::from(amount.cents()))
                        .ok_or(Error::<T>::Underflow)?;
                    TotalSupply::<T>::put(supply);
                }
                LedgerOp::Transfer {
                    from, to, amount, ..
                } => {
                    Self::debit(&from, amount)?;
                    Self::credit(&to, amount)?;
                }
                // The credit line lives in the account state.
                LedgerOp::SetCreditLine { .. } => {}
            }
            Ok(())
        }

        /// Money for an account that moved to a new key reaches the
        /// account it moved to (a repayment to a lender, for example).
        fn credit(id: &CoreId, amount: Amount) -> DispatchResult {
            let id = Self::resolve(*id);
            let balance = Balances::<T>::get(id).checked_credit(amount);
            Balances::<T>::insert(id, balance.map_err(|e| Self::rule(e.into()))?);
            Ok(())
        }

        /// The ledger refuses on its own what would take a balance below
        /// minus its credit line, whatever the plan says.
        fn debit(id: &CoreId, amount: Amount) -> DispatchResult {
            let line = Accounts::<T>::get(id).map_or(Amount::ZERO, |s| s.loan.credit_line);
            let balance = Balances::<T>::get(id);
            balance.check_debit(amount, line).map_err(Self::rule)?;
            let balance = balance.checked_debit(amount);
            Balances::<T>::insert(id, balance.map_err(|e| Self::rule(e.into()))?);
            Ok(())
        }

        /// The invariants of the whole state. Run after every block by
        /// `try-runtime`, and by the tests.
        #[cfg(any(test, feature = "try-runtime"))]
        pub fn do_try_state() -> Result<(), &'static str> {
            let totals = PublicTotals::<T>::get();
            let supply = TotalSupply::<T>::get();
            if totals.supply() != Ok(supply) {
                return Err("supply of the ledger differs from the public totals");
            }
            let mut sum: i128 = 0;
            let mut debt: u128 = 0;
            for (id, balance) in Balances::<T>::iter() {
                sum = sum
                    .checked_add(i128::from(balance.cents()))
                    .ok_or("overflow")?;
                let Some(state) = Accounts::<T>::get(id) else {
                    return Err("balance without an account");
                };
                let free = i128::from(balance.cents())
                    .checked_add(i128::from(state.loan.credit_line.cents()))
                    .ok_or("overflow")?;
                if free < 0 {
                    return Err("balance below the credit line");
                }
                if balance.positive_part() < state.locked_years() {
                    return Err("more locked than there is");
                }
            }
            if i128::try_from(supply) != Ok(sum) {
                return Err("sum of balances differs from the supply");
            }
            for (id, state) in Accounts::<T>::iter() {
                if state.id != id {
                    return Err("account stored under a foreign key");
                }
                if state.loan.outstanding.is_zero() != state.loan.lender.is_none() {
                    return Err("debt and lender do not match");
                }
                debt = debt
                    .checked_add(u128::from(state.loan.outstanding.cents()))
                    .ok_or("overflow")?;
                if let Some(person) = state.person {
                    if Self::holder_of(&person) != Some(id) {
                        return Err("person not registered for the account");
                    }
                }
            }
            let mut backed: u128 = 0;
            for (id, amount) in Backed::<T>::iter() {
                if !Accounts::<T>::contains_key(id) || MovedTo::<T>::contains_key(id) {
                    return Err("bought money recorded for an account that is gone");
                }
                backed = backed
                    .checked_add(u128::from(amount.cents()))
                    .ok_or("overflow")?;
            }
            if backed != totals.purchased {
                return Err("bought money recorded per account differs from the public totals");
            }
            if totals.outstanding() != Ok(debt) {
                return Err("recorded debt differs from the public totals");
            }
            for (_person, account) in PersonAccount::<T>::iter() {
                let holder = Self::resolve(account);
                let state = Accounts::<T>::get(holder).ok_or("person registered for no account")?;
                // An identifier a person had before points at the account
                // too; the account names the present one.
                if state.person.is_none() {
                    return Err("person registered for an account that is nobody's");
                }
            }
            for (from, to) in MovedTo::<T>::iter() {
                let closed = Accounts::<T>::get(from)
                    .is_some_and(|state| state.status == AccountStatus::Closed);
                if !closed || !Accounts::<T>::contains_key(to) {
                    return Err("an account that moved is not closed, or moved to nowhere");
                }
                if !Balances::<T>::get(from).positive_part().is_zero() {
                    return Err("money left behind on an account that moved");
                }
            }
            let count = ParamsCount::<T>::get();
            let list: alloc::vec::Vec<Params> =
                (0..count).filter_map(ParamsVersions::<T>::get).collect();
            if u32::try_from(list.len()) != Ok(count)
                || ParamsVersions::<T>::iter().count() != list.len()
            {
                return Err("parameter versions missing or beyond the count");
            }
            if !list.is_empty() && capita_core::params::check_sequence(&list).is_err() {
                return Err("parameter versions out of order");
            }
            if count > 0 && DayRules::<T>::get() >= count {
                return Err("the day close points beyond the versions");
            }
            Self::days_try_state()
        }
    }
}
