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

//! `economy`: simulated worlds on the real rules (ADR 0080).
//!
//! ```text
//! cargo run --release -p capita-economy -- ladder
//! cargo run --release -p capita-economy -- run --people 1000000 --years 20
//! ```

#![allow(clippy::arithmetic_side_effects)]

use std::path::PathBuf;
use std::process::ExitCode;

use capita_economy::people::World;
use capita_economy::report::{in_percent, ladder, ladder_rules, live, past};
use capita_rulefile::RuleSet;

const USAGE: &str = "usage: economy ladder [--part NAME] [--rules FILE]
       economy past [--rules FILE]
       economy run [--people N] [--years N] [--wants CAPITA] [--seed N] [--rules FILE]
  ladder  the tables of docs/payout-ladder-values.md, as Markdown; --part: one of
          worlds leftover groups sizes dates shocks guesses switches
  past    the tables of docs/adr/0120: what the years of life before the check bring
  run     one world, year by year; stops at the first cent too many or too few";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("economy: {problem}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<String, String> {
    let mut args = args.into_iter();
    let command = args.next().ok_or("no command")?;
    let mut rules = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let mut world = World::middle();
    let mut part = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = || {
            value
                .replace('_', "")
                .parse::<u32>()
                .map_err(|_| format!("{flag}: a whole number"))
        };
        match flag.as_str() {
            "--rules" => rules = PathBuf::from(&value),
            "--people" => world.people = number()?.clamp(10, 5_000_000),
            "--years" => world.years = number()?.clamp(1, 60),
            "--wants" => world.wants = u64::from(number()?) * 100,
            "--part" => part = Some(value.clone()),
            "--seed" => world.seed = u64::from(number()?),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let set = RuleSet::read(&rules).map_err(|e| e.to_string())?;
    let (params, escrow) = ladder_rules(&set)?;
    match command.as_str() {
        "ladder" => ladder(&params, escrow, part.as_deref()).map_err(|b| b.0),
        "past" => past(&set),
        "run" => {
            let run = live(&params, escrow, world).map_err(|b| b.0)?;
            let mut text = String::from(
                "year | created | burnt | spent | wished, not paid | payouts | payments (Capita)\n",
            );
            for (i, y) in run.years.iter().enumerate() {
                text.push_str(&format!(
                    "{:4} | {} | {} | {} | {} | {} | {}\n",
                    i + 1,
                    y.issued / 100,
                    y.burnt / 100,
                    y.spent / 100,
                    y.missed / 100,
                    y.payouts,
                    y.trips
                ));
            }
            for d in &run.decisions {
                text.push_str(&format!(
                    "day {}: {} active, {} % unused, {} % empty: {:?}, step {}\n",
                    d.day,
                    d.used.members,
                    in_percent(d.used.unspent_share()),
                    in_percent(d.used.empty_share()),
                    d.signal,
                    d.step.cents() / 100
                ));
            }
            text.push_str(&format!(
                "{} people ever, {} members counted, {} of them alive and verified; {} Capita exist, every cent accounted for\n",
                run.people,
                run.members.0,
                run.members.1,
                run.supply / 100
            ));
            Ok(text)
        }
        other => Err(format!("unknown command {other}")),
    }
}
