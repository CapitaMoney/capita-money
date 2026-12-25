// Capita Money – capita-works
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The copyright check.
//!
//! ```text
//! capita-works <configuration file>       run the service
//! capita-works <configuration file> key   print the public key (for the ledger's list)
//! capita-works compare <file> <file>      how alike two files are
//! ```

use std::path::Path;
use std::process::ExitCode;

use capita_goods::registry::{Match, Print};
use capita_prints::Prints;
use capita_works_service::config::Config;
use capita_works_service::hex;
use capita_works_service::http::serve;
use capita_works_service::reader::{read_one_file, CHECKED, READ};

const USAGE: &str =
    "usage: capita-works <configuration file> [key] | capita-works compare <file> <file>";

/// Any two different things agree this little that it is worth telling.
fn compare(a: &str, b: &str) -> Result<(), String> {
    let read = |path: &str| {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        Prints::of(&bytes).map_err(|e| format!("{path}: {e}"))
    };
    let set = capita_rulefile::RuleSet::from_toml(include_str!("../../../rules/alpha.toml"))
        .map_err(|e| e.to_string())?;
    let rules = set.goods.params().map_err(|e| e.to_string())?;
    match read(a)?.matches(&read(b)?, &rules) {
        Some(Match::SameFile) => println!("the same file"),
        Some(Match::Similar(share)) => println!("alike: {} %", share.ppm() / 10_000),
        None => println!("not alike"),
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [READ] => read_one_file(false),
        [READ, CHECKED] => read_one_file(true),
        ["compare", a, b] => compare(a, b),
        [config] => {
            let config = Config::load(Path::new(config))?;
            serve(&config.checker()?, &config.listen)
        }
        [config, "key"] => {
            let checker = Config::load(Path::new(config))?.checker()?;
            println!("public key (Ed25519)  0x{}", hex(&checker.public_key()));
            println!("service number        {}", checker.number());
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("capita-works: {problem}");
            ExitCode::FAILURE
        }
    }
}
