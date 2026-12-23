// SPDX-License-Identifier: AGPL-3.0-only
//! A runtime with the holders and a sudo key.

use core::time::Duration;
use std::cell::RefCell;

use frame_support::traits::UnixTime;
use frame_support::{derive_impl, parameter_types};
use sp_runtime::BuildStorage;

use crate as pallet_capita_holders;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Holders: pallet_capita_holders,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

pub const DAY: u64 = 86_400;

thread_local! {
    static NOW: RefCell<u64> = const { RefCell::new(1_800_000_000) };
    static KEY: RefCell<bool> = const { RefCell::new(true) };
    static UPGRADE: RefCell<bool> = const { RefCell::new(false) };
}

pub struct Clock;
impl UnixTime for Clock {
    fn now() -> Duration {
        Duration::from_secs(NOW.with(|n| *n.borrow()))
    }
}
pub fn later(secs: u64) {
    NOW.with(|n| *n.borrow_mut() += secs);
}

pub struct Key;
impl crate::MasterKey for Key {
    fn exists() -> bool {
        KEY.with(|k| *k.borrow())
    }
    fn retire() {
        KEY.with(|k| *k.borrow_mut() = false);
    }
    fn forget_upgrade() {
        UPGRADE.with(|u| *u.borrow_mut() = false);
    }
}
/// A new program was let in, or is waiting still.
pub fn let_in() {
    UPGRADE.with(|u| *u.borrow_mut() = true);
}
pub fn waiting() -> bool {
    UPGRADE.with(|u| *u.borrow())
}

pub struct Never;
impl frame_support::traits::Contains<RuntimeCall> for Never {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::System(frame_system::Call::kill_storage { .. })
        )
    }
}

parameter_types! {
    pub const Fewest: u32 = 3;
    pub const Most: u32 = 8;
    pub const MaxCall: u32 = 256;
    pub const Notice: u64 = 7 * DAY;
    pub const PlanOpen: u64 = 30 * DAY;
}

impl pallet_capita_holders::Config for Test {
    type Call = RuntimeCall;
    type Time = Clock;
    type MasterKey = Key;
    type Never = Never;
    type Fewest = Fewest;
    type Most = Most;
    type MaxCall = MaxCall;
    type Notice = Notice;
    type PlanOpen = PlanOpen;
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    KEY.with(|k| *k.borrow_mut() = true);
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| System::set_block_number(1));
    ext
}
