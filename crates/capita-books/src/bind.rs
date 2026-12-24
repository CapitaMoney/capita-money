// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Parts become a book.

use crate::list::{Entry, List, Place};
use crate::model::{letters, visit, Block, Book, Chapter, Finding, Part, Picture, Run, Shown};
use crate::{draft, MakeError};
use std::collections::{BTreeMap, BTreeSet};

/// What came out of reading a file.
pub type Read = Result<Part, String>;

/// What the seller should know, file by file.
pub type Findings = Vec<(String, Finding)>;

/// Most letters of a book, in bytes: some 2,500 pages. Setting them takes
/// 3 GB of memory, and the process that does it has 4.
const LETTERS: usize = 5_000_000;

/// The word over the table of contents.
fn contents(language: &str) -> &'static str {
    match language.split('-').next().unwrap_or("") {
        "de" => "Inhalt",
        "fr" => "Table des matières",
        "es" => "Índice",
        "pt" => "Sumário",
        "it" => "Indice",
        "nl" => "Inhoud",
        "pl" => "Spis treści",
        "cs" => "Obsah",
        "da" => "Indhold",
        "sv" => "Innehåll",
        "nb" | "nn" | "no" => "Innhold",
        "fi" => "Sisällys",
        "hu" => "Tartalom",
        "ro" => "Cuprins",
        "tr" => "İçindekiler",
        "el" => "Περιεχόμενα",
        "ru" => "Содержание",
        "uk" => "Зміст",
        "ar" => "المحتويات",
        "he" => "תוכן העניינים",
        "hi" => "विषय-सूची",
        "zh" => "目录",
        "ja" => "目次",
        "ko" => "차례",
        _ => "Contents",
    }
}

fn from_right(language: &str) -> bool {
    matches!(
        language.split('-').next(),
        Some("ar" | "arc" | "ckb" | "dv" | "fa" | "he" | "ps" | "sd" | "ug" | "ur" | "yi")
    )
}

/// `03_first-lesson.md` as a title: `first lesson`.
fn title_of(file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    let name = name.rsplit_once('.').map_or(name, |(n, _)| n);
    let words = name.replace(['_', '-'], " ");
    let plain = words.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '.');
    let title = if plain.is_empty() { &words } else { plain };
    draft::line(title)
}

/// Only pictures: such a file joins the chapter before it.
fn only_pictures(part: &Part) -> bool {
    part.title.is_none()
        && part
            .blocks
            .iter()
            .all(|b| matches!(b, Block::Picture { .. }))
}

/// Files whose picture another file of the book shows in its text.
fn shown_elsewhere(places: &[Place], parts: &BTreeMap<String, Read>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for part in places
        .iter()
        .filter_map(|p| parts.get(&p.file)?.as_ref().ok())
    {
        visit(&mut part.blocks.clone(), &mut |_| {}, &mut |shown| {
            if let Shown::File(name) = shown {
                out.insert(name.clone());
            }
        });
    }
    out
}

/// The names of pictures that `parts` show and that are not read yet.
#[must_use]
pub fn wanted(parts: &BTreeMap<String, Read>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for part in parts.values().filter_map(|p| p.as_ref().ok()) {
        visit(&mut part.blocks.clone(), &mut |_| {}, &mut |shown| {
            if let Shown::File(name) = shown {
                if !parts.contains_key(name) {
                    out.insert(name.clone());
                }
            }
        });
    }
    out
}

/// Pictures of the book, each one once.
struct Pictures {
    all: Vec<Picture>,
    files: BTreeMap<String, usize>,
}

impl Pictures {
    fn add(&mut self, picture: &Picture) -> usize {
        let place = self.all.len();
        self.all.push(picture.clone());
        place
    }

    /// The picture that the file `name` is.
    fn file(&mut self, name: &str, parts: &BTreeMap<String, Read>) -> Result<usize, String> {
        if let Some(place) = self.files.get(name) {
            return Ok(*place);
        }
        let part = match parts.get(name) {
            Some(Ok(part)) => part,
            Some(Err(why)) => return Err(why.clone()),
            None => return Err("there is no such file".into()),
        };
        let picture = part
            .pictures
            .first()
            .filter(|_| only_pictures(part))
            .ok_or("it is not a picture")?;
        let place = self.add(picture);
        self.files.insert(name.to_owned(), place);
        Ok(place)
    }
}

/// Puts one book of the list together. `parts`: every file that was read,
/// by its name; `today`: used if the list names no day.
///
/// The findings come with the book and without it. A book that is there may
/// miss files: they are in the findings.
pub fn bind(
    list: &List,
    entry: &Entry,
    places: &[Place],
    parts: &BTreeMap<String, Read>,
    today: &str,
) -> (Result<Book, MakeError>, Findings) {
    let mut findings = Findings::new();
    let book = put_together(list, entry, places, parts, today, &mut findings);
    (book, findings)
}

fn put_together(
    list: &List,
    entry: &Entry,
    places: &[Place],
    parts: &BTreeMap<String, Read>,
    today: &str,
    findings: &mut Findings,
) -> Result<Book, MakeError> {
    let mut said = 0usize;
    let mut pictures = Pictures {
        all: Vec::new(),
        files: BTreeMap::new(),
    };
    let elsewhere = shown_elsewhere(places, parts);
    let cover = match &entry.cover {
        None => None,
        Some(name) => Some(
            pictures
                .file(name, parts)
                .map_err(|why| MakeError(format!("the cover {name}: {why}")))?,
        ),
    };
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut numbers: BTreeMap<String, usize> = BTreeMap::new();
    for place in places {
        let part = match parts.get(&place.file) {
            Some(Ok(part)) => part,
            other => {
                let why = match other {
                    Some(Err(why)) => why.clone(),
                    _ => "it was not read".into(),
                };
                findings.push((place.file.clone(), Finding::LeftOut { why }));
                continue;
            }
        };
        let picture = only_pictures(part);
        if picture && place.found && elsewhere.contains(&place.file) {
            continue;
        }
        for f in &part.findings {
            findings.push((place.file.clone(), f.clone()));
        }
        let mut long = said;
        letters(&part.blocks, &mut |t| long = long.saturating_add(t.len()));
        if long > LETTERS {
            let why = "too many letters for one book; put it into another one".into();
            findings.push((place.file.clone(), Finding::LeftOut { why }));
            continue;
        }
        said = long;
        let mut blocks = part.blocks.clone();
        let mut missing: Vec<Finding> = Vec::new();
        let mut here: BTreeMap<usize, usize> = BTreeMap::new();
        visit(&mut blocks, &mut |_| {}, &mut |shown| {
            let place = match &*shown {
                Shown::Here(n) => match here.get(n) {
                    Some(place) => Some(*place),
                    None => part.pictures.get(*n).map(|p| {
                        let place = pictures.add(p);
                        here.insert(*n, place);
                        place
                    }),
                },
                Shown::File(name) => match pictures.file(name, parts) {
                    Ok(place) => Some(place),
                    Err(why) => {
                        let name = name.clone();
                        missing.push(Finding::PictureMissing { name, why });
                        None
                    }
                },
            };
            *shown = Shown::Here(place.unwrap_or(usize::MAX));
        });
        without_missing(&mut blocks);
        findings.extend(missing.into_iter().map(|f| (place.file.clone(), f)));
        match chapters.last_mut() {
            Some(before) if picture && place.title.is_none() => {
                before.blocks.extend(blocks);
                numbers.insert(place.file.clone(), chapters.len().saturating_sub(1));
            }
            _ => {
                let title = place.title.as_deref().map(draft::line);
                let title = title
                    .or_else(|| part.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| title_of(&place.file));
                if let Some(own) = part.title.as_ref().filter(|t| **t != title) {
                    if part.title_is_line {
                        let runs = vec![Run::plain(own)];
                        blocks.insert(0, Block::Paragraph { runs });
                    }
                }
                numbers.insert(place.file.clone(), chapters.len());
                chapters.push(Chapter { title, blocks });
            }
        }
    }
    if chapters.is_empty() {
        return Err(MakeError("no file of this book could be read".into()));
    }
    // links to other files of the book lead to their chapters
    for c in &mut chapters {
        visit(
            &mut c.blocks,
            &mut |runs| {
                let notes = runs.iter_mut().flat_map(|r| {
                    std::iter::once(&mut r.dress.to)
                        .chain(r.note.iter_mut().map(|n| &mut n.dress.to))
                });
                for to in notes {
                    let outside = to.as_deref().is_some_and(|t| {
                        let begins = |s| t.starts_with(s);
                        ["http://", "https://", "mailto:"].into_iter().any(begins)
                    });
                    if !outside {
                        *to = to
                            .as_ref()
                            .and_then(|name| numbers.get(name))
                            .map(|n| format!("#{n}"));
                    }
                }
            },
            &mut |_| {},
        );
    }
    let date = if list.date.is_empty() {
        today.to_owned()
    } else {
        list.date.clone()
    };
    let word = draft::line(&entry.contents);
    let book = Book {
        title: draft::line(&entry.title),
        subtitle: draft::line(&entry.subtitle),
        author: draft::line(&entry.author),
        language: entry.language.clone(),
        imprint: draft::line(&list.imprint),
        date,
        contents: if word.is_empty() {
            contents(&entry.language).to_owned()
        } else {
            word
        },
        from_right: from_right(&entry.language),
        cover,
        chapters,
        pictures: pictures.all,
    };
    Ok(book)
}

/// Takes out pictures that are not there.
fn without_missing(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|b| match b {
        Block::Picture { picture, .. } | Block::Page { picture, .. } => {
            *picture != Shown::Here(usize::MAX)
        }
        Block::Quote { blocks } => {
            without_missing(blocks);
            !blocks.is_empty()
        }
        Block::List { items, .. } => {
            items.iter_mut().for_each(without_missing);
            items.retain(|i| !i.is_empty());
            !items.is_empty()
        }
        _ => true,
    });
}
