// Capita Money – capita-core
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Every named implementation of every open formula (ADR 0037) against the
//! same cases. The expectations are exhaustive `match`es: a new name does
//! not compile until it has its expected values here.

#![allow(
    missing_docs,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use capita_core::attributes::VerificationLevel;
use capita_core::issuance::dose::{signal, DoseStep, Signal, UseCounts, UseRecord};
use capita_core::issuance::policy::{
    BackingPolicy, DistributionPolicy, PayoutPolicy, Policies, ReleasePolicy,
};
use capita_core::issuance::schedule::{live_numbers, DayCounts};
use capita_core::issuance::years::YearsParams;
use capita_core::params::{
    AgeGroup, AgeGroups, BackingParams, BaselineParams, CountryGni, DoseParams, GniParams,
    IssuanceParams, PayoutCeilingParams, WelcomeParams, YearlyCap,
};
use capita_core::types::{Amount, Balance, CountryCode, Date, Factor, Share, WeightedYears};

fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}

fn capita(n: u64) -> Amount {
    Amount::from_capita(n).unwrap()
}

fn years(n: u64) -> WeightedYears {
    WeightedYears::from_years(n).unwrap()
}

/// The presets of `rules/alpha.toml`, with `policy`.
fn rules(policy: Policies) -> IssuanceParams {
    let group = |lid| AgeGroup {
        group_weight: Factor::ONE,
        age_lid: lid,
        yearly_cap: YearlyCap::Gni,
    };
    IssuanceParams {
        min_level: VerificationLevel(1),
        age_group: AgeGroups {
            working_from_age: 18,
            pension_from_age: 65,
            kids: group(None),
            working: group(Some(18)),
            pension: group(None),
        },
        gni: GniParams {
            default: capita(240),
            by_country: vec![CountryGni {
                country: CountryCode(*b"DE"),
                gni_per_person: capita(54_000),
                year: 2025,
            }],
        },
        baseline: BaselineParams {
            step: cents(1),
            backing_target: Factor::ONE,
        },
        payout_ceiling: PayoutCeilingParams {
            start: capita(1),
            max: capita(4),
            hold_days: 400,
        },
        welcome: WelcomeParams { seed: capita(1) },
        policy,
        backing: BackingParams {
            money_target_months: 2,
        },
        new_member_hold_days: 0,
        dose: DoseParams {
            start: capita(1),
            rise: capita(1),
            max: capita(4),
            step_month: 1,
            step_day: 1,
            window_days: 365,
            min_active_members: 1_000,
            unspent_hold_above: Share::from_ppm(500_000).unwrap(),
            empty_rise_above: Share::from_ppm(333_333).unwrap(),
            empty_below: Share::from_ppm(100_000).unwrap(),
            working_age_lid: false,
            elderly_factor: Factor::ONE,
            signals: true,
        },
        years: YearsParams::off(),
        unproven_age: IssuanceParams::off().unproven_age,
    }
}

/// The same day for every implementation: 100 verified members of working
/// age (weight 18 each, 1 800), 20 expected new members, revenue 12 000 of
/// the last 365 days, 3 000 Capita in circulation.
fn day() -> DayCounts {
    DayCounts {
        verified_members: 100,
        expected_new_members: 20,
        weight_of_verified_members: years(1_800),
        market_revenue_last_365_days: capita(12_000),
        capita_in_circulation: capita(3_000),
        dose_step: None,
    }
}

// ------------------------------------------------------------------ backing

fn expected_room(p: BackingPolicy) -> Amount {
    match p {
        // 12 000 − 3 000
        BackingPolicy::UncoveredRoom => capita(9_000),
        // 12 000, circulation not subtracted
        BackingPolicy::FullRevenue => capita(12_000),
        // 2 months of 1 000 − 3 000 → nothing
        BackingPolicy::MoneyTarget => Amount::ZERO,
    }
}

#[test]
fn every_backing_measure_on_the_same_day() {
    for p in BackingPolicy::ALL {
        let r = rules(Policies {
            backing: *p,
            ..Policies::default()
        });
        let imp = p.implementation();
        let d = day();
        let room = imp
            .uncovered_room(&r, d.market_revenue_last_365_days, d.capita_in_circulation)
            .unwrap();
        assert_eq!(room, expected_room(*p), "{}", p.name());
        // Never more room than a year of revenue.
        assert!(room <= d.market_revenue_last_365_days, "{}", p.name());
        // No revenue, no room.
        let none = imp
            .uncovered_room(&r, Amount::ZERO, d.capita_in_circulation)
            .unwrap();
        assert_eq!(none, Amount::ZERO, "{}", p.name());
    }
}

#[test]
fn a_money_target_of_twelve_months_is_the_uncovered_room() {
    let mut r = rules(Policies {
        backing: BackingPolicy::MoneyTarget,
        ..Policies::default()
    });
    r.backing.money_target_months = 12;
    let d = day();
    let target = BackingPolicy::MoneyTarget
        .implementation()
        .uncovered_room(&r, d.market_revenue_last_365_days, d.capita_in_circulation)
        .unwrap();
    let room = BackingPolicy::UncoveredRoom
        .implementation()
        .uncovered_room(&r, d.market_revenue_last_365_days, d.capita_in_circulation)
        .unwrap();
    assert_eq!(target, room);
}

// ------------------------------------------------------------- distribution

fn expected_weight(p: DistributionPolicy) -> WeightedYears {
    match p {
        // 1 800 + 20 × 18
        DistributionPolicy::MembersAndExpected => years(2_160),
        DistributionPolicy::VerifiedOnly => years(1_800),
    }
}

fn expected_baseline(p: DistributionPolicy) -> Amount {
    match p {
        // 9 000 ÷ 2 160 = 4.1666… → 4.16
        DistributionPolicy::MembersAndExpected => cents(416),
        // 9 000 ÷ 1 800
        DistributionPolicy::VerifiedOnly => capita(5),
    }
}

#[test]
fn every_distribution_on_the_same_day() {
    for p in DistributionPolicy::ALL {
        let r = rules(Policies {
            distribution: *p,
            ..Policies::default()
        });
        let imp = p.implementation();
        let room = capita(9_000);
        let weight = imp.total_age_weight(&day()).unwrap();
        assert_eq!(weight, expected_weight(*p), "{}", p.name());
        let baseline = imp.distribution_baseline(&r, room, weight).unwrap();
        assert_eq!(baseline, expected_baseline(*p), "{}", p.name());
        // Shared out in full, the baseline never needs more than the room.
        let spent = u128::from(baseline.cents()) * u128::from(weight.millionths())
            / u128::from(WeightedYears::SCALE);
        assert!(spent <= u128::from(room.cents()), "{}", p.name());
        // Nobody to share with: nothing.
        let empty = imp
            .distribution_baseline(&r, room, WeightedYears::ZERO)
            .unwrap();
        assert_eq!(empty, Amount::ZERO, "{}", p.name());
    }
}

// ------------------------------------------------------------------ release

/// `(lowest baseline of the hold days, ceiling the day before)` → ceiling.
fn expected_ceiling(p: ReleasePolicy, lowest: Amount, before: Option<Amount>) -> Amount {
    match p {
        ReleasePolicy::LowestOfHoldDays => lowest.clamp(capita(1), capita(4)),
        ReleasePolicy::StraightBaseline => capita(4),
        ReleasePolicy::NeverFalling => {
            let today = lowest.clamp(capita(1), capita(4));
            before.map_or(today, |b| b.max(today)).min(capita(4))
        }
    }
}

#[test]
fn every_release_rate_on_the_same_days() {
    let cases = [
        (Amount::ZERO, None),
        (cents(150), None),
        (cents(150), Some(cents(250))),
        (capita(9), Some(capita(2))),
        (cents(40), Some(capita(4))),
    ];
    for p in ReleasePolicy::ALL {
        let r = rules(Policies {
            release: *p,
            ..Policies::default()
        });
        for (lowest, before) in cases {
            let ceiling = p.implementation().payout_ceiling(&r, lowest, before);
            assert_eq!(
                ceiling,
                expected_ceiling(*p, lowest, before),
                "{} {lowest:?} {before:?}",
                p.name()
            );
            assert!(ceiling <= r.payout_ceiling.max, "{}", p.name());
        }
    }
}

#[test]
fn a_drought_pays_the_baseline_whatever_the_release_rate() {
    for p in ReleasePolicy::ALL {
        let r = rules(Policies {
            release: *p,
            ..Policies::default()
        });
        // A drought day after a ceiling of 2.00: room for 0.40 only.
        let d = DayCounts {
            verified_members: 100,
            expected_new_members: 0,
            weight_of_verified_members: years(1_800),
            market_revenue_last_365_days: capita(3_720),
            capita_in_circulation: capita(3_000),
            dose_step: None,
        };
        let earlier = vec![capita(2); 500];
        let n = live_numbers(&r, &d, &earlier, Some(capita(2))).unwrap();
        assert_eq!(n.distribution_baseline, cents(40), "{}", p.name());
        assert_eq!(n.paid_per_weighted_year(), cents(40), "{}", p.name());
    }
}

// ------------------------------------------------------------------- payout

/// `(age, residence, paid per weighted year)` → birthday payout.
fn expected_birthday(p: PayoutPolicy, age: u16, de: bool, paid: Amount) -> Amount {
    let weight = match p {
        PayoutPolicy::AgeWeight => match age {
            18..=64 => 18,
            _ => u64::from(age),
        },
        PayoutPolicy::FlatPerPerson => 1,
        // The full age: the working-age lid is off.
        PayoutPolicy::AgeLadder => u64::from(age),
    };
    let cap = if de { capita(54_000) } else { capita(240) };
    cents(paid.cents() * weight).min(cap)
}

#[test]
fn every_payout_amount_on_the_same_people() {
    let people = [
        (0, false),
        (7, false),
        (17, true),
        (18, true),
        (40, false),
        (64, true),
        (65, false),
        (90, true),
    ];
    for p in PayoutPolicy::ALL {
        let r = rules(Policies {
            payout: *p,
            ..Policies::default()
        });
        for paid in [Amount::ZERO, cents(37), capita(1), capita(4)] {
            for (age, de) in people {
                let residence = de.then_some(CountryCode(*b"DE"));
                let pay = r.birthday_payout(age, residence, paid).unwrap();
                assert_eq!(
                    pay,
                    expected_birthday(*p, age, de, paid),
                    "{} age {age} paid {paid:?}",
                    p.name()
                );
            }
            // The welcome gift: the seed, or more when a weighted year pays more.
            assert_eq!(r.welcome_gift(paid), paid.max(capita(1)), "{}", p.name());
        }
        // The cap holds at any level: 90 × 4.00 = 360 > 240.
        assert!(r.birthday_payout(90, None, capita(4)).unwrap() <= capita(240));
    }
}

// --------------------------------------------------------------- whole days

#[test]
fn the_default_formulas_are_the_payout_schedule_of_adr_0036() {
    // Same day through `live_numbers`: the values ADR 0036 fixed.
    let r = rules(Policies::default());
    let n = live_numbers(&r, &day(), &[], None).unwrap();
    assert_eq!(n.uncovered_room, capita(9_000));
    assert_eq!(n.total_age_weight, years(2_160));
    assert_eq!(n.distribution_baseline, cents(416));
    // A young record (fewer than 400 days): the lowest ceiling.
    assert_eq!(n.payout_ceiling, capita(1));
    assert_eq!(n.paid_per_weighted_year(), capita(1));
}

#[test]
fn no_combination_pays_more_than_the_room_on_one_day() {
    // Every combination of the formulas: one day's baseline over
    // the total weight never exceeds the room of that day.
    for payout in PayoutPolicy::ALL {
        for backing in BackingPolicy::ALL {
            for distribution in DistributionPolicy::ALL {
                for release in ReleasePolicy::ALL {
                    let policy = Policies {
                        payout: *payout,
                        backing: *backing,
                        distribution: *distribution,
                        release: *release,
                    };
                    let r = rules(policy);
                    let n = live_numbers(&r, &day(), &[capita(3); 400], Some(capita(3))).unwrap();
                    if r.follows_ladder() {
                        // The ladder pays its step whatever the room is.
                        assert_eq!(n.paid_per_weighted_year(), capita(1));
                        continue;
                    }
                    let spent = u128::from(n.paid_per_weighted_year().cents())
                        * u128::from(n.total_age_weight.millionths())
                        / u128::from(WeightedYears::SCALE);
                    assert!(spent <= u128::from(n.uncovered_room.cents()), "{policy:?}");
                    assert!(n.paid_per_weighted_year() <= n.distribution_baseline);
                }
            }
        }
    }
}

// ----------------------------------------------------------- the age ladder

fn ladder() -> IssuanceParams {
    rules(Policies {
        payout: PayoutPolicy::AgeLadder,
        ..Policies::default()
    })
}

fn balance(cents: i64) -> Balance {
    Balance::from_cents(cents)
}

/// 1 200 members who got 100 each.
fn used(unspent_percent: u64, buyers: u32, empty: u32) -> UseCounts {
    UseCounts {
        members: 1_200,
        paid: capita(120_000),
        unspent: capita(1_200 * unspent_percent),
        buyers,
        empty,
    }
}

#[test]
fn the_ladder_pays_its_step_without_any_sale() {
    let r = ladder();
    let mut d = day();
    d.market_revenue_last_365_days = Amount::ZERO;
    // The first day: the start.
    let n = live_numbers(&r, &d, &[], None).unwrap();
    assert_eq!(n.uncovered_room, Amount::ZERO);
    assert_eq!(n.paid_per_weighted_year(), capita(1));
    assert_eq!(
        r.birthday_payout(40, None, n.paid_per_weighted_year())
            .unwrap(),
        capita(40)
    );
    d.dose_step = Some(capita(3));
    let n = live_numbers(&r, &d, &[], None).unwrap();
    assert_eq!(n.paid_per_weighted_year(), capita(3));
    // Another formula does not see the step.
    let old = rules(Policies::default());
    let n = live_numbers(&old, &d, &[], None).unwrap();
    assert_eq!(n.dose_step, None);
    assert_eq!(n.paid_per_weighted_year(), Amount::ZERO);
}

#[test]
fn lid_and_elderly_factor_are_switches_of_the_ladder() {
    let mut r = ladder();
    let weight = |r: &IssuanceParams, age| r.weight_of_age(age).unwrap();
    for age in [0, 17, 40, 64, 65, 90] {
        assert_eq!(weight(&r, age), years(u64::from(age)));
    }
    r.dose.working_age_lid = true;
    assert_eq!(weight(&r, 40), years(18));
    assert_eq!(weight(&r, 65), years(65));
    r.dose.elderly_factor = Factor::from_ppm(1_500_000);
    assert_eq!(weight(&r, 64), years(18));
    assert_eq!(weight(&r, 80), years(120));
}

#[test]
fn the_two_signals() {
    let r = ladder().dose;
    // Too many: more than half unused. Exactly half is not more.
    assert_eq!(signal(&r, &used(51, 900, 0)), Signal::Unused);
    assert_eq!(signal(&r, &used(50, 900, 0)), Signal::Quiet);
    // Too few: more than a third of the buyers ran empty.
    assert_eq!(signal(&r, &used(20, 900, 301)), Signal::Empty);
    assert_eq!(signal(&r, &used(20, 900, 299)), Signal::Quiet);
    // Both: hold.
    assert_eq!(signal(&r, &used(51, 900, 900)), Signal::Unused);
    // Too few people say nothing.
    let few = UseCounts {
        members: 999,
        ..used(20, 900, 900)
    };
    assert_eq!(signal(&r, &few), Signal::TooFewMembers);
    // Nobody at all, and no such limit: quiet, no division by zero.
    let mut open = r;
    open.min_active_members = 0;
    assert_eq!(signal(&open, &UseCounts::default()), Signal::Quiet);
}

#[test]
fn the_step_rises_once_a_year_up_to_the_highest_and_never_falls() {
    let mut r = ladder().dose;
    let new_year = |year| {
        let date = Date::new(year, 1, 1).unwrap();
        (date, date.day_number().unwrap())
    };
    // In force since 2 July 2027: on 1 January 2028 half a window only.
    let first = Date::new(2027, 7, 2).unwrap().day_number().unwrap();
    let mut step = DoseStep::first(&r, first);
    let (date, day) = new_year(2028);
    assert!(!step.is_due(&r, date, day));
    // Then every 1 January, and on no other day.
    let mut amounts = Vec::new();
    for year in 2029..=2033 {
        let (date, day) = new_year(year);
        assert!(step.is_due(&r, date, day), "{year}");
        assert!(!step.is_due(&r, date.next().unwrap(), day + 1));
        step = step.after(&r, Signal::Empty, day).unwrap();
        amounts.push(step.amount.cents());
    }
    assert_eq!(amounts, [200, 300, 400, 400, 400]);
    let (_, day) = new_year(2034);
    for s in [Signal::Unused, Signal::Quiet, Signal::TooFewMembers] {
        assert_eq!(step.after(&r, s, day).unwrap(), step);
    }
    // A lower maximum in later rules takes nothing away.
    r.max = capita(2);
    assert_eq!(step.after(&r, Signal::Empty, day).unwrap(), step);
}

#[test]
fn a_member_is_counted_by_what_is_left_of_the_last_payout() {
    let r = ladder().dose;
    // The welcome gift opens the record and counts nothing.
    let record = UseRecord::first(10);
    assert_eq!(record.counted, UseCounts::default());
    let record = record.moved(&r, balance(0), true).unwrap();
    assert_eq!(record.counted, UseCounts::default());
    // 40 paid, 41 in the wallet: at most the payout is unspent. Who paid
    // somebody before is a buyer.
    let record = record.paid(&r, 400, capita(40), balance(4_100)).unwrap();
    assert_eq!(record.day, 400);
    let full = UseCounts {
        members: 1,
        paid: capita(40),
        unspent: capita(40),
        buyers: 1,
        empty: 0,
    };
    assert_eq!(record.counted, full);
    // Exactly a tenth left is not empty, a cent less is.
    let at = |left| record.moved(&r, balance(left), true).unwrap().counted;
    assert_eq!((at(400).empty, at(400).unspent), (0, capita(4)));
    assert_eq!((at(399).empty, at(399).unspent), (1, cents(399)));
    // Below zero is empty too.
    assert_eq!((at(-5).empty, at(-5).unspent), (1, Amount::ZERO));
    // Two payouts without paying anybody: no buyer, however little is left.
    let quiet = record.paid(&r, 765, capita(41), balance(0)).unwrap();
    assert_eq!((quiet.counted.buyers, quiet.counted.empty), (0, 0));
    // Counts add up and come apart again.
    let sum = full.plus(at(399)).unwrap();
    assert_eq!(sum.minus(full).unwrap(), at(399));
    assert!(full.minus(sum).is_err());
}

#[test]
fn the_dials_of_the_ladder_are_checked() {
    let good = ladder();
    good.validate().unwrap();
    let bad = |change: &dyn Fn(&mut IssuanceParams)| {
        let mut r = good.clone();
        change(&mut r);
        assert!(r.validate().is_err());
    };
    bad(&|r| r.dose.start = capita(5));
    bad(&|r| (r.dose.step_month, r.dose.step_day) = (2, 29));
    bad(&|r| r.dose.window_days = 0);
    bad(&|r| r.dose.window_days = 366);
}
