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

use capita_trustee::{
    answer, check, close, count, deal, hex, index_of, join, jury, status, unhex, Fail, Rpc, Secrets,
};
use clap::{Parser, Subcommand};
use rand::rngs::OsRng;

/// A trustee of the secret ballot: box key, deal, share check and
/// complaints, answers, count. The app's trustee screen does the same.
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
    /// Step 3: open the own boxes, check the shares; complain about the
    /// dealers whose share is wrong.
    Check {
        /// The council.
        #[arg(long)]
        council: u32,
    },
    /// Step 4: answer the complaints against the own deal (the shares owed,
    /// in public; the chain checks them).
    Answer {
        /// The council.
        #[arg(long)]
        council: u32,
    },
    /// End a step whose time is over: who did not act is left out (anyone
    /// may send it).
    Close {
        /// The council.
        #[arg(long)]
        council: u32,
    },
    /// Step 5: decrypt a closed poll with the share; counts once enough
    /// trustees did.
    Count {
        /// The council.
        #[arg(long)]
        council: u32,
        /// The poll.
        #[arg(long)]
        poll: u32,
    },
    /// Open the own part of the sum of a jury's answers, once everybody on it
    /// has answered (ADR 0196).
    Jury {
        /// The council.
        #[arg(long)]
        council: u32,
        /// What the case is about, as the ledger writes it (hex).
        #[arg(long)]
        subject: String,
    },
    /// Where a council stands: step, trustees left out, complaints.
    Status {
        /// The council.
        #[arg(long)]
        council: u32,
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
            let again = me.deal.is_some();
            let (dealt, call) = deal(&chain, &me, &mut OsRng)?;
            save(&cli.dir, &dealt)?;
            if again {
                println!("The same deal as before (not on the chain yet): send it.");
            } else {
                println!(
                    "Deal of trustee {} of council {council}; the polynomial is forgotten, \
                     the shares it gave are kept until the key stands (for complaints).",
                    me.index
                );
            }
            send(&call);
        }
        Step::Check { council } => {
            let me = load(&cli.dir, council)?;
            let (checked, call, complaints) = check(&chain, &me)?;
            save(&cli.dir, &checked)?;
            if complaints.is_empty() {
                println!("All shares good.");
            } else {
                println!(
                    "The shares of dealers {complaints:?} do NOT match: this call complains. \
                     Each must answer with the share in public, or is left out."
                );
            }
            send(&call);
        }
        Step::Answer { council } => {
            let me = load(&cli.dir, council)?;
            match answer(&chain, &me)? {
                Some(call) => {
                    println!(
                        "The answers to the complaints against trustee {}'s deal \
                         (checked against the chain first).",
                        me.index
                    );
                    send(&call);
                }
                None => println!("No complaint against this trustee's deal is open."),
            }
        }
        Step::Close { council } => {
            let call = close(&chain, council)?;
            println!("The step's time is over: this call ends it (any account may send it).");
            send(&call);
        }
        Step::Count { council, poll } => {
            let me = load(&cli.dir, council)?;
            let (with_share, call, counts) = count(&chain, &me, poll, &mut OsRng)?;
            if with_share != me {
                save(&cli.dir, &with_share)?;
                println!("The share of the election key matches the chain; it is kept.");
            }
            match counts {
                Some(c) => println!("Counts of poll {poll}: {c:?} – this call publishes them."),
                None => println!("Too few trustees decrypted yet: this call adds the own part."),
            }
            send(&call);
        }
        Step::Jury { council, subject } => {
            let me = load(&cli.dir, council)?;
            let (with_share, call) = jury(&chain, &me, &unhex(&subject)?, &mut OsRng)?;
            if with_share != me {
                save(&cli.dir, &with_share)?;
                println!("The share of the election key matches the chain; it is kept.");
            }
            send(&call);
        }
        Step::Status { council } => {
            for line in status(&chain, council)? {
                println!("{line}");
            }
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
