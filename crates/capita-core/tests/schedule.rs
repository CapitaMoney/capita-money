// Capita Money – capita-core
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The payout schedule (rule 4 v0.41, ADR 0036): the live numbers and what
//! a person receives – with the examples of the spec
//! (`P04.2_money-rules/payout-variables.md`, C32, C33): 35 members, the
//! seed covered by sales, the 400-day hold against one big sale, the
//! drought.
//!
//! The numbers here are the presets of the rules file, written out on
//! purpose: a change of the rules file must not break these tests.

#![allow(
    missing_docs,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation
)]

use capita_core::attributes::VerificationLevel;
use capita_core::issuance::policy::Policies;
use capita_core::issuance::schedule::{
    age_group, age_weight, birthday_payout, distribution_baseline, live_numbers, lowest_baseline,
    paid_per_weighted_year, payout_ceiling, total_age_weight, uncovered_room, welcome_gift,
    yearly_cap, BaselineChange, DayCounts, LiveNumbers, REVENUE_DAYS,
};
use capita_core::issuance::years::YearsParams;
use capita_core::params::{
    AgeGroup, AgeGroups, BackingParams, BaselineParams, CountryGni, DoseParams, GniParams,
    IssuanceParams, PayoutCeilingParams, WelcomeParams, YearlyCap,
};
use capita_core::types::{Amount, CountryCode, Factor, Share, WeightedYears};
use proptest::prelude::*;

fn cents(n: u64) -> Amount {
    Amount::from_cents(n)
}

fn capita(n: u64) -> Amount {
    Amount::from_capita(n).unwrap()
}

fn years(n: u64) -> WeightedYears {
    WeightedYears::from_years(n).unwrap()
}

/// The presets of `rules/alpha.toml` (rule 4 v0.41).
fn alpha() -> IssuanceParams {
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
            by_country: vec![
                CountryGni {
                    country: CountryCode(*b"BI"),
                    gni_per_person: capita(240),
                    year: 2025,
                },
                CountryGni {
                    country: CountryCode(*b"DE"),
                    gni_per_person: capita(54_000),
                    year: 2025,
                },
            ],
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
        policy: Policies::default(),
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

// ------------------------------------------------------------ the words

#[test]
fn the_presets_are_valid() {
    alpha().validate().unwrap();
}

#[test]
fn age_groups_meet_without_gap_or_overlap() {
    let groups = alpha().age_group;
    let is = |age, group: &AgeGroup| core::ptr::eq(age_group(&groups, age), group);
    for age in 0..18 {
        assert!(is(age, &groups.kids), "{age}");
    }
    for age in 18..65 {
        assert!(is(age, &groups.working), "{age}");
    }
    for age in 65..130 {
        assert!(is(age, &groups.pension), "{age}");
    }
}

#[test]
fn kids_count_their_age_working_age_at_most_18_pension_its_age() {
    let groups = alpha().age_group;
    let w = |age| age_weight(&groups, age).unwrap();
    assert_eq!(w(0), years(0));
    assert_eq!(w(10), years(10));
    assert_eq!(w(17), years(17));
    assert_eq!(w(18), years(18));
    assert_eq!(w(30), years(18));
    assert_eq!(w(64), years(18));
    // "old ones get more already due to their age" (owner O34).
    assert_eq!(w(65), years(65));
    assert_eq!(w(70), years(70));
}

#[test]
fn a_group_weight_multiplies_the_counted_years() {
    let mut groups = alpha().age_group;
    groups.pension.group_weight = Factor::from_ppm(2_000_000);
    groups.kids.group_weight = Factor::from_ppm(500_000);
    assert_eq!(age_weight(&groups, 70).unwrap(), years(140));
    assert_eq!(
        age_weight(&groups, 9).unwrap(),
        WeightedYears::from_millionths(4_500_000)
    );
    // A lid on the working age that a government lowers.
    groups.working.age_lid = Some(10);
    assert_eq!(age_weight(&groups, 40).unwrap(), years(10));
}

#[test]
fn expected_new_members_count_at_the_average_weight() {
    // 35 members of working age (630) and 5 accounts waiting for their
    // verification: 5 × 18 more.
    assert_eq!(total_age_weight(years(630), 35, 5).unwrap(), years(720));
    // No member yet: no average, nothing to add.
    assert_eq!(total_age_weight(years(0), 0, 50).unwrap(), years(0));
}

// ----------------------------------------------- the room and the baseline

#[test]
fn the_seed_is_covered_by_sales_before_any_new_capita_come() {
    // C33: 35 members × 1 seed = 35 in circulation.
    let rules = alpha().baseline;
    let room = |revenue| uncovered_room(&rules, capita(revenue), capita(35)).unwrap();
    // Revenue 20: covered 57 %, no room, nothing new.
    assert_eq!(room(20), Amount::ZERO);
    // Revenue 35: the seed is covered in full – still nothing new.
    assert_eq!(room(35), Amount::ZERO);
    // Revenue 665: room 630.
    assert_eq!(room(665), capita(630));
}

#[test]
fn thirty_five_members_of_working_age_get_18_a_year_at_baseline_one() {
    // C32: 35 members, all 18–64 → weight 18 each, total 630. The baseline
    // reaches 1.00 when the room is 630 → everyone 18 a year.
    let rules = alpha();
    let total = total_age_weight(years(35 * 18), 35, 0).unwrap();
    assert_eq!(total, years(630));
    let base = |room| distribution_baseline(&rules.baseline, room, total).unwrap();
    assert_eq!(base(capita(630)), capita(1));
    // One cent short: 0.99 – the baseline counts in whole cents, down.
    assert_eq!(base(cents(62_999)), cents(99));
    assert_eq!(base(capita(1_260)), capita(2));
    let paid = paid_per_weighted_year(base(capita(630)), capita(1));
    assert_eq!(birthday_payout(&rules, 30, None, paid).unwrap(), capita(18));
    assert_eq!(birthday_payout(&rules, 10, None, paid).unwrap(), capita(10));
    assert_eq!(birthday_payout(&rules, 70, None, paid).unwrap(), capita(70));
}

#[test]
fn the_baseline_moves_in_its_steps_rounded_down() {
    let mut rules = alpha().baseline;
    rules.step = cents(5);
    // 777.49 over 630 = 1.234… → 1.20 in steps of 0.05.
    assert_eq!(
        distribution_baseline(&rules, cents(77_749), years(630)).unwrap(),
        cents(120)
    );
    // Nobody counted: zero, not a division by zero.
    assert_eq!(
        distribution_baseline(&rules, capita(100), WeightedYears::ZERO).unwrap(),
        Amount::ZERO
    );
}

#[test]
fn a_lower_backing_target_makes_more_room() {
    let mut rules = alpha().baseline;
    // 50 %: every Capita covered by half a year of sales.
    rules.backing_target = Factor::from_ppm(500_000);
    assert_eq!(
        uncovered_room(&rules, capita(500), capita(600)).unwrap(),
        capita(400)
    );
    // 200 %: two years of sales per Capita (the O15 indicator).
    rules.backing_target = Factor::from_ppm(2_000_000);
    assert_eq!(
        uncovered_room(&rules, capita(500), capita(200)).unwrap(),
        capita(50)
    );
}

// ----------------------------------------------------------- the ceiling

#[test]
fn the_ceiling_is_the_lowest_baseline_of_the_last_400_days() {
    let rules = alpha().payout_ceiling;
    // A young record: the days before it count as 0 → the lowest ceiling.
    let young = vec![capita(3); 399];
    assert_eq!(lowest_baseline(&young, 400), Amount::ZERO);
    assert_eq!(payout_ceiling(&rules, Amount::ZERO), capita(1));
    // 400 days at 1.50 or more: the ceiling rises to 1.50.
    let mut held = vec![Amount::ZERO; 100];
    held.extend(vec![cents(150); 200]);
    held.extend(vec![cents(170); 200]);
    assert_eq!(lowest_baseline(&held, 400), cents(150));
    assert_eq!(payout_ceiling(&rules, cents(150)), cents(150));
    // Never above 4.00.
    assert_eq!(payout_ceiling(&rules, capita(9)), capita(4));
}

#[test]
fn below_the_ceiling_the_baseline_is_paid_above_it_the_rest_stays_unissued() {
    // Drought: the baseline is paid, possibly 0.
    assert_eq!(paid_per_weighted_year(cents(40), capita(1)), cents(40));
    assert_eq!(
        paid_per_weighted_year(Amount::ZERO, capita(1)),
        Amount::ZERO
    );
    // Above the ceiling: the ceiling (the rest is the reserve).
    assert_eq!(paid_per_weighted_year(cents(230), capita(1)), capita(1));
}

/// A host in miniature: closes one day after the other with
/// [`live_numbers`] and keeps the record of baselines.
struct Days {
    rules: IssuanceParams,
    baselines: Vec<Amount>,
    ceiling: Option<Amount>,
}

impl Days {
    fn new(rules: IssuanceParams) -> Self {
        Self {
            rules,
            baselines: Vec::new(),
            ceiling: None,
        }
    }

    fn close(&mut self, counts: &DayCounts) -> LiveNumbers {
        let numbers = live_numbers(&self.rules, counts, &self.baselines, self.ceiling).unwrap();
        self.baselines.push(numbers.distribution_baseline);
        self.ceiling = Some(numbers.payout_ceiling);
        numbers
    }
}

fn members(n: u64, room: Amount) -> DayCounts {
    DayCounts {
        verified_members: n,
        expected_new_members: 0,
        weight_of_verified_members: years(n * 18),
        market_revenue_last_365_days: room,
        capita_in_circulation: Amount::ZERO,
        dose_step: None,
    }
}

#[test]
fn the_ceiling_rises_only_after_400_days_and_falls_after_a_drought() {
    let mut days = Days::new(alpha());
    // 35 members, room for 1.50 per weighted year (945), every day.
    for day in 1..=400 {
        let numbers = days.close(&members(35, capita(945)));
        assert_eq!(numbers.distribution_baseline, cents(150));
        let expected = if day < 400 { capita(1) } else { cents(150) };
        assert_eq!(numbers.payout_ceiling, expected, "day {day}");
    }
    // One dry day: 0.50. Everyone gets the baseline, the ceiling falls
    // back to its start …
    let dry = days.close(&members(35, capita(315)));
    assert_eq!(dry.distribution_baseline, cents(50));
    assert_eq!(dry.payout_ceiling, capita(1));
    assert_eq!(dry.paid_per_weighted_year(), cents(50));
    assert_eq!(
        dry.distribution_baseline_change,
        BaselineChange::Fall(capita(1))
    );
    // … and must be earned again: 399 days at 1.50 are not enough.
    for _ in 1..=399 {
        let numbers = days.close(&members(35, capita(945)));
        assert_eq!(numbers.payout_ceiling, capita(1));
        assert_eq!(numbers.paid_per_weighted_year(), capita(1));
    }
    let numbers = days.close(&members(35, capita(945)));
    assert_eq!(numbers.payout_ceiling, cents(150));
}

/// The spike case (C32, C33): a small steady market, then one big sale of
/// 5 000. Members of working age, birthdays spread over the year, each
/// birthday paid at that day's amount; every payout adds to circulation.
/// Returns the highest ceiling seen and what was issued in all.
fn spike(hold_days: u16) -> (Amount, Amount) {
    let mut rules = alpha();
    rules.payout_ceiling.hold_days = hold_days;
    let mut days = Days::new(rules.clone());
    let members: u64 = 35;
    // Seeds: one each.
    let mut circulation = capita(members);
    // Steady sales: 0.10 a day (36.50 a year) – just above the seeds.
    let mut sales = Vec::new();
    let mut highest = Amount::ZERO;
    let mut issued = Amount::ZERO;
    for day in 0..1_200u32 {
        let mut today = cents(10);
        if day == 500 {
            today = today.checked_add(capita(5_000)).unwrap();
        }
        sales.push(today);
        let start = sales.len().saturating_sub(REVENUE_DAYS as usize);
        let revenue = sales[start..]
            .iter()
            .fold(Amount::ZERO, |sum, s| sum.checked_add(*s).unwrap());
        let numbers = days.close(&DayCounts {
            verified_members: members,
            expected_new_members: 0,
            weight_of_verified_members: years(members * 18),
            market_revenue_last_365_days: revenue,
            capita_in_circulation: circulation,
            dose_step: None,
        });
        highest = highest.max(numbers.payout_ceiling);
        // Member m has a birthday on day m × 10 of each year.
        for m in 0..members {
            if u64::from(day % 365) == m * 10 {
                let paid = numbers.paid_per_weighted_year();
                let payout = birthday_payout(&rules, 30, None, paid).unwrap();
                circulation = circulation.checked_add(payout).unwrap();
                issued = issued.checked_add(payout).unwrap();
            }
        }
    }
    (highest, issued)
}

#[test]
fn one_big_sale_alone_never_lifts_the_ceiling() {
    // With the 400-day hold the sale drops out of the 365-day revenue
    // before the test ends: the ceiling stays at its start.
    let (highest, issued) = spike(400);
    assert_eq!(highest, capita(1));
    // The sale paid one year of birthdays at the ceiling (35 × 18 = 630),
    // not a cent more.
    assert!(issued <= capita(630), "{issued:?}");
    // With a hold of 365 days the same sale would carry the whole test on
    // its last day and lift the ceiling: why 400, not 365 (C32).
    let (highest, _) = spike(365);
    assert!(highest > capita(1), "{highest:?}");
}

// ---------------------------------------------------------- the person

#[test]
fn the_yearly_cap_is_the_gni_of_the_residence_or_the_lowest_in_the_world() {
    let mut rules = alpha();
    let de = Some(CountryCode(*b"DE"));
    let bi = Some(CountryCode(*b"BI"));
    // At the highest ceiling a 90-year-old would get 360.
    let paid = capita(4);
    assert_eq!(birthday_payout(&rules, 90, de, paid).unwrap(), capita(360));
    // Living in Burundi, or with no residence proven: 240.
    assert_eq!(birthday_payout(&rules, 90, bi, paid).unwrap(), capita(240));
    assert_eq!(
        birthday_payout(&rules, 90, None, paid).unwrap(),
        capita(240)
    );
    // A country the table does not list: the default too.
    assert_eq!(
        yearly_cap(&rules, 90, Some(CountryCode(*b"XX"))),
        capita(240)
    );
    // A lowered cap for the working age only (M14): never above the GNI.
    rules.age_group.working.yearly_cap = YearlyCap::Lowered(capita(50));
    assert_eq!(yearly_cap(&rules, 30, de), capita(50));
    assert_eq!(yearly_cap(&rules, 30, bi), capita(50));
    assert_eq!(yearly_cap(&rules, 70, de), capita(54_000));
    rules.age_group.working.yearly_cap = YearlyCap::Lowered(capita(500));
    assert_eq!(yearly_cap(&rules, 30, bi), capita(240));
}

#[test]
fn the_welcome_gift_is_the_seed_or_the_day_s_amount_when_higher() {
    let rules = alpha().welcome;
    // O30: first members get 1 Capita (the minimum) …
    assert_eq!(welcome_gift(&rules, Amount::ZERO), capita(1));
    assert_eq!(welcome_gift(&rules, cents(40)), capita(1));
    // … the baseline grows to 1.23 → newcomers get 1.23.
    assert_eq!(welcome_gift(&rules, cents(123)), cents(123));
}

#[test]
fn the_baseline_change_is_the_arrow_of_the_dashboard() {
    let mut days = Days::new(alpha());
    let first = days.close(&members(35, capita(630)));
    assert_eq!(first.distribution_baseline_change, BaselineChange::Same);
    let up = days.close(&members(35, cents(63_630)));
    assert_eq!(
        up.distribution_baseline_change,
        BaselineChange::Rise(cents(1))
    );
    let same = days.close(&members(35, cents(63_630)));
    assert_eq!(same.distribution_baseline_change, BaselineChange::Same);
}

#[test]
fn rules_that_contradict_themselves_are_refused() {
    let mut rules = alpha();
    rules.age_group.working_from_age = 70;
    assert!(rules.validate().is_err());
    let mut rules = alpha();
    rules.baseline.step = Amount::ZERO;
    assert!(rules.validate().is_err());
    let mut rules = alpha();
    rules.baseline.backing_target = Factor::ZERO;
    assert!(rules.validate().is_err());
    let mut rules = alpha();
    rules.payout_ceiling.start = capita(5);
    assert!(rules.validate().is_err());
    let mut rules = alpha();
    rules.payout_ceiling.hold_days = 0;
    assert!(rules.validate().is_err());
    rules.payout_ceiling.hold_days = 1_001;
    assert!(rules.validate().is_err());
}

proptest! {
    /// Whatever the counts: the baseline never pays out more than the room
    /// (baseline × total weight ≤ room), the ceiling stays within its
    /// bounds, and nothing panics.
    #[test]
    fn the_numbers_never_promise_more_than_the_room(
        members in 0u64..1_000_000,
        expected in 0u64..1_000_000,
        weight_years in 0u64..100,
        revenue in 0u64..10_000_000_000,
        circulation in 0u64..10_000_000_000,
        earlier in proptest::collection::vec(0u64..1_000, 0..420),
    ) {
        let rules = alpha();
        let counts = DayCounts {
            verified_members: members,
            expected_new_members: expected,
            weight_of_verified_members: years(members * weight_years),
            market_revenue_last_365_days: cents(revenue),
            capita_in_circulation: cents(circulation),
            dose_step: None,
        };
        let earlier: Vec<Amount> = earlier.into_iter().map(cents).collect();
        let n = live_numbers(&rules, &counts, &earlier, None).unwrap();
        let spent = u128::from(n.distribution_baseline.cents())
            * u128::from(n.total_age_weight.millionths())
            / u128::from(WeightedYears::SCALE);
        prop_assert!(spent <= u128::from(n.uncovered_room.cents()));
        prop_assert!(n.payout_ceiling >= rules.payout_ceiling.start);
        prop_assert!(n.payout_ceiling <= rules.payout_ceiling.max);
        prop_assert!(n.paid_per_weighted_year() <= n.distribution_baseline);
    }
}
