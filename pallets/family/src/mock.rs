// SPDX-License-Identifier: AGPL-3.0-only
//! A minimal runtime for the tests. Claims and accounts are a stand-in that
//! remembers what the pallet asks of them.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use capita_core::attributes::VerificationLevel;
use capita_core::types::{AccountId as CoreId, Date, Timestamp};
use capita_credential::types::{Claim, IssuerId, Serial, Signature, SubjectRef};
use frame_support::dispatch::DispatchResult;
use frame_support::traits::Contains;
use frame_support::weights::Weight;
use frame_support::{derive_impl, parameter_types};
use sp_runtime::{traits::IdentityLookup, AccountId32, BuildStorage, DispatchError};

use crate as pallet_capita_family;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Family: pallet_capita_family,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
    type AccountId = AccountId32;
    type Lookup = IdentityLookup<Self::AccountId>;
}

parameter_types! {
    pub const ParentLevel: u8 = 2;
    pub const OwnCheckFromAge: u16 = 14;
    pub const ParentCheckUntilAge: u16 = 18;
    pub const MaxPerYear: u32 = 3;
    /// `issuance.kids.hold_until_age`, or what a test sets.
    pub storage HoldUntilAge: u16 = 0;
    pub const HelperTerm: u64 = 365 * 86_400;
    pub const VouchedPerDay: u32 = 2;
    /// `vouching.on`, or what a test sets.
    pub storage VouchingOn: bool = true;
    pub const Vouchers: u32 = 2;
    pub const VouchPerYear: u32 = 3;
    pub const VouchWithin: u64 = 86_400;
}

/// `remark` stands for claiming, `remark_with_event` for paying.
pub struct Allowed;
impl Contains<RuntimeCall> for Allowed {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(call, RuntimeCall::System(frame_system::Call::remark { .. }))
            || Paying::contains(call)
    }
}
pub struct Paying;
impl Contains<RuntimeCall> for Paying {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::System(frame_system::Call::remark_with_event { .. })
        )
    }
}

/// `remark` of the word "stop" stands for objecting to a move.
pub struct Objecting;
impl Contains<RuntimeCall> for Objecting {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(
            call,
            RuntimeCall::System(frame_system::Call::remark { remark }) if remark == b"stop"
        )
    }
}

impl pallet_capita_family::Config for Test {
    type RuntimeCall = RuntimeCall;
    type Ledger = Book;
    type ChildCalls = Allowed;
    type SpendingCalls = Paying;
    type ObjectingCalls = Objecting;
    type AccreditorOrigin = frame_system::EnsureRoot<AccountId32>;
    type ParentLevel = ParentLevel;
    type OwnCheckFromAge = OwnCheckFromAge;
    type ParentCheckUntilAge = ParentCheckUntilAge;
    type MaxPerYear = MaxPerYear;
    type HoldUntilAge = HoldUntilAge;
    type HelperTerm = HelperTerm;
    type VouchedPerDay = VouchedPerDay;
    type VouchingOn = VouchingOn;
    type Vouchers = Vouchers;
    type VouchPerYear = VouchPerYear;
    type VouchWithin = VouchWithin;
}

/// What the stand-in holds.
#[derive(Default)]
pub struct State {
    pub now: u64,
    pub levels: BTreeMap<AccountId32, u8>,
    pub born: BTreeMap<AccountId32, Date>,
    pub open: BTreeSet<AccountId32>,
    pub presented: Vec<AccountId32>,
    pub moves: Vec<AccountId32>,
    pub refuse: bool,
    pub locked: BTreeSet<AccountId32>,
    pub closed: BTreeSet<AccountId32>,
    pub went: BTreeMap<AccountId32, AccountId32>,
}

thread_local! {
    pub static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub struct Book;

impl crate::Ledger<AccountId32> for Book {
    fn now() -> u64 {
        with(|s| s.now)
    }
    fn level(who: &AccountId32) -> u8 {
        with(|s| s.levels.get(who).copied().unwrap_or(0))
    }
    fn born(who: &AccountId32) -> Option<Date> {
        with(|s| s.born.get(who).copied())
    }
    fn active(who: &AccountId32) -> bool {
        with(|s| !s.locked.contains(who) && !s.closed.contains(who))
    }
    fn closed(who: &AccountId32) -> bool {
        with(|s| s.closed.contains(who))
    }
    fn today(who: &AccountId32) -> AccountId32 {
        let mut who = who.clone();
        while let Some(to) = with(|s| s.went.get(&who).cloned()) {
            who = to;
        }
        who
    }
    fn lives(who: &AccountId32) -> bool {
        !Self::closed(who) && Self::level(who) > 0
    }
    fn open(who: &AccountId32) -> DispatchResult {
        with(|s| s.open.insert(who.clone()));
        Ok(())
    }
    fn present(who: &AccountId32, claim: Claim, _: Signature) -> DispatchResult {
        if with(|s| s.refuse) {
            return Err(DispatchError::Other("bad claim"));
        }
        with(|s| {
            s.levels.insert(who.clone(), claim.level.0);
            s.presented.push(who.clone());
        });
        Ok(())
    }
    fn request_move(who: &AccountId32, _: Claim, _: Signature) -> DispatchResult {
        with(|s| s.moves.push(who.clone()));
        Ok(())
    }
    fn weight() -> Weight {
        Weight::zero()
    }
}

/// The first second of a day.
pub fn day(year: u16, month: u8, day: u8) -> u64 {
    u64::from(Date::new(year, month, day).unwrap().day_number().unwrap()) * 86_400
}

pub fn claim(subject: &AccountId32, level: u8, born: Option<(u16, u8, u8)>) -> Claim {
    Claim {
        issuer: IssuerId(0),
        serial: Serial([0; 16]),
        subject: CoreId(subject.clone().into()),
        subject_ref: SubjectRef([0; 32]),
        replaces: None,
        level: VerificationLevel(level),
        residence: None,
        born: born.map(|(y, m, d)| Date::new(y, m, d).unwrap()),
        attributes: Vec::new(),
        issued_at: Timestamp::from_secs(with(|s| s.now)),
        expires_at: None,
    }
}

/// A chain on 15 January 2027.
pub fn new_test_ext() -> sp_io::TestExternalities {
    with(|s| {
        *s = State {
            now: day(2027, 1, 15),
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
