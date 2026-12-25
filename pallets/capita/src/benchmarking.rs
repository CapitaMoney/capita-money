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

//! Benchmarks of every call of the pallet (frame-benchmarking v2), each in
//! its worst case, and of closing a day (`close_day`), which the clock of a
//! block does before any call (ADR 0042). `scripts/benchmark-pallet.sh` runs them in the
//! runtime and writes `weights.rs`.
//!
//! The rules: [`HISTORY`] versions of the chain's own rules, the first in
//! force before the accounts were opened, the others beginning one after
//! the other until [`NOW`] – so every call loads as many as a call may
//! (ADR 0043). Each has everything a vote may switch on that costs –
//! demurrage, loans with a repayment share, a rate on every step of the
//! ladder, the balance of a closed account burnt – and changes rate and
//! demurrage a little, so that every version is a break. The accounts: opened and verified (date of birth,
//! residence) 400 days before [`NOW`], nothing claimed or settled since,
//! a birthday inside the claim window; a lender whose key moved
//! [`MAX_MOVES`] times, so a payment to it follows the longest chain.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use capita_core::account::AccountStatus;
use capita_core::attributes::{Attestation, Residence, VerificationLevel};
use capita_core::issuance::schedule::{EXPECTED_MEMBER_DAYS, REVENUE_DAYS};
use capita_core::params::{ClosedBalance, Params, MAX_HOLD_DAYS};
use capita_core::types::{
    AccountId as CoreId, Amount, CountryCode, Date, Duration, ParamsVersion, PersonId, Rate, Share,
    TierId, Timestamp,
};
use frame_benchmarking::v2::*;
use frame_support::traits::EnsureOrigin;
use frame_system::RawOrigin;

use crate::days::day_of;
use crate::*;

/// Versions of the rules a call loads at most
/// (`capita_core::history::MAX_VERSIONS_PER_CALL`): the accounts of the
/// benchmarks reach back across this many.
const HISTORY: u32 = capita_core::history::MAX_VERSIONS_PER_CALL;

/// Noon on 2027-03-01: the first of March in a year without 29 February,
/// so closing the day ages two birthday cohorts.
const NOW: u64 = 1_803_902_400;

/// A day in seconds.
const DAY: u64 = 86_400;

/// When the accounts of the benchmarks were opened and verified.
const START: u64 = NOW - 400 * DAY;

/// Days before [`NOW`] that are closed one by one (the rest is skipped):
/// more than a claim window of 14 days.
const CLOSED_DAYS: u32 = 16;

/// The year of [`NOW`].
const YEAR: u16 = 2027;

/// Years of birth in a birthday cohort: ages 1 to 130.
const AGES: u16 = 130;

/// The loan of the benchmarks, in cents.
const LOAN: u64 = 10_000;

/// Sets the clock and closes the days it reached, as the blocks in between
/// would.
fn set_time<T: Config>(secs: u64) {
    T::BenchmarkHelper::set_time(secs);
    Pallet::<T>::catch_up_days();
}

fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}

fn id<T: Config>(who: &T::AccountId) -> CoreId {
    Pallet::<T>::id(who.clone())
}

/// The rules of the chain as `count` versions: the first in force since
/// the epoch, the others beginning one after the other between [`START`]
/// and [`NOW`], each switched to its most costly settings.
fn versions<T: Config>(count: u32) -> Vec<Params> {
    let base = in_force::<T>();
    let mut worst = base.clone();
    worst.demurrage.free_allowance = Amount::ZERO;
    worst.loans.max_credit_line = worst.loans.max_credit_line.max(cents(LOAN));
    worst.loans.max_outstanding = worst.loans.max_outstanding.max(cents(LOAN));
    worst.loans.repayment_share = Share::from_ppm(500_000).expect("half");
    worst.ripening = Duration::ZERO;
    worst.closed_balance = ClosedBalance::Burn;
    let span = (NOW - START - DAY) / u64::from(count);
    (1..=count)
        .map(|n| {
            let mut params = worst.clone();
            for step in params.ladder.iter_mut() {
                let per = Duration::from_secs(60 + u64::from(n % 2));
                step.rate = Rate::new(cents(1), per).expect("a rate");
            }
            params.demurrage.rate = Share::from_ppm(10_000 + n).expect("1 %");
            params.version = ParamsVersion(n);
            params.valid_from = match n {
                1 => Timestamp::from_secs(1),
                _ => Timestamp::from_secs(START + u64::from(n - 1) * span),
            };
            params
        })
        .collect()
}

/// Puts `list` in place of the versions of the rules.
fn put_rules<T: Config>(list: Vec<Params>) {
    let _ = ParamsVersions::<T>::clear(u32::MAX, None);
    let count = u32::try_from(list.len()).expect("a few versions");
    for (index, params) in (0..count).zip(list) {
        ParamsVersions::<T>::insert(index, params);
    }
    ParamsCount::<T>::put(count);
    DayRules::<T>::kill();
}

/// The rules of the chain as [`HISTORY`] versions.
fn rules<T: Config>() {
    put_rules::<T>(versions::<T>(HISTORY));
}

/// What `present` and its like ask of the ledger ([`Pallet::do_attest`]) for
/// a member who slept until now, over `count` versions of the rules: the
/// account, and the renewed statement about its person.
pub fn slept<T: Config>(count: u32) -> (CoreId, Attestation) {
    put_rules::<T>(versions::<T>(count));
    ClosedUntil::<T>::kill();
    set_time::<T>(START);
    let who = member::<T>("sleeper", 1);
    later::<T>();
    (id::<T>(&who), attestation::<T>(1, NOW))
}

/// The newest version of the rules.
fn in_force<T: Config>() -> Params {
    let last = ParamsCount::<T>::get()
        .checked_sub(1)
        .expect("the chain has rules");
    ParamsVersions::<T>::get(last).expect("the chain has rules")
}

/// The highest level a step of the ladder asks for, at least the level
/// that pays.
fn top_level<T: Config>() -> VerificationLevel {
    let params = in_force::<T>();
    let ladder = params.ladder.iter().map(|step| step.min_level);
    ladder
        .max()
        .unwrap_or(VerificationLevel(0))
        .max(params.issuance.min_level)
}

/// The highest step of the ladder.
fn top_tier<T: Config>() -> TierId {
    let level = top_level::<T>();
    in_force::<T>()
        .ladder
        .iter()
        .filter(|step| step.min_level <= level)
        .map(|step| step.id)
        .next_back()
        .expect("a step of the ladder")
}

/// The rules in place, the clock at [`START`], the first day of the chain
/// (a test chain may have closed a later one at its genesis).
pub fn setup<T: Config>() {
    rules::<T>();
    ClosedUntil::<T>::kill();
    set_time::<T>(START);
}

/// Lets the clock run to [`NOW`]: the last [`CLOSED_DAYS`] days are closed,
/// today too. The days before have the numbers of the first: a chain closes
/// each, and a birthday among them is paid at them.
pub fn later<T: Config>() {
    let today = day_of(Timestamp::from_secs(NOW)).expect("a day");
    let first = day_of(Timestamp::from_secs(START)).expect("a day");
    if let Some(numbers) = DayRecords::<T>::get(first) {
        for day in first..=today - CLOSED_DAYS {
            DayRecords::<T>::insert(day, numbers);
        }
    }
    ClosedUntil::<T>::put(today - CLOSED_DAYS);
    set_time::<T>(NOW);
}

/// An account opened now.
fn opened<T: Config>(name: &'static str) -> T::AccountId {
    let who: T::AccountId = account(name, 0, 0);
    Pallet::<T>::open(RawOrigin::Signed(who.clone()).into()).expect("a new account opens");
    who
}

/// A statement about person `person`, issued at `at`: the top level, a
/// residence and a date of birth with a birthday 9 days before [`NOW`].
fn attestation<T: Config>(person: u8, at: u64) -> Attestation {
    Attestation {
        person: PersonId([person; 32]),
        replaces: None,
        level: top_level::<T>(),
        residence: Some(Residence {
            country: CountryCode(*b"DE"),
            proven_at: Timestamp::from_secs(at),
        }),
        born: Some(Date::new(1970, 2, 20).expect("a date")),
        attributes: vec![],
        issued_at: Timestamp::from_secs(at),
        expires_at: None,
    }
}

/// A member: opened and verified now (the welcome gift paid), with money
/// bought.
pub fn member<T: Config>(name: &'static str, person: u8) -> T::AccountId {
    let who = opened::<T>(name);
    let now = Pallet::<T>::now().secs();
    Pallet::<T>::do_attest(id::<T>(&who), Some(attestation::<T>(person, now)))
        .expect("the person is verified");
    Pallet::<T>::do_purchase(id::<T>(&who), cents(2 * LOAN)).expect("money is bought");
    who
}

/// Moves the key `from` [`MAX_MOVES`] times, the last time to `to`: a
/// payment to `from` follows the longest chain.
fn chain<T: Config>(from: CoreId, to: CoreId) {
    let mut key = from;
    for n in 1..MAX_MOVES {
        let mut next = from.0;
        next[..4].copy_from_slice(&n.to_le_bytes());
        next[4] = 0xee;
        MovedTo::<T>::insert(key, CoreId(next));
        key = CoreId(next);
    }
    MovedTo::<T>::insert(key, to);
}

/// A borrower owing [`LOAN`] to a lender whose key then moved
/// [`MAX_MOVES`] times: (borrower, lender).
fn indebted<T: Config>() -> (T::AccountId, T::AccountId) {
    let lender = member::<T>("lender", 1);
    let borrower = member::<T>("borrower", 2);
    Pallet::<T>::offer_loan(
        RawOrigin::Signed(lender.clone()).into(),
        borrower.clone(),
        cents(LOAN),
    )
    .expect("the offer stands");
    Pallet::<T>::accept_loan(RawOrigin::Signed(borrower.clone()).into(), lender.clone())
        .expect("the loan is made");
    let mut to = id::<T>(&lender).0;
    to[31] ^= 0xff;
    chain::<T>(id::<T>(&lender), CoreId(to));
    (borrower, lender)
}

fn origin<O: EnsureOrigin<R>, R>() -> Result<R, BenchmarkError> {
    O::try_successful_origin().map_err(|_| BenchmarkError::Weightless)
}

#[benchmarks]
mod benchmarks {
    use super::*;

    #[benchmark]
    fn open() {
        setup::<T>();
        later::<T>();
        let who: T::AccountId = account("new", 0, 0);

        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()));

        assert!(Accounts::<T>::contains_key(id::<T>(&who)));
    }

    #[benchmark]
    fn claim() {
        setup::<T>();
        let (borrower, _) = indebted::<T>();
        later::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(borrower.clone()));

        let state = Accounts::<T>::get(id::<T>(&borrower)).expect("the account");
        assert_eq!(state.issuance.last_claim, Timestamp::from_secs(NOW));
        assert!(state.loan.outstanding < cents(LOAN));
    }

    #[benchmark]
    fn transfer() {
        setup::<T>();
        let payer = member::<T>("payer", 1);
        let payee = member::<T>("payee", 2);
        let old: T::AccountId = account("old key", 0, 0);
        chain::<T>(id::<T>(&old), id::<T>(&payee));
        later::<T>();
        let before = Balances::<T>::get(id::<T>(&payee));

        #[extrinsic_call]
        _(RawOrigin::Signed(payer), old, cents(100));

        assert!(Balances::<T>::get(id::<T>(&payee)) != before);
    }

    #[benchmark]
    fn set_tier() {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();
        let tier = top_tier::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()), tier);

        let state = Accounts::<T>::get(id::<T>(&who)).expect("the account");
        assert_eq!(state.tier, tier);
    }

    #[benchmark]
    fn offer_loan() {
        setup::<T>();
        let lender = opened::<T>("lender");
        let borrower = opened::<T>("borrower");

        #[extrinsic_call]
        _(
            RawOrigin::Signed(lender.clone()),
            borrower.clone(),
            cents(LOAN),
        );

        assert!(LoanOffers::<T>::contains_key(
            id::<T>(&lender),
            id::<T>(&borrower)
        ));
    }

    #[benchmark]
    fn withdraw_loan_offer() {
        setup::<T>();
        let lender = opened::<T>("lender");
        let borrower = opened::<T>("borrower");
        let signed = RawOrigin::Signed(lender.clone());
        Pallet::<T>::offer_loan(signed.clone().into(), borrower.clone(), cents(LOAN))
            .expect("the offer stands");

        #[extrinsic_call]
        _(signed, borrower.clone());

        assert!(!LoanOffers::<T>::contains_key(
            id::<T>(&lender),
            id::<T>(&borrower)
        ));
    }

    #[benchmark]
    fn accept_loan() {
        setup::<T>();
        let lender = member::<T>("lender", 1);
        let borrower = member::<T>("borrower", 2);
        Pallet::<T>::offer_loan(
            RawOrigin::Signed(lender.clone()).into(),
            borrower.clone(),
            cents(LOAN),
        )
        .expect("the offer stands");
        later::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(borrower.clone()), lender);

        let state = Accounts::<T>::get(id::<T>(&borrower)).expect("the account");
        assert_eq!(state.loan.outstanding, cents(LOAN));
    }

    #[benchmark]
    fn repay() {
        setup::<T>();
        let (borrower, _) = indebted::<T>();
        later::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(borrower.clone()), cents(LOAN / 2));

        let state = Accounts::<T>::get(id::<T>(&borrower)).expect("the account");
        assert_eq!(state.loan.outstanding, cents(LOAN / 2));
    }

    #[benchmark]
    fn close() {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()));

        assert_eq!(
            Pallet::<T>::status_of(&id::<T>(&who)),
            Some(AccountStatus::Closed)
        );
    }

    #[benchmark]
    fn freeze_own() {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();

        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()));

        assert_eq!(
            Pallet::<T>::status_of(&id::<T>(&who)),
            Some(AccountStatus::HolderFrozen)
        );
    }

    #[benchmark]
    fn set_credit_line() -> Result<(), BenchmarkError> {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();
        let origin = origin::<T::CreditOrigin, T::RuntimeOrigin>()?;

        #[extrinsic_call]
        _(origin, who.clone(), cents(LOAN));

        let state = Accounts::<T>::get(id::<T>(&who)).expect("the account");
        assert_eq!(state.loan.credit_line, cents(LOAN));
        Ok(())
    }

    #[benchmark]
    fn purchase() -> Result<(), BenchmarkError> {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();
        let origin = origin::<T::PurchaseOrigin, T::RuntimeOrigin>()?;
        let before = Backed::<T>::get(id::<T>(&who));

        #[extrinsic_call]
        _(origin, who.clone(), cents(LOAN));

        assert!(Backed::<T>::get(id::<T>(&who)) > before);
        Ok(())
    }

    #[benchmark]
    fn attest() -> Result<(), BenchmarkError> {
        setup::<T>();
        let who = opened::<T>("new member");
        later::<T>();
        let origin = origin::<T::IdentityOrigin, T::RuntimeOrigin>()?;
        let statement = Some(attestation::<T>(1, NOW));

        #[extrinsic_call]
        _(origin, who.clone(), statement);

        assert!(Members::<T>::contains_key(id::<T>(&who)));
        Ok(())
    }

    #[benchmark]
    fn set_status() -> Result<(), BenchmarkError> {
        setup::<T>();
        let who = member::<T>("member", 1);
        later::<T>();
        let origin = origin::<T::IdentityOrigin, T::RuntimeOrigin>()?;

        #[extrinsic_call]
        _(origin, who.clone(), AccountStatus::Closed);

        assert!(!Members::<T>::contains_key(id::<T>(&who)));
        Ok(())
    }

    #[benchmark]
    fn record_sale() -> Result<(), BenchmarkError> {
        setup::<T>();
        let buyer = member::<T>("buyer", 1);
        let seller = member::<T>("seller", 2);
        later::<T>();
        let origin = origin::<T::MarketOrigin, T::RuntimeOrigin>()?;

        #[extrinsic_call]
        _(origin, buyer.clone(), seller.clone(), [1; 32], cents(100));

        assert!(CountedSales::<T>::contains_key(
            (id::<T>(&buyer), id::<T>(&seller)),
            [1; 32]
        ));
        Ok(())
    }

    #[benchmark]
    fn enact_params() -> Result<(), BenchmarkError> {
        rules::<T>();
        set_time::<T>(NOW);
        let origin = origin::<T::GovernanceOrigin, T::RuntimeOrigin>()?;
        let mut next = in_force::<T>();
        next.version = ParamsVersion(HISTORY + 1);
        next.valid_from = Timestamp::from_secs(NOW + DAY);

        #[extrinsic_call]
        _(origin, Box::new(next));

        assert_eq!(ParamsCount::<T>::get(), HISTORY + 1);
        Ok(())
    }

    /// Bringing forward an account that slept across twice as many versions
    /// as a call loads: verified at [`START`] under the first, a birthday
    /// in the first window, demurrage charged under every version.
    #[benchmark]
    fn catch_up() {
        let list = versions::<T>(2 * HISTORY);
        put_rules::<T>(list.iter().take(1).cloned().collect());
        ClosedUntil::<T>::kill();
        set_time::<T>(START);
        let sleeper = member::<T>("sleeper", 1);
        put_rules::<T>(list);
        later::<T>();
        let anyone: T::AccountId = account("anyone", 0, 0);

        #[extrinsic_call]
        _(RawOrigin::Signed(anyone), sleeper.clone(), 0);

        let state = Accounts::<T>::get(id::<T>(&sleeper)).expect("the account");
        assert!(state.issuance.paid_until > Timestamp::from_secs(START));
        assert!(state.demurrage_settled_at > Timestamp::from_secs(START));
    }

    /// Closing one day, as the clock of a block does: two full birthday
    /// cohorts (1 March and 29 February) age, the weights of [`AGES`] ages
    /// are summed, a day of sales and a day of openings fall out of their
    /// windows, the held baselines are full.
    #[benchmark]
    fn close_day() {
        rules::<T>();
        set_time::<T>(NOW);
        let today = day_of(Timestamp::from_secs(NOW)).expect("a day");
        ClosedUntil::<T>::put(today - 1);
        for year in YEAR - AGES..YEAR {
            BirthdayCohorts::<T>::insert((3, 1), year, 1);
            if Date::new(year, 2, 29).is_ok() {
                BirthdayCohorts::<T>::insert((2, 29), year, 1);
            }
        }
        for age in 0..=AGES {
            AgeCounts::<T>::insert(age, 2);
        }
        SalesOn::<T>::insert(today - REVENUE_DAYS - 1, cents(100));
        OpenedOn::<T>::insert(today - EXPECTED_MEMBER_DAYS - 1, 1);
        let held = vec![cents(100); usize::from(MAX_HOLD_DAYS)];
        RecentBaselines::<T>::put(
            frame_support::BoundedVec::try_from(held).expect("within the bound"),
        );

        #[block]
        {
            Pallet::<T>::close_due_days();
        }

        assert_eq!(ClosedUntil::<T>::get(), Some(today));
    }

    impl_benchmark_test_suite!(
        Pallet,
        crate::mock::new_test_ext(crate::mock::params_schedule()),
        crate::mock::Test
    );
}
