// SPDX-License-Identifier: AGPL-3.0-only
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_core::types::{AccountId as CoreId, Amount, Duration, Share, Timestamp};
use capita_goods::corner::CornerParams;
use capita_goods::GoodsParams;
use frame_support::weights::Weight;
use frame_support::{derive_impl, parameter_types};
use sp_runtime::{traits::IdentityLookup, AccountId32, BuildStorage};

use crate as pallet_capita_works;
use crate::Selling;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Works: pallet_capita_works,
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
    pub storage Rules: GoodsParams = GoodsParams {
        ban_months: 1,
        reset_after: Duration::from_secs(730 * DAY),
        compensation_factor: 1,
        finder_reward_factor: 1,
        max_downloads: 8,
        answer_time: Duration::from_secs(14 * DAY),
        earnings_hold: Duration::from_secs(14 * DAY),
        match_threshold: Share::from_ppm(500_000).unwrap(),
        image_threshold: Share::from_ppm(900_000).unwrap(),
        check_within: Duration::from_secs(7 * DAY),
        open_offers: 20,
        reports: true,
        open_reports: 3,
        wrong_reports: 3,
        report_again: Duration::from_secs(180 * DAY),
        late_objection: Duration::from_secs(730 * DAY),
        packages: 3,
        gift: false,
        resale: false,
    };
}

parameter_types! {
    pub Corner: CornerParams = CornerParams {
        places: 3,
        most: 5,
        step: Amount::from_cents(1),
        show_id_within: Duration::from_secs(60 * DAY),
        needs_email: true,
    };
}

impl pallet_capita_works::Config for Test {
    type Accounts = Book;
    type Paused = frame_support::traits::ConstBool<false>;
    type DeciderOrigin = frame_system::EnsureRoot<AccountId32>;
    type RegistryOrigin = frame_system::EnsureRoot<AccountId32>;
    type Rewards = Book;
    type Rules = Rules;
    type Corner = Corner;
    type UnsignedPriority = frame_support::traits::ConstU64<10>;
}

/// The accounts of the tests: 1 to 99 are members, 100 to 199 have shown no
/// ID yet, a moved one has another first key.
#[derive(Default)]
pub struct State {
    pub now: u64,
    pub first: BTreeMap<CoreId, CoreId>,
    pub verified: Vec<CoreId>,
    /// What is owed to finders: seller, finder, cents, case.
    pub owed: Vec<(CoreId, CoreId, u64, u64)>,
}

thread_local! {
    pub static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub struct Book;

impl crate::Accounts for Book {
    fn now() -> Timestamp {
        Timestamp::from_secs(with(|s| s.now))
    }
    fn first(account: &CoreId) -> CoreId {
        with(|s| s.first.get(account).copied().unwrap_or(*account))
    }
    fn current(account: &CoreId) -> bool {
        with(|s| !s.first.values().any(|old| old == account))
    }
    fn selling(account: &CoreId) -> Option<Selling> {
        match account.0[0] {
            0..=99 => Some(Selling::Freely),
            _ if with(|s| s.verified.contains(account)) => Some(Selling::Freely),
            100..=199 => Some(Selling::InCorner),
            _ => None,
        }
    }
    fn verified(account: &CoreId) -> bool {
        Self::selling(account) == Some(Selling::Freely)
    }
    fn weight() -> Weight {
        Weight::zero()
    }
}

impl crate::Rewards for Book {
    fn owe(seller: &CoreId, finder: &CoreId, amount: Amount, case: u64) {
        with(|s| s.owed.push((*seller, *finder, amount.cents(), case)));
    }
    fn withdraw(seller: &CoreId, case: u64) {
        with(|s| s.owed.retain(|o| (o.0, o.3) != (*seller, case)));
    }
    fn weight() -> Weight {
        Weight::zero()
    }
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    with(|s| {
        *s = State {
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
