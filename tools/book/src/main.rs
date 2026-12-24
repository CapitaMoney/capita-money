// Capita Money – capita-book
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Books out of a folder of single files, on the seller's own computer.
//!
//! ```text
//! capita-book list <folder> [--each 50] > books.toml   a first list, to be changed
//! capita-book make <folder> books.toml <out>           the books
//! capita-book make … --fonts <folder>                  more scripts for the PDF
//! ```
//! `<out>` gets a folder for each book: `….epub`, `…-a4.pdf`,
//! `…-letter.pdf` and `report.txt`, which says what was left out and what
//! needs a look. Nothing is sent anywhere.

mod apart;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use apart::{Apart, WORK};
use capita_books::bind::{bind, wanted, Read as ReadPart};
use capita_books::list::{first, List};
use capita_books::{read, Paper};
use clap::{Parser, Subcommand};

/// Most files in the folder.
const FILES: usize = 20_000;
/// Most folders inside each other.
const DEEP: usize = 20;
/// Most that all files of one run may hold together.
const ALL: u64 = 4 * 1024 * 1024 * 1024;
/// Largest file the market takes (ADR 0058).
const SOLD: usize = 100 * 1024 * 1024;

/// Many single files become one book: EPUB to read, PDF to print.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Writes a first list of the files in a folder.
    List {
        /// The folder with the single files.
        folder: PathBuf,
        /// Files in one book.
        #[arg(long, default_value_t = 50)]
        each: usize,
    },
    /// Makes the books of a list.
    Make {
        /// The folder with the single files.
        folder: PathBuf,
        /// The list.
        list: PathBuf,
        /// Where the books go; folders of older books are kept.
        out: PathBuf,
        /// A folder with fonts for scripts the program has no letters for.
        #[arg(long)]
        fonts: Option<PathBuf>,
    },
}

fn at(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The files in `folder` and below, by their names with `/`. Links are not
/// followed: they could lead anywhere on the disk.
fn files(folder: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut open = vec![(folder.to_path_buf(), String::new(), 0usize)];
    while let Some((path, before, depth)) = open.pop() {
        for entry in std::fs::read_dir(&path).map_err(at(&path))? {
            let entry = entry.map_err(at(&path))?;
            let kind = entry.file_type().map_err(at(&path))?;
            let Ok(name) = entry.file_name().into_string() else {
                eprintln!(
                    "left out, its name is not readable: {}",
                    entry.path().display()
                );
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let name = format!("{before}{name}");
            if kind.is_file() {
                out.push(name);
            } else if kind.is_dir() && depth < DEEP {
                open.push((entry.path(), format!("{name}/"), depth.saturating_add(1)));
            } else {
                eprintln!("left out, a link or something else: {name}");
            }
        }
        if out.len() > FILES {
            return Err(format!("more than {FILES} files in {}", folder.display()));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Reads one file, if it is not too large and what is read so far leaves
/// room for it.
fn load(folder: &Path, name: &str, so_far: &mut u64) -> Result<Vec<u8>, String> {
    let path = folder.join(name);
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > u64::try_from(read::LARGEST).unwrap_or(u64::MAX) {
        return Err("larger than 100 MB".into());
    }
    *so_far = so_far.saturating_add(size);
    if *so_far > ALL {
        return Err("too much at once; make fewer books in one run".into());
    }
    std::fs::read(&path).map_err(|e| e.to_string())
}

/// Today, as `2026-12-24` (days of the civil calendar after Howard Hinnant).
fn today() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut days = seconds.checked_div(86_400).unwrap_or(0);
    let leap = |y: u64| (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400);
    let mut year = 1970u64;
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days = days.saturating_sub(length);
        year = year.saturating_add(1);
    }
    let february = if leap(year) { 29 } else { 28 };
    let mut month = 1u32;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days = days.saturating_sub(length);
        month = month.saturating_add(1);
    }
    format!("{year:04}-{month:02}-{:02}", days.saturating_add(1))
}

/// A title as the name of a folder and a file.
fn name_of(title: &str, used: &mut BTreeSet<String>) -> String {
    let mut name: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .to_lowercase()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(60)
        .collect();
    if name.is_empty() {
        name = "book".into();
    }
    let plain = name.clone();
    let mut n = 2u32;
    while !used.insert(name.clone()) {
        name = format!("{plain}-{n}");
        n = n.saturating_add(1);
    }
    name
}

fn make(folder: &Path, list: &Path, out: &Path, fonts: Option<&Path>) -> Result<bool, String> {
    let text = std::fs::read_to_string(list).map_err(at(list))?;
    let list = List::read(&text)?;
    let names = files(folder)?;
    let plan = list.plan(&names)?;
    let apart = Apart {
        program: std::env::current_exe().map_err(|e| e.to_string())?,
    };
    let mut so_far = 0u64;
    let fonts: Vec<Vec<u8>> = match fonts {
        None => Vec::new(),
        Some(folder) => files(folder)?
            .iter()
            .filter(|n| {
                let n = n.to_lowercase();
                [".ttf", ".otf", ".ttc", ".otc"]
                    .iter()
                    .any(|e| n.ends_with(e))
            })
            .map(|n| load(folder, n, &mut so_far).map_err(|e| format!("{n}: {e}")))
            .collect::<Result<_, _>>()?,
    };

    // A file read as pages in one book and as text in another is read twice.
    let mut read_as: [BTreeMap<String, ReadPart>; 2] = Default::default();
    let mut read_one = |name: &str, pages: bool| {
        load(folder, name, &mut so_far).and_then(|bytes| apart.read(name, &bytes, pages))
    };
    let covers = list.book.iter().filter_map(|b| b.cover.as_deref());
    let mut all: BTreeSet<(&str, bool)> = covers.map(|c| (c, false)).collect();
    all.extend(
        plan.books
            .iter()
            .flatten()
            .map(|p| (p.file.as_str(), p.pages)),
    );
    for (n, (name, pages)) in (1usize..).zip(&all) {
        eprintln!("reading {n} of {}: {name}", all.len());
        let part = read_one(name, *pages);
        let [text, kept] = &mut read_as;
        let place = if *pages { kept } else { text };
        place.insert((*name).to_owned(), part);
    }
    for parts in &mut read_as {
        for name in wanted(parts) {
            if names.contains(&name) {
                let part = read_one(&name, false);
                parts.insert(name, part);
            }
        }
    }

    let mut used = BTreeSet::new();
    let mut whole = true;
    let mut shown: BTreeSet<String> = BTreeSet::new();
    let today = today();
    for (entry, places) in list.book.iter().zip(&plan.books) {
        let mut parts = BTreeMap::new();
        for p in places {
            let [text, kept] = &read_as;
            let from = if p.pages { kept } else { text };
            if let Some(part) = from.get(&p.file) {
                parts.insert(p.file.clone(), part.clone());
            }
        }
        for from in &read_as {
            for name in wanted(&parts).into_iter().chain(entry.cover.clone()) {
                if let Some(part) = from.get(&name) {
                    shown.insert(name.clone());
                    parts.entry(name).or_insert_with(|| part.clone());
                }
            }
        }
        let name = name_of(&entry.title, &mut used);
        eprintln!("making {name}");
        let folder = out.join(&name);
        std::fs::create_dir_all(&folder).map_err(at(&folder))?;
        let mut report = format!("{}\n", entry.title);
        let mut say = |line: String| {
            report.push_str(&line);
            report.push('\n');
        };
        match bind(&list, entry, places, &parts, &today) {
            Err(why) => {
                say(format!("NO BOOK: {why}"));
                whole = false;
            }
            Ok((book, findings)) => {
                say(format!(
                    "{} chapters, {} pictures",
                    book.chapters.len(),
                    book.pictures.len()
                ));
                whole &= !findings
                    .iter()
                    .any(|(_, f)| matches!(f, capita_books::model::Finding::LeftOut { .. }));
                for (file, finding) in &findings {
                    say(format!("{file}: {finding}"));
                }
                let mut gone = String::new();
                let mut pdf = |paper| {
                    let made = apart.pdf(&book, paper, &fonts);
                    made.map(|(file, letters)| {
                        gone = letters;
                        file
                    })
                };
                let made = [
                    (format!("{name}.epub"), apart.epub(&book)),
                    (format!("{name}-a4.pdf"), pdf(Paper::A4)),
                    (format!("{name}-letter.pdf"), pdf(Paper::Letter)),
                ];
                for (file, made) in made {
                    match made {
                        Ok(bytes) => {
                            let mega = bytes.len().div_ceil(1024 * 1024);
                            say(format!("{file}: up to {mega} MB"));
                            if bytes.len() > SOLD {
                                say(format!("{file}: too large for the market (100 MB), make two books of it"));
                                whole = false;
                            }
                            let path = folder.join(&file);
                            std::fs::write(&path, bytes).map_err(at(&path))?;
                        }
                        Err(why) => {
                            say(format!("{file}: NOT MADE: {why}"));
                            whole = false;
                        }
                    }
                }
                if !gone.is_empty() {
                    say(format!("gaps in the PDF, no font for: {gone}"));
                }
            }
        }
        let path = folder.join("report.txt");
        std::fs::write(&path, &report).map_err(at(&path))?;
        println!("{report}");
    }
    let left: Vec<&String> = plan.left.iter().filter(|f| !shown.contains(*f)).collect();
    if !left.is_empty() {
        println!("in no book:");
        left.iter().for_each(|f| println!("  {f}"));
    }
    Ok(whole)
}

fn run() -> Result<bool, String> {
    if std::env::args().nth(1).as_deref() == Some(WORK) {
        return apart::work().map(|()| true);
    }
    match Cli::parse().command {
        Command::List { folder, each } => {
            print!("{}", first(&files(&folder)?, each));
            Ok(true)
        }
        Command::Make {
            folder,
            list,
            out,
            fonts,
        } => make(&folder, &list, &out, fonts.as_deref()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        // the books are there, but something is missing in them
        Ok(false) => ExitCode::from(2),
        Err(problem) => {
            eprintln!("capita-book: {problem}");
            ExitCode::FAILURE
        }
    }
}
