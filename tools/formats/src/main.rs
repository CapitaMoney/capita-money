// Capita Money – capita-files
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Files of all kinds made ready for the market, on the seller's own
//! computer.
//!
//! ```text
//! capita-files look <folder>              what would become of each file
//! capita-files make <folder> <out>        the files, ready for the market
//! capita-files audiobook <folder> <out>   the sounds in it as one book
//! ```
//! Subtitles lie beside their film: `lesson.mp4`, `lesson.en.srt`. `<out>`
//! gets a folder for each good and `report.txt`, which says what was left
//! out and what needs a look. Nothing is sent anywhere.

mod apart;

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use apart::{Apart, Task};
use capita_apart::WORK;
use capita_formats::sound::chapter_title;
use capita_formats::{Beside, Good, Rules, Said};
use clap::{Args, Parser, Subcommand};

/// Most files in the folder.
const FILES: usize = 20_000;
/// Most folders inside each other.
const DEEP: usize = 20;
/// The rules this program was built with.
const RULES: &str = include_str!("../../../rules/alpha.toml");

/// Makes the files in a folder ready for the market.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Another file of rules than the one built in.
    #[arg(long, global = true)]
    rules: Option<PathBuf>,
}

/// What the seller says about all files of a run.
#[derive(Args)]
struct About {
    /// Who made them, as buyers shall read it.
    #[arg(long)]
    author: Option<String>,
    /// Second at which the free taste of a sound or film begins.
    #[arg(long, default_value_t = 0)]
    taste_from: u32,
    /// The size of PDFs matters (patterns, templates): adds lines to measure.
    #[arg(long)]
    true_size: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Says what would become of each file, and writes nothing.
    Look {
        /// The folder.
        folder: PathBuf,
        #[command(flatten)]
        about: About,
    },
    /// Makes the files ready.
    Make {
        /// The folder.
        folder: PathBuf,
        /// Where they go.
        out: PathBuf,
        #[command(flatten)]
        about: About,
    },
    /// Makes one audiobook of all sounds in a folder, in the order of their
    /// names; each is a chapter.
    Audiobook {
        /// The folder.
        folder: PathBuf,
        /// Where it goes.
        out: PathBuf,
        /// Its title.
        #[arg(long)]
        title: String,
        #[command(flatten)]
        about: About,
    },
}

fn at(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// `text` for a screen or a report: names and words of strangers must not
/// move the cursor, end the line or turn its direction.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            c if c.is_control() => '\u{fffd}',
            '\u{61c}'
            | '\u{feff}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// The files in `folder` and below, by their names with `/`. Links are not
/// followed: they could lead anywhere on the disk.
fn files(folder: &Path, out: Option<&Path>, told: &mut Vec<String>) -> Result<Vec<String>, String> {
    let out = out.and_then(|o| o.canonicalize().ok());
    let mut found = Vec::new();
    let mut open = vec![(folder.to_path_buf(), String::new(), 0usize)];
    while let Some((path, before, depth)) = open.pop() {
        for entry in std::fs::read_dir(&path).map_err(at(&path))? {
            let entry = entry.map_err(at(&path))?;
            let kind = entry.file_type().map_err(at(&path))?;
            let Ok(name) = entry.file_name().into_string() else {
                told.push(format!(
                    "left out, its name is not readable: {}",
                    entry.path().display()
                ));
                continue;
            };
            if name.starts_with('.') || (kind.is_dir() && entry.path().canonicalize().ok() == out) {
                continue;
            }
            let name = format!("{before}{name}");
            if kind.is_file() {
                found.push(name);
            } else if kind.is_dir() && depth < DEEP {
                open.push((entry.path(), format!("{name}/"), depth.saturating_add(1)));
            } else {
                told.push(format!("left out, a link or something else: {name}"));
            }
        }
        if found.len() > FILES {
            return Err(format!("more than {FILES} files in {}", folder.display()));
        }
    }
    found.sort_unstable();
    Ok(found)
}

fn load(folder: &Path, name: &str) -> Result<Vec<u8>, String> {
    let path = folder.join(name);
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > u64::try_from(capita_formats::LARGEST).unwrap_or(u64::MAX) {
        return Err("larger than 1 GB".into());
    }
    std::fs::read(&path).map_err(|e| e.to_string())
}

/// The name of a file as a name on every system.
fn name_of(name: &str, used: &mut BTreeSet<String>) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let words: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let words: Vec<&str> = words.split('-').filter(|w| !w.is_empty()).collect();
    let mut name: String = words.join("-").chars().take(60).collect();
    if name.is_empty() {
        name = "good".into();
    }
    let first = name.clone();
    let mut n = 2u32;
    while !used.insert(name.to_lowercase()) {
        name = format!("{first}-{n}");
        n = n.saturating_add(1);
    }
    name
}

/// `lesson.en.srt` belongs to `lesson.mp4`: the language in between.
fn subtitles_of<'a>(film: &str, names: &'a [String]) -> Vec<(String, &'a String)> {
    let Some((stem, _)) = film.rsplit_once('.') else {
        return Vec::new();
    };
    names
        .iter()
        .filter_map(|n| {
            let (rest, ending) = n.rsplit_once('.')?;
            if !matches!(ending.to_lowercase().as_str(), "srt" | "vtt") {
                return None;
            }
            let language = rest.strip_prefix(stem)?.strip_prefix('.')?;
            (!language.contains(['.', '/'])).then(|| (language.to_owned(), n))
        })
        .collect()
}

fn said(report: &mut String, before: &str, all: &[Said]) {
    for s in all {
        let _ = writeln!(report, "  {before}{}", plain(&s.words));
    }
}

/// Writes what was made, and says so.
fn keep(good: &Good, name: &str, out: Option<&Path>, report: &mut String) -> Result<(), String> {
    said(report, "", &good.facts);
    said(report, "! ", &good.notes);
    let folder = out.map(|o| o.join(name));
    if let Some(folder) = &folder {
        std::fs::create_dir_all(folder).map_err(at(folder))?;
    }
    for f in &good.files {
        let file = format!("{name}{}.{}", f.role.suffix(), f.ending);
        let free = if f.role.is_free() {
            ", free to see"
        } else {
            ""
        };
        let kilo = f.bytes.len().div_ceil(1_000);
        let _ = writeln!(report, "  → {file} ({kilo} KB{free})");
        if let Some(folder) = &folder {
            let path = folder.join(&file);
            std::fs::write(&path, &f.bytes).map_err(at(&path))?;
        }
    }
    Ok(())
}

fn run_all(folder: &Path, out: Option<&Path>, about: About, rules: &Rules) -> Result<bool, String> {
    let mut told = Vec::new();
    let names = files(folder, out, &mut told)?;
    let apart = Apart(capita_apart::Apart::new()?);
    let mut used = BTreeSet::new();
    let mut report = String::new();
    let mut whole = true;
    let beside: BTreeSet<&String> = names
        .iter()
        .flat_map(|n| subtitles_of(n, &names))
        .map(|(_, n)| n)
        .collect();
    for name in names.iter().filter(|n| !beside.contains(n)) {
        eprintln!("{}", plain(name));
        let _ = writeln!(report, "{}", plain(name));
        let words = subtitles_of(name, &names);
        let answer = load(folder, name).and_then(|bytes| {
            let mut files = vec![bytes];
            for (_, n) in &words {
                files.push(load(folder, n)?);
            }
            let beside = Beside {
                title: None,
                author: about.author.clone(),
                taste_from: about.taste_from,
                true_size: about.true_size,
                subtitles: words.iter().map(|(l, _)| l.clone()).collect(),
            };
            let name = name.clone();
            Ok(apart.ask(&Task::Make { name, beside }, rules, &files))
        });
        match answer {
            Ok(Ok(good)) => keep(&good, &name_of(name, &mut used), out, &mut report)?,
            Ok(Err(why)) => {
                whole = false;
                let _ = writeln!(report, "  NOT TAKEN: {}", plain(&why.words));
            }
            Err(why) => {
                whole = false;
                let _ = writeln!(report, "  NOT READ: {}", plain(&why));
            }
        }
    }
    finish(&report, &told, out)?;
    Ok(whole)
}

fn finish(report: &str, told: &[String], out: Option<&Path>) -> Result<(), String> {
    let mut report = report.to_owned();
    for t in told {
        let _ = writeln!(report, "{}", plain(t));
    }
    if let Some(out) = out {
        std::fs::create_dir_all(out).map_err(at(out))?;
        let path = out.join("report.txt");
        std::fs::write(&path, &report).map_err(at(&path))?;
    }
    print!("{report}");
    Ok(())
}

fn audiobook(
    folder: &Path,
    out: &Path,
    title: &str,
    about: About,
    rules: &Rules,
) -> Result<bool, String> {
    let mut told = Vec::new();
    let sounds = ["mp3", "wav", "flac", "aif", "aiff", "ogg"];
    let names = files(folder, Some(out), &mut told)?;
    let (names, others): (Vec<_>, Vec<_>) = names.into_iter().partition(|n| {
        n.rsplit_once('.')
            .is_some_and(|(_, e)| sounds.contains(&e.to_lowercase().as_str()))
    });
    told.extend(others.iter().map(|n| format!("no sound, left out: {n}")));
    let mut bytes = Vec::with_capacity(names.len());
    for n in &names {
        bytes.push(load(folder, n).map_err(|e| format!("{n}: {e}"))?);
    }
    let titles = (1usize..)
        .zip(&names)
        .map(|(n, name)| chapter_title(name, n))
        .collect();
    let beside = Beside {
        title: Some(title.to_owned()),
        author: about.author,
        taste_from: about.taste_from,
        ..Beside::default()
    };
    let apart = Apart(capita_apart::Apart::new()?);
    let answer = apart.ask(&Task::Audiobook { titles, beside }, rules, &bytes);
    let mut report = format!("{}\n", plain(title));
    let whole = match answer {
        Ok(good) => {
            let name = name_of(title, &mut BTreeSet::new());
            keep(&good, &name, Some(out), &mut report)?;
            true
        }
        Err(why) => {
            let _ = writeln!(report, "  NOT TAKEN: {}", plain(&why.words));
            false
        }
    };
    finish(&report, &told, Some(out))?;
    Ok(whole)
}

fn run() -> Result<bool, String> {
    if std::env::args().nth(1).as_deref() == Some(WORK) {
        return apart::work().map(|()| true);
    }
    let cli = Cli::parse();
    let text = match &cli.rules {
        Some(path) => std::fs::read_to_string(path).map_err(at(path))?,
        None => RULES.to_owned(),
    };
    let rules =
        Rules::read(&capita_rulefile::RuleSet::from_toml(&text).map_err(|e| e.to_string())?)?;
    match cli.command {
        Command::Look { folder, about } => run_all(&folder, None, about, &rules),
        Command::Make { folder, out, about } => {
            std::fs::create_dir_all(&out).map_err(at(&out))?;
            if out.canonicalize().ok() == folder.canonicalize().ok() {
                return Err("what is made needs a folder of its own".into());
            }
            run_all(&folder, Some(&out), about, &rules)
        }
        Command::Audiobook {
            folder,
            out,
            title,
            about,
        } => audiobook(&folder, &out, &title, about, &rules),
    }
}

/// 0: all done; 1: something was not taken; 2: nothing was done.
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(why) => {
            eprintln!("{}", plain(&why));
            ExitCode::from(2)
        }
    }
}
