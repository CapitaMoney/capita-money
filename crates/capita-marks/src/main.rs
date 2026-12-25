// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-marks` – personal copies and fingerprints from the command line,
//! for the market service and for checking a leaked file by hand.
//!
//! ```text
//! capita-marks fingerprint book.epub
//! capita-marks compare original.epub found.epub
//! capita-marks payload --secret service.key --sale 7KQF-3MZD
//! capita-marks mark --secret service.key --sale 7KQF-3MZD book.epub copy.epub
//! capita-marks read found.epub
//! capita-marks trace original.mp3 found.m4a payloads.txt
//! ```
//! Output is JSON on standard output.

use capita_goods::fingerprint::Fingerprint;
use capita_marks::payload::Mark;
use capita_marks::{carries, differences, fingerprint, personalise, read, Kind};
use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;

/// Personal copies of sold digital goods and the fingerprints of a work.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Exact hash and text print of a file.
    Fingerprint {
        /// The file.
        file: PathBuf,
    },
    /// How alike two files are.
    Compare {
        /// The first file.
        a: PathBuf,
        /// The second file.
        b: PathBuf,
    },
    /// The payload a sale's copies carry.
    Payload {
        #[command(flatten)]
        sale: Sale,
    },
    /// Writes the personal copy of a file for a sale.
    Mark {
        #[command(flatten)]
        sale: Sale,
        /// The original.
        input: PathBuf,
        /// Where the personal copy goes.
        output: PathBuf,
    },
    /// Whose copy of a picture, a sound or a film it is, beside the original.
    Trace {
        /// The original.
        original: PathBuf,
        /// The copy that was found.
        copy: PathBuf,
        /// All sales, one a line: the id, and the generation of the licence
        /// after a blank if it is not 0.
        sales: PathBuf,
        /// File with the secret of the market service.
        #[arg(long)]
        secret: PathBuf,
    },
    /// Reads the marks of a file.
    Read {
        /// The file.
        file: PathBuf,
    },
}

#[derive(clap::Args)]
struct Sale {
    /// File with the secret of the market service (at least 32 bytes).
    #[arg(long)]
    secret: PathBuf,
    /// Id of the sale.
    #[arg(long)]
    sale: String,
    /// Generation of the licence: 0 for the buyer, +1 for each gift.
    #[arg(long, default_value_t = 0)]
    generation: u8,
}

impl Sale {
    fn mark(&self) -> Result<Mark, String> {
        let secret =
            std::fs::read(&self.secret).map_err(|e| format!("{}: {e}", self.secret.display()))?;
        Mark::for_sale(&secret, &self.sale, self.generation)
    }
}

fn load(path: &PathBuf) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn print_json(kind: Kind, f: &Fingerprint) -> serde_json::Value {
    json!({
        "kind": kind,
        "sha256": f.hash.to_string(),
        "text_print": f.text.map(|t| t.0.to_vec()),
    })
}

fn run(cli: Cli) -> Result<serde_json::Value, String> {
    match cli.command {
        Command::Fingerprint { file } => {
            let (kind, f) = fingerprint(&load(&file)?).map_err(|e| e.to_string())?;
            Ok(print_json(kind, &f))
        }
        Command::Compare { a, b } => {
            let (_, fa) = fingerprint(&load(&a)?).map_err(|e| e.to_string())?;
            let (_, fb) = fingerprint(&load(&b)?).map_err(|e| e.to_string())?;
            let similarity = match (fa.text, fb.text) {
                (Some(x), Some(y)) => Some(x.similarity(&y).ppm()),
                _ => None,
            };
            Ok(json!({
                "same_file": fa.hash == fb.hash,
                "text_similarity_ppm": similarity,
            }))
        }
        Command::Payload { sale } => Ok(json!({ "payload": sale.mark()?.payload.to_string() })),
        Command::Mark {
            sale,
            input,
            output,
        } => {
            let mark = sale.mark()?;
            let original = load(&input)?;
            let copy = personalise(&original, &mark).map_err(|e| e.to_string())?;
            if !carries(&original, &copy, &mark).map_err(|e| e.to_string())? {
                return Err("the mark would not be found in this file".into());
            }
            std::fs::write(&output, copy).map_err(|e| format!("{}: {e}", output.display()))?;
            Ok(json!({ "payload": mark.payload.to_string(), "output": output }))
        }
        Command::Trace {
            original,
            copy,
            sales,
            secret,
        } => {
            let secret = load(&secret)?;
            let list =
                std::fs::read_to_string(&sales).map_err(|e| format!("{}: {e}", sales.display()))?;
            let of = |line: &str| {
                let (sale, generation) = line.rsplit_once(' ').unwrap_or((line, "0"));
                let generation = generation.parse().map_err(|e| format!("{line}: {e}"))?;
                Mark::for_sale(&secret, sale, generation)
            };
            let list = list.lines().map(str::trim).filter(|l| !l.is_empty());
            let sales = list.map(of).collect::<Result<Vec<_>, _>>()?;
            let cells = differences(&load(&original)?, &load(&copy)?).map_err(|e| e.to_string())?;
            let found = cells.trace(&sales);
            let named: Vec<_> = found
                .sales
                .iter()
                .map(|(p, score)| json!({ "payload": p.to_string(), "score": score }))
                .collect();
            Ok(json!({
                "cells": found.cells,
                "needed": found.needed,
                "best": found.best,
                "sales": named,
            }))
        }
        Command::Read { file } => {
            let r = read(&load(&file)?).map_err(|e| e.to_string())?;
            let found: Vec<_> = r
                .found
                .iter()
                .map(|f| json!({ "layer": f.layer, "payload": f.payload.to_string() }))
                .collect();
            Ok(json!({
                "payload": r.payload.map(|p| p.to_string()),
                "mixed": r.mixed,
                "found": found,
            }))
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(v) => {
            println!("{v:#}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("capita-marks: {e}");
            ExitCode::FAILURE
        }
    }
}
