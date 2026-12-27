// SPDX-License-Identifier: AGPL-3.0-only
//! A runtime with the market pallet alone, over a small ledger kept in
//! memory: balances, members, moves and a clock.

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_core::escrow::EscrowRules;
use capita_core::types::{AccountId as CoreId, Amount, Duration, Timestamp};
use capita_goods::sanction::{Action, Ladder};
use frame_support::dispatch::DispatchResult;
use frame_support::weights::Weight;
use frame_support::{derive_impl, parameter_types};
use sp_runtime::{traits::IdentityLookup, AccountId32, BuildStorage, DispatchError};

use crate as pallet_capita_market;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Market: pallet_capita_market,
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
    pub storage Open: bool = true;
    pub storage CountSales: bool = true;
    pub storage WithoutId: bool = false;
    pub const ShowIdWithin: Duration = Duration::from_secs(60 * DAY);
    pub const Escrow: EscrowRules = EscrowRules {
        send_within: Duration::from_secs(7 * DAY),
        release_digital: Duration::from_secs(7 * DAY),
        release_shipping: Duration::from_secs(30 * DAY),
        max_hold: Duration::from_secs(60 * DAY),
        keep_ended: Duration::from_secs(30 * DAY),
    };
    pub const Seller: Ladder = Ladder {
        ban_months: 3,
        reset_after: Duration::from_secs(730 * DAY),
    };
}

impl pallet_capita_market::Config for Test {
    type Ledger = Book;
    type Goods = Registry;
    type DeciderOrigin = frame_system::EnsureRoot<AccountId32>;
    type Open = Open;
    type CountSales = CountSales;
    type WithoutId = WithoutId;
    type ShowIdWithin = ShowIdWithin;
    type Escrow = Escrow;
    type Seller = Seller;
}

/// The registry of the tests: one new work, one person banned elsewhere.
pub const NEW_WORK: [u8; 32] = [0xee; 32];
pub const STOLEN: [u8; 32] = [0xdd; 32];
pub const FREE_FROM: u64 = T0 + 14 * DAY;
/// First byte of a work of the 1-cent corner; the second is its place.
pub const CORNER: u8 = 0xcc;
pub struct Registry;

impl crate::Goods for Registry {
    fn for_sale(item: &[u8; 32], _: &CoreId) -> bool {
        *item != STOLEN
    }
    fn taken(item: &[u8; 32], _: &CoreId) -> bool {
        with(|s| s.taken.contains(item))
    }
    fn free_from(item: &[u8; 32]) -> Option<Timestamp> {
        (*item == NEW_WORK).then(|| Timestamp::from_secs(FREE_FROM))
    }
    fn corner(item: &[u8; 32], _: &CoreId) -> Option<Amount> {
        (item[0] == CORNER).then(|| Amount::from_cents(item[1].into()))
    }
    fn bought(item: &[u8; 32], seller: &CoreId, buyer: &CoreId, amount: Amount, _: u64) {
        with(|s| s.bought.push((*item, *seller, *buyer, amount.cents())));
    }
    fn sent(item: &[u8; 32], _: &CoreId, amount: Amount) {
        with(|s| s.sent.push((*item, amount.cents())));
    }
    fn returned(_: &CoreId, _: &CoreId, sale: u64) {
        with(|s| s.returned.push(sale));
    }
    fn allows(account: &CoreId, action: Action, _: Timestamp) -> bool {
        *account != CoreId([66; 32]) || action.banned_from().is_none()
    }
    fn weight() -> Weight {
        Weight::zero()
    }
    fn item_weight() -> Weight {
        Weight::zero()
    }
}

/// The ledger of the tests.
#[derive(Default)]
pub struct State {
    pub now: u64,
    pub balances: BTreeMap<CoreId, u64>,
    pub members: Vec<CoreId>,
    pub closed: Vec<CoreId>,
    pub sold: Vec<(CoreId, CoreId, [u8; 32], u64)>,
    pub frozen: Vec<CoreId>,
    pub moved: BTreeMap<CoreId, CoreId>,
    pub taken: Vec<[u8; 32]>,
    pub catching_up: bool,
    /// Shown an ID, and in the hold of a new member.
    pub in_hold: Vec<CoreId>,
    pub bought: Vec<([u8; 32], CoreId, CoreId, u64)>,
    pub returned: Vec<u64>,
    pub sent: Vec<([u8; 32], u64)>,
}

thread_local! {
    pub static LEDGER: RefCell<State> = RefCell::new(State { now: T0, ..State::default() });
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    LEDGER.with(|l| f(&mut l.borrow_mut()))
}

pub struct Book;

impl crate::Ledger for Book {
    fn ready() -> bool {
        with(|l| !l.catching_up)
    }
    fn now() -> Timestamp {
        Timestamp::from_secs(with(|l| l.now))
    }
    fn spendable(account: &CoreId) -> Amount {
        if with(|l| l.frozen.contains(account)) {
            return Amount::ZERO;
        }
        let balance = with(|l| l.balances.get(account).copied().unwrap_or(0));
        let held = Market::held(account).cents();
        Amount::from_cents(balance.saturating_sub(held))
    }
    fn resolve(account: &CoreId) -> CoreId {
        with(|l| l.moved.get(account).copied().unwrap_or(*account))
    }
    fn gone(account: &CoreId) -> bool {
        with(|l| l.closed.contains(account))
    }
    fn active(account: &CoreId) -> bool {
        with(|l| !l.frozen.contains(account) && !l.closed.contains(account))
    }
    fn verified(account: &CoreId) -> bool {
        with(|l| l.members.contains(account))
    }
    fn receives(account: &CoreId) -> bool {
        Self::verified(account)
    }
    fn known(account: &CoreId) -> bool {
        Self::verified(account) || with(|l| l.in_hold.contains(account))
    }
    fn pay(from: CoreId, to: CoreId, amount: Amount) -> DispatchResult {
        if Self::spendable(&from) < amount || with(|l| l.frozen.contains(&to)) {
            return Err(DispatchError::Other("not enough"));
        }
        with(|l| {
            *l.balances.entry(from).or_default() -= amount.cents();
            *l.balances.entry(to).or_default() += amount.cents();
        });
        Ok(())
    }
    fn sold(buyer: CoreId, seller: CoreId, item: [u8; 32], amount: Amount) {
        with(|l| l.sold.push((buyer, seller, item, amount.cents())));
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
