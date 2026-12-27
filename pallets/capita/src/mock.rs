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

//! A minimal runtime for the tests: system, timestamp and this pallet.

use capita_core::attributes::VerificationLevel;
use capita_core::params::{
    AgeGroup, CapParams, ClosedBalance, DemurrageParams, IssuanceParams, LadderStep, LoanParams,
    Params, YearlyCap,
};
use capita_core::ports::{Event as RuleEvent, NoGate};
use capita_core::types::{
    AccountId as CoreId, Amount, Duration, Factor, ParamsVersion, Rate, Share, TierId,
    Timestamp as Instant,
};
use frame_support::derive_impl;
use frame_system::EnsureRoot;
use sp_runtime::traits::IdentityLookup;
use sp_runtime::{AccountId32, BuildStorage};

use crate as pallet_capita;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Timestamp: pallet_timestamp,
        Capita: pallet_capita,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountId = AccountId32;
    type Lookup = IdentityLookup<Self::AccountId>;
}

#[derive_impl(pallet_timestamp::config_preludes::TestDefaultConfig)]
impl pallet_timestamp::Config for Test {
    // Setting the clock closes the days it reached (ADR 0042).
    type OnTimestampSet = Capita;
}

frame_support::parameter_types! {
    /// Whether an update converts the records.
    pub static IsPaused: bool = false;
    /// Days until an account closes by itself; zero: never.
    pub static CloseAfter: u32 = 0;
}

impl pallet_capita::Config for Test {
    type Time = Timestamp;
    type GovernanceOrigin = EnsureRoot<AccountId32>;
    type IdentityOrigin = EnsureRoot<AccountId32>;
    type PurchaseOrigin = EnsureRoot<AccountId32>;
    type CreditOrigin = EnsureRoot<AccountId32>;
    type MarketOrigin = EnsureRoot<AccountId32>;
    type TierGate = NoGate;
    type Watch = Watched;
    type Holds = Held;
    type Dependants = ();
    type Moves = ();
    type CloseAfter = CloseAfter;
    type Paused = IsPaused;
    type WeightInfo = ();
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper = Clock;
}

/// The clock of the benchmarks.
#[cfg(feature = "runtime-benchmarks")]
pub struct Clock;

#[cfg(feature = "runtime-benchmarks")]
impl pallet_capita::BenchmarkHelper for Clock {
    fn set_time(secs: u64) {
        Timestamp::set_timestamp(secs * 1_000);
    }
}

/// Start of the test clock, seconds since the Unix epoch.
pub const T0: u64 = 1_800_000_000;
pub const MINUTE: u64 = 60;
pub const HOUR: u64 = 3_600;
pub const DAY: u64 = 86_400;
pub const MONTH: u64 = 2_629_800;

pub fn acct(n: u8) -> AccountId32 {
    AccountId32::new([n; 32])
}

pub fn cid(n: u8) -> CoreId {
    CoreId([n; 32])
}

pub fn signed(n: u8) -> RuntimeOrigin {
    RuntimeOrigin::signed(acct(n))
}

pub fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}

pub fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}

/// `T0` plus `offset` seconds.
pub fn ts(offset: u64) -> Instant {
    Instant::from_secs(T0 + offset)
}

/// Sets the block time to `T0` plus `offset` seconds.
/// Sets the clock as a block does, and lets the blocks after it close the
/// days a jump left open ([`pallet_capita::DAYS_PER_BLOCK`] per block).
pub fn set_time(offset: u64) {
    Timestamp::set_timestamp((T0 + offset) * 1_000);
    catch_up();
}

/// Closes the days the clock has reached, block by block.
pub fn catch_up() {
    Capita::catch_up_days();
}

pub fn balance(n: u8) -> i64 {
    pallet_capita::Balances::<Test>::get(cid(n)).cents()
}

fn step(id: u16, level: u8, amount: u64, per: u64) -> LadderStep {
    LadderStep {
        id: TierId(id),
        min_level: VerificationLevel(level),
        rate: Rate::new(cents(amount), Duration::from_secs(per)).unwrap(),
    }
}

/// Version 1, in force since the epoch. Ladder: step 0 = 1 cent per hour
/// (unverified), step 1 = 1 cent per minute (level 1), step 2 = 3 cents per
/// minute (level 2). Start grant 100 cents, caps far above the rates,
/// 14-day claim window, no ripening, no demurrage, repayment share 50 %.
pub fn params() -> Params {
    Params {
        version: ParamsVersion(1),
        valid_from: Instant::from_secs(0),
        ladder: vec![
            step(0, 0, 1, HOUR),
            step(1, 1, 1, MINUTE),
            step(2, 2, 3, MINUTE),
        ],
        issuance: IssuanceParams::off(),
        claim_window: Duration::from_secs(14 * DAY),
        caps: CapParams {
            period: Duration::MONTH,
            global_cap: cents(100_000_000),
            by_country: vec![],
            ramp: Duration::ZERO,
        },
        loans: LoanParams {
            max_credit_line: cents(50_000),
            max_outstanding: cents(100_000),
            repayment_share: Share::from_ppm(500_000).unwrap(),
        },
        demurrage: DemurrageParams {
            rate: Share::ZERO,
            period: Duration::MONTH,
            free_allowance: Amount::ZERO,
        },
        ripening: Duration::ZERO,
        sponsor_keys: vec![],
        closed_balance: ClosedBalance::Keep,
    }
}

/// [`params`] with money by age instead of the ladder (ADR 0026): 2 Capita
/// per year of age on each birthday, 1 Capita per year of age at the first
/// verification, nothing by rate.
/// The payout schedule with the presets of the alpha rules (rule 4
/// v0.41) and no ladder amount.
pub fn params_schedule() -> Params {
    let mut p = params();
    p.ladder = vec![step(0, 0, 0, MONTH), step(1, 1, 0, MONTH)];
    let group = |lid| AgeGroup {
        group_weight: Factor::ONE,
        age_lid: lid,
        yearly_cap: YearlyCap::Gni,
    };
    let mut issuance = IssuanceParams::off();
    issuance.age_group.kids = group(None);
    issuance.age_group.working = group(Some(18));
    issuance.age_group.pension = group(None);
    issuance.gni.default = cents(24_000);
    issuance.payout_ceiling.start = cents(100);
    issuance.payout_ceiling.max = cents(400);
    issuance.payout_ceiling.hold_days = 400;
    issuance.welcome.seed = cents(100);
    p.issuance = issuance;
    p
}

pub fn params_with_demurrage() -> Params {
    let mut p = params();
    p.demurrage.rate = Share::from_ppm(10_000).unwrap();
    p.demurrage.free_allowance = cents(1_000);
    p
}

/// A chain at block 1, time `T0`, with `params` as genesis rules.
pub fn new_test_ext(params: Params) -> sp_io::TestExternalities {
    ext(Some(params))
}

/// A chain at block 1, time `T0`, with or without genesis rules.
pub fn ext(params: Option<Params>) -> sp_io::TestExternalities {
    let mut storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    pallet_capita::GenesisConfig::<Test> {
        params,
        ..Default::default()
    }
    .assimilate_storage(&mut storage)
    .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| {
        System::set_block_number(1);
        set_time(0);
    });
    ext
}

/// Dispatches a call of the pallet the way a block does: inside a storage
/// transaction, so that a failed call leaves no trace.
pub fn call(origin: RuntimeOrigin, call: pallet_capita::Call<Test>) -> sp_runtime::DispatchResult {
    use sp_runtime::traits::Dispatchable;
    RuntimeCall::Capita(call)
        .dispatch(origin)
        .map(|_| ())
        .map_err(|e| e.error)
}

/// The rule events deposited so far, oldest first.
pub fn rule_events() -> Vec<RuleEvent> {
    System::events()
        .into_iter()
        .filter_map(|record| match record.event {
            RuntimeEvent::Capita(pallet_capita::Event::Rule(event)) => Some(event),
            _ => None,
        })
        .collect()
}

/// What the ledger told its watchers (`crate::Watch`), in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    PaidOut(CoreId, Amount),
    Paid(CoreId, CoreId, Amount),
    Gone(CoreId),
}

thread_local! {
    pub static TOLD: core::cell::RefCell<Vec<Told>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// Takes what the ledger told since the last call.
pub fn told() -> Vec<Told> {
    TOLD.with(|t| t.take())
}

/// Writes down what the ledger tells.
pub struct Watched;

impl crate::Watch for Watched {
    fn paid_out(account: &CoreId, amount: Amount, _: capita_core::types::Timestamp) {
        TOLD.with(|t| t.borrow_mut().push(Told::PaidOut(*account, amount)));
    }
    fn paid(from: &CoreId, to: &CoreId, amount: Amount, _: capita_core::types::Timestamp) {
        TOLD.with(|t| t.borrow_mut().push(Told::Paid(*from, *to, amount)));
    }
    fn gone(account: &CoreId) {
        TOLD.with(|t| t.borrow_mut().push(Told::Gone(*account)));
    }
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}

thread_local! {
    /// Capita held back per account (`crate::Holds`), set by the tests.
    pub static HELD: core::cell::RefCell<Vec<(CoreId, Amount)>> = const { core::cell::RefCell::new(Vec::new()) };
    /// Accounts with an open purchase, set by the tests.
    pub static PROMISED: core::cell::RefCell<Vec<CoreId>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// Holds `amount` back in `account`.
pub fn hold(account: CoreId, amount: Amount) {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        h.retain(|(a, _)| *a != account);
        h.push((account, amount));
    });
}

/// A hold the tests set; it follows a move and ends with the account.
pub struct Held;

impl crate::Holds for Held {
    fn held(account: &CoreId, _: capita_core::types::Timestamp) -> Amount {
        HELD.with(|h| {
            h.borrow()
                .iter()
                .find(|(a, _)| a == account)
                .map_or(Amount::ZERO, |(_, x)| *x)
        })
    }
    fn moved(from: &CoreId, to: &CoreId, _: capita_core::types::Timestamp) {
        HELD.with(|h| {
            for (a, _) in h.borrow_mut().iter_mut() {
                if a == from {
                    *a = *to;
                }
            }
        });
    }
    fn promised(account: &CoreId) -> bool {
        PROMISED.with(|p| p.borrow().contains(account))
    }
    fn closed(account: &CoreId) {
        HELD.with(|h| h.borrow_mut().retain(|(a, _)| a != account));
    }
    fn weight() -> frame_support::weights::Weight {
        frame_support::weights::Weight::zero()
    }
}
