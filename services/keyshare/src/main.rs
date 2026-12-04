// Capita Money – capita-keyshare-service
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

//! `capita-keyshare` – a share holder of the person key (ADR 0038).
//!
//! ```text
//! capita-keyshare seed <file>                          a new secret seed (holder or identity service), mode 600
//! capita-keyshare public <seed file> <index> <url>     the holder as a session lists it (JSON)
//! capita-keyshare client-key <seed file>               an identity service's public key, for the holders' lists
//! capita-keyshare session <t> <holder.json>... [--from <record.json>]
//!                                                      a session (JSON): new key, or the key of the record handed on
//! capita-keyshare plan <session.json> <board url> <minutes per round>
//!                                                      the ceremony (JSON), its rounds from now, with a fresh
//!                                                      session id (deals of an earlier try never count)
//! capita-keyshare ceremony <seed file> <plan.json> <share out> <record out> --rules <rules file> [--old-share <file>] [--open]
//!                                                      this party's part; refuses a session the rules do not ask
//!                                                      for; --open: this holder hosts the board
//! capita-keyshare whole <person-key secret file> <seed file> <url> <record out> <share out>
//!                                                      the one secret of an identity service as a key of one holder,
//!                                                      to hand on to share holders (same person keys)
//! capita-keyshare record <record.json>                 what a key record says
//! capita-keyshare ask <record.json> <client seed file> <input> [--local <person-key secret file>]
//!                                                      the person key of `input` through the holders (a check
//!                                                      of a running key); --local: and from the one secret, compared
//! capita-keyshare serve <configuration file>           run the holder
//! ```

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use capita_keyshare::eval::{random32, scalar_of_local_secret};
use capita_keyshare::{BadAnswer, Holder, KeyRecord, Session, ThresholdKey};
use capita_keyshare_service::board::Plan;
use capita_keyshare_service::ceremony::{run as take_part, Part, SystemClock};
use capita_keyshare_service::client::{HttpBoard, HttpHolders};
use capita_keyshare_service::config::{
    private, read_holder, read_record, read_seed, read_share, session_fits_rules, write_public,
    write_secret, write_share, Config,
};
use capita_keyshare_service::{hex, unhex};
use capita_person_key::{KeyService, LocalKey};
use capita_rulefile::RuleSet;
use zeroize::Zeroizing;

const USAGE: &str = "usage: capita-keyshare seed|public|client-key|session|plan|ceremony|whole|record|ask|serve … (see the source's head)";

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn print(value: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn describe(record: &KeyRecord) {
    println!("key id      {}", hex(&record.key_id()));
    println!(
        "threshold   {} of {}",
        record.threshold,
        record.holders.len()
    );
    for h in &record.holders {
        println!(
            "holder {:>3}  {}  {}",
            h.holder.index,
            if h.confirmation.is_some() {
                "confirmed  "
            } else {
                "unconfirmed"
            },
            h.holder.url
        );
    }
}

/// The one secret of an identity service (`keys.person_key_secret_file`):
/// hexadecimal, mode 600.
fn local_secret(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    private(path)?;
    let text = Zeroizing::new(
        std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
    );
    unhex(text.trim())
        .map(Zeroizing::new)
        .ok_or_else(|| format!("{}: not hexadecimal", path.display()))
}

/// The parties' signing keys, to compare by other means (phone, in
/// person) with what each holder printed for itself: whoever writes the
/// session could list holders of its own.
fn parties(plan: &Plan) {
    for h in plan.dealers() {
        eprintln!("dealer {:>3}  {}  {}", h.index, hex(&h.sign), h.url);
    }
    for h in &plan.session.holders {
        eprintln!("holder {:>3}  {}  {}", h.index, hex(&h.sign), h.url);
    }
    eprintln!("compare these signing keys with the holders before going on");
}

fn left_out(bad: &BadAnswer) {
    eprintln!(
        "capita-keyshare: holder {} left out: {}",
        bad.holder, bad.why
    );
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize| args.get(n).map(String::as_str).ok_or(USAGE);
    match arg(0)? {
        "seed" => {
            let seed = Zeroizing::new(hex(&random32()));
            write_secret(Path::new(arg(1)?), &format!("{}\n", seed.as_str()))
        }
        "public" => {
            let me = read_holder(Path::new(arg(1)?))?;
            let index: u16 = arg(2)?.parse().map_err(|_| "index: 1 … 65535")?;
            if index == 0 {
                return Err("index: 1 … 65535".into());
            }
            let card = me.public(index, arg(3)?);
            eprintln!(
                "signing key {} – give it the other holders by other means (phone, in person)",
                hex(&card.sign)
            );
            print(&card)
        }
        "client-key" => {
            let seed = read_seed(Path::new(arg(1)?))?;
            let key = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key();
            println!("{}", hex(key.as_bytes()));
            Ok(())
        }
        "session" => {
            let threshold: u16 = arg(1)?.parse().map_err(|_| "threshold: a number")?;
            let mut holders: Vec<Holder> = Vec::new();
            let mut from = None;
            let mut rest = args.iter().skip(2);
            while let Some(a) = rest.next() {
                if a == "--from" {
                    let path = rest.next().ok_or(USAGE)?;
                    from = Some(read_record(Path::new(path))?);
                } else {
                    holders.push(read_json(a)?);
                }
            }
            holders.sort_by_key(|h| h.index);
            let session = Session {
                id: random32(),
                threshold,
                holders,
                from,
            };
            session.check().map_err(|e| e.to_string())?;
            print(&session)
        }
        "plan" => {
            let mut session: Session = read_json(arg(1)?)?;
            // every plan its own session: a retry never takes up the deals
            // of an earlier one
            session.id = random32();
            let minutes: u64 = arg(3)?.parse().map_err(|_| "minutes: a number")?;
            let round = minutes.saturating_mul(60);
            let deal_by = capita_keyshare_service::now().saturating_add(round);
            let complain_by = deal_by.saturating_add(round);
            let plan = Plan {
                session,
                board: arg(2)?.to_owned(),
                deal_by,
                complain_by,
                confirm_by: complain_by.saturating_add(round),
            };
            plan.check()?;
            eprintln!("ceremony {}", hex(&plan.id()));
            parties(&plan);
            print(&plan)
        }
        "ceremony" => {
            let me = read_holder(Path::new(arg(1)?))?;
            let plan: Plan = read_json(arg(2)?)?;
            let (share_out, record_out) = (Path::new(arg(3)?), Path::new(arg(4)?));
            for out in [share_out, record_out] {
                if out.exists() {
                    return Err(format!("{}: exists; not overwritten", out.display()));
                }
            }
            let mut old = None;
            let mut open_board = false;
            let mut rules = None;
            let mut rest = args.iter().skip(5);
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--open" => open_board = true,
                    "--old-share" => {
                        old = Some(read_share(Path::new(rest.next().ok_or(USAGE)?))?);
                    }
                    "--rules" => rules = Some(rest.next().ok_or(USAGE)?),
                    _ => return Err(USAGE.into()),
                }
            }
            let rules = rules.ok_or("--rules <rules file>: the session must be what the rules ask for (keyshare.threshold of keyshare.holders)")?;
            let text = std::fs::read_to_string(rules).map_err(|e| format!("{rules}: {e}"))?;
            let set = RuleSet::from_toml(&text).map_err(|e| format!("{rules}: {e}"))?;
            session_fits_rules(&plan.session, &set)?;
            eprintln!("ceremony {}", hex(&plan.id()));
            parties(&plan);
            let log = |line: &str| eprintln!("capita-keyshare: {line}");
            let part = Part {
                plan: &plan,
                me: &me,
                old: old.as_ref(),
                open_board,
                log: &log,
            };
            let board = HttpBoard::new(&plan.board, Duration::from_secs(10));
            let clock = SystemClock {
                poll: Duration::from_secs(1),
            };
            let done = take_part(&part, &board, &clock)?;
            if let Some(share) = &done.share {
                write_share(share_out, share)?;
            }
            let json = serde_json::to_string_pretty(&done.record).map_err(|e| e.to_string())?;
            write_public(record_out, &format!("{json}\n"))?;
            describe(&done.record);
            match &done.share {
                Some(share) => {
                    println!("share of holder {} in {}", share.index, share_out.display())
                }
                None => println!("no share for this party"),
            }
            Ok(())
        }
        "whole" => {
            let secret = local_secret(Path::new(arg(1)?))?;
            let scalar = Zeroizing::new(
                scalar_of_local_secret(&secret).map_err(|_| "the secret: at least 32 bytes")?,
            );
            let me = read_holder(Path::new(arg(2)?))?;
            let (record, share) = KeyRecord::whole(&scalar, &me, arg(3)?);
            let json = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?;
            write_share(Path::new(arg(5)?), &share)?;
            write_public(Path::new(arg(4)?), &format!("{json}\n"))?;
            describe(&record);
            Ok(())
        }
        "record" => {
            describe(&read_record(Path::new(arg(1)?))?);
            Ok(())
        }
        "ask" => {
            let record_file = arg(1)?;
            let record = read_record(Path::new(record_file))?;
            let client = read_seed(Path::new(arg(2)?))?;
            let input = arg(3)?.as_bytes();
            let key = ThresholdKey::new(
                record,
                &client,
                HttpHolders::new(Duration::from_secs(10)),
                left_out,
            )
            .map_err(|e| format!("{record_file}: {e}"))?;
            let shared = key
                .evaluate(input)
                .map_err(|e| format!("the holders: {e:?}"))?;
            println!("shared      {}", hex(&shared));
            if arg(4).ok() == Some("--local") {
                let secret = local_secret(Path::new(arg(5)?))?;
                let local = LocalKey::from_secret(&secret)
                    .map_err(|_| "the secret: at least 32 bytes")?
                    .evaluate(input)
                    .map_err(|e| format!("{e:?}"))?;
                println!("local       {}", hex(&local));
                if local != shared {
                    return Err("the holders' key is not the one secret's key".into());
                }
                println!("the same");
            }
            Ok(())
        }
        "serve" => {
            let config = Config::load(Path::new(arg(1)?))?;
            let node = config.node()?;
            let (_, info) = node.handle("GET", "/v1/info", &[]);
            eprintln!("capita-keyshare: {info}");
            capita_keyshare_service::http::serve(&node, &config.listen)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("capita-keyshare: {problem}");
            ExitCode::FAILURE
        }
    }
}
