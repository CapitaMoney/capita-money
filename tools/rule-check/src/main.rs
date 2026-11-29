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

//! `rule-check compare`: the named versions of the open payout formulas
//! side by side (ADR 0037), as Markdown.
//!
//! ```text
//! cargo run -p capita-rule-check -- compare
//! cargo run -p capita-rule-check -- compare --rules rules/dev-fast.toml --members 1000 --years 3
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use capita_rulefile::RuleSet;

const USAGE: &str = "usage: rule-check compare [--rules FILE] [--members N,N,…] [--years N]
  --rules    rules file (default: rules/alpha.toml of this repository)
  --members  member counts (default: 100,1000,100000)
  --years    years to run (default: 5)";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("rule-check: {problem}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<String, String> {
    let mut args = args.into_iter();
    if args.next().as_deref() != Some("compare") {
        return Err("the one command is \"compare\"".into());
    }
    let mut rules = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let mut members = vec![100, 1_000, 100_000];
    let mut years = 5;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--rules" => rules = PathBuf::from(value),
            "--members" => {
                members = value
                    .split(',')
                    .map(|n| n.trim().replace('_', "").parse::<u32>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| "--members: whole numbers, comma-separated".to_owned())?;
            }
            "--years" => {
                years = value
                    .parse::<u32>()
                    .ok()
                    .filter(|y| (1..=50).contains(y))
                    .ok_or("--years: 1 to 50")?;
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let set = RuleSet::read(&rules).map_err(|e| e.to_string())?;
    let params = set.params().map_err(|e| e.to_string())?;
    let mut text = format!(
        "# Rule check: payout formulas compared\n\nRules file `{}` (set `{}`, params_version {}).\n\n",
        rules
            .file_name()
            .map_or_else(|| rules.display().to_string(), |f| f.to_string_lossy().into_owned()),
        set.set.name,
        set.set.params_version,
    );
    text.push_str(
        &capita_rule_check::compare(&params.issuance, &members, years)
            .map_err(|e| format!("{e:?}"))?,
    );
    Ok(text)
}
