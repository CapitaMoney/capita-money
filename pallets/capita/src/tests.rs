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

//! The rules, run through the pallet: storage, ledger, origins, events.
//!
//! The rules themselves are tested in `capita-core`. These tests check what
//! the pallet adds, and that the invariants of the core hold on chain state.

use capita_core::account::AccountStatus;
use capita_core::attributes::{Attestation, VerificationLevel};
use capita_core::ports::Event as RuleEvent;
use capita_core::totals::Totals;
use capita_core::types::{Date, ParamsVersion, PersonId, TierId};
use frame_support::{assert_noop, assert_ok};
use sp_runtime::DispatchError::BadOrigin;

use crate::mock::*;
use crate::{
    Accounts, Backed, Call, CapitaInCirculation, ClosedUntil, DayRecords, DistributionBaseline,
    DistributionBaselineChange, Error, Event, ExpectedNewMembers, LapsedMembers, LoanOffers,
    MarketRevenueLast365Days, Members, MovedTo, ParamsCount, PayoutCeiling, PersonAccount,
    PublicTotals, Rested, TotalAgeWeight, TotalSupply, UncoveredRoom, UseOf, UseOn,
    VerifiedMembers,
};
use capita_core::errors::CoreError;
use capita_core::issuance::dose::Signal;
use capita_core::issuance::policy::PayoutPolicy;
use capita_core::issuance::schedule::BaselineChange;
use capita_core::issuance::years::{StepKind, StepRule, YearsParams};
use capita_core::params::{DoseParams, Params};
use capita_core::types::{Amount, Factor, Share, WeightedYears};

fn open(n: u8) {
    assert_ok!(call(signed(n), Call::open {}));
}

fn attestation(person: u8, level: u8) -> Attestation {
    Attestation {
        replaces: None,
        person: PersonId([person; 32]),
        level: VerificationLevel(level),
        residence: None,
        born: None,
        attributes: vec![],
        issued_at: Capita::now(),
        expires_at: None,
    }
}

/// Opens account `n` and attests `level`; it stands on the ladder step of
/// the same number.
fn member(n: u8, level: u8) {
    open(n);
    let attestation = Some(attestation(n, level));
    assert_ok!(call(
        root(),
        Call::attest {
            account: acct(n),
            attestation
        }
    ));
    // The verification moved it there by itself (ADR 0060).
    let tier = Accounts::<Test>::get(cid(n)).unwrap().tier;
    assert_eq!(tier, TierId(u16::from(level)));
}

fn purchase(n: u8, amount: u64) {
    assert_ok!(call(
        root(),
        Call::purchase {
            account: acct(n),
            amount: cents(amount)
        }
    ));
}

fn transfer(from: u8, to: u8, amount: u64) -> sp_runtime::DispatchResult {
    call(
        signed(from),
        Call::transfer {
            to: acct(to),
            amount: cents(amount),
        },
    )
}

/// The invariants of the whole chain state hold.
fn check() {
    assert_eq!(Capita::do_try_state(), Ok(()));
}

#[test]
fn opening_an_account_creates_no_capita() {
    new_test_ext(params()).execute_with(|| {
        assert_eq!(System::providers(&acct(1)), 0);
        open(1);
        // No Capita before the first verification (rule 5 v0.33, ADR 0036).
        assert_eq!(balance(1), 0);
        // the account now exists for every other pallet of the chain
        assert_eq!(System::providers(&acct(1)), 1);
        assert_eq!(TotalSupply::<Test>::get(), 0);
        assert_eq!(PublicTotals::<Test>::get().accounts_opened, 1);
        assert_eq!(
            rule_events(),
            vec![RuleEvent::AccountOpened {
                account: cid(1),
                at: ts(0)
            }]
        );
        // An expected new member, for 12 months.
        assert_eq!(ExpectedNewMembers::<Test>::get(), 1);
        assert_noop!(call(signed(1), Call::open {}), Error::<Test>::AccountExists);
        assert_noop!(call(signed(2), Call::claim {}), Error::<Test>::NoAccount);
        check();
    });
}

#[test]
fn nothing_works_before_rules_are_enacted() {
    ext(None).execute_with(|| {
        assert_noop!(call(signed(1), Call::open {}), Error::<Test>::NoParams);
        let mut broken = params();
        broken.ladder.clear();
        assert_noop!(
            call(
                root(),
                Call::enact_params {
                    params: Box::new(broken)
                }
            ),
            Error::<Test>::InvalidParams
        );
        assert_ok!(call(
            root(),
            Call::enact_params {
                params: Box::new(params())
            }
        ));
        // The clock of the next block closes the first day.
        assert_noop!(call(signed(1), Call::open {}), Error::<Test>::DayNotClosed);
        set_time(MINUTE);
        open(1);
        check();
    });
}

#[test]
fn a_member_claims_one_cent_per_minute_of_block_time() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        set_time(HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 60);
        assert_eq!(
            rule_events().last(),
            Some(&RuleEvent::Claimed {
                account: cid(1),
                issued: cents(60),
                repaid: cents(0),
                from: ts(0),
                to: ts(HOUR)
            })
        );
        // A second claim in the same block finds nothing.
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 60);
        // Device time plays no part: only block time moves the claim.
        set_time(HOUR + 90);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 61);
        assert_eq!(PublicTotals::<Test>::get().issued, 61);
        check();
    });
}

#[test]
fn payments_respect_balance_and_credit_line() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        purchase(1, 500);
        assert_noop!(transfer(1, 2, 501), Error::<Test>::InsufficientFunds);
        assert_noop!(transfer(1, 1, 1), Error::<Test>::SameAccount);
        assert_noop!(transfer(1, 2, 0), Error::<Test>::ZeroAmount);
        assert_noop!(transfer(1, 3, 1), Error::<Test>::NoAccount);
        assert_ok!(transfer(1, 2, 500));
        assert_eq!((balance(1), balance(2)), (0, 500));

        let line = |limit| Call::set_credit_line {
            account: acct(1),
            limit: cents(limit),
        };
        assert_noop!(call(signed(1), line(400)), BadOrigin);
        assert_noop!(call(root(), line(50_001)), Error::<Test>::CreditLineTooHigh);
        assert_ok!(call(root(), line(400)));
        assert_ok!(transfer(1, 2, 400));
        assert_eq!(balance(1), -400);
        assert_noop!(transfer(1, 2, 1), Error::<Test>::InsufficientFunds);
        // The line cannot be cut below what is drawn.
        assert_noop!(call(root(), line(399)), Error::<Test>::InsufficientFunds);
        // Money moved, none was created.
        assert_eq!(TotalSupply::<Test>::get(), 500);
        assert_eq!(PublicTotals::<Test>::get().paid, 900);
        check();
    });
}

#[test]
fn a_loan_needs_both_sides_and_is_repaid_from_claims_without_interest() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        purchase(2, 1_000);
        let accept = || call(signed(1), Call::accept_loan { lender: acct(2) });
        let offer = |amount| {
            call(
                signed(2),
                Call::offer_loan {
                    borrower: acct(1),
                    amount: cents(amount),
                },
            )
        };
        // Nobody can be made a debtor, nobody a lender, by the other side.
        assert_noop!(accept(), Error::<Test>::NoLoanOffer);
        assert_ok!(offer(100));
        assert_eq!(balance(1), 0);
        assert_ok!(call(
            signed(2),
            Call::withdraw_loan_offer { borrower: acct(1) }
        ));
        assert_noop!(accept(), Error::<Test>::NoLoanOffer);

        // An offer above the funds of the lender fails at acceptance and
        // stays on the books untouched.
        assert_ok!(offer(1_001));
        assert_noop!(accept(), Error::<Test>::InsufficientFunds);
        assert_eq!(LoanOffers::<Test>::get(cid(2), cid(1)), Some(cents(1_001)));

        assert_ok!(offer(100));
        assert_ok!(accept());
        assert_eq!((balance(1), balance(2)), (100, 900));
        assert_eq!(LoanOffers::<Test>::get(cid(2), cid(1)), None);

        // One hour: 60 cents issued, half goes on to the lender.
        set_time(HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!((balance(1), balance(2)), (130, 930));
        assert_noop!(
            call(signed(1), Call::repay { amount: cents(71) }),
            Error::<Test>::RepaymentExceedsDebt
        );
        assert_ok!(call(signed(1), Call::repay { amount: cents(60) }));
        set_time(2 * HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        // Lent 100, repaid exactly 100.
        assert_eq!(balance(2), 1_000);
        let state = Accounts::<Test>::get(cid(1)).unwrap();
        assert!(state.loan.outstanding.is_zero() && state.loan.lender.is_none());
        let totals = PublicTotals::<Test>::get();
        assert_eq!((totals.lent, totals.repaid), (100, 100));
        check();
    });
}

#[test]
fn only_the_named_origins_may_use_the_privileged_calls() {
    new_test_ext(params()).execute_with(|| {
        open(1);
        let account = acct(1);
        let privileged = [
            Call::purchase {
                account: account.clone(),
                amount: cents(1),
            },
            Call::attest {
                account: account.clone(),
                attestation: None,
            },
            Call::set_status {
                account: account.clone(),
                status: AccountStatus::Frozen,
            },
            Call::set_credit_line {
                account: account.clone(),
                limit: cents(1),
            },
            Call::record_sale {
                buyer: account.clone(),
                seller: account,
                item: [0; 32],
                amount: cents(1),
            },
            Call::enact_params {
                params: Box::new(params()),
            },
        ];
        for privileged_call in privileged {
            assert_noop!(call(signed(1), privileged_call), BadOrigin);
        }
        // And the other way round: root is not a person.
        assert_noop!(call(root(), Call::claim {}), BadOrigin);
    });
}

#[test]
fn new_rules_apply_from_their_start_and_never_before() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        let mut v2 = params();
        v2.version = ParamsVersion(2);
        v2.valid_from = ts(DAY);
        v2.ladder[1].rate =
            capita_core::types::Rate::new(cents(2), capita_core::types::Duration::MINUTE).unwrap();
        assert_ok!(call(
            root(),
            Call::enact_params {
                params: Box::new(v2.clone())
            }
        ));
        assert_eq!(
            rule_events().last(),
            Some(&RuleEvent::ParamsEnacted {
                version: ParamsVersion(2),
                valid_from: ts(DAY)
            })
        );
        set_time(2 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        // One day at 1 cent per minute, one day at 2.
        assert_eq!(balance(1), 1_440 + 2_880);

        let mut retroactive = v2.clone();
        retroactive.version = ParamsVersion(3);
        retroactive.valid_from = ts(DAY + 1);
        let mut same_version = v2;
        same_version.valid_from = ts(3 * DAY);
        for refused in [retroactive, same_version] {
            assert_noop!(
                call(
                    root(),
                    Call::enact_params {
                        params: Box::new(refused)
                    }
                ),
                Error::<Test>::InvalidParams
            );
        }
        assert_eq!(ParamsCount::<Test>::get(), 2);
        check();
    });
}

#[test]
fn demurrage_is_settled_by_the_pallet_before_money_moves() {
    new_test_ext(params_with_demurrage()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        purchase(1, 101_000);
        let supply = TotalSupply::<Test>::get();
        set_time(MONTH);
        // 1 % of the 100 000 cents above the free allowance is burnt first.
        assert_ok!(transfer(1, 2, 10));
        assert_eq!(balance(1), 101_000 - 1_000 - 10);
        assert_eq!(balance(2), 10);
        assert_eq!(TotalSupply::<Test>::get(), supply - 1_000);
        assert_eq!(PublicTotals::<Test>::get().demurrage, 1_000);
        // A claim settles too – also the lender it repays.
        set_time(MONTH + HOUR);
        assert_ok!(call(signed(2), Call::claim {}));
        assert_eq!(
            Accounts::<Test>::get(cid(2)).unwrap().demurrage_settled_at,
            ts(MONTH + HOUR)
        );
        check();
    });
}

#[test]
fn frozen_and_closed_accounts_receive_nothing() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        purchase(2, 50);
        let status = |status| Call::set_status {
            account: acct(1),
            status,
        };
        set_time(HOUR);
        assert_ok!(call(root(), status(AccountStatus::Frozen)));
        set_time(5 * HOUR);
        assert_noop!(
            call(signed(1), Call::claim {}),
            Error::<Test>::AccountNotActive
        );
        assert_noop!(transfer(2, 1, 1), Error::<Test>::AccountNotActive);
        assert_ok!(call(root(), status(AccountStatus::Active)));
        set_time(6 * HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        // The hour before the freeze and the hour after it; nothing between.
        assert_eq!(balance(1), 120);

        // Locked by the holder ("my key was stolen"): nobody spends, claims
        // or ends the account, the key cannot open it again, and paying
        // into it fails as well. Only the authority reopens it here.
        assert_ok!(call(signed(1), Call::freeze_own {}));
        assert_eq!(
            Capita::status_of(&cid(1)),
            Some(AccountStatus::HolderFrozen)
        );
        set_time(7 * HOUR);
        for refused in [Call::claim {}, Call::close {}, Call::freeze_own {}] {
            assert_noop!(call(signed(1), refused), Error::<Test>::AccountNotActive);
        }
        assert_noop!(transfer(1, 2, 1), Error::<Test>::AccountNotActive);
        assert_noop!(transfer(2, 1, 1), Error::<Test>::AccountNotActive);
        assert_ok!(call(root(), status(AccountStatus::Active)));
        // The hour in the lock was not lost: a lock is not a sanction.
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 180);

        // Exit by the holder is final.
        assert_ok!(call(signed(1), Call::close {}));
        assert_noop!(
            call(signed(1), Call::claim {}),
            Error::<Test>::AccountNotActive
        );
        assert_noop!(
            call(root(), status(AccountStatus::Active)),
            Error::<Test>::AccountNotActive
        );
        check();
    });
}

#[test]
fn one_person_holds_one_account() {
    new_test_ext(params()).execute_with(|| {
        open(1);
        open(2);
        let attest = |n: u8, attestation| {
            call(
                root(),
                Call::attest {
                    account: acct(n),
                    attestation,
                },
            )
        };
        assert_ok!(attest(1, Some(attestation(7, 1))));
        assert_eq!(PersonAccount::<Test>::get(PersonId([7; 32])), Some(cid(1)));
        assert_noop!(
            attest(2, Some(attestation(7, 1))),
            Error::<Test>::DuplicatePerson
        );
        assert_noop!(
            attest(1, Some(attestation(8, 1))),
            Error::<Test>::PersonMismatch
        );
        // A step needs its level; a revoked verification loses it.
        assert_noop!(
            call(signed(1), Call::set_tier { tier: TierId(2) }),
            Error::<Test>::LevelTooLow
        );
        // A lower one may be chosen, until the next verification.
        let tier = || Accounts::<Test>::get(cid(1)).unwrap().tier;
        assert_ok!(call(signed(1), Call::set_tier { tier: TierId(0) }));
        assert_eq!(tier(), TierId(0));
        assert_ok!(attest(1, Some(attestation(7, 1))));
        assert_eq!(tier(), TierId(1));
        assert_ok!(attest(1, None));
        assert_noop!(
            call(signed(1), Call::set_tier { tier: TierId(1) }),
            Error::<Test>::LevelTooLow
        );
        check();
    });
}

#[test]
fn a_person_known_under_a_new_identifier_keeps_the_account_and_the_old_one_stays_taken() {
    new_test_ext(params()).execute_with(|| {
        open(1);
        open(2);
        let attest = |n: u8, attestation| {
            call(
                root(),
                Call::attest {
                    account: acct(n),
                    attestation,
                },
            )
        };
        assert_ok!(attest(1, Some(attestation(7, 1))));
        // A new name, a new secret of the identity services: person 8 is
        // stated to be who was known as person 7.
        let mut renamed = attestation(8, 1);
        renamed.replaces = Some(PersonId([7; 32]));
        // On another account it would be a second one of the same person.
        assert_noop!(
            attest(2, Some(renamed.clone())),
            Error::<Test>::DuplicatePerson
        );
        assert_ok!(attest(1, Some(renamed.clone())));
        assert_eq!(
            Accounts::<Test>::get(cid(1)).unwrap().person,
            Some(PersonId([8; 32]))
        );
        // Both identifiers name account 1: nobody opens a second account
        // under the old one, or under the new one.
        assert_eq!(Capita::holder_of(&PersonId([7; 32])), Some(cid(1)));
        assert_eq!(Capita::holder_of(&PersonId([8; 32])), Some(cid(1)));
        assert_noop!(
            attest(2, Some(attestation(7, 1))),
            Error::<Test>::DuplicatePerson
        );
        assert_noop!(
            attest(2, Some(attestation(8, 1))),
            Error::<Test>::DuplicatePerson
        );
        // The same statement again changes nothing.
        assert_ok!(attest(1, Some(renamed)));
        check();
    });
}

#[test]
fn an_account_moves_to_a_new_key_and_payments_to_the_old_one_follow() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        open(3);
        purchase(1, 500);
        purchase(3, 300);
        set_time(10 * DAY);
        // The key of account 1 is lost. Its person opens account 2 with a
        // new key and is verified again.
        open(2);
        set_time(10 * DAY + HOUR);
        let supply = TotalSupply::<Test>::get();
        // Not for somebody else, and not onto the account of somebody.
        assert_noop!(
            Capita::do_move(cid(1), cid(2), &attestation(4, 1)),
            Error::<Test>::NotAccountOfPerson
        );
        assert_noop!(
            Capita::do_move(cid(3), cid(2), &attestation(1, 1)),
            Error::<Test>::DuplicatePerson
        );
        assert_ok!(Capita::do_move(cid(1), cid(2), &attestation(1, 1)));
        assert_eq!(MovedTo::<Test>::get(cid(1)), Some(cid(2)));
        assert_eq!(Capita::holder_of(&PersonId([1; 32])), Some(cid(2)));
        let (old, new) = (
            Accounts::<Test>::get(cid(1)).unwrap(),
            Accounts::<Test>::get(cid(2)).unwrap(),
        );
        assert_eq!(old.status, AccountStatus::Closed);
        assert_eq!(old.person, None);
        assert_eq!(new.person, Some(PersonId([1; 32])));
        assert_eq!(new.tier, TierId(1));
        // 500 bought.
        assert_eq!(balance(1), 0);
        assert_eq!(balance(2), 500);
        assert_eq!(TotalSupply::<Test>::get(), supply);
        assert!(rule_events()
            .iter()
            .any(|e| matches!(e, RuleEvent::AccountMoved { .. })));
        // The record of bought money moves along, out of sight.
        assert_eq!(Backed::<Test>::get(cid(1)), cents(0));
        assert_eq!(Backed::<Test>::get(cid(2)), cents(500));
        assert_eq!(Backed::<Test>::get(cid(3)), cents(300));
        // What accrued under the old key is claimed with the new one: ten
        // days and an hour at a cent a minute, and the cent account 2
        // accrued in its hour on the first step.
        assert_ok!(call(signed(2), Call::claim {}));
        let accrued = i64::try_from((10 * DAY + HOUR) / MINUTE).unwrap() + 1;
        assert_eq!(balance(2), 500 + accrued);
        // The old key moves nothing any more; a payment to the old account
        // reaches the new one.
        assert_noop!(transfer(1, 3, 1), Error::<Test>::AccountNotActive);
        assert_noop!(
            call(signed(1), Call::claim {}),
            Error::<Test>::AccountNotActive
        );
        assert_ok!(transfer(3, 1, 200));
        assert_eq!(balance(1), 0);
        assert_eq!(balance(2), 700 + accrued);
        // The person cannot be verified for a third account, and the new
        // account moves on if its key is lost as well.
        open(4);
        assert_noop!(
            call(
                root(),
                Call::attest {
                    account: acct(4),
                    attestation: Some(attestation(1, 1)),
                }
            ),
            Error::<Test>::DuplicatePerson
        );
        assert_ok!(Capita::do_move(cid(2), cid(4), &attestation(1, 1)));
        assert_eq!(Capita::resolve(cid(1)), cid(4));
        assert_ok!(transfer(3, 1, 100));
        assert_eq!(balance(4), 700 + accrued + 100);
        assert_eq!(Backed::<Test>::get(cid(4)), cents(500));
        check();
    });
}

/// Verifies account `n` for a person born on `born`.
fn verify_born(n: u8, born: Date) {
    let stated = Attestation {
        born: Some(born),
        ..attestation(n, 1)
    };
    assert_ok!(call(
        root(),
        Call::attest {
            account: acct(n),
            attestation: Some(stated),
        }
    ));
}

fn sale(buyer: u8, seller: u8, item: u8, amount: u64) -> sp_runtime::DispatchResult {
    call(
        root(),
        Call::record_sale {
            buyer: acct(buyer),
            seller: acct(seller),
            item: [item; 32],
            amount: cents(amount),
        },
    )
}

fn years(n: u64) -> WeightedYears {
    WeightedYears::from_years(n).unwrap()
}

/// A formula switches only with a new version of the rules (ADR 0037):
/// the days before keep what they paid.
#[test]
fn a_new_rules_version_switches_the_release_rate() {
    use capita_core::issuance::policy::ReleasePolicy;
    new_test_ext(params_schedule()).execute_with(|| {
        let born = |n: u8| Date::new(1996, 3 + (n - 1) / 28, 1 + (n - 1) % 28).unwrap();
        for n in 1..=35 {
            open(n);
            verify_born(n, born(n));
        }
        // Seeds covered, then room for 2.00 per weighted year (2 × 630).
        assert_ok!(sale(1, 2, 1, 3_500));
        assert_ok!(sale(3, 4, 2, 63_000));
        assert_ok!(sale(5, 6, 3, 63_000));
        let mut v2 = params_schedule();
        v2.version = ParamsVersion(2);
        // From the start of day 2.
        v2.valid_from = capita_core::types::Timestamp::from_secs(u64::from(capita_day(2)) * DAY);
        v2.issuance.policy.release = ReleasePolicy::StraightBaseline;
        assert_ok!(call(
            root(),
            Call::enact_params {
                params: Box::new(v2)
            }
        ));
        set_time(DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        // Version 1, lowest-of-hold-days: a young record keeps the lowest
        // ceiling, 1.00.
        assert_eq!(DistributionBaseline::<Test>::get(), cents(200));
        assert_eq!(PayoutCeiling::<Test>::get(), cents(100));
        set_time(2 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        // Version 2, straight-baseline: no ceiling below the max (4.00).
        assert_eq!(PayoutCeiling::<Test>::get(), cents(400));
        let paid = |day| {
            DayRecords::<Test>::get(capita_day(day))
                .unwrap()
                .paid_per_weighted_year()
        };
        assert_eq!(paid(1), cents(100));
        assert_eq!(paid(2), cents(200));
        check();
    });
}

/// The age ladder on chain (ADR 0050): birthdays pay without a sale; a
/// year later the wallets of those who buy are empty and the step rises.
#[test]
fn the_age_ladder_pays_without_sales_and_rises_when_wallets_run_empty() {
    let mut rules = params_schedule();
    rules.issuance.policy.payout = PayoutPolicy::AgeLadder;
    rules.issuance.dose = DoseParams {
        start: cents(100),
        rise: cents(100),
        max: cents(400),
        step_month: 6,
        step_day: 1,
        window_days: 365,
        min_active_members: 3,
        unspent_hold_above: Share::from_ppm(500_000).unwrap(),
        empty_rise_above: Share::from_ppm(333_333).unwrap(),
        empty_below: Share::from_ppm(100_000).unwrap(),
        working_age_lid: false,
        elderly_factor: Factor::ONE,
        signals: true,
    };
    new_test_ext(rules).execute_with(|| {
        let at = |year, month, day| {
            Date::new(year, month, day)
                .and_then(|d| d.start().ok_or(CoreError::InvalidState("start")))
                .unwrap()
                .secs()
                - T0
        };
        let decided = || {
            System::events()
                .into_iter()
                .filter_map(|r| match r.event {
                    RuntimeEvent::Capita(Event::DoseDecided {
                        signal, used, step, ..
                    }) => Some((signal, used, step)),
                    _ => None,
                })
                .next_back()
        };
        // Three members born 1 March 1987, and one who never comes back.
        for n in 1..=4 {
            open(n);
            verify_born(n, Date::new(1987, 3, 1).unwrap());
        }
        // The gift opens the record and counts nothing.
        assert_eq!(UseOf::<Test>::iter().count(), 4);
        assert_eq!(UseOn::<Test>::iter().count(), 0);

        // 1 March 2027: 40 years old, no sale ever: 40.00.
        set_time(at(2027, 3, 1));
        for n in 1..=3 {
            assert_ok!(call(signed(n), Call::claim {}));
            assert_eq!(balance(n), 100 + 4_000);
        }
        let day = Date::new(2027, 3, 1).unwrap().day_number().unwrap();
        let sum = UseOn::<Test>::get(day);
        assert_eq!((sum.members, sum.paid), (3, cents(12_000)));
        assert_eq!((sum.unspent, sum.buyers), (cents(12_000), 0));
        check();

        // The step date of the first year: the ladder has not stood for a
        // window yet, nothing is decided.
        set_time(at(2027, 6, 1));
        assert_eq!(decided(), None);

        // Everything still unused a year later: hold.
        set_time(at(2028, 3, 1));
        for n in 1..=3 {
            assert_ok!(call(signed(n), Call::claim {}));
        }
        set_time(at(2028, 6, 1));
        let (signal, used, step) = decided().unwrap();
        assert_eq!((signal, step), (Signal::Unused, cents(100)));
        assert_eq!((used.members, used.unspent), (3, cents(12_300)));

        // Members 1 and 2 give everything to 5, who is no member: their
        // wallets are empty, and most of the payouts is used.
        open(5);
        assert_ok!(transfer(1, 5, 8_200));
        assert_ok!(transfer(2, 5, 8_100));
        assert_eq!(UseOf::<Test>::get(cid(5)), None);
        check();
        set_time(at(2029, 3, 1));
        for n in 1..=3 {
            assert_ok!(call(signed(n), Call::claim {}));
        }
        // 1 paid 42.00 and gives it away; 2 too; both bought before.
        assert_ok!(transfer(1, 5, balance(1).unsigned_abs()));
        assert_ok!(transfer(2, 5, balance(2).unsigned_abs()));
        set_time(at(2029, 6, 1));
        let (signal, used, step) = decided().unwrap();
        assert_eq!((used.buyers, used.empty), (2, 2));
        assert_eq!((signal, step), (Signal::Empty, cents(200)));

        // From now on 2.00 per year of age, also as the gift of newcomers.
        open(6);
        verify_born(6, Date::new(1990, 9, 9).unwrap());
        assert_eq!(balance(6), 200);
        set_time(at(2030, 3, 1));
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 2 * 4_300);
        check();

        // A closed account is counted no more.
        assert_ok!(Capita::do_set_status(cid(1), AccountStatus::Closed));
        assert_eq!(UseOf::<Test>::get(cid(1)), None);
        check();
    });
}

/// The spec example (C32, C33) on chain: 35 members of working age, one
/// seed each; sales cover the seeds first; with a room of 630 the baseline
/// is 1.00 and a birthday pays 18.
#[test]
fn thirty_five_members_are_paid_from_the_uncovered_room() {
    new_test_ext(params_schedule()).execute_with(|| {
        // Born 1996 (30 years old at the start of the test clock, 15 January
        // 2027), birthdays spread from 1 March on.
        let born = |n: u8| Date::new(1996, 3 + (n - 1) / 28, 1 + (n - 1) % 28).unwrap();
        for n in 1..=35 {
            open(n);
            verify_born(n, born(n));
        }
        // The welcome gift: the seed, at once – nothing else yet.
        assert_eq!(balance(1), 100);
        assert_eq!(VerifiedMembers::<Test>::get(), 35);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 0);
        assert_eq!(TotalSupply::<Test>::get(), 3_500);
        assert_eq!(ClosedUntil::<Test>::get(), Some(capita_day(0)));
        check();

        // Sales of 35.00: the seeds are covered, still no room.
        assert_ok!(sale(1, 2, 1, 3_500));
        set_time(DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(MarketRevenueLast365Days::<Test>::get(), cents(3_500));
        assert_eq!(CapitaInCirculation::<Test>::get(), cents(3_500));
        assert_eq!(UncoveredRoom::<Test>::get(), Amount::ZERO);
        assert_eq!(DistributionBaseline::<Test>::get(), Amount::ZERO);
        assert_eq!(PayoutCeiling::<Test>::get(), cents(100));

        // 630.00 more: room 630, total age weight 630 → baseline 1.00.
        assert_ok!(sale(3, 4, 2, 63_000));
        // Counted once per buyer, seller and item; only between members.
        assert_ok!(sale(3, 4, 2, 63_000));
        assert_eq!(MarketRevenueLast365Days::<Test>::get(), cents(66_500));
        open(40);
        assert_noop!(sale(40, 1, 3, 100), Error::<Test>::NotAMember);
        assert_noop!(sale(1, 1, 3, 100), Error::<Test>::SameAccount);
        assert_noop!(
            call(
                signed(1),
                Call::record_sale {
                    buyer: acct(1),
                    seller: acct(2),
                    item: [9; 32],
                    amount: cents(1),
                }
            ),
            sp_runtime::DispatchError::BadOrigin
        );
        set_time(2 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(UncoveredRoom::<Test>::get(), cents(63_000));
        // Account 40 is an expected new member: 35 × 18 + 18.
        assert_eq!(TotalAgeWeight::<Test>::get(), years(648));
        assert_eq!(DistributionBaseline::<Test>::get(), cents(97));
        assert_ok!(Capita::do_set_status(cid(40), AccountStatus::Closed));
        set_time(3 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(TotalAgeWeight::<Test>::get(), years(630));
        assert_eq!(DistributionBaseline::<Test>::get(), cents(100));
        assert_eq!(
            DistributionBaselineChange::<Test>::get(),
            BaselineChange::Rise(cents(3))
        );
        assert_eq!(PayoutCeiling::<Test>::get(), cents(100));
        let record = DayRecords::<Test>::get(capita_day(3)).unwrap();
        assert_eq!(record.paid_per_weighted_year(), cents(100));

        // Member 1 turns 31 on 1 March 2027: min(31, 18) × 1.00 = 18.
        let birthday = born(1).birthday(31).and_then(Date::start).unwrap().secs() - T0;
        set_time(birthday);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 100 + 1_800);
        // Never twice.
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 1_900);
        check();
    });
}

/// The day number of the test clock plus `days`.
fn capita_day(days: u64) -> u32 {
    u32::try_from((T0 + days * DAY) / DAY).unwrap()
}

#[test]
fn the_welcome_gift_comes_once_per_person_and_the_count_follows_the_person() {
    new_test_ext(params_schedule()).execute_with(|| {
        let born = Date::new(1990, 5, 17).unwrap();
        open(1);
        open(2);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 2);
        // Without a date of birth: verified, but no member and no gift.
        assert_ok!(call(
            root(),
            Call::attest {
                account: acct(1),
                attestation: Some(attestation(1, 1)),
            }
        ));
        assert_eq!(balance(1), 0);
        assert_eq!(VerifiedMembers::<Test>::get(), 0);
        verify_born(1, born);
        assert_eq!(balance(1), 100);
        assert_eq!(
            rule_events().last(),
            Some(&RuleEvent::Claimed {
                account: cid(1),
                issued: cents(100),
                repaid: cents(0),
                from: ts(0),
                to: ts(0)
            })
        );
        assert_eq!(VerifiedMembers::<Test>::get(), 1);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 1);
        assert_eq!(Members::<Test>::get(cid(1)), Some(born));
        // Once per person: a later statement pays nothing more.
        set_time(DAY);
        verify_born(1, born);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 100);
        // A corrected date of birth is filed anew.
        let corrected = Date::new(1950, 5, 17).unwrap();
        verify_born(1, corrected);
        assert_eq!(Members::<Test>::get(cid(1)), Some(corrected));
        set_time(2 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(TotalAgeWeight::<Test>::get(), years(76 + 76));
        check();

        // The key is lost: the account moves to account 2, the count with
        // it; the new key earns no second gift and is no longer expected.
        let stated = Attestation {
            born: Some(corrected),
            ..attestation(1, 1)
        };
        assert_ok!(Capita::do_move(cid(1), cid(2), &stated));
        assert_eq!(balance(2), 100);
        assert_eq!(VerifiedMembers::<Test>::get(), 1);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 0);
        assert_eq!(Members::<Test>::get(cid(2)), Some(corrected));
        assert!(Accounts::<Test>::get(cid(2)).unwrap().welcome_gift_made);
        // Closed for good: no member any more.
        assert_ok!(Capita::do_set_status(cid(2), AccountStatus::Closed));
        assert_eq!(VerifiedMembers::<Test>::get(), 0);
        set_time(3 * DAY);
        open(3);
        assert_eq!(TotalAgeWeight::<Test>::get(), years(0));
        check();
    });
}

#[test]
fn days_without_any_call_are_closed_in_order_and_sales_leave_after_365_days() {
    new_test_ext(params_schedule()).execute_with(|| {
        for n in 1..=2 {
            open(n);
            verify_born(n, Date::new(1990, 6, n).unwrap());
        }
        assert_ok!(sale(1, 2, 1, 5_000));
        // The 37th birthday of member 1, 1 June 2027, the first call since
        // the sale: paid at that day's numbers. Room 50 − 2 seeds = 48 over
        // 36 weighted years → baseline 1.33; a young record keeps the
        // ceiling at 1.00 → min(37, 18) × 1.00 = 18.
        let birthday = Date::new(2027, 6, 1).unwrap().start().unwrap().secs() - T0;
        set_time(birthday);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 100 + 1_800);
        assert_eq!(DistributionBaseline::<Test>::get(), cents(133));
        assert_eq!(PayoutCeiling::<Test>::get(), cents(100));
        // Then nothing for a long time: the next call closes every day.
        set_time(400 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(ClosedUntil::<Test>::get(), Some(capita_day(400)));
        for day in [0, 1, 200, 365, 366, 399, 400] {
            assert!(DayRecords::<Test>::get(capita_day(day)).is_some(), "{day}");
        }
        // The sale counted for the 365 days after it, then left.
        let revenue = |day| {
            DayRecords::<Test>::get(capita_day(day))
                .unwrap()
                .market_revenue_last_365_days
        };
        assert_eq!(revenue(0), Amount::ZERO);
        assert_eq!(revenue(1), cents(5_000));
        assert_eq!(revenue(365), cents(5_000));
        assert_eq!(revenue(366), Amount::ZERO);
        assert_eq!(MarketRevenueLast365Days::<Test>::get(), Amount::ZERO);
        // Drought: no room, no payout.
        assert_eq!(DistributionBaseline::<Test>::get(), Amount::ZERO);
        // Member 2 never claimed its birthday: lapsed after the claim
        // window, as always.
        assert_ok!(call(signed(2), Call::claim {}));
        assert_eq!(balance(2), 100);
        check();
    });
}

/// Verifies member `n`, born in 1990, for `days` from now.
fn verify_for(n: u8, days: u64) {
    let stated = Attestation {
        born: Some(Date::new(1990, 5, 17).unwrap()),
        expires_at: Some(ts(Capita::now().secs() + days * DAY - T0)),
        ..attestation(n, 1)
    };
    let attestation = Some(stated);
    let account = acct(n);
    assert_ok!(call(
        root(),
        Call::attest {
            account,
            attestation
        }
    ));
}

fn burning() -> Params {
    Params {
        closed_balance: capita_core::params::ClosedBalance::Burn,
        ..params_schedule()
    }
}

#[test]
fn an_account_closes_by_itself_long_after_the_last_verification() {
    new_test_ext(burning()).execute_with(|| {
        CloseAfter::set(1_000);
        let status = |n| Accounts::<Test>::get(cid(n)).unwrap().status;
        for n in 1..=4 {
            open(n);
            verify_for(n, 100);
        }
        // Never verified: nobody's member, and nothing closes it.
        open(5);
        // The last day before the time is up nothing happens.
        set_time(500 * DAY);
        verify_for(2, 100);
        set_time(1_100 * DAY);
        assert_eq!(status(1), AccountStatus::Active);
        assert_eq!(balance(1), 100);
        check();
        // Held back by an open purchase: 3 waits, and is looked at again.
        HELD.with(|h| h.borrow_mut().push((cid(3), cents(1))));
        PROMISED.with(|p| p.borrow_mut().push(cid(3)));
        // Frozen by the authority: the same.
        let frozen = AccountStatus::Frozen;
        assert_ok!(Capita::do_set_status(cid(4), frozen));
        let before = TotalSupply::<Test>::get();
        set_time(1_101 * DAY);
        assert_eq!(status(1), AccountStatus::Closed);
        assert_eq!(balance(1), 0, "its Givens are destroyed");
        assert_eq!(TotalSupply::<Test>::get(), before - 100);
        assert_eq!(Rested::<Test>::get(cid(1)), Some(capita_day(1_101)));
        // Verified in between: the years begin anew.
        assert_eq!(status(2), AccountStatus::Active);
        assert_eq!(status(3), AccountStatus::Active);
        assert_eq!(status(4), frozen);
        assert_eq!(status(5), AccountStatus::Active);
        check();
        PROMISED.with(|p| p.borrow_mut().clear());
        assert_ok!(Capita::do_set_status(cid(4), AccountStatus::HolderFrozen));
        set_time(1_130 * DAY);
        assert_eq!(status(3), AccountStatus::Active);
        set_time(1_131 * DAY);
        assert_eq!(status(3), AccountStatus::Closed);
        assert_eq!(status(4), AccountStatus::Closed, "locked by its holder");
        set_time(1_601 * DAY);
        assert_eq!(status(2), AccountStatus::Closed);
        assert_eq!(LapsedMembers::<Test>::iter().count(), 0);
        check();
    });
}

#[test]
fn asleep_across_many_versions_an_account_still_closes_on_its_day() {
    // With a holding fee, and without one as in the rules of today.
    for fee in [true, false] {
        let first = Params {
            closed_balance: capita_core::params::ClosedBalance::Burn,
            ..params_with_demurrage()
        };
        new_test_ext(first.clone()).execute_with(|| {
            let status = || Accounts::<Test>::get(cid(1)).unwrap().status;
            CloseAfter::set(500);
            open(1);
            verify_for(1, 100);
            purchase(1, 100_000);
            enact_versions(&first, 40, 10 * DAY);
            if !fee {
                let mut last = first.clone();
                last.version = ParamsVersion(first.version.0 + 41);
                last.valid_from = ts(410 * DAY);
                last.demurrage.rate = capita_core::types::Share::from_ppm(0).unwrap();
                let params = Box::new(last);
                assert_ok!(call(root(), Call::enact_params { params }));
            }
            set_time(600 * DAY);
            assert_eq!(status(), AccountStatus::Active);
            set_time(601 * DAY);
            assert_eq!(status(), AccountStatus::Closed, "{fee}");
            assert_eq!((balance(1), TotalSupply::<Test>::get()), (0, 0));
            check();
        });
    }
}

#[test]
fn the_years_of_a_child_begin_when_it_is_grown_up() {
    new_test_ext(burning()).execute_with(|| {
        CloseAfter::set(1_000);
        open(1);
        let born = Date::new(2012, 5, 17).unwrap();
        let account = acct(1);
        let attestation = Some(Attestation {
            born: Some(born),
            expires_at: Some(ts(100 * DAY)),
            ..attestation(1, 1)
        });
        assert_ok!(call(
            root(),
            Call::attest {
                account,
                attestation
            }
        ));
        set_time(1_200 * DAY);
        assert_eq!(
            Accounts::<Test>::get(cid(1)).unwrap().status,
            AccountStatus::Active
        );
        let grown = born.birthday(18).unwrap().day_number();
        assert_eq!(LapsedMembers::<Test>::get(cid(1)), grown);
        check();
    });
}

#[test]
fn while_the_rule_is_off_nothing_closes_and_the_days_are_kept() {
    new_test_ext(burning()).execute_with(|| {
        let status = || Accounts::<Test>::get(cid(1)).unwrap().status;
        open(1);
        verify_for(1, 100);
        set_time(3_000 * DAY);
        assert_eq!(status(), AccountStatus::Active);
        assert_eq!(LapsedMembers::<Test>::get(cid(1)), Some(capita_day(101)));
        CloseAfter::set(2_900);
        set_time(3_000 * DAY + 60);
        assert_eq!(status(), AccountStatus::Active);
        set_time(3_001 * DAY);
        assert_eq!(status(), AccountStatus::Closed);
        check();
    });
}

#[test]
fn who_comes_back_starts_empty_and_no_year_pays_twice() {
    new_test_ext(burning()).execute_with(|| {
        CloseAfter::set(1_000);
        for n in 1..=3 {
            open(n);
            verify_for(n, 100);
        }
        // 3 leaves by its own wish: that is for good.
        assert_ok!(call(signed(3), Call::close {}));
        set_time(1_200 * DAY);
        assert_eq!(VerifiedMembers::<Test>::get(), 0);
        // Under the old key: the account opens again.
        verify_for(1, 100);
        assert_eq!(
            Accounts::<Test>::get(cid(1)).unwrap().status,
            AccountStatus::Active
        );
        assert_eq!(balance(1), 0, "no second welcome gift");
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 0, "nor the birthdays in between");
        assert_eq!(VerifiedMembers::<Test>::get(), 1);
        check();
        // Under a new key: the same, and the old account stays closed.
        open(6);
        let stated = Attestation {
            born: Some(Date::new(1990, 5, 17).unwrap()),
            ..attestation(2, 1)
        };
        assert_ok!(Capita::do_move(cid(2), cid(6), &stated));
        assert_eq!(balance(6), 0);
        assert_eq!(Capita::holder_of(&PersonId([2; 32])), Some(cid(6)));
        assert_eq!(
            Accounts::<Test>::get(cid(2)).unwrap().status,
            AccountStatus::Closed
        );
        assert_eq!(Rested::<Test>::iter().count(), 0);
        assert_eq!(VerifiedMembers::<Test>::get(), 2);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 0);
        check();
        // Closed by its holder, or by the authority: no way back.
        let attestation = Some(attestation(3, 1));
        assert!(Capita::do_attest(cid(3), attestation).is_err());
        assert_eq!(
            Accounts::<Test>::get(cid(3)).unwrap().status,
            AccountStatus::Closed
        );
        // The next birthday pays again, once there is something to pay out.
        let birthday = Date::new(2030, 5, 17).unwrap().start().unwrap().secs() - T0;
        assert!(birthday > 1_201 * DAY && birthday < 1_300 * DAY);
        set_time(1_201 * DAY);
        assert_ok!(sale(1, 6, 1, 5_000));
        set_time(birthday);
        assert_ok!(call(signed(1), Call::claim {}));
        assert!(balance(1) > 0);
        check();
    });
}

#[test]
fn who_never_verifies_again_is_no_longer_counted() {
    new_test_ext(params_schedule()).execute_with(|| {
        let born = Date::new(1990, 5, 17).unwrap();
        let verify = |n: u8, days: u64| {
            let stated = Attestation {
                born: Some(born),
                expires_at: Some(ts(Capita::now().secs() + days * DAY - T0)),
                ..attestation(n, 1)
            };
            assert_ok!(call(
                root(),
                Call::attest {
                    account: acct(n),
                    attestation: Some(stated)
                }
            ));
        };
        let counted = || {
            check();
            (
                VerifiedMembers::<Test>::get(),
                LapsedMembers::<Test>::iter().count(),
                ExpectedNewMembers::<Test>::get(),
            )
        };
        for n in 1..=5 {
            open(n);
        }
        // Four verify for 100 days, one of them is dead soon after; the
        // fifth never does.
        for n in 1..=4 {
            verify(n, 100);
        }
        assert_eq!(counted(), (4, 0, 1));
        // One renews early, and is counted for as long as that holds.
        set_time(50 * DAY);
        verify(1, 100);
        // The day the time is up still counts them; then they leave.
        set_time(100 * DAY);
        assert_eq!(counted(), (1, 3, 1), "three run out");
        assert_eq!(TotalAgeWeight::<Test>::get(), years(18 * 5));
        set_time(101 * DAY);
        assert_eq!(counted(), (1, 3, 1));
        assert_eq!(TotalAgeWeight::<Test>::get(), years(18 + 18));
        assert_eq!(
            System::events()
                .iter()
                .filter(|e| matches!(e.event, RuntimeEvent::Capita(Event::MemberLapsed { .. })))
                .count(),
            3
        );
        // Back again: counted once more, and nobody else's place among the
        // expected members is taken.
        verify(2, 100);
        assert_eq!(counted(), (2, 2, 1));
        // A new key takes the lapsed count along.
        open(6);
        assert_eq!(counted(), (2, 2, 2));
        let stated = Attestation {
            born: Some(born),
            ..attestation(3, 1)
        };
        assert_ok!(Capita::do_move(cid(3), cid(6), &stated));
        assert_eq!(counted(), (3, 1, 1));
        // Closed while it was not counted: nothing is counted off twice.
        assert_ok!(Capita::do_set_status(cid(4), AccountStatus::Closed));
        assert_eq!(counted(), (3, 0, 1));
        // Taken back: at once.
        assert_ok!(call(
            root(),
            Call::attest {
                account: acct(2),
                attestation: None
            }
        ));
        assert_eq!(counted(), (2, 1, 1));
        // No end is stated for the sixth, the first ends on day 150.
        set_time(160 * DAY);
        assert_eq!(counted(), (1, 2, 1));
        // A birthday passes; who comes back is a year older.
        set_time(250 * DAY);
        verify(1, 100);
        assert_eq!(counted(), (2, 1, 1));
    });
}

#[test]
fn many_checks_ending_on_one_day_leave_the_day_before_and_nobody_waits() {
    new_test_ext(params_schedule()).execute_with(|| {
        let many = u8::try_from(crate::days::LAPSES_PER_BLOCK).unwrap() + 10;
        for n in 1..=many {
            open(n);
            let mut stated = attestation(n, 1);
            stated.born = Date::new(1990, 5, 17).ok();
            stated.expires_at = Some(ts(10 * DAY));
            assert_ok!(Capita::do_attest(cid(n), Some(stated)));
        }
        let first = ClosedUntil::<Test>::get().unwrap();
        set_time(9 * DAY);
        assert_eq!(VerifiedMembers::<Test>::get(), u64::from(many));
        // The first block of the last day closes it with everybody, then
        // they begin to leave; the second takes the rest.
        Timestamp::set_timestamp((T0 + 10 * DAY) * 1_000);
        assert_eq!(VerifiedMembers::<Test>::get(), 10);
        check();
        Capita::close_due_days();
        assert_eq!(VerifiedMembers::<Test>::get(), 0);
        // One verifies again the same evening.
        let mut again = attestation(1, 1);
        again.born = Date::new(1990, 5, 17).ok();
        again.expires_at = Some(ts(100 * DAY));
        assert_ok!(Capita::do_attest(cid(1), Some(again)));
        check();
        Timestamp::set_timestamp((T0 + 11 * DAY) * 1_000);
        assert!(Capita::ready(), "the first block of the day closes it");
        let of = |day| {
            DayRecords::<Test>::get(first + day)
                .unwrap()
                .verified_members
        };
        assert_eq!((of(10), of(11)), (u64::from(many), 1));
        check();
    });
}

#[test]
fn a_day_is_closed_once_all_whose_verification_ended_have_left() {
    new_test_ext(params_schedule()).execute_with(|| {
        let born = Date::new(1990, 5, 17).unwrap();
        // One ends on day 9, the others on day 11: more than a block takes.
        let many = u16::try_from(crate::days::LAPSES_BEFORE_CLOSE).unwrap() + 10;
        let person = |n: u16| {
            let mut id = [7; 32];
            id[..2].copy_from_slice(&n.to_le_bytes());
            sp_runtime::AccountId32::new(id)
        };
        for n in 0..=many {
            let id = capita_core::types::AccountId(person(n).into());
            assert_ok!(call(RuntimeOrigin::signed(person(n)), Call::open {}));
            let mut stated = attestation(1, 1);
            stated.person = PersonId(id.0);
            stated.born = Some(born);
            stated.expires_at = Some(ts(if n == 0 { 9 * DAY } else { 11 * DAY }));
            assert_ok!(Capita::do_attest(id, Some(stated)));
        }
        let all = u64::from(many) + 1;
        assert_eq!(VerifiedMembers::<Test>::get(), all);
        check();
        // The chain stood still for twelve days.
        let first = ClosedUntil::<Test>::get().unwrap();
        Timestamp::set_timestamp((T0 + 12 * DAY) * 1_000);
        for _ in 0..4 {
            Capita::close_due_days();
            check();
        }
        let counted: Vec<_> = (0..=12)
            .map(|d| DayRecords::<Test>::get(first + d).map(|r| r.verified_members))
            .collect();
        // The first day was closed before anybody came; the checks end during
        // a day, and the next one counts without them.
        let mut right = vec![Some(0)];
        right.extend([Some(all); 9]);
        right.extend([Some(all - 1), Some(all - 1), Some(0)]);
        assert_eq!(counted, right);
    });
}

#[test]
fn a_frozen_account_gets_its_welcome_gift_when_reopened() {
    new_test_ext(params_schedule()).execute_with(|| {
        open(1);
        assert_ok!(Capita::do_set_status(cid(1), AccountStatus::Frozen));
        let stated = Attestation {
            born: Some(Date::new(1990, 5, 17).unwrap()),
            ..attestation(1, 1)
        };
        assert_ok!(Capita::do_attest(cid(1), Some(stated)));
        // Set aside, not paid: a frozen account receives nothing.
        assert_eq!(balance(1), 0);
        set_time(DAY);
        assert_ok!(Capita::do_set_status(cid(1), AccountStatus::Active));
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 100);
        check();
    });
}

#[test]
fn bought_money_is_recorded_apart_and_spends_like_any_other() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        assert!(Capita::can_buy(&cid(1)) && !Capita::can_buy(&cid(8)));
        assert_ok!(Capita::do_purchase(cid(1), cents(700)));
        purchase(1, 300);
        assert_noop!(
            Capita::do_purchase(cid(8), cents(1)),
            Error::<Test>::NoAccount
        );
        assert_noop!(
            Capita::do_purchase(cid(1), cents(0)),
            Error::<Test>::ZeroAmount
        );
        assert_eq!(Backed::<Test>::get(cid(1)), cents(1_000));
        assert_eq!(PublicTotals::<Test>::get().purchased, 1_000);
        // Paid on: plain Capita for the receiver, the record stays where
        // the money was bought.
        assert_ok!(transfer(1, 2, 400));
        assert_eq!((balance(1), balance(2)), (600, 400));
        assert_eq!(Backed::<Test>::get(cid(2)), cents(0));
        assert_ok!(call(
            root(),
            Call::set_status {
                account: acct(2),
                status: AccountStatus::Frozen
            }
        ));
        assert!(!Capita::can_buy(&cid(2)));
        check();
    });
}

#[test]
fn pallet_events_report_offers() {
    new_test_ext(params()).execute_with(|| {
        open(1);
        open(2);
        assert_ok!(call(
            signed(2),
            Call::offer_loan {
                borrower: acct(1),
                amount: cents(5)
            }
        ));
        System::assert_last_event(
            Event::LoanOffered {
                lender: cid(2),
                borrower: cid(1),
                amount: cents(5),
            }
            .into(),
        );
    });
}

/// A small deterministic random number generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }

    fn who(&mut self) -> u8 {
        u8::try_from(self.next(4)).unwrap() + 1
    }
}

/// Whatever people and authorities do, in whatever order, the state of the
/// chain keeps every invariant after every single call – successful or not.
fn random_history(rules: capita_core::params::Params, seed: u64, steps: u32) -> Totals {
    new_test_ext(rules).execute_with(|| {
        for n in 1..=4 {
            open(n);
        }
        let mut rng = Rng(seed);
        let mut clock = 0;
        for _ in 0..steps {
            clock += rng.next(2 * DAY);
            set_time(clock);
            let (a, b) = (rng.who(), rng.who());
            let amount = cents(rng.next(3_000));
            let _ = match rng.next(16) {
                0..=3 => call(signed(a), Call::claim {}),
                4..=5 => call(
                    signed(a),
                    Call::transfer {
                        to: acct(b),
                        amount,
                    },
                ),
                6 => call(
                    signed(a),
                    Call::offer_loan {
                        borrower: acct(b),
                        amount,
                    },
                ),
                7 => call(signed(a), Call::accept_loan { lender: acct(b) }),
                8 => call(signed(a), Call::repay { amount }),
                9 => call(
                    root(),
                    Call::record_sale {
                        buyer: acct(a),
                        seller: acct(b),
                        item: [u8::try_from(rng.next(4)).unwrap(); 32],
                        amount,
                    },
                ),
                10 => {
                    let tier = TierId(u16::try_from(rng.next(4)).unwrap());
                    call(signed(a), Call::set_tier { tier })
                }
                11 => call(
                    root(),
                    Call::set_credit_line {
                        account: acct(a),
                        limit: amount,
                    },
                ),
                12 => call(
                    root(),
                    Call::purchase {
                        account: acct(a),
                        amount,
                    },
                ),
                13..=14 => {
                    let level = u8::try_from(rng.next(3)).unwrap();
                    let mut stated = attestation(a, level);
                    if rng.next(2) == 0 {
                        // A date of birth makes a member (and a cohort).
                        // Born on 29 February 2000 (birthday 1 March in
                        // other years), or on 1 March.
                        let born = if a == 4 {
                            (2000, 2, 29)
                        } else {
                            (1940 + u16::from(a) * 15, 3, 1)
                        };
                        stated.born = Some(Date::new(born.0, born.1, born.2).unwrap());
                    }
                    let attestation = Some(stated);
                    call(
                        root(),
                        Call::attest {
                            account: acct(a),
                            attestation,
                        },
                    )
                }
                _ => {
                    let status = match rng.next(40) {
                        0 => AccountStatus::Closed,
                        1..=9 => AccountStatus::Frozen,
                        _ => AccountStatus::Active,
                    };
                    call(
                        root(),
                        Call::set_status {
                            account: acct(a),
                            status,
                        },
                    )
                }
            };
            check();
        }
        PublicTotals::<Test>::get()
    })
}

/// The histories were not empty: every kind of money movement happened.
fn assert_eventful(histories: &[Totals]) {
    let sum = |field: fn(&Totals) -> u128| histories.iter().map(field).sum::<u128>();
    assert!(sum(|t| t.issued) > 0 && sum(|t| t.purchased) > 0 && sum(|t| t.paid) > 0);
    assert!(sum(|t| t.lent) > 0 && sum(|t| t.repaid) > 0);
}

#[test]
fn random_histories_keep_every_invariant() {
    let histories: Vec<_> = (1..=12)
        .map(|seed| random_history(params(), seed, 400))
        .collect();
    assert_eventful(&histories);
}

#[test]
fn random_histories_with_demurrage_and_ripening_keep_every_invariant() {
    let histories: Vec<_> = (1..=12)
        .map(|seed| {
            let mut rules = params_with_demurrage();
            rules.demurrage.free_allowance = cents(100);
            rules.ripening = capita_core::types::Duration::from_secs(seed * HOUR);
            random_history(rules, 100 + seed, 400)
        })
        .collect();
    assert_eventful(&histories);
    assert!(histories.iter().any(|t| t.demurrage > 0));
}

/// The clock closes the day of a block before any call: a call never
/// closes one and is weighed alone.
#[test]
fn setting_the_clock_closes_the_day_before_any_call() {
    new_test_ext(params()).execute_with(|| {
        let today = capita_day(0);
        assert_eq!(ClosedUntil::<Test>::get(), Some(today));
        Timestamp::set_timestamp((T0 + DAY) * 1_000);
        assert_eq!(ClosedUntil::<Test>::get(), Some(today + 1));
        assert_ok!(call(signed(1), crate::Call::open {}));
        assert_eq!(ClosedUntil::<Test>::get(), Some(today + 1));
    });
}

/// After a halt a block closes at most DAYS_PER_BLOCK days; calls wait
/// until the blocks after it have caught up, and the weight of the closes
/// is in the block.
#[test]
fn after_a_halt_the_days_close_over_several_blocks() {
    use crate::WeightInfo;
    use frame_support::dispatch::DispatchClass;
    new_test_ext(params()).execute_with(|| {
        assert_ok!(call(signed(1), crate::Call::open {}));
        let today = capita_day(0);
        let gap = u64::from(crate::DAYS_PER_BLOCK) * 2 + 3;
        let before = System::block_weight()
            .get(DispatchClass::Mandatory)
            .ref_time();
        Timestamp::set_timestamp((T0 + gap * DAY) * 1_000);
        let used = System::block_weight()
            .get(DispatchClass::Mandatory)
            .ref_time()
            - before;
        assert_eq!(
            ClosedUntil::<Test>::get(),
            Some(today + crate::DAYS_PER_BLOCK)
        );
        let close = <() as WeightInfo>::close_day().ref_time();
        assert!(used >= u64::from(crate::DAYS_PER_BLOCK) * close);
        assert_noop!(
            call(signed(1), crate::Call::claim {}),
            crate::Error::<Test>::DayNotClosed
        );
        Capita::close_due_days();
        assert_eq!(
            ClosedUntil::<Test>::get(),
            Some(today + 2 * crate::DAYS_PER_BLOCK)
        );
        Capita::close_due_days();
        assert_eq!(
            ClosedUntil::<Test>::get(),
            Some(today + 2 * crate::DAYS_PER_BLOCK + 3)
        );
        assert_ok!(call(signed(1), crate::Call::claim {}));
        // Every day in between closed, in order.
        for day in today..=today + 2 * crate::DAYS_PER_BLOCK + 3 {
            assert!(DayRecords::<Test>::contains_key(day));
        }
    });
}

/// New rules need no recount over all members: the weights are summed by
/// age at every close, under the rules of the day.
#[test]
fn new_rules_weigh_the_members_by_age_at_the_next_close() {
    new_test_ext(params_schedule()).execute_with(|| {
        let born = capita_core::types::Date::new(1990, 6, 1).unwrap();
        for n in 1..=3u8 {
            assert_ok!(call(signed(n), crate::Call::open {}));
            verify_born(n, born);
        }
        let age = born.age_on(capita_core::types::Date::of(ts(0)).unwrap());
        assert_eq!(crate::AgeCounts::<Test>::get(age), 3);
        set_time(DAY);
        let weight = crate::WeightOfVerifiedMembers::<Test>::get();
        assert!(weight.millionths() > 0);
        let mut next = params_schedule();
        next.version = capita_core::types::ParamsVersion(2);
        next.valid_from = ts(2 * DAY);
        next.issuance.age_group.working.group_weight =
            capita_core::types::Factor::from_ppm(2_000_000);
        assert_ok!(call(
            root(),
            crate::Call::enact_params {
                params: Box::new(next)
            }
        ));
        // A day closes under the rules in force at its start.
        set_time(2 * DAY);
        assert_eq!(crate::WeightOfVerifiedMembers::<Test>::get(), weight);
        set_time(3 * DAY);
        assert_eq!(
            crate::WeightOfVerifiedMembers::<Test>::get().millionths(),
            2 * weight.millionths()
        );
        assert_eq!(Capita::do_try_state(), Ok(()));
    });
}

// ------------------------------------------- the versions of the rules (ADR 0043)

/// Enacts versions 2 … `n` + 1 of `base`, the k-th beginning `k` × `every`
/// seconds after `T0`, each enacted half that time before it begins; the
/// rate of step 1 and the demurrage change with each.
fn enact_versions(base: &capita_core::params::Params, n: u32, every: u64) {
    for k in 1..=n {
        let start = u64::from(k) * every;
        set_time(start - every / 2);
        let mut next = base.clone();
        next.version = ParamsVersion(base.version.0 + k);
        next.valid_from = ts(start);
        next.ladder[1].rate = capita_core::types::Rate::new(
            cents(1 + u64::from(k % 3)),
            capita_core::types::Duration::MINUTE,
        )
        .unwrap();
        next.demurrage.rate = capita_core::types::Share::from_ppm((k % 4 + 1) * 5_000).unwrap();
        assert_ok!(call(
            root(),
            Call::enact_params {
                params: Box::new(next)
            }
        ));
    }
}

fn versions() -> Vec<capita_core::params::Params> {
    (0..ParamsCount::<Test>::get())
        .map(|i| crate::ParamsVersions::<Test>::get(i).unwrap())
        .collect()
}

fn amount_of(plan: &capita_core::plan::Plan, burn: bool) -> i64 {
    use capita_core::ports::LedgerOp;
    plan.ops
        .iter()
        .map(|op| match (op, burn) {
            (LedgerOp::Burn { amount, .. }, true) | (LedgerOp::Mint { amount, .. }, false) => {
                i64::try_from(amount.cents()).unwrap()
            }
            _ => 0,
        })
        .sum()
}

#[test]
fn an_account_asleep_across_many_versions_catches_up_and_loses_nothing() {
    let mut first = params_with_demurrage();
    first.claim_window = capita_core::types::Duration::ZERO;
    new_test_ext(first.clone()).execute_with(|| {
        member(1, 1);
        purchase(1, 100_000);
        enact_versions(&first, 40, 10 * DAY);
        set_time(400 * DAY + 5 * HOUR);

        // What one call with every version would burn and mint.
        let list = versions();
        let now = Capita::now();
        let state = Accounts::<Test>::get(cid(1)).unwrap();
        let held = crate::Balances::<Test>::get(cid(1));
        let settled = capita_core::demurrage::plan_demurrage(&state, held, &list, now).unwrap();
        let days = crate::days::ChainDays::<Test>::default();
        let claim = capita_core::issuance::plan_claim(&settled.state, &list, &days, now).unwrap();
        let expected = held.cents() - amount_of(&settled, true) + amount_of(&claim, false);
        assert!(amount_of(&settled, true) > 0 && amount_of(&claim, false) > 0);

        // Anyone may catch it up, naming the version in force back then.
        assert_noop!(
            call(
                signed(9),
                Call::catch_up {
                    account: acct(1),
                    from: 5
                }
            ),
            Error::<Test>::NotTheVersionThen
        );
        let mut steps = 0;
        while let Err(error) = call(signed(1), Call::claim {}) {
            assert_eq!(error, Error::<Test>::TooManyVersions.into());
            let state = Accounts::<Test>::get(cid(1)).unwrap();
            let reach = capita_core::history::reaches_back_to(&state, true, true, now);
            let from = list.iter().rposition(|p| p.valid_from <= reach).unwrap();
            let from = u32::try_from(from).unwrap();
            assert_ok!(call(
                signed(9),
                Call::catch_up {
                    account: acct(1),
                    from
                }
            ));
            steps += 1;
        }
        assert!(steps >= 2, "{steps} catch-ups");
        assert_eq!(balance(1), expected);
        check();
    });
}

#[test]
fn only_a_few_versions_may_wait_for_their_start() {
    new_test_ext(params()).execute_with(|| {
        let enact = |n: u32, start: u64| {
            let mut next = params();
            next.version = ParamsVersion(n);
            next.valid_from = ts(start);
            call(
                root(),
                Call::enact_params {
                    params: Box::new(next),
                },
            )
        };
        for n in 2..=5 {
            assert_ok!(enact(n, u64::from(n) * DAY));
        }
        assert_noop!(enact(6, 6 * DAY), Error::<Test>::TooManyPendingVersions);
        set_time(2 * DAY);
        assert_ok!(enact(6, 6 * DAY));
        assert_eq!(ParamsCount::<Test>::get(), 6);
        check();
    });
}

#[test]
fn a_day_closes_under_the_version_in_force_at_its_start() {
    new_test_ext(params_schedule()).execute_with(|| {
        let today = ClosedUntil::<Test>::get().unwrap();
        // Twenty versions begin within one day.
        enact_versions(&params_schedule(), 20, 2 * MINUTE);
        assert_eq!(crate::DayRules::<Test>::get(), 0);
        // The next day: the block whose clock reaches it reads 16 of them,
        // the next block the rest, and closes it.
        Timestamp::set_timestamp((T0 + DAY) * 1_000);
        assert_eq!(ClosedUntil::<Test>::get(), Some(today));
        assert_eq!(crate::DayRules::<Test>::get(), 16);
        Capita::close_due_days();
        assert_eq!(ClosedUntil::<Test>::get(), Some(today + 1));
        assert_eq!(crate::DayRules::<Test>::get(), 20);
        check();
    });
}

#[test]
fn a_payment_reaches_an_account_asleep_across_many_versions() {
    let mut first = params();
    first.claim_window = capita_core::types::Duration::ZERO;
    new_test_ext(first.clone()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        purchase(2, 1_000);
        enact_versions(&first, 20, 10 * DAY);
        for v in 1..=20 {
            let mut p = crate::ParamsVersions::<Test>::get(v).unwrap();
            p.demurrage.rate = capita_core::types::Share::ZERO;
            crate::ParamsVersions::<Test>::insert(v, p);
        }
        set_time(201 * DAY);
        // A payment settles no entitlement: it loads only the rules of now.
        assert_ok!(transfer(2, 1, 500));
        assert_noop!(
            call(signed(1), Call::claim {}),
            Error::<Test>::TooManyVersions
        );
        check();
    });
}

#[test]
fn a_new_member_is_held_a_week_and_counted_at_the_release() {
    let mut rules = params_schedule();
    rules.issuance.new_member_hold_days = 7;
    new_test_ext(rules).execute_with(|| {
        let born = Date::new(1990, 5, 17).unwrap();
        open(1);
        verify_born(1, born);
        // Nothing created, nobody counted, not in the census.
        assert_eq!(balance(1), 0);
        assert_eq!(VerifiedMembers::<Test>::get(), 0);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 1);
        assert_eq!(Members::<Test>::get(cid(1)), None);
        assert_eq!(Capita::person_of(&cid(1)), None);
        assert!(Capita::has_person(&cid(1)));
        let state = Accounts::<Test>::get(cid(1)).unwrap();
        assert_eq!(state.held_until, Some(ts(7 * DAY)));
        assert_eq!(state.issuance.carried, cents(100));
        set_time(6 * DAY);
        assert_noop!(call(signed(1), Call::claim {}), Error::<Test>::OnHold);
        // Day 7: the first claim releases the gift and counts the member.
        set_time(7 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 100);
        assert_eq!(VerifiedMembers::<Test>::get(), 1);
        assert_eq!(ExpectedNewMembers::<Test>::get(), 0);
        assert_eq!(Members::<Test>::get(cid(1)), Some(born));
        assert!(Capita::person_of(&cid(1)).is_some());
        assert_eq!(Accounts::<Test>::get(cid(1)).unwrap().held_until, None);
        check();

        // Caught during the hold: closed, nothing ever created.
        open(2);
        let stated = Attestation {
            born: Some(born),
            ..attestation(2, 1)
        };
        assert_ok!(call(
            root(),
            Call::attest {
                account: acct(2),
                attestation: Some(stated),
            }
        ));
        assert_eq!(ExpectedNewMembers::<Test>::get(), 1);
        set_time(8 * DAY);
        assert_ok!(Capita::do_set_status(cid(2), AccountStatus::Closed));
        assert_eq!(ExpectedNewMembers::<Test>::get(), 0);
        assert_eq!(VerifiedMembers::<Test>::get(), 1);
        set_time(30 * DAY);
        assert_noop!(
            call(signed(2), Call::claim {}),
            Error::<Test>::AccountNotActive
        );
        assert_eq!(balance(2), 0);
        check();
    });
}

#[test]
fn the_watchers_learn_of_payouts_payments_and_accounts_that_are_gone() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        open(3);
        told();
        // A claim tells what it created for the account: the payout.
        set_time(HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(told(), [Told::PaidOut(cid(1), cents(60))]);
        // A payment tells who paid whom how much; a refused one nothing.
        assert_ok!(transfer(1, 2, 50));
        assert_eq!(told(), [Told::Paid(cid(1), cid(2), cents(50))]);
        assert!(transfer(1, 2, 5_000).is_err());
        assert_eq!(told(), []);
        // A payment to a moved account names the account it moved to.
        assert_ok!(Capita::do_move(cid(2), cid(3), &attestation(2, 1)));
        assert!(told().contains(&Told::Gone(cid(2))));
        assert_ok!(transfer(1, 2, 5));
        assert_eq!(told(), [Told::Paid(cid(1), cid(3), cents(5))]);
        // Closing ends the account.
        assert_ok!(call(signed(1), Call::close {}));
        assert_eq!(told(), [Told::Gone(cid(1))]);
        check();
    });
}

#[test]
fn held_capita_stay_in_the_account_but_its_key_cannot_spend_them() {
    new_test_ext(params()).execute_with(|| {
        member(1, 1);
        member(2, 1);
        open(3);
        set_time(HOUR);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!(balance(1), 60);
        // 50 held (reserved kudos, ADR 0048): 10 can leave, not 11.
        hold(cid(1), cents(50));
        assert_eq!(Capita::spendable(&cid(1)), cents(10));
        assert!(transfer(1, 2, 11).is_err());
        assert_ok!(transfer(1, 2, 10));
        assert_eq!(balance(1), 50);
        // The holder moves them: it lifts the hold, then pays.
        hold(cid(1), Amount::ZERO);
        assert_ok!(Capita::do_pay(cid(1), cid(2), cents(50)));
        assert_eq!((balance(1), balance(2)), (0, 60));
        // A hold follows a move to a new key and ends with the account.
        hold(cid(2), cents(60));
        assert_ok!(Capita::do_move(cid(2), cid(3), &attestation(2, 1)));
        assert_eq!(Capita::spendable(&cid(3)), Amount::ZERO);
        assert_ok!(call(signed(3), Call::close {}));
        assert!(HELD.with(|h| h.borrow().iter().all(|(a, _)| *a != cid(3))));
        check();
    });
}

/// One verification per year of life (ADR 0120), the order of owner O149:
/// e-mail nothing, selfie, document and bank account a year each.
fn params_years() -> capita_core::params::Params {
    let step = |kind, years| StepRule {
        kind,
        years,
        open: true,
    };
    let mut rules = params_schedule();
    rules.issuance.policy.payout = PayoutPolicy::AgeLadder;
    rules.issuance.dose.start = cents(100);
    rules.issuance.dose.max = cents(400);
    rules.issuance.dose.signals = false;
    rules.issuance.new_member_hold_days = 7;
    rules.issuance.years = YearsParams {
        on: true,
        steps: vec![
            step(StepKind::Email, 0),
            step(StepKind::Selfie, 1),
            step(StepKind::Document, 1),
            step(StepKind::BankCent, 1),
        ],
        full_from: StepKind::Document,
        back_pay_days: 0,
        next_year_days: 365,
    };
    rules
}

#[test]
fn steps_create_the_years_of_life_and_the_document_makes_them_sendable() {
    new_test_ext(params_years()).execute_with(|| {
        let free = |n: u8| Capita::free(&cid(n), Capita::now()).unwrap().cents();
        open(1);
        open(2);
        verify_born(2, Date::new(1960, 5, 17).unwrap());
        assert_ok!(Capita::do_prove(cid(1), StepKind::Email));
        assert_eq!(balance(1), 0);
        // The selfie: year 1, kept for the hold of a new member.
        assert_ok!(Capita::do_prove(cid(1), StepKind::Selfie));
        assert_eq!(balance(1), 0);
        // The same step a second time, for example from another device.
        assert_noop!(
            Capita::do_prove(cid(1), StepKind::Selfie),
            Error::<Test>::StepProven
        );
        assert_noop!(
            Capita::do_prove(cid(1), StepKind::AddressLetter),
            Error::<Test>::StepNotOpen
        );
        set_time(7 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!((balance(1), free(1)), (100, 0));
        assert_noop!(transfer(1, 2, 1), Error::<Test>::InsufficientFunds);
        check();
        // Who the person is: what is there is theirs. Years 2 and 3 wait
        // for the hold, which begins anew: only now can it show that the
        // person has another account.
        verify_born(1, Date::new(1990, 5, 17).unwrap());
        assert_eq!((balance(1), free(1)), (100, 100));
        assert_ok!(Capita::do_prove(cid(1), StepKind::BankCent));
        assert_eq!(balance(1), 100);
        set_time(14 * DAY);
        assert_ok!(call(signed(1), Call::claim {}));
        assert_eq!((balance(1), free(1)), (600, 600));
        assert_ok!(transfer(1, 2, 600));
        assert_noop!(
            Capita::do_prove(cid(1), StepKind::FaceCheck),
            Error::<Test>::StepNotOpen
        );
        check();
    });
}

#[test]
fn a_locked_account_proves_no_step() {
    new_test_ext(params_years()).execute_with(|| {
        assert_noop!(
            Capita::do_prove(cid(1), StepKind::Email),
            Error::<Test>::NoAccount
        );
        open(1);
        assert_ok!(Capita::do_set_status(cid(1), AccountStatus::Frozen));
        assert_noop!(
            Capita::do_prove(cid(1), StepKind::Selfie),
            Error::<Test>::AccountNotActive
        );
    });
}
