// Capita Money – rule check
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

//! Rule check of the payout schedule: the named versions of the open
//! formulas (ADR 0037) side by side, on 100, 1 000 and 100 000 members.
//!
//! The rules come from the rules file (`rules/alpha.toml`, read with
//! `capita-rulefile`), the arithmetic from `capita-core` – the same code the
//! chain runs. A small host in memory closes one day after the other like
//! `pallet-capita` does: it ages the members on their birthdays, counts the
//! live numbers ([`capita_core::issuance::schedule::live_numbers`]), pays
//! the birthdays and welcome gifts of the day with that day's amount.
//!
//! Capita come only from issuance and change hands only between members
//! (rule 3, earn only): nobody buys them. Sales are paid with Capita that
//! exist, so [`Assumptions::velocity_percent`] can limit them to what the
//! money in circulation can carry; the money-limit table runs the backing
//! measures at several such limits.
//!
//! Everything that is not a rule is an assumption, named in [`Assumptions`]
//! (mostly guesses). Same input, same tables: no randomness.
//!
//! A tool, not chain code: the numbers are cents in `u64`/`u128`, far from
//! overflow for 100 000 members over a few years, so plain arithmetic is
//! used (the workspace denies it for chain code).

#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use std::collections::VecDeque;
use std::fmt::Write as _;

use capita_core::errors::CoreError;
use capita_core::issuance::policy::{
    BackingPolicy, DistributionPolicy, PayoutPolicy, Policies, ReleasePolicy,
};
use capita_core::issuance::schedule::{live_numbers, DayCounts, LiveNumbers};
use capita_core::params::IssuanceParams;
use capita_core::types::{Amount, WeightedYears};

/// Days in a simulated year (no leap years: assumptions are coarser).
pub const YEAR: u32 = 365;

/// What is not a rule. Every value is a guess unless its note says more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assumptions {
    /// Members at the end of the join phase.
    pub members: u32,
    /// Days over which they join, evenly.
    pub join_days: u32,
    /// Days from opening the account to the verification.
    pub verify_after_days: u32,
    /// Paid sales between members the members want, cents per verified
    /// member and year.
    pub sales_per_member_year: u64,
    /// How often a Capita can change hands in a year, in percent (400 = 4
    /// times): a day's sales are at most the Capita in circulation × this
    /// ÷ 365, because members pay with Capita they have. `None`: sales as
    /// wanted, whatever circulates.
    pub velocity_percent: Option<u64>,
    /// Drought: from this day on …
    pub drought_from_day: u32,
    /// … for this many days …
    pub drought_days: u32,
    /// … sales are this percentage of normal.
    pub drought_sales_percent: u64,
    /// Percentages of kids (0–17) and of pension age (65+); the rest is of
    /// working age. Ages spread evenly inside each group.
    pub kids_percent: u32,
    /// See `kids_percent`.
    pub pension_percent: u32,
}

impl Assumptions {
    /// The defaults for `members` members. Sales 30 Capita per member and
    /// year: a guess (rule-check.md: seller share 5 %, a few sales each),
    /// not limited by the money in circulation. Ages: world
    /// population ≈ 25 % under 18, ≈ 10 % 65+ (UN WPP 2024, rounded);
    /// members are adults more often: 15 % kids, 12 % pension age, guess.
    #[must_use]
    pub fn for_members(members: u32) -> Self {
        Self {
            members,
            join_days: YEAR,
            verify_after_days: 30,
            sales_per_member_year: 3_000,
            velocity_percent: None,
            drought_from_day: 2 * YEAR + 90,
            drought_days: 120,
            drought_sales_percent: 30,
            kids_percent: 15,
            pension_percent: 12,
        }
    }
}

/// One member of the simulation.
#[derive(Clone, Copy, Debug)]
struct Member {
    /// Age in years on the day the account opens.
    age: u16,
    /// Day of the year of the birthday (0 … 364).
    birthday: u32,
    /// Day the account opens.
    opens: u32,
}

/// The members, the same for every version: deterministic.
fn members(a: &Assumptions) -> Vec<Member> {
    let n = a.members;
    (0..n)
        .map(|i| {
            let bucket = (i * 37) % 100;
            let age = if bucket < a.kids_percent {
                1 + (i * 7) % 17
            } else if bucket >= 100 - a.pension_percent {
                65 + (i * 13) % 26
            } else {
                18 + (i * 11) % 47
            };
            let opens = if n <= 1 {
                0
            } else {
                u32::try_from(u64::from(i) * u64::from(a.join_days) / u64::from(n)).unwrap_or(0)
            };
            Member {
                age: u16::try_from(age).unwrap_or(0),
                birthday: (i * 97) % YEAR,
                opens,
            }
        })
        .collect()
}

/// The state of the simulation at the end of a year.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct YearEnd {
    /// The year, 1 = first.
    pub year: u32,
    /// The live numbers of the last day.
    pub numbers: LiveNumbers,
    /// Issued by the payout schedule up to now: birthdays and welcome
    /// gifts – every Capita there is (rule 3).
    pub issued: Amount,
    /// Of `issued`, by birthdays.
    pub birthdays: Amount,
    /// Paid sales of this year.
    pub sales: Amount,
    /// Sales of this year the members wanted but could not pay: the money
    /// in circulation was too little (see `velocity_percent`).
    pub sales_missed: Amount,
    /// The birthday payout of a 40-year-old on the last day.
    pub birthday_at_40: Amount,
    /// Days of this year on which a weighted year paid less than the day
    /// before.
    pub falling_days: u32,
}

impl YearEnd {
    /// Backing %: market revenue of the last 365 days ÷ Capita in
    /// circulation, whole percent; `None` while nothing circulates.
    #[must_use]
    pub fn backing_percent(&self) -> Option<u64> {
        let circulation = self.numbers.capita_in_circulation.cents();
        (circulation > 0)
            .then(|| self.numbers.market_revenue_last_365_days.cents() * 100 / circulation)
    }
}

/// Runs `years` years of the schedule under `rules`.
pub fn simulate(
    rules: &IssuanceParams,
    a: &Assumptions,
    years: u32,
) -> Result<Vec<YearEnd>, CoreError> {
    let people = members(a);
    let mut by_birthday: Vec<Vec<u32>> = vec![Vec::new(); YEAR as usize];
    let mut opening: Vec<Vec<u32>> = vec![Vec::new(); (a.join_days + 1) as usize];
    for (i, m) in people.iter().enumerate() {
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        by_birthday[m.birthday as usize].push(i);
        opening[m.opens as usize].push(i);
    }
    let mut age: Vec<u16> = people.iter().map(|m| m.age).collect();
    let mut verified = vec![false; people.len()];
    let mut verifying: VecDeque<(u32, u32)> = VecDeque::new();

    let mut verified_members = 0u64;
    let mut expected = 0u64;
    let mut weight = WeightedYears::ZERO;
    let mut sales: VecDeque<u64> = VecDeque::new();
    let mut revenue = 0u64;
    let mut sales_carry = 0u128;
    let mut circulation = 0u64;
    let mut issued = 0u64;
    let mut birthdays = 0u64;
    let mut year_sales = 0u64;
    let mut year_wanted = 0u64;
    let mut wanted_carry = 0u128;
    let mut baselines: Vec<Amount> = Vec::new();
    let mut ceiling: Option<Amount> = None;
    let mut paid_before: Option<Amount> = None;
    let mut falling = 0u32;
    let mut out = Vec::new();

    for day in 0..years * YEAR {
        // Revenue of the last 365 days: yesterday's sales in, the oldest out.
        let factor = if day >= a.drought_from_day && day < a.drought_from_day + a.drought_days {
            u128::from(a.drought_sales_percent)
        } else {
            100
        };
        // Scaled by 100 × 365: percent and days.
        let per_day = 100 * u128::from(YEAR);
        let wanted = u128::from(verified_members) * u128::from(a.sales_per_member_year) * factor;
        let payable = a.velocity_percent.map_or(wanted, |v| {
            wanted.min(u128::from(circulation) * u128::from(v))
        });
        let scaled = payable + sales_carry;
        let today_sales = u64::try_from(scaled / per_day).unwrap_or(u64::MAX);
        sales_carry = scaled % per_day;
        let scaled_wanted = wanted + wanted_carry;
        year_wanted += u64::try_from(scaled_wanted / per_day).unwrap_or(u64::MAX);
        wanted_carry = scaled_wanted % per_day;
        year_sales += today_sales;
        if sales.len() == YEAR as usize {
            revenue -= sales.pop_front().unwrap_or(0);
        }
        sales.push_back(today_sales);
        revenue += today_sales;

        // Expected new members: unverified accounts (all verify within the
        // 12 months the chain counts them).
        let opens: &[u32] = opening.get(day as usize).map_or(&[], Vec::as_slice);
        expected += opens.len() as u64;
        for &i in opens {
            verifying.push_back((day + a.verify_after_days, i));
        }

        // Birthdays age the members before the day is counted.
        let today = by_birthday[(day % YEAR) as usize].clone();
        for &i in &today {
            let i = i as usize;
            let old = age[i];
            age[i] = old.saturating_add(1);
            if verified[i] {
                weight = weight
                    .checked_sub(rules.weight_of_age(old)?)?
                    .checked_add(rules.weight_of_age(age[i])?)?;
            }
        }

        // Close the day.
        let counts = DayCounts {
            verified_members,
            expected_new_members: expected,
            weight_of_verified_members: weight,
            market_revenue_last_365_days: Amount::from_cents(revenue),
            capita_in_circulation: Amount::from_cents(circulation),
            // No wallets here, so the two use signals have nothing to say:
            // the age ladder stays on its first step.
            dose_step: None,
        };
        let numbers = live_numbers(rules, &counts, &baselines, ceiling)?;
        if baselines.len() >= 1_000 {
            baselines.remove(0);
        }
        baselines.push(numbers.distribution_baseline);
        ceiling = Some(numbers.payout_ceiling);
        let paid = numbers.paid_per_weighted_year();
        if paid_before.is_some_and(|b| paid < b) {
            falling += 1;
        }
        paid_before = Some(paid);

        // Birthdays pay with the day's amount.
        for &i in &today {
            let i = i as usize;
            if verified[i] {
                let pay = rules.birthday_payout(age[i], None, paid)?.cents();
                circulation += pay;
                issued += pay;
                birthdays += pay;
            }
        }

        // Verifications of the day: the welcome gift.
        while verifying.front().is_some_and(|(due, _)| *due == day) {
            let Some((_, i)) = verifying.pop_front() else {
                break;
            };
            verified[i as usize] = true;
            verified_members += 1;
            expected = expected.saturating_sub(1);
            weight = weight.checked_add(rules.weight_of_age(age[i as usize])?)?;
            let gift = rules.welcome_gift(paid).cents();
            circulation += gift;
            issued += gift;
        }

        if day % YEAR == YEAR - 1 {
            out.push(YearEnd {
                year: day / YEAR + 1,
                numbers,
                issued: Amount::from_cents(issued),
                birthdays: Amount::from_cents(birthdays),
                sales: Amount::from_cents(year_sales),
                sales_missed: Amount::from_cents(year_wanted.saturating_sub(year_sales)),
                birthday_at_40: rules.birthday_payout(40, None, paid)?,
                falling_days: falling,
            });
            falling = 0;
            year_sales = 0;
            year_wanted = 0;
        }
    }
    Ok(out)
}

/// One version to compare: a name and the formulas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variant {
    /// What changed against the rules file, or "rules file".
    pub label: &'static str,
    /// The name of the changed formula, or "".
    pub name: &'static str,
    /// The formulas.
    pub policy: Policies,
}

/// The rules file's formulas, then each other named version of each
/// formula, one change at a time.
#[must_use]
pub fn variants(file: Policies) -> Vec<Variant> {
    let mut list = vec![Variant {
        label: "rules file",
        name: "",
        policy: file,
    }];
    for p in PayoutPolicy::ALL.iter().filter(|p| **p != file.payout) {
        list.push(Variant {
            label: "payout",
            name: p.name(),
            policy: Policies { payout: *p, ..file },
        });
    }
    for p in BackingPolicy::ALL.iter().filter(|p| **p != file.backing) {
        list.push(Variant {
            label: "backing",
            name: p.name(),
            policy: Policies {
                backing: *p,
                ..file
            },
        });
    }
    for p in DistributionPolicy::ALL
        .iter()
        .filter(|p| **p != file.distribution)
    {
        list.push(Variant {
            label: "distribution",
            name: p.name(),
            policy: Policies {
                distribution: *p,
                ..file
            },
        });
    }
    for p in ReleasePolicy::ALL.iter().filter(|p| **p != file.release) {
        list.push(Variant {
            label: "release",
            name: p.name(),
            policy: Policies {
                release: *p,
                ..file
            },
        });
    }
    list
}

/// Capita with two decimals and thin thousands, like the rule-check
/// tables: 12 345.67.
#[must_use]
pub fn capita(a: Amount) -> String {
    let cents = a.cents();
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (n, c) in whole.chars().enumerate() {
        if n > 0 && (whole.len() - n).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(c);
    }
    format!("{grouped}.{:02}", cents % 100)
}

/// How often a Capita changes hands per year in the money-limit table, in
/// percent; `None` = not limited (the first tables).
pub const MONEY_LIMITS: [Option<u64>; 6] =
    [Some(50), Some(100), Some(150), Some(300), Some(1_200), None];

/// The comparison as Markdown: the formulas of the file, the assumptions,
/// one table per member count, then the money-limit table.
pub fn compare(
    rules: &IssuanceParams,
    member_counts: &[u32],
    years: u32,
) -> Result<String, CoreError> {
    let mut md = String::new();
    let _ = writeln!(md, "Formulas of the rules file:\n");
    for (path, name) in rules.policy.lines() {
        let _ = writeln!(md, "- `{path}` = `{name}`");
    }
    let base = Assumptions::for_members(0);
    let _ = writeln!(
        md,
        "\nAssumptions (guesses): members join evenly over {} days and verify {} days after \
         joining; members want paid sales of {} Capita per verified member and year; drought \
         from day {} for {} days at {} % of the sales; {} % kids, {} % of pension age; \
         residence unknown (yearly cap = `issuance.gni.default`). Nobody buys Capita (rule 3, \
         earn only).\n",
        base.join_days,
        base.verify_after_days,
        capita(Amount::from_cents(base.sales_per_member_year)),
        base.drought_from_day,
        base.drought_days,
        base.drought_sales_percent,
        base.kids_percent,
        base.pension_percent,
    );
    let _ = writeln!(
        md,
        "Columns: year; Capita in circulation; issued by the schedule (birthdays and welcome \
         gifts); of it by birthdays; backing % (revenue of the last 365 days ÷ circulation); \
         distribution baseline, payout ceiling and paid per weighted year on the last day; a \
         40-year-old's birthday on the last day; days of the year on which a weighted year paid \
         less than the day before."
    );
    for &n in member_counts {
        let a = Assumptions::for_members(n);
        let _ = writeln!(
            md,
            "\n### {} members, sales not limited by the money\n",
            capita_count(n)
        );
        let _ = writeln!(
            md,
            "| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |"
        );
        let _ = writeln!(md, "|---|---|---|---|---|---|---|---|---|---|---|");
        for v in variants(rules.policy) {
            let r = IssuanceParams {
                policy: v.policy,
                ..rules.clone()
            };
            let label = label(&v);
            let ends = simulate(&r, &a, years)?;
            for e in ends
                .iter()
                .filter(|e| e.year == 1 || e.year == 3 || e.year == years)
            {
                let _ = writeln!(
                    md,
                    "| {label} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    e.year,
                    capita(e.numbers.capita_in_circulation),
                    capita(e.issued),
                    capita(e.birthdays),
                    backing(e),
                    capita(e.numbers.distribution_baseline),
                    capita(e.numbers.payout_ceiling),
                    capita(e.numbers.paid_per_weighted_year()),
                    capita(e.birthday_at_40),
                    e.falling_days,
                );
            }
        }
    }
    let Some(n) = member_counts
        .iter()
        .copied()
        .find(|n| *n >= 1_000)
        .or_else(|| member_counts.last().copied())
    else {
        return Ok(md);
    };
    let _ = writeln!(
        md,
        "\n### Money limit: {} members, each backing measure\n\n\
         Members pay with Capita they have (rule 3), so a year's sales are at most the Capita \
         in circulation × how often a Capita changes hands in a year (\"turns\"); \"–\" = not \
         limited, as above. Sales missed: wanted but not payable that year.\n",
        capita_count(n)
    );
    let _ = writeln!(
        md,
        "| turns | backing | year | circulation | birthdays | sales | sales missed | paid | at 40 |"
    );
    let _ = writeln!(md, "|---|---|---|---|---|---|---|---|---|");
    for limit in MONEY_LIMITS {
        let a = Assumptions {
            velocity_percent: limit,
            ..Assumptions::for_members(n)
        };
        let turns = limit.map_or_else(|| "–".to_owned(), turns);
        for b in BackingPolicy::ALL {
            let r = IssuanceParams {
                policy: Policies {
                    backing: *b,
                    ..rules.policy
                },
                ..rules.clone()
            };
            let ends = simulate(&r, &a, years)?;
            for e in ends.iter().filter(|e| e.year == 1 || e.year == years) {
                let _ = writeln!(
                    md,
                    "| {turns} | `{}` | {} | {} | {} | {} | {} | {} | {} |",
                    b.name(),
                    e.year,
                    capita(e.numbers.capita_in_circulation),
                    capita(e.birthdays),
                    capita(e.sales),
                    capita(e.sales_missed),
                    capita(e.numbers.paid_per_weighted_year()),
                    capita(e.birthday_at_40),
                );
            }
        }
    }
    Ok(md)
}

fn label(v: &Variant) -> String {
    if v.name.is_empty() {
        v.label.to_owned()
    } else {
        format!("{} = `{}`", v.label, v.name)
    }
}

fn backing(e: &YearEnd) -> String {
    e.backing_percent()
        .map_or_else(|| "–".to_owned(), |p| p.to_string())
}

/// Turns a year from percent: 150 → "1.5×".
fn turns(percent: u64) -> String {
    let whole = percent / 100;
    let tenth = (percent % 100) / 10;
    if tenth == 0 {
        format!("{whole}×")
    } else {
        format!("{whole}.{tenth}×")
    }
}

/// A count with thin thousands: 100 000.
fn capita_count(n: u32) -> String {
    let s = capita(Amount::from_cents(u64::from(n) * 100));
    s.trim_end_matches(".00").to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn amounts_read_like_the_tables() {
        assert_eq!(capita(Amount::from_cents(1_234_567)), "12 345.67");
        assert_eq!(capita(Amount::from_cents(5)), "0.05");
        assert_eq!(capita_count(100_000), "100 000");
    }

    fn alpha() -> IssuanceParams {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../rules/alpha.toml");
        capita_rulefile::RuleSet::read(std::path::Path::new(path))
            .unwrap()
            .params()
            .unwrap()
            .issuance
    }

    #[test]
    fn the_same_input_gives_the_same_tables() {
        let rules = alpha();
        let a = Assumptions::for_members(1_000);
        assert_eq!(
            simulate(&rules, &a, 2).unwrap(),
            simulate(&rules, &a, 2).unwrap()
        );
    }

    #[test]
    fn the_uncovered_room_keeps_the_backing_and_full_revenue_does_not() {
        let rules = alpha();
        let a = Assumptions::for_members(1_000);
        let file = simulate(&rules, &a, 5).unwrap();
        for e in &file {
            assert!(e.backing_percent().unwrap() >= 100, "{e:?}");
        }
        let full = IssuanceParams {
            policy: Policies {
                backing: BackingPolicy::FullRevenue,
                ..rules.policy
            },
            ..rules.clone()
        };
        let last = simulate(&full, &a, 5).unwrap().pop().unwrap();
        assert!(last.backing_percent().unwrap() < 100, "{last:?}");
        assert!(last.issued > file.last().unwrap().issued);
    }

    #[test]
    fn below_one_turn_a_year_the_uncovered_room_pays_no_birthday() {
        // Makers who keep their Capita (C120 point 1): a year's sales stay
        // below the Capita in circulation, so the room never opens.
        let rules = alpha();
        let slow = Assumptions {
            velocity_percent: Some(50),
            ..Assumptions::for_members(1_000)
        };
        for e in simulate(&rules, &slow, 3).unwrap() {
            assert_eq!(e.birthdays, Amount::ZERO, "{e:?}");
            assert!(e.sales_missed > Amount::ZERO, "{e:?}");
        }
        // Three turns a year: the room opens, birthdays pay.
        let busy = Assumptions {
            velocity_percent: Some(300),
            ..slow
        };
        let last = simulate(&rules, &busy, 3).unwrap().pop().unwrap();
        assert!(last.birthdays > Amount::ZERO, "{last:?}");
    }

    #[test]
    fn turns_read_like_the_table() {
        assert_eq!(turns(50), "0.5×");
        assert_eq!(turns(100), "1×");
        assert_eq!(turns(1_200), "12×");
    }

    #[test]
    fn every_named_version_is_compared() {
        let v = variants(Policies::default());
        let others = PayoutPolicy::ALL.len()
            + BackingPolicy::ALL.len()
            + DistributionPolicy::ALL.len()
            + ReleasePolicy::ALL.len()
            - 4;
        assert_eq!(v.len(), 1 + others);
    }
}
