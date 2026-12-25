// Capita Money – tool of a key holder
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! `capita-holder` – for one of several people who hold a key together
//! (docs/powers.md).

#![forbid(unsafe_code)]

use std::io::{BufRead as _, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use capita_holder::chain::{self, Node, Plan, State};
use capita_holder::{keys, release};
use capita_signers::{hex, public};

const USAGE: &str = "capita-holder – for one of several people who hold a key together

  capita-holder key <key file>                 make your key; prints the public half for the others
  capita-holder public <key file>              prints it again

On the chain (--node http://127.0.0.1:9944: a node of your own is best):
  capita-holder status                         who holds, what is proposed
  capita-holder accept <key file>              you are appointed and say yes
  capita-holder upgrade <key file> <runtime.wasm>   propose a new program for the chain
  capita-holder propose <key file> <0x call>   propose anything else
  capita-holder agree <key file> <plan>        after reading it
  capita-holder take-back <key file> <plan>    you no longer agree
  capita-holder run <key file> <plan>          once enough agree and the notice has passed
  capita-holder bring <runtime.wasm>           bring the program that was let in (needs no key)
  capita-holder hash <runtime.wasm>            the hash the chain knows a program by

New versions of the programs, after building them yourself (hosting/build.sh):
  capita-holder sign <key file> <hosting/dist/version> [--with <list signed by others>]

  capita-holder newest <hosting/dist/version>  name it on the chain, once enough have signed (needs no key)

  --yes   do not ask before signing";

struct Words {
    plain: Vec<String>,
    node: String,
    with: Option<String>,
    yes: bool,
}

fn words() -> Result<Words, String> {
    let mut w = Words {
        plain: Vec::new(),
        node: "http://127.0.0.1:9944".into(),
        with: None,
        yes: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--node" => w.node = value()?,
            "--with" => w.with = Some(value()?),
            "--yes" => w.yes = true,
            "--help" | "-h" => return Err(USAGE.into()),
            option if option.starts_with("--") => {
                return Err(format!("unknown option {option}\n\n{USAGE}"))
            }
            _ => w.plain.push(arg),
        }
    }
    Ok(w)
}

/// Says a time from now, in days and hours.
fn from_now(then: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let Some(left) = then.checked_sub(now).filter(|l| *l > 0) else {
        return "now".into();
    };
    let (days, rest) = (left / 86_400, left % 86_400);
    format!(
        "in {days} days {} hours {} minutes",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// The rules this program was built with.
fn rules() -> Result<capita_rulefile::RuleSet, String> {
    capita_rulefile::RuleSet::from_toml(include_str!("../../../rules/alpha.toml"))
        .map_err(|e| e.to_string())
}

/// The notice in them.
fn notice() -> Option<u64> {
    Some(rules().ok()?.holders.notice.value.0.secs())
}

fn show_plan(id: u32, plan: &Plan, state: &State) {
    let needed = state.circle.as_ref().map_or(0, |c| c.needed);
    println!("\nplan {id}: {}", chain::in_words(&plan.call));
    println!("    proposed by {}", hex(&plan.by));
    println!("    {} agree, {needed} needed:", plan.agreed.len());
    for who in &plan.agreed {
        println!("      {}", hex(who));
    }
    if let Some(since) = plan.enough_since {
        let all = state
            .circle
            .as_ref()
            .is_some_and(|c| c.people.len() == plan.agreed.len());
        println!(
            "    enough agree. It may run {}",
            if all {
                "now: all agree".to_owned()
            } else {
                notice().map_or_else(
                    || "after the notice".to_owned(),
                    |notice| {
                        format!(
                            "{} (by the notice in the rules of this version)",
                            from_now(since.saturating_add(notice))
                        )
                    },
                )
            }
        );
    }
    println!("    lapses {}", from_now(plan.until));
}

fn show(state: &State) {
    match &state.circle {
        None => println!("no holders in office: the one master key (sudo) decides"),
        Some(c) => {
            println!("{} holders, {} must agree:", c.people.len(), c.needed);
            for who in &c.people {
                println!("  {}", hex(who));
            }
        }
    }
    if let Some((circle, accepted)) = &state.appointed {
        println!(
            "\nappointed, in office once all have accepted ({} needed later):",
            circle.needed
        );
        for who in &circle.people {
            let said = if accepted.contains(who) {
                "accepted"
            } else {
                "not yet"
            };
            println!("  {} {said}", hex(who));
        }
    }
    if let Some(hash) = &state.let_in {
        println!(
            "\nLET IN, NOT BROUGHT YET: a new program for the chain, hash {}\n  Anybody can bring it. To stop it, let another one in.",
            hex(hash)
        );
    }
    for (id, plan) in &state.plans {
        show_plan(*id, plan, state);
    }
    if state.circle.is_some() && state.plans.is_empty() {
        println!("\nno open plan");
    }
}

fn sure(yes: bool, question: &str) -> Result<(), String> {
    if yes {
        return Ok(());
    }
    print!("{question} Type yes: ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.trim() == "yes" {
        Ok(())
    } else {
        Err("nothing signed".into())
    }
}

fn number(text: &str) -> Result<u32, String> {
    text.parse()
        .map_err(|_| format!("{text} is no plan's number"))
}

fn program(path: &str) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    // A plain or a compressed WebAssembly program.
    let known = [&b"\0asm"[..], &[82, 188, 83, 118, 70, 219, 142, 5][..]];
    if !known.iter().any(|begin| bytes.starts_with(begin)) {
        return Err(format!("{path} is no program for the chain"));
    }
    Ok(bytes)
}

fn run() -> Result<(), String> {
    let w = words()?;
    let node = Node::new(&w.node);
    let plain: Vec<&str> = w.plain.iter().map(String::as_str).collect();
    let sent = "it is in the chain. What it did: capita-holder status";
    match plain.as_slice() {
        ["key", file] => {
            println!("{}", keys::make(Path::new(file))?);
            eprintln!("Your key is in {file}. Whoever has the file can sign as you: keep it, and a copy, where only you can reach it.");
        }
        ["public", file] => println!("{}", public(&keys::read(Path::new(file))?)),
        ["hash", wasm] => println!("{}", hex(&chain::program_hash(&program(wasm)?))),
        ["status"] => show(&node.state()?),
        ["accept", file] => {
            let seed = keys::read(Path::new(file))?;
            let state = node.state()?;
            show(&state);
            let (circle, _) = state.appointed.ok_or("nobody is appointed at the moment")?;
            sure(
                w.yes,
                "\nYou take on this duty with exactly these people. Have you compared their keys?",
            )?;
            node.send(&seed, &chain::accept(&circle))?;
            println!("{sent}");
        }
        ["upgrade", file, wasm] => {
            let hash = chain::program_hash(&program(wasm)?);
            propose(&node, file, &chain::authorize_upgrade(&hash), w.yes)?;
            println!("{sent}\nTell the others which commit to build and compare.");
        }
        ["propose", file, call] => {
            propose(&node, file, &chain::bytes(call)?, w.yes)?;
            println!("{sent}");
        }
        ["agree", file, plan] => {
            let (seed, id) = (keys::read(Path::new(file))?, number(plan)?);
            let it = node.plan(id)?;
            show_plan(id, &it, &node.state()?);
            sure(w.yes, "\nYou agree to exactly this.")?;
            node.send(&seed, &chain::agree(id, &it.call))?;
            println!("{sent}");
        }
        ["take-back", file, plan] => {
            let (seed, id) = (keys::read(Path::new(file))?, number(plan)?);
            node.send(
                &seed,
                &chain::holders_call(chain::TAKE_BACK, &id.to_le_bytes()),
            )?;
            println!("{sent}");
        }
        ["run", file, plan] => {
            let (seed, id) = (keys::read(Path::new(file))?, number(plan)?);
            let it = node.plan(id)?;
            show_plan(id, &it, &node.state()?);
            sure(w.yes, "\nIt is done now, for everybody.")?;
            let rest = [&id.to_le_bytes()[..], &it.call].concat();
            node.send(&seed, &chain::holders_call(chain::RUN, &rest))?;
            println!("{sent}");
        }
        ["bring", wasm] => {
            node.submit(&chain::bring_program(&program(wasm)?))?;
            println!("handed to the node: the chain runs it from the next blocks on");
        }
        ["sign", file, folder] => {
            let seed = keys::read(Path::new(file))?;
            let with = w.with.as_deref().map(Path::new);
            let about = release::look(Path::new(folder), with)?;
            println!(
                "version {} (number {}), commit {}",
                about.version, about.number, about.commit
            );
            for (name, hash) in &about.files {
                println!("  {hash}  {name}");
            }
            sure(
                w.yes,
                "Signing says: I built these files myself from the published code of this commit, and the chain may name it as the newest version.",
            )?;
            let (list, signatures) = release::sign(&seed, Path::new(folder), with)?;
            println!(
                "version {} (commit {}) signed; {signatures} signatures in {folder}/{}",
                list.version,
                list.commit,
                capita_signers::release::FILE
            );
        }
        ["newest", folder] => {
            let (number, transaction) = release::naming(Path::new(folder), &rules()?)?;
            node.submit(&transaction)?;
            println!("handed to the node: the chain names version number {number}, unless it knows a newer one");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn propose(node: &Node, file: &str, call: &[u8], yes: bool) -> Result<(), String> {
    let seed = keys::read(Path::new(file))?;
    println!("you propose, and agree to: {}", chain::in_words(call));
    sure(yes, "")?;
    node.send(&seed, &chain::holders_call(chain::PROPOSE, call))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
