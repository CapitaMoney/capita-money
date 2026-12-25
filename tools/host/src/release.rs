// Capita Money – hosting kit
// SPDX-License-Identifier: AGPL-3.0-only

//! A newer version, found by the kit itself (ADR 0102). Several people have
//! built it, each for themselves, and signed the list of its files; how many
//! must have signed, and who, stands in the rules of the version that is
//! installed. Where the files lie does not matter: a place can hold back a
//! version, it cannot make one.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use capita_rulefile::RuleSet;
use capita_signers::release::{List, Newest, SignedList, FILE};
use capita_signers::unhex;

use crate::check::ask_newest;
use crate::install::{current, update, Notes};
use crate::machine::{said, Machine, PROGRAMS};
use crate::package::{self, hash_file, processor};

/// Largest list read.
const MOST_LIST: u64 = 1024 * 1024;
/// Largest package fetched.
const MOST_PACKAGE: u64 = 1024 * 1024 * 1024;

/// Longest time for a package: slow lines at home are fine.
const MOST_TIME: Duration = Duration::from_secs(2 * 3600);

/// Looks for the newest signed version and updates to it. `from`: a folder
/// or addresses to look at instead of the places the rules name; the
/// signatures count all the same.
///
/// # Errors
/// Nobody signs versions yet, no place answers, too few have signed.
pub fn update_signed(machine: &Machine, from: &[String]) -> Result<Notes, String> {
    update_known(machine, from, ask_newest(machine))
}

/// The same; `chain` is what the chain says about the newest version. A place
/// that keeps quiet about a version is found out by it, and of two lists with
/// the same number only the one the chain names is taken.
///
/// # Errors
/// As [`update_signed`]; the places offer something else than the chain names.
pub fn update_known(
    machine: &Machine,
    from: &[String],
    chain: Option<Newest>,
) -> Result<Notes, String> {
    machine.may_change()?;
    if current(machine).is_none() {
        return Err("nothing is installed yet: capita-host install".into());
    }
    let now = machine.at(format!("{PROGRAMS}/now"));
    let have = package::List::read(&now)?;
    let file = now.join("rules/alpha.toml");
    let text = fs::read_to_string(&file).map_err(|e| said(&file, &e))?;
    let rules = RuleSet::from_toml(&text)
        .map_err(|e| e.to_string())?
        .release;
    let trusted: Vec<[u8; 32]> = rules
        .signers
        .value
        .iter()
        .filter_map(|k| unhex(k))
        .collect();
    if trusted.is_empty() {
        return Err("nobody is named yet who signs new versions; with the hash the project publishes: capita-host update <package> --sha256 <hash>".into());
    }
    let places = if from.is_empty() {
        rules.places.value
    } else {
        from.to_vec()
    };
    let mut why = Vec::new();
    let mut found: Vec<(List, String)> = Vec::new();
    for place in places {
        match fetch_list(&place).and_then(|l| {
            let list = l.proven(&trusted, rules.needed.value)?;
            match chain {
                Some(c) if c.number == list.number && c.list != l.hash() => Err(format!(
                    "its list of version {} is not the one the chain names",
                    list.version
                )),
                _ => Ok(list),
            }
        }) {
            Ok(list) => found.push((list, place)),
            Err(e) => why.push(format!("{place}: {e}")),
        }
    }
    let newest = found.iter().map(|(l, _)| l.number).max();
    let held_back = chain
        .map(|c| c.number)
        .filter(|n| *n > have.number && newest.is_none_or(|found| found < *n))
        .map(|n| {
            format!(
                "the chain names version number {n}, and none of these places offers it: somebody holds it back, or it is still on its way. If this stays so, get it from other people: capita-host update --from <folder or address>"
            )
        });
    let Some(newest) = newest else {
        why.extend(held_back);
        return Err(format!("no signed version found.\n  {}", why.join("\n  ")));
    };
    if newest <= have.number {
        if let Some(note) = held_back {
            why.insert(0, note);
            return Err(why.join("\n  "));
        }
        return Ok(vec![format!(
            "{} is the newest version signed by {} people",
            have.version, rules.needed.value
        )]);
    }
    // One place may have the list and not the package, or a broken one.
    for (list, place) in found.iter().filter(|(l, _)| l.number == newest) {
        let got = take(machine, list, place, |file, hash| {
            update(machine, file, hash)
        });
        match got {
            Ok(mut notes) => {
                notes.push(format!("built from commit {}", list.commit));
                notes.extend(held_back);
                return Ok(notes);
            }
            Err(Left::Place(e)) => why.push(format!("{place}: {e}")),
            Err(Left::Update(e)) => return Err(e),
        }
    }
    Err(format!(
        "version {newest} is signed, but no place has its package.\n  {}",
        why.join("\n  ")
    ))
}

/// Why nothing was installed: another place may do better, or not.
enum Left {
    Place(String),
    Update(String),
}

/// Fetches the package of `list` from `place`; `then` installs it.
fn take(
    machine: &Machine,
    list: &List,
    place: &str,
    then: impl FnOnce(&Path, &str) -> Result<Notes, String>,
) -> Result<Notes, Left> {
    let name = format!("capita-host-{}-{}.tar.gz", list.version, processor());
    let hash = list
        .files
        .get(&name)
        .ok_or_else(|| Left::Place(format!("version {} has no package {name}", list.version)))?;
    let work = machine.at(format!("{PROGRAMS}/versions/.fetched"));
    let _ = fs::remove_dir_all(&work);
    machine.folder(&work, 0o700, None).map_err(Left::Update)?;
    let file = work.join("package.tar.gz");
    let done = fetch(place, &name, &file)
        .and_then(|()| hash_file(&file))
        .and_then(|is| {
            if &is == hash {
                Ok(())
            } else {
                Err("its package is not the one that was signed".into())
            }
        })
        .map_err(Left::Place)
        .and_then(|()| then(&file, hash).map_err(Left::Update));
    let _ = fs::remove_dir_all(&work);
    done
}

fn fetch_list(place: &str) -> Result<SignedList, String> {
    let mut text = String::new();
    open(place, FILE, Duration::from_secs(60))?
        .take(MOST_LIST)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    SignedList::parse(&text)
}

fn fetch(place: &str, name: &str, to: &Path) -> Result<(), String> {
    let mut from = open(place, name, MOST_TIME)?.take(MOST_PACKAGE);
    let mut file = fs::File::create(to).map_err(|e| said(to, &e))?;
    std::io::copy(&mut from, &mut file)
        .and_then(|_| file.flush())
        .map_err(|e| format!("{name}: {e}"))
}

/// A file of a place: of a folder here, or of an address with https.
/// `within`: for everything, so that no place can hold an update up by
/// sending a byte now and then.
fn open(place: &str, name: &str, within: Duration) -> Result<Box<dyn std::io::Read>, String> {
    if place.starts_with("https://") {
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .timeout_connect(Duration::from_secs(20))
            .timeout(within)
            .redirects(5)
            .build();
        let answer = agent
            .get(&format!("{}/{name}", place.trim_end_matches('/')))
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => format!("{name}: answer {code}"),
                ureq::Error::Transport(e) => format!("no answer: {e}"),
            })?;
        return Ok(Box::new(answer.into_reader()));
    }
    let path = PathBuf::from(place).join(name);
    let file = fs::File::open(&path).map_err(|e| said(&path, &e))?;
    Ok(Box::new(file))
}
