// SPDX-License-Identifier: AGPL-3.0-only
//! A runtime with the funnel pallet alone: the ledger's three messages are
//! called directly.

use frame_support::{derive_impl, parameter_types};
use sp_runtime::{traits::IdentityLookup, AccountId32, BuildStorage};

use crate as pallet_capita_funnel;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Funnel: pallet_capita_funnel,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountId = AccountId32;
    type Lookup = IdentityLookup<Self::AccountId>;
}

pub const DAY: u64 = 86_400;

parameter_types! {
    pub const PassShare: u32 = 900_000;
    pub const PassWithin: u64 = 30 * DAY;
}

impl pallet_capita_funnel::Config for Test {
    type PassShare = PassShare;
    type PassWithin = PassWithin;
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    sp_io::TestExternalities::new(storage)
}
