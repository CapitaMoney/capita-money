// SPDX-License-Identifier: AGPL-3.0-only
//! A runtime with the kudos pallet alone, over a small ledger kept in
//! memory: balances, members, moves and a clock.

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_core::types::{AccountId as CoreId, Amount, Timestamp};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;
use frame_support::{derive_impl, parameter_types};
use sp_runtime::{traits::IdentityLookup, AccountId32, BuildStorage, DispatchError};

use crate as pallet_capita_kudos;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Kudos: pallet_capita_kudos,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountId = AccountId32;
    type Lookup = IdentityLookup<Self::AccountId>;
}

pub const DAY: u64 = 86_400;
pub const T0: u64 = 1_800_000_000;

parameter_types! {
    pub const ReserveFor: u64 = 90 * DAY;
    pub const MaxOpen: u32 = 3;
}

impl pallet_capita_kudos::Config for Test {
    type Ledger = Book;
    type ReserveFor = ReserveFor;
    type MaxOpen = MaxOpen;
}

/// The ledger of the tests.
#[derive(Default)]
pub struct State {
    pub now: u64,
    pub balances: BTreeMap<CoreId, u64>,
    pub members: Vec<CoreId>,
    pub frozen: Vec<CoreId>,
    pub moved: BTreeMap<CoreId, CoreId>,
}

thread_local! {
    pub static LEDGER: RefCell<State> = RefCell::new(State { now: T0, ..State::default() });
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    LEDGER.with(|l| f(&mut l.borrow_mut()))
}

pub struct Book;

impl crate::Ledger for Book {
    fn now() -> Timestamp {
        Timestamp::from_secs(with(|l| l.now))
    }
    fn spendable(account: &CoreId) -> Amount {
        if with(|l| l.frozen.contains(account)) {
            return Amount::ZERO;
        }
        let balance = with(|l| l.balances.get(account).copied().unwrap_or(0));
        let held = Kudos::held(account, Self::now()).cents();
        Amount::from_cents(balance.saturating_sub(held))
    }
    fn resolve(account: &CoreId) -> CoreId {
        with(|l| l.moved.get(account).copied().unwrap_or(*account))
    }
    fn is_member(account: &CoreId) -> bool {
        with(|l| l.members.contains(account))
    }
    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
        if Self::spendable(&from) < amount {
            return Err(DispatchError::Other("not enough"));
        }
        with(|l| {
            *l.balances.entry(from).or_default() -= amount.cents();
            *l.balances.entry(to).or_default() += amount.cents();
        });
        Ok(())
    }
    fn pay_weight() -> Weight {
        Weight::zero()
    }
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    LEDGER.with(|l| {
        *l.borrow_mut() = State {
            now: T0,
            ..State::default()
        }
    });
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| System::set_block_number(1));
    ext
}

impl Book {
    /// The clock, for the tests.
    pub fn now_ts() -> Timestamp {
        <Self as crate::Ledger>::now()
    }
}
