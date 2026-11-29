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
use capita_core::issuance::policy::{
    BackingPolicy, DistributionPolicy, PayoutPolicy, Policies, RecruitCommissionPolicy,
    ReleasePolicy,
};
use capita_core::issuance::schedule::{live_numbers, DayCounts};
use capita_core::params::{
    AgeGroup, AgeGroups, BackingParams, BaselineParams, CountryGni, GniParams, IssuanceParams,
    PayoutCeilingParams, RecruitCommissionParams, WelcomeParams, YearlyCap,
};
use capita_core::types::{Amount, CountryCode, Factor, WeightedYears};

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
        recruit_commission: RecruitCommissionParams {
            amount: capita(1),
            yearly_max_recruits: 18,
        },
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
        DistributionPolicy::MembersAndExpected | DistributionPolicy::DigiPot => years(2_160),
        DistributionPolicy::VerifiedOnly => years(1_800),
    }
}

fn expected_baseline(p: DistributionPolicy) -> Amount {
    match p {
        // 9 000 ÷ 2 160 = 4.1666… → 4.16
        DistributionPolicy::MembersAndExpected | DistributionPolicy::DigiPot => cents(416),
        // 9 000 ÷ 1 800
        DistributionPolicy::VerifiedOnly => capita(5),
    }
}

fn expected_digi_pot(p: DistributionPolicy) -> Amount {
    match p {
        DistributionPolicy::MembersAndExpected | DistributionPolicy::VerifiedOnly => Amount::ZERO,
        // Paid 1.00: reserve 2 160 × 2.00 = 4 320; above it 4 680; one month
        // of payouts 2 160 ÷ 12 = 180 → 180.
        DistributionPolicy::DigiPot => capita(180),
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
        let pot = imp.digi_pot_of_month(&r, room, weight, capita(1)).unwrap();
        assert_eq!(pot, expected_digi_pot(*p), "{}", p.name());
        assert!(pot <= room, "{}", p.name());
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

// ------------------------------------------------------------------ recruit

fn expected_commission(p: RecruitCommissionPolicy, paid: Amount, recruits: u16) -> Amount {
    match p {
        RecruitCommissionPolicy::Off => Amount::ZERO,
        RecruitCommissionPolicy::Flat if recruits < 18 => capita(1),
        RecruitCommissionPolicy::WeightedYear if recruits < 18 => paid,
        RecruitCommissionPolicy::Flat | RecruitCommissionPolicy::WeightedYear => Amount::ZERO,
    }
}

#[test]
fn every_recruit_commission_on_the_same_recruits() {
    for p in RecruitCommissionPolicy::ALL {
        let r = rules(Policies {
            recruit_commission: *p,
            ..Policies::default()
        });
        for paid in [Amount::ZERO, cents(37), capita(3)] {
            for recruits in [0, 1, 17, 18, 400] {
                assert_eq!(
                    r.recruit_commission(paid, recruits),
                    expected_commission(*p, paid, recruits),
                    "{} paid {paid:?} recruits {recruits}",
                    p.name()
                );
            }
        }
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
    // Every combination of the on-chain formulas: one day's baseline over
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
                        recruit_commission: RecruitCommissionPolicy::Off,
                    };
                    let r = rules(policy);
                    let n = live_numbers(&r, &day(), &[capita(3); 400], Some(capita(3))).unwrap();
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
