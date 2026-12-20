// Capita Money – capita-rules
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

//! Every rule set of the repository runs through the core: whatever the
//! numbers of a rules file are, the rules hold. No number is expected here,
//! so a change of rules never breaks these tests – only rules that do not
//! work do.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use capita_core::attributes::{Attestation, VerificationLevel};
use capita_core::issuance::plan_claim;
use capita_core::issuance::schedule::{birthday_payout, welcome_gift};
use capita_core::lifecycle::{plan_attest, plan_open, plan_set_tier};
use capita_core::params::Params;
use capita_core::plan::Plan;
use capita_core::ports::{FlatPayout, LedgerOp, NoGate};
use capita_core::types::{AccountId, Amount, Date, Duration, PersonId, Timestamp};

const T0: u64 = 1_800_000_000;

/// A host whose live numbers pay 1.00 per weighted year of age every day.
const PAID: Amount = Amount::from_cents(100);
const DAYS: FlatPayout = FlatPayout(PAID);

fn sets() -> Vec<(&'static str, Params)> {
    capita_rules::SETS
        .iter()
        .map(|name| {
            (
                *name,
                capita_rules::params_of(name).expect("checked by the build"),
            )
        })
        .collect()
}

fn minted(plan: &Plan) -> u64 {
    plan.ops
        .iter()
        .map(|op| match op {
            LedgerOp::Mint { amount, .. } => amount.cents(),
            _ => 0,
        })
        .sum()
}

#[test]
fn the_sets_are_those_of_the_rules_folder() {
    assert_eq!(capita_rules::SETS, ["alpha", "dev-fast"]);
    assert_eq!(capita_rules::alpha::NAME, "alpha");
    assert_eq!(capita_rules::dev_fast::NAME, "dev-fast");
    assert!(capita_rules::params_of("no such set").is_none());
    assert_eq!(
        capita_rules::alpha::params(),
        capita_rules::params_of("alpha")
    );
}

#[test]
fn every_set_passes_the_validation_of_the_core() {
    for (name, params) in sets() {
        params.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(params.valid_from, Timestamp::from_secs(0), "{name}");
    }
    assert!(!capita_rules::alpha::MEMBERSHIP_PERIOD.is_zero());
    assert!(!capita_rules::dev_fast::MEMBERSHIP_PERIOD.is_zero());
}

/// A person opens an account, is verified at the highest level of the
/// ladder, moves up step by step and claims after each cap period.
#[test]
fn a_person_goes_from_opening_to_claims_under_every_set() {
    for (name, params) in sets() {
        let list = [params.clone()];
        let t0 = Timestamp::from_secs(T0);
        let opened = plan_open(AccountId([1; 32]), &params, t0).unwrap();
        // nothing exists before the first verification
        assert_eq!(minted(&opened), 0, "{name}");

        let top = params.ladder.iter().map(|s| s.min_level).max().unwrap();
        let attestation = Attestation {
            replaces: None,
            person: PersonId([1; 32]),
            level: top,
            residence: None,
            born: None,
            attributes: vec![],
            issued_at: t0,
            expires_at: None,
        };
        let mut state = plan_attest(&opened.state, &list, &DAYS, Some(&attestation), None, t0)
            .unwrap()
            .state;

        let period = params.caps.period;
        let mut now = t0;
        for step in &params.ladder {
            state = plan_set_tier(&state, &list, &DAYS, &NoGate, step.id, now)
                .unwrap_or_else(|e| panic!("{name}, step {}: {e}", step.id.0))
                .state;
            now = now.checked_add(period).unwrap();
            let claim = plan_claim(&state, &list, &DAYS, now).unwrap();
            let issued = minted(&claim);
            // never more than the rate of the step over the time that
            // counts, and never more than the cap of the period
            // A window of zero is none: the whole period counts.
            let counted = match params.claim_window.secs() {
                0 => period,
                window => Duration::from_secs(period.secs().min(window)),
            };
            let at_most = step.rate.accrued(counted).unwrap().cents();
            assert!(
                issued <= at_most,
                "{name}, step {}: {issued} > {at_most}",
                step.id.0
            );
            assert!(issued <= params.caps.global_cap.cents(), "{name}");
            // a rate of nothing issues nothing; a rate of something that
            // amounts to a cent or more within the time issues something
            assert_eq!(issued == 0, at_most == 0, "{name}, step {}", step.id.0);
            // claiming again at the same moment gives nothing
            let again = plan_claim(&claim.state, &list, &DAYS, now).unwrap();
            assert_eq!(minted(&again), 0, "{name}");
            state = claim.state;
        }
    }
}

/// The payout schedule follows the file under every set: the first
/// verification pays the welcome gift, once; the next birthday pays the
/// day's amount times the age weight (at most the yearly cap) on top of
/// what the ladder gives.
#[test]
fn a_person_with_a_date_of_birth_gets_the_payout_schedule_under_every_set() {
    for (name, params) in sets() {
        let list = [params.clone()];
        let t0 = Timestamp::from_secs(T0);
        let today = Date::of(t0).unwrap();
        // Born 36 years and a day before the birthday that comes next.
        let born = Date::new(today.year() - 37, 5, 17).unwrap();
        let age = born.age_on(today);
        let opened = plan_open(AccountId([1; 32]), &params, t0).unwrap();
        let attestation = |born| Attestation {
            replaces: None,
            person: PersonId([1; 32]),
            level: params.issuance.min_level,
            residence: None,
            born,
            attributes: vec![],
            issued_at: t0,
            expires_at: None,
        };

        // without a date of birth: no member, no gift
        let undated = plan_attest(
            &opened.state,
            &list,
            &DAYS,
            Some(&attestation(None)),
            None,
            t0,
        );
        let undated = plan_claim(&undated.unwrap().state, &list, &DAYS, t0).unwrap();
        assert_eq!(minted(&undated), 0, "{name}");

        let verified = plan_attest(
            &opened.state,
            &list,
            &DAYS,
            Some(&attestation(Some(born))),
            None,
            t0,
        );
        // the gift comes with the first claim after the new-member hold
        // (ADR 0044); during it nothing is created
        let verified = verified.unwrap().state;
        let hold = u64::from(params.issuance.new_member_hold_days) * 86_400;
        let released = Timestamp::from_secs(T0 + hold);
        if hold > 0 {
            assert!(plan_claim(&verified, &list, &DAYS, t0).is_err(), "{name}");
        }
        let first = plan_claim(&verified, &list, &DAYS, released).unwrap();
        assert_eq!(
            minted(&first),
            welcome_gift(&params.issuance.welcome, PAID).cents(),
            "{name}"
        );
        // a second statement pays no second time
        let again = plan_attest(
            &first.state,
            &list,
            &DAYS,
            Some(&attestation(Some(born))),
            None,
            released,
        );
        let again = plan_claim(&again.unwrap().state, &list, &DAYS, released).unwrap();
        assert_eq!(minted(&again), 0, "{name}");

        // the birthday: the amount by age, plus at most what the ladder
        // gives within the claim window
        let birthday = born.birthday(age + 1).and_then(Date::start).unwrap();
        let eve = plan_claim(
            &first.state,
            &list,
            &DAYS,
            birthday.checked_sub(Duration::DAY).unwrap(),
        );
        let day = plan_claim(&eve.unwrap().state, &list, &DAYS, birthday).unwrap();
        let by_age = birthday_payout(&params.issuance, age + 1, None, PAID)
            .unwrap()
            .cents();
        assert!(by_age > 0, "{name}");
        let by_rate = params
            .ladder
            .iter()
            .map(|s| s.rate.accrued(Duration::DAY).unwrap().cents())
            .max()
            .unwrap();
        let issued = minted(&day);
        assert!(
            (by_age..=by_age + by_rate).contains(&issued),
            "{name}: {issued} for {by_age} by the schedule"
        );
    }
}

/// Without a verification an account stands on the first step, whatever
/// that step issues, and cannot move up.
#[test]
fn an_unverified_account_stays_on_the_first_step_under_every_set() {
    for (name, params) in sets() {
        let list = [params.clone()];
        let t0 = Timestamp::from_secs(T0);
        let state = plan_open(AccountId([2; 32]), &params, t0).unwrap().state;
        let first = params.ladder.first().unwrap();
        assert_eq!(state.tier, first.id, "{name}");
        assert_eq!(first.min_level, VerificationLevel(0), "{name}");
        for step in params
            .ladder
            .iter()
            .filter(|s| s.min_level > VerificationLevel(0))
        {
            assert!(
                plan_set_tier(&state, &list, &DAYS, &NoGate, step.id, t0).is_err(),
                "{name}: step {} without verification",
                step.id.0
            );
        }
    }
}
