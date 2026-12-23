// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! `capita-host` – run services of Capita Money at home (hosting/README.md).

/// Like the standard one, but a reader that stops early (`| head`) is no
/// reason to fail.
macro_rules! println {
    ($($what:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($what)*);
    }};
}

use std::io::{BufRead as _, IsTerminal as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use capita_host::backup;
use capita_host::check::{self, State};
use capita_host::install::{self, Wishes};
use capita_host::machine::{said, Machine};
use capita_host::release;
use capita_host::services::SERVICES;
use capita_host::writer;

const USAGE: &str = "capita-host – run services of Capita Money at home

  capita-host services                        what can be hosted
  sudo ./capita-host install <service>...     from the unpacked package's folder
       --chain <file>          the chain's description (first node)
       --trial-chain           instead: a chain of your own, to try things out
       --profile full|writer|archive          what the node is for (full)
       --public                let other nodes connect to this one (open 30333 and 30334 in the router)
       --relay <https://...>   relay the mailbox is reached through (may be repeated)
       --domain <name>         domain of a relay
       --url <https://...>     where a share holder is reached
  capita-host check [--json]                  is all well? (sudo: looks at more)
  sudo capita-host update [--from <folder or https://...>]
                                              the newest version enough people have signed; goes back
                                              by itself if it does not run
  sudo capita-host update <package.tar.gz> --sha256 <hash>
                                              this package, by the hash the project publishes
  sudo capita-host back                       the version before
  sudo capita-host backup <file> [--passphrase-file <file>]
  sudo capita-host restore <file> [--passphrase-file <file>]
  sudo capita-host remove <service>... [--with-data]
  sudo capita-host writer-keys <0x account>   keys for a node that writes blocks, bound to your account

  --root <folder>   work in a folder instead of this computer (tests, images)";

struct Words {
    plain: Vec<String>,
    root: Option<PathBuf>,
    wishes: Wishes,
    sha256: Option<String>,
    from: Vec<String>,
    passphrase_file: Option<PathBuf>,
    json: bool,
    with_data: bool,
}

fn words() -> Result<Words, String> {
    let mut w = Words {
        plain: Vec::new(),
        root: None,
        wishes: Wishes::default(),
        sha256: None,
        from: Vec::new(),
        passphrase_file: None,
        json: false,
        with_data: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--root" => w.root = Some(PathBuf::from(value()?)),
            "--chain" => w.wishes.chain = Some(PathBuf::from(value()?)),
            "--trial-chain" => w.wishes.trial = true,
            "--profile" => w.wishes.profile = Some(value()?),
            "--public" => w.wishes.public = true,
            "--relay" => w.wishes.relays.push(value()?),
            "--domain" => w.wishes.domain = Some(value()?),
            "--url" => w.wishes.url = Some(value()?),
            "--sha256" => w.sha256 = Some(value()?),
            "--from" => w.from.push(value()?),
            "--passphrase-file" => w.passphrase_file = Some(PathBuf::from(value()?)),
            "--json" => w.json = true,
            "--with-data" => w.with_data = true,
            "--help" | "-h" => w.plain.push("help".into()),
            other if other.starts_with('-') => return Err(format!("unknown: {other}\n\n{USAGE}")),
            _ => w.plain.push(arg),
        }
    }
    Ok(w)
}

fn passphrase(w: &Words) -> Result<Option<String>, String> {
    let Some(file) = &w.passphrase_file else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(file).map_err(|e| said(file, &e))?;
    let text = text.trim().to_owned();
    if text.chars().count() < 12 {
        return Err("the passphrase needs at least 12 letters".into());
    }
    Ok(Some(text))
}

fn one_file(rest: &[String]) -> Result<&Path, String> {
    match rest {
        [file] => Ok(Path::new(file)),
        _ => Err(format!("one file, please\n\n{USAGE}")),
    }
}

fn run() -> Result<ExitCode, String> {
    let w = words()?;
    let machine = w
        .root
        .clone()
        .map_or_else(Machine::here, Machine::in_folder);
    let (command, rest) = w
        .plain
        .split_first()
        .map_or(("help", &[][..]), |(c, r)| (c.as_str(), r));
    let notes = match command {
        "services" => {
            for s in SERVICES {
                let who = if s.role { "role" } else { "everybody" };
                println!("{:<9} {who:<10} {}", s.name, s.about);
            }
            println!("\neverybody: useful from the first day. role: the community gives it, the chain lists it.");
            println!("The front desk (folder desk) goes on ordinary web space: desk/README.md.");
            Vec::new()
        }
        "install" => {
            let me = std::env::current_exe()
                .and_then(|p| p.canonicalize())
                .map_err(|e| e.to_string())?;
            let folder = me.parent().ok_or("this program lies nowhere")?;
            install::install(&machine, folder, rest, &w.wishes)?
        }
        "update" => {
            if rest.is_empty() && w.sha256.is_none() {
                release::update_signed(&machine, &w.from)?
            } else {
                let hash = w
                    .sha256
                    .as_deref()
                    .ok_or("--sha256 <hash>: the package's hash, as the project publishes it")?;
                install::update(&machine, one_file(rest)?, hash)?
            }
        }
        "back" => install::back(&machine)?,
        // Called by `update` in the version it turned to.
        "units" => install::units_again(&machine).map(|()| Vec::new())?,
        // Called as the mailbox's user, for its own folder.
        "texts" => match rest {
            [from, to] => {
                install::copy_texts(Path::new(from), Path::new(to)).map(|()| Vec::new())?
            }
            _ => return Err(USAGE.into()),
        },
        "writer-keys" => match rest {
            [account] => writer::keys(&machine, account)?,
            _ => return Err(format!("your account, please\n\n{USAGE}")),
        },
        "check" => {
            let found = check::all(&machine)?;
            if w.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&found).map_err(|e| e.to_string())?
                );
            } else {
                for f in &found {
                    let mark = match f.state {
                        State::Ok => "ok    ",
                        State::Look => "look  ",
                        State::Broken => "BROKEN",
                    };
                    println!("{mark}  {}", f.what);
                    if !f.advice.is_empty() {
                        println!("        -> {}", f.advice);
                    }
                }
            }
            let broken = found.iter().any(|f| f.state == State::Broken);
            return Ok(if broken {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            });
        }
        "backup" => {
            let file = one_file(rest)?;
            let given = passphrase(&w)?;
            let key = given.clone().map_or_else(backup::new_passphrase, Ok)?;
            // Before the work: whatever happens to it, no backup without its key.
            if given.is_none() {
                println!("Passphrase – write it down now, it is shown only once:\n\n    {key}\n");
            }
            backup::backup(&machine, file, &key)?
        }
        "restore" => {
            let key = match passphrase(&w)? {
                Some(key) => key,
                None => {
                    if std::io::stdin().is_terminal() {
                        eprint!("Passphrase: ");
                    }
                    let mut line = String::new();
                    std::io::stdin()
                        .lock()
                        .read_line(&mut line)
                        .map_err(|e| e.to_string())?;
                    line.trim().to_owned()
                }
            };
            backup::restore(&machine, one_file(rest)?, &key)?
        }
        "remove" => install::remove(&machine, rest, w.with_data)?,
        "help" => {
            println!("{USAGE}");
            Vec::new()
        }
        other => return Err(format!("unknown: {other}\n\n{USAGE}")),
    };
    for note in notes {
        println!("{note}");
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(problem) => {
            eprintln!("capita-host: {problem}");
            ExitCode::FAILURE
        }
    }
}
