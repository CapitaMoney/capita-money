// Capita Money – capita-trustee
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

//! The trustee tool on the command line (ADR 0035). Each step reads the
//! chain, keeps the trustee's secrets in its folder and prints the call data
//! the trustee sends from its own account – in polkadot.js Apps:
//! Developer → Extrinsics → Decode, paste, submit with the trustee account.
//! The tool never holds the account's key.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use capita_trustee::{check, count, deal, hex, index_of, join, unhex, Fail, Rpc, Secrets};
use clap::{Parser, Subcommand};
use rand::rngs::OsRng;

/// A trustee of the secret ballot: box key, deal, share check, count.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// The node of the test network (JSON-RPC over HTTP).
    #[arg(long, global = true, default_value = "http://127.0.0.1:9944")]
    rpc: String,
    /// The folder of this trustee's secrets: one file per council.
    #[arg(long, global = true, default_value = "capita-trustee")]
    dir: PathBuf,
    #[command(subcommand)]
    step: Step,
}

#[derive(Subcommand)]
enum Step {
    /// Step 1: a box key for the council (the others seal shares with it).
    Join {
        /// The council.
        #[arg(long)]
        council: u32,
        /// This trustee's account (public key, 32 bytes hex).
        #[arg(long)]
        account: String,
    },
    /// Step 2: the deal, once all trustees joined.
    Deal {
        /// The council.
        #[arg(long)]
        council: u32,
    },
    /// Step 3: open the own boxes, check the shares, keep the sum.
    Check {
        /// The council.
        #[arg(long)]
        council: u32,
    },
    /// Step 4: decrypt a closed poll with the share; counts once enough
    /// trustees did.
    Count {
        /// The council.
        #[arg(long)]
        council: u32,
        /// The poll.
        #[arg(long)]
        poll: u32,
    },
}

fn file(dir: &Path, council: u32) -> PathBuf {
    dir.join(format!("council-{council}.json"))
}

fn load(dir: &Path, council: u32) -> Result<Secrets, Fail> {
    let path = file(dir, council);
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("{}: {e} (run `join` first)", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes the secrets beside, readable by the owner only, then swaps them
/// in: a cut mid-way leaves the old file whole.
fn save(dir: &Path, secrets: &Secrets) -> Result<(), Fail> {
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = file(dir, secrets.council);
    let fresh = path.with_extension("json.new");
    let text = serde_json::to_string_pretty(secrets).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&fresh);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options
        .open(&fresh)
        .map_err(|e| format!("{}: {e}", fresh.display()))?;
    out.write_all(text.as_bytes())
        .and_then(|()| out.sync_all())
        .map_err(|e| format!("{}: {e}", fresh.display()))?;
    fs::rename(&fresh, &path).map_err(|e| format!("{}: {e}", path.display()))
}

fn send(call: &[u8]) {
    println!("Call data – polkadot.js Apps: Developer → Extrinsics → Decode, paste, submit with the trustee account:");
    println!("{}", hex(call));
}

fn run(cli: Cli) -> Result<(), Fail> {
    let chain = Rpc { url: cli.rpc };
    match cli.step {
        Step::Join { council, account } => {
            let path = file(&cli.dir, council);
            if path.exists() {
                return Err(format!(
                    "{}: already joined – a second box key would orphan the first",
                    path.display()
                ));
            }
            let account: [u8; 32] = unhex(&account)?
                .try_into()
                .map_err(|_| "the account takes 32 bytes")?;
            let index = index_of(&chain, council, &account)?;
            let (secrets, call) = join(&chain, council, index, &mut OsRng)?;
            save(&cli.dir, &secrets)?;
            println!(
                "Trustee {index} of council {council}; box secret kept in {}.",
                path.display()
            );
            send(&call);
        }
        Step::Deal { council } => {
            let me = load(&cli.dir, council)?;
            let call = deal(&chain, &me, &mut OsRng)?;
            println!(
                "Deal of trustee {} of council {council}; the polynomial is forgotten.",
                me.index
            );
            send(&call);
        }
        Step::Check { council } => {
            let me = load(&cli.dir, council)?;
            let (checked, call) = check(&chain, &me)?;
            if checked.share.is_some() {
                save(&cli.dir, &checked)?;
                println!("All shares good; the share of the election key is kept.");
            } else {
                println!("A share does NOT match its dealer: sending this stops the council (it never counts).");
            }
            send(&call);
        }
        Step::Count { council, poll } => {
            let me = load(&cli.dir, council)?;
            let (call, counts) = count(&chain, &me, poll, &mut OsRng)?;
            match counts {
                Some(c) => println!("Counts of poll {poll}: {c:?} – this call publishes them."),
                None => println!("Too few trustees decrypted yet: this call adds the own part."),
            }
            send(&call);
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capita-trustee: {e}");
            ExitCode::FAILURE
        }
    }
}
