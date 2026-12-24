// Capita Money – economy simulator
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

//! What the payout ladder does in many worlds, and with which values
//! (`issuance.dose.*`): the tables behind `docs/payout-ladder-values.md`.

use std::fmt::Write as _;
use std::sync::Mutex;

use capita_core::escrow::EscrowRules;
use capita_core::issuance::dose::{signal, Signal, UseCounts};
use capita_core::issuance::policy::PayoutPolicy;
use capita_core::params::{DoseParams, Params};
use capita_core::types::{Amount, Factor, Share};
use capita_rulefile::RuleSet;

use crate::host::{Decision, Host, Memory};
use crate::life::{Books, Broken, Economy, Year};
use crate::people::{Growth, Plot, World};

/// The rules of a file with the payout formula `age-ladder` in force.
pub fn ladder_rules(set: &RuleSet) -> Result<(Params, EscrowRules), String> {
    let mut params = set.params().map_err(|e| e.to_string())?;
    params.issuance.policy.payout = PayoutPolicy::AgeLadder;
    // What the two signals would decide; in force they are off (O149).
    params.issuance.dose.signals = true;
    let times = &set.market.escrow;
    let escrow = EscrowRules {
        send_within: times.send_within.value.0,
        release_digital: times.release_digital.value.0,
        release_shipping: times.release_shipping.value.0,
        max_hold: times.max_hold.value.0,
        keep_ended: times.keep_ended.value.0,
    };
    Ok((params, escrow))
}

/// The rules of ADR 0120: every year of life pays once, 1 Given per year of
/// age for good. `back_pay_days`: how often a past year comes; `None`: the
/// welcome gift as before, for comparison.
pub fn years_rules(
    set: &RuleSet,
    back_pay_days: Option<u16>,
) -> Result<(Params, EscrowRules), String> {
    let (mut params, escrow) = ladder_rules(set)?;
    params.issuance.dose.signals = false;
    params.issuance.years.on = back_pay_days.is_some();
    params.issuance.years.back_pay_days = back_pay_days.unwrap_or(0);
    params
        .validate()
        .map_err(|e| format!("the rules do not fit: {e:?}"))?;
    Ok((params, escrow))
}

/// The tables of ADR 0120: what the past brings into the world.
pub fn past(set: &RuleSet) -> Result<String, String> {
    let ways = [
        ("welcome gift, birthdays only", None),
        ("no past at all", Some(0)),
        ("a past year every day", Some(1)),
        ("a past year a week", Some(7)),
        ("a past year a month", Some(30)),
    ];
    let shapes = [
        ("the crowd joins over ten years", World::middle()),
        (
            "everybody joins in year 1",
            World {
                growth: Growth::Flat,
                ..World::middle()
            },
        ),
    ];
    let mut out = String::new();
    for (name, world) in shapes {
        let runs = all(&ways, |(_, days)| {
            let (params, escrow) = years_rules(set, *days)?;
            live(&params, escrow, world).map_err(|b| b.0)
        });
        let runs: Vec<Run> = runs.into_iter().collect::<Result<_, _>>()?;
        let _ = write!(out, "\n### {name}\n\n| Way |");
        for year in 1..=world.years {
            let _ = write!(out, " created in year {year} |");
        }
        out.push_str(" exist at the end | per living member |\n|---|");
        out.push_str(&"---|".repeat(world.years as usize + 2));
        out.push('\n');
        for ((way, _), run) in ways.iter().zip(&runs) {
            let _ = write!(out, "| {way} |");
            for year in &run.years {
                let _ = write!(out, " {} |", year.issued / 100);
            }
            let members = u128::try_from(run.members.1.max(1)).unwrap_or(1);
            let _ = writeln!(
                out,
                " {} | {} |",
                run.supply / 100,
                run.supply / 100 / members
            );
        }
    }
    Ok(out)
}

/// One finished run.
#[derive(Clone, Debug)]
pub struct Run {
    /// The step decisions.
    pub decisions: Vec<Decision>,
    /// What people wanted against what step 1 pays, in percent.
    pub need: u64,
    /// The sums of each year.
    pub years: Vec<Year>,
    /// Members the ledger counts at the end, and those of them alive and
    /// verified.
    pub members: (u64, usize),
    /// Capita at the end, in cents.
    pub supply: u128,
    /// Everybody who ever had an account.
    pub people: usize,
}

/// The books for `params`.
#[must_use]
pub fn books(params: &Params) -> Books {
    let rules = &params.issuance;
    Books {
        cap: rules.gni.default.cents(),
        seed: rules.welcome.seed.cents(),
        lid: rules.dose.working_age_lid,
        elderly: u64::from(rules.dose.elderly_factor.ppm()) / 10_000,
        years: rules.years.on.then(|| u32::from(rules.years.back_pay_days)),
    }
}

/// Lives a world to its end; the ledger is compared with the books of the
/// simulation every day and recounted from scratch every year.
pub fn live(params: &Params, escrow: EscrowRules, world: World) -> Result<Run, Broken> {
    let host = Memory::new(params.clone(), escrow);
    let mut economy = Economy::new(host, world, books(params));
    let mut years = Vec::new();
    for _ in 0..world.years {
        economy.live_days(365)?;
        economy.host.audit().map_err(Broken)?;
        years.push(economy.take_year());
    }
    // Some days more, so that the last 1 January is decided.
    economy.live_days(10)?;
    Ok(Run {
        decisions: economy.host.decisions().to_vec(),
        need: economy.need_percent(),
        years,
        members: (economy.host.figures().members, economy.verified_and_alive()),
        supply: economy.host.supply(),
        people: economy.people(),
    })
}

/// Does `job` for every item, on half of the cores; results in order.
pub fn all<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let next = Mutex::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..(cores / 2).max(1) {
            scope.spawn(|| loop {
                let at = {
                    let Ok(mut next) = next.lock() else { return };
                    *next += 1;
                    *next - 1
                };
                let Some(item) = items.get(at) else { return };
                let result = job(item);
                if let Ok(mut done) = done.lock() {
                    done.push((at, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_default();
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, r)| r).collect()
}

/// `params` with the ladder standing still on `step` for good.
#[must_use]
pub fn frozen(params: &Params, step: u64) -> Params {
    let mut params = params.clone();
    params.issuance.dose.start = Amount::from_cents(step * 100);
    params.issuance.dose.min_active_members = u32::MAX;
    params
}

/// A share of whole percent.
#[must_use]
pub fn percent(p: u32) -> Share {
    Share::from_ppm(p.min(100) * 10_000).unwrap_or(Share::ZERO)
}

/// Whole percent of a share.
#[must_use]
pub const fn in_percent(s: Share) -> u32 {
    s.ppm() / 10_000
}

/// What the ladder would do under `rules`, reading the signals of a world
/// that stands still on each step (`by_step[step − 1]`, one count a year).
#[must_use]
pub fn walk(rules: &DoseParams, by_step: &[Vec<UseCounts>]) -> Vec<u64> {
    let years = by_step.first().map_or(0, Vec::len);
    let mut step = 1;
    (0..years)
        .map(|year| {
            let used = by_step
                .get(step - 1)
                .and_then(|s| s.get(year))
                .copied()
                .unwrap_or_default();
            if signal(rules, &used) == Signal::Empty && step < by_step.len() {
                step += 1;
            }
            step as u64
        })
        .collect()
}

/// The values of the ladder tried, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dials {
    /// `unspent_hold_above`.
    pub hold: u32,
    /// `empty_rise_above`.
    pub rise: u32,
    /// `empty_below`.
    pub below: u32,
}

/// The values compared in every table: those of the rules file first.
const SETS: [Dials; 6] = [
    Dials {
        hold: 50,
        rise: 33,
        below: 10,
    },
    Dials {
        hold: 70,
        rise: 33,
        below: 10,
    },
    Dials {
        hold: 80,
        rise: 33,
        below: 10,
    },
    Dials {
        hold: 80,
        rise: 30,
        below: 10,
    },
    Dials {
        hold: 80,
        rise: 25,
        below: 10,
    },
    Dials {
        hold: 90,
        rise: 20,
        below: 10,
    },
];

impl Dials {
    fn put(self, params: &Params, min_active: u32) -> Params {
        let mut params = params.clone();
        params.issuance.dose = self.on(params.issuance.dose, min_active);
        params
    }

    fn on(self, dose: DoseParams, min_active: u32) -> DoseParams {
        DoseParams {
            min_active_members: min_active,
            unspent_hold_above: percent(self.hold),
            empty_rise_above: percent(self.rise),
            empty_below: percent(self.below),
            ..dose
        }
    }

    fn name(self) -> String {
        format!("{} / {} / {}", self.hold, self.rise, self.below)
    }
}

/// Savers in 1 000 and yearly wants in cents: the 30 worlds.
const SAVERS: [u32; 3] = [100, 250, 400];
const WANTS: [u64; 10] = [
    1_500, 2_500, 3_500, 4_500, 6_000, 7_500, 9_000, 11_000, 14_000, 18_000,
];

fn calm() -> World {
    World {
        people: 3_000,
        years: 12,
        wants: 3_500,
        ..World::middle()
    }
}

/// The step at the end of a run, in whole Capita.
fn last_step(run: &Run) -> u64 {
    run.decisions.last().map_or(1, |d| d.step.cents() / 100)
}

fn runs<T: Sync>(
    items: &[T],
    escrow: EscrowRules,
    make: impl Fn(&T) -> (Params, World) + Sync,
) -> Result<Vec<Run>, Broken> {
    all(items, |item| {
        let (params, world) = make(item);
        live(&params, escrow, world)
    })
    .into_iter()
    .collect()
}

/// Writes one part of the page.
type Part = fn(&Params, EscrowRules, &mut String) -> Result<(), Broken>;

/// The parts of the page, by name.
const PARTS: [(&str, Part); 8] = [
    ("worlds", worlds),
    ("leftover", leftover),
    ("groups", groups),
    ("sizes", sizes),
    ("dates", seasons),
    ("shocks", shocks),
    ("guesses", guesses),
    ("switches", switches),
];

/// The tables of the page, as Markdown: every part, or the one named.
pub fn ladder(params: &Params, escrow: EscrowRules, part: Option<&str>) -> Result<String, Broken> {
    let mut out = String::new();
    for (name, write) in PARTS {
        if part.is_none_or(|wanted| wanted == name) {
            write(params, escrow, &mut out)?;
        }
    }
    if out.is_empty() {
        return Err(Broken(format!("parts: {:?}", PARTS.map(|(name, _)| name))));
    }
    Ok(out)
}

fn worlds(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let mut items = Vec::new();
    for savers in SAVERS {
        for wants in WANTS {
            for step in 1..=4 {
                items.push((savers, wants, step));
            }
        }
    }
    let done = runs(&items, escrow, |&(savers, wants, step)| {
        (
            frozen(params, step),
            World {
                savers,
                wants,
                ..calm()
            },
        )
    })?;
    let _ = writeln!(
        out,
        "### What the ledger sees\n\nA quarter savers; the ladder held on one step for 12 years. \"Need\": what buyers would like to spend in a year, against what step 1 pays them. Each cell: Capita unused / wallets empty on 1 January.\n\n| Need | step 1 | step 2 | step 3 | step 4 | after a whole year, step 1 |\n|---|---|---|---|---|---|"
    );
    for (runs, item) in done.chunks(4).zip(items.chunks(4)) {
        if item[0].0 != 250 {
            continue;
        }
        let _ = write!(out, "| {} % ", runs[0].need);
        let cell = |u: UseCounts| {
            format!(
                "| {} % / {} % ",
                in_percent(u.unspent_share()),
                in_percent(u.empty_share())
            )
        };
        for run in runs {
            out.push_str(&cell(
                run.decisions.last().map(|d| d.used).unwrap_or_default(),
            ));
        }
        out.push_str(&cell(
            runs[0]
                .years
                .last()
                .map(|y| y.after_a_year)
                .unwrap_or_default(),
        ));
        out.push_str("|\n");
    }
    let _ = writeln!(
        out,
        "\n### Which values find the step people need\n\n30 worlds: need 40 % to 550 %, savers 10, 25 and 40 %. Too low / too high: one whole step or more beside the need after 12 years.\n\n| hold above / rise above / empty below | too low | fits | too high |\n|---|---|---|---|"
    );
    let mut tried: Vec<Dials> = SETS.to_vec();
    for hold in [60, 70, 80, 90] {
        for rise in [20, 25, 30, 40] {
            tried.push(Dials {
                hold,
                rise,
                below: 10,
            });
        }
    }
    let mut seen = Vec::new();
    for dials in tried {
        if seen.contains(&dials) {
            continue;
        }
        seen.push(dials);
        let rules = dials.on(params.issuance.dose, 100);
        let (low, fit, high) = score(&rules, &done, |run| {
            run.decisions.iter().skip(1).map(|d| d.used).collect()
        });
        let _ = writeln!(out, "| {} | {low} | {fit} | {high} |", dials.name());
    }
    let _ = writeln!(
        out,
        "\nMeasured after a whole year instead (each member when the next payout arrives):\n\n| hold above / rise above / empty below | too low | fits | too high |\n|---|---|---|---|"
    );
    for (hold, rise) in [(60, 50), (70, 40), (70, 45), (70, 50), (80, 45), (80, 50)] {
        let dials = Dials {
            hold,
            rise,
            below: 10,
        };
        let rules = dials.on(params.issuance.dose, 100);
        let (low, fit, high) = score(&rules, &done, |run| {
            run.years.iter().skip(1).map(|y| y.after_a_year).collect()
        });
        let _ = writeln!(out, "| {} | {low} | {fit} | {high} |", dials.name());
    }
    Ok(())
}

fn leftover(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    const BELOW: [u32; 4] = [5, 10, 20, 30];
    let mut items = Vec::new();
    for below in BELOW {
        for wants in WANTS {
            for step in 1..=4 {
                items.push((below, wants, step));
            }
        }
    }
    let best = SETS[3];
    let done = runs(&items, escrow, |&(below, wants, step)| {
        let mut params = frozen(params, step);
        params.issuance.dose.empty_below = percent(below);
        (params, World { wants, ..calm() })
    })?;
    let _ = writeln!(
        out,
        "\n### What counts as empty\n\nThe ten needs with a quarter savers, hold above {} %, rise above {} %. Too low / fits / too high out of ten.\n\n| Empty = less left than | wallets empty, need about 100 % | too low / fits / too high |\n|---|---|---|",
        best.hold, best.rise
    );
    for (below, runs) in BELOW.iter().zip(done.chunks(WANTS.len() * 4)) {
        let rules = Dials {
            below: *below,
            ..best
        }
        .on(params.issuance.dose, 100);
        let (low, fit, high) = score(&rules, runs, |run| {
            run.decisions.iter().skip(1).map(|d| d.used).collect()
        });
        // The third of the needs is the world content with step 1.
        let calm = runs[2 * 4].decisions.last().map(|d| d.used);
        let _ = writeln!(
            out,
            "| {below} % of the last payout | {} % | {low} / {fit} / {high} |",
            in_percent(calm.unwrap_or_default().empty_share())
        );
    }
    Ok(())
}

/// Too low, fitting, too high: out of the worlds of [`worlds`].
fn score(
    rules: &DoseParams,
    done: &[Run],
    used: impl Fn(&Run) -> Vec<UseCounts>,
) -> (u32, u32, u32) {
    let (mut low, mut fit, mut high) = (0, 0, 0);
    for runs in done.chunks(4) {
        let by_step: Vec<_> = runs.iter().map(&used).collect();
        let step = walk(rules, &by_step).last().copied().unwrap_or(1) * 100;
        let need = runs[0].need.clamp(100, 400);
        if step + 100 <= need {
            low += 1;
        } else if step >= need + 100 {
            high += 1;
        } else {
            fit += 1;
        }
    }
    (low, fit, high)
}

const SHARES: [u32; 13] = [0, 20, 40, 60, 80, 100, 120, 150, 200, 250, 300, 350, 400];

fn groups(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let mut items = Vec::new();
    for dials in SETS {
        for plot in [Plot::Empty, Plot::Full] {
            for plotters in SHARES {
                items.push((dials, plot, plotters));
            }
        }
    }
    let done = runs(&items, escrow, |&(dials, plot, plotters)| {
        // To push: a world that is content with step 1. To hold back: one
        // that needs step 3.
        let wants = if plot == Plot::Empty { 3_500 } else { 9_000 };
        (
            dials.put(params, 100),
            World {
                plot,
                plotters,
                wants,
                ..calm()
            },
        )
    })?;
    let _ = writeln!(
        out,
        "\n### How big a group must be to move the ladder\n\nPush: all hand their Capita to one of them on 31 December and get them back on 2 January; the world is content with step 1. Hold back: a group that spends nothing for years, in a world that needs step 3.\n\n| hold above / rise above / empty below | pushes a step up | keeps the ladder on step 1 |\n|---|---|---|"
    );
    let smallest = |plot: Plot, dials: Dials, moved: &dyn Fn(&Run) -> bool| {
        items
            .iter()
            .zip(&done)
            .find(|((d, p, _), run)| *d == dials && *p == plot && moved(run))
            .map_or_else(
                || "more than 40 %".to_owned(),
                |((_, _, share), _)| {
                    if *share == SHARES[0] {
                        "happens without a group".to_owned()
                    } else {
                        format!("{} % of the members", share / 10)
                    }
                },
            )
    };
    for dials in SETS {
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            dials.name(),
            smallest(Plot::Empty, dials, &|run| last_step(run) > 1),
            smallest(Plot::Full, dials, &|run| last_step(run) == 1),
        );
    }
    // The same groups, measured after a whole year: frozen on step 1.
    let done = runs(&SHARES, escrow, |&plotters| {
        (
            frozen(params, 1),
            World {
                plot: Plot::Empty,
                plotters,
                ..calm()
            },
        )
    })?;
    let _ = writeln!(
        out,
        "\nThe pushing group, what each way of measuring sees (step 1, need about 100 %):\n\n| Group | wallets empty on 1 January | wallets empty after a whole year |\n|---|---|---|"
    );
    for (share, run) in SHARES.iter().zip(&done) {
        let _ = writeln!(
            out,
            "| {} % | {} % | {} % |",
            share / 10,
            in_percent(
                run.decisions
                    .last()
                    .map(|d| d.used)
                    .unwrap_or_default()
                    .empty_share()
            ),
            in_percent(
                run.years
                    .last()
                    .map(|y| y.after_a_year)
                    .unwrap_or_default()
                    .empty_share()
            ),
        );
    }
    Ok(())
}

fn sizes(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    const PEOPLE: [u32; 6] = [100, 300, 1_000, 3_000, 10_000, 30_000];
    const SEEDS: u8 = 12;
    let items: Vec<_> = PEOPLE
        .iter()
        .flat_map(|people| (1..=SEEDS).map(|seed| (*people, u64::from(seed))))
        .collect();
    let done = runs(&items, escrow, |&(people, seed)| {
        let world = World {
            people,
            seed,
            growth: Growth::Flat,
            years: 8,
            ..calm()
        };
        (frozen(params, 1), world)
    })?;
    let _ = writeln!(
        out,
        "\n### How many members must be active\n\nThe same world (content with step 1), {SEEDS} times with other dice, 7 decisions each. False alarms: decisions in which chance alone lifts the empty wallets above the line.\n\n| Active members | wallets empty, lowest … highest | false alarms at 25 % | at 20 % |\n|---|---|---|---|"
    );
    for (people, runs) in PEOPLE.iter().zip(done.chunks(usize::from(SEEDS))) {
        let shares: Vec<Share> = runs
            .iter()
            .flat_map(|r| r.decisions.iter().skip(1).map(|d| d.used.empty_share()))
            .collect();
        let over = |line: u32| shares.iter().filter(|s| **s > percent(line)).count();
        let low = shares.iter().min().copied().unwrap_or(Share::ZERO);
        let high = shares.iter().max().copied().unwrap_or(Share::ZERO);
        let _ = writeln!(
            out,
            "| {people} | {} % … {} % | {} of {} | {} of {} |",
            in_percent(low),
            in_percent(high),
            over(25),
            shares.len(),
            over(20),
            shares.len(),
        );
    }
    Ok(())
}

fn seasons(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let dates = [(1, 1), (2, 1), (4, 1), (7, 1), (10, 1)];
    let items: Vec<_> = dates
        .iter()
        .flat_map(|date| [100, 200, 400].map(|december| (*date, december)))
        .collect();
    let done = runs(&items, escrow, |&((month, day), december)| {
        let mut params = frozen(params, 1);
        params.issuance.dose.step_month = month;
        params.issuance.dose.step_day = day;
        (params, World { december, ..calm() })
    })?;
    let _ = writeln!(
        out,
        "\n### The day of the decision\n\nWallets empty on that day (need about 100 %), when people spend in December as always, twice or four times as much.\n\n| Step date | as always | twice | four times |\n|---|---|---|---|"
    );
    let empty = |run: &Run| {
        in_percent(
            run.decisions
                .last()
                .map(|d| d.used)
                .unwrap_or_default()
                .empty_share(),
        )
    };
    for ((month, day), runs) in dates.iter().zip(done.chunks(3)) {
        let _ = writeln!(
            out,
            "| {month:02}-{day:02} | {} % | {} % | {} % |",
            empty(&runs[0]),
            empty(&runs[1]),
            empty(&runs[2])
        );
    }
    let windows = [90, 180, 270, 365];
    let items: Vec<_> = windows
        .iter()
        .flat_map(|window| [3_500, 9_000].map(|wants| (*window, wants)))
        .collect();
    let done = runs(&items, escrow, |&(window, wants)| {
        let mut params = frozen(params, 1);
        params.issuance.dose.window_days = window;
        (params, World { wants, ..calm() })
    })?;
    let _ = writeln!(
        out,
        "\n### The window\n\nUnused / empty on 1 January, counting only members paid within the window.\n\n| Window | content with step 1 | needs step 3 |\n|---|---|---|"
    );
    let both = |run: &Run| {
        let used = run.decisions.last().map(|d| d.used).unwrap_or_default();
        format!(
            "{} % / {} %",
            in_percent(used.unspent_share()),
            in_percent(used.empty_share())
        )
    };
    for (window, runs) in windows.iter().zip(done.chunks(2)) {
        let _ = writeln!(
            out,
            "| {window} days | {} | {} |",
            both(&runs[0]),
            both(&runs[1])
        );
    }
    Ok(())
}

fn shocks(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let best = SETS[3];
    let worlds = [
        ("content with step 1, steady growth", calm()),
        (
            "content with step 1, four fifths join within 3 months of year 5",
            World {
                growth: Growth::Wave,
                ..calm()
            },
        ),
        (
            "needs step 2, the same wave",
            World {
                growth: Growth::Wave,
                wants: 6_000,
                ..calm()
            },
        ),
        (
            "needs step 3, steady growth",
            World {
                wants: 9_000,
                ..calm()
            },
        ),
        (
            "needs step 4, steady growth",
            World {
                wants: 14_000,
                ..calm()
            },
        ),
        (
            "content with step 1, 2 % fake accounts that pass every payout on",
            World {
                funnels: 20,
                ..calm()
            },
        ),
        (
            "content with step 1, 5 % fake accounts",
            World {
                funnels: 50,
                ..calm()
            },
        ),
        (
            "content with step 1, 10 % fake accounts",
            World {
                funnels: 100,
                ..calm()
            },
        ),
        (
            "content with step 1, half of all sales held by the market",
            World {
                escrow: 500,
                ..calm()
            },
        ),
        (
            "content with step 1, nobody sells but neighbours",
            World {
                makers: 0,
                ..calm()
            },
        ),
    ];
    let items: Vec<_> = worlds
        .iter()
        .flat_map(|(_, world)| [SETS[0], best].map(|dials| (*world, dials)))
        .collect();
    let done = runs(&items, escrow, |&(world, dials)| {
        (dials.put(params, 1_000), world)
    })?;
    let _ = writeln!(
        out,
        "\n### Year by year, with waves and fake accounts\n\nThe step on each 1 January from year 2 on; 3 000 people, at least 1 000 active.\n\n| World | {} (now) | {} |\n|---|---|---|",
        SETS[0].name(),
        best.name()
    );
    let steps = |run: &Run| {
        run.decisions
            .iter()
            .map(|d| (d.step.cents() / 100).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    for ((name, _), runs) in worlds.iter().zip(done.chunks(2)) {
        let _ = writeln!(
            out,
            "| {name} | {} | {} |",
            steps(&runs[0]),
            steps(&runs[1])
        );
    }
    Ok(())
}

fn guesses(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let base = World {
        people: 2_000,
        ..calm()
    };
    let worlds = [
        ("as above, 2 000 people", base),
        ("only 2 of 100 sell", World { makers: 20, ..base }),
        (
            "15 of 100 sell",
            World {
                makers: 150,
                ..base
            },
        ),
        (
            "20 of 100 fetch months late",
            World {
                sleepers: 200,
                ..base
            },
        ),
        (
            "60 of 100 only save",
            World {
                savers: 600,
                ..base
            },
        ),
        ("nobody only saves", World { savers: 0, ..base }),
        (
            "everybody joins in year 1",
            World {
                growth: Growth::Flat,
                ..base
            },
        ),
        (
            "every sale held by the market",
            World {
                escrow: 1_000,
                ..base
            },
        ),
    ];
    let mut items = Vec::new();
    for (_, world) in worlds {
        for wants in WANTS {
            for step in 1..=4 {
                items.push((World { wants, ..world }, step));
            }
        }
    }
    let done = runs(&items, escrow, |&(world, step)| {
        (frozen(params, step), world)
    })?;
    let _ = writeln!(
        out,
        "\n### If the guesses about people are wrong\n\nThe same ten needs, one guess changed at a time. Too low / fits / too high out of ten.\n\n| World | {} (now) | {} | {} |\n|---|---|---|---|",
        SETS[0].name(),
        SETS[3].name(),
        SETS[4].name()
    );
    for ((name, _), runs) in worlds.iter().zip(done.chunks(WANTS.len() * 4)) {
        let _ = write!(out, "| {name} ");
        for dials in [SETS[0], SETS[3], SETS[4]] {
            let rules = dials.on(params.issuance.dose, 100);
            let (low, fit, high) = score(&rules, runs, |run| {
                run.decisions.iter().skip(1).map(|d| d.used).collect()
            });
            let _ = write!(out, "| {low} / {fit} / {high} ");
        }
        out.push_str("|\n");
    }
    Ok(())
}

fn switches(params: &Params, escrow: EscrowRules, out: &mut String) -> Result<(), Broken> {
    let kinds = [
        ("as now: full age, no extra", false, 1_000_000),
        ("working-age lid on (18 to 64 count as 18)", true, 1_000_000),
        ("elderly × 1.5", false, 1_500_000),
        ("elderly × 2", false, 2_000_000),
    ];
    let done = runs(&kinds, escrow, |&(_, lid, elderly)| {
        let mut params = frozen(params, 1);
        params.issuance.dose.working_age_lid = lid;
        params.issuance.dose.elderly_factor = Factor::from_ppm(elderly);
        (
            params,
            World {
                wants: 6_000,
                ..calm()
            },
        )
    })?;
    let _ = writeln!(
        out,
        "\n### Lid and elderly factor\n\nThe same world on step 1.\n\n| Switch | created in the last year | need | unused / empty |\n|---|---|---|---|"
    );
    for ((name, _, _), run) in kinds.iter().zip(&done) {
        let used = run.decisions.last().map(|d| d.used).unwrap_or_default();
        let _ = writeln!(
            out,
            "| {name} | {} Capita | {} % | {} % / {} % |",
            run.years.last().map_or(0, |y| y.issued / 100),
            run.need,
            in_percent(used.unspent_share()),
            in_percent(used.empty_share())
        );
    }
    Ok(())
}
