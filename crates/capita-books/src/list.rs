// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The seller's list: which files make which book, in which order.
//!
//! ```toml
//! author = "Rosa Example"
//! language = "en"
//!
//! [[book]]
//! title = "First steps"
//! chapters = ["*/introduction.md", "*/lesson-01.*"]
//!
//! [[book]]
//! title = "Second steps"
//! subtitle = "Lessons two to four"
//! cover = "pictures/cover.jpg"
//! chapters = ["*/lesson-02.*", { file = "extra.docx", title = "One more" }]
//! ```
//! `*` stands for any letters, also for folders. What a pattern finds is
//! put in the order people count (2 before 10). A file that is in a book
//! already is not taken by a later pattern, so a last book with `"*"` takes
//! the rest; named without `*` it can be in as many books as wanted.

use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Most files in one book.
pub const FILES: usize = 3_000;

/// The whole list.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Who wrote the books, unless a book says otherwise.
    #[serde(default)]
    pub author: String,
    /// The language of the books, unless a book says otherwise: `de`, `pt-BR`.
    #[serde(default)]
    pub language: String,
    /// A line at the foot of every title page.
    #[serde(default)]
    pub imprint: String,
    /// The day of the edition, `2026-12-24`; without it the day it is made.
    #[serde(default)]
    pub date: String,
    /// The books.
    pub book: Vec<Entry>,
}

/// One book of the list.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Its title.
    pub title: String,
    /// A second line.
    #[serde(default)]
    pub subtitle: String,
    /// Who wrote it.
    #[serde(default)]
    pub author: String,
    /// Its language.
    #[serde(default)]
    pub language: String,
    /// A picture for the front.
    #[serde(default)]
    pub cover: Option<String>,
    /// The word over the table of contents, if the program has none in this
    /// language.
    #[serde(default)]
    pub contents: String,
    /// Its files, in order.
    pub chapters: Vec<Take>,
}

/// What to take into a book.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Take {
    /// A name, or a pattern with `*`.
    Files(String),
    /// A name or pattern and more to say about it.
    With(With),
}

/// A name or pattern and more to say about it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct With {
    /// The name or pattern.
    pub file: String,
    /// The title of the chapter (one file only).
    #[serde(default)]
    pub title: Option<String>,
    /// PDF: keep the pages as they look.
    #[serde(default)]
    pub pages: bool,
}

/// A file with its place in a book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The name of the file.
    pub file: String,
    /// The title the seller gave.
    pub title: Option<String>,
    /// PDF: keep the pages as they look.
    pub pages: bool,
    /// Found by a pattern, not named.
    pub found: bool,
}

/// Which files go where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// For each book of the list its files in order.
    pub books: Vec<Vec<Place>>,
    /// Files in no book.
    pub left: Vec<String>,
}

impl List {
    /// Reads a list.
    ///
    /// # Errors
    /// What is wrong with it, for its writer.
    pub fn read(text: &str) -> Result<Self, String> {
        let mut list: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if list.book.is_empty() {
            return Err("the list has no book".into());
        }
        for b in &mut list.book {
            for (own, all) in [
                (&mut b.author, &list.author),
                (&mut b.language, &list.language),
            ] {
                if own.trim().is_empty() {
                    own.clone_from(all);
                }
            }
            let title = &b.title;
            if title.trim().is_empty() {
                return Err("a book has no title".into());
            }
            if b.author.trim().is_empty() {
                return Err(format!("{title}: no author"));
            }
            if !is_language(&b.language) {
                return Err(format!(
                    "{title}: say the language as in language = \"de\" (its short name of two or three letters)"
                ));
            }
        }
        if !list.date.is_empty() && !is_date(&list.date) {
            return Err("write the date as in date = \"2026-12-24\"".into());
        }
        Ok(list)
    }

    /// Which of `files` go where.
    ///
    /// # Errors
    /// A name nobody has, a pattern that finds nothing, too many files.
    pub fn plan(&self, files: &[String]) -> Result<Plan, String> {
        let mut sorted: Vec<&String> = files.iter().collect();
        sorted.sort_by(|a, b| counted(a, b));
        let mut taken: BTreeSet<&str> = self
            .book
            .iter()
            .filter_map(|b| b.cover.as_deref())
            .collect();
        for cover in &taken {
            if !files.iter().any(|f| f == cover) {
                return Err(format!("there is no file {cover} (cover)"));
            }
        }
        // what is named anywhere is not found by a pattern elsewhere
        let named = |t: &Take| match t {
            Take::Files(f) | Take::With(With { file: f, .. }) => !f.contains('*'),
        };
        for take in self.book.iter().flat_map(|b| &b.chapters) {
            if let (true, Take::Files(f) | Take::With(With { file: f, .. })) = (named(take), take) {
                taken.insert(f);
            }
        }
        let mut plan = Plan::default();
        for b in &self.book {
            let mut places = Vec::new();
            for take in &b.chapters {
                let with = match take {
                    Take::Files(file) => With {
                        file: file.clone(),
                        title: None,
                        pages: false,
                    },
                    Take::With(with) => with.clone(),
                };
                let found = with.file.contains('*');
                let hits: Vec<&String> = if found {
                    sorted
                        .iter()
                        .filter(|f| !taken.contains(f.as_str()) && fits(&with.file, f))
                        .copied()
                        .collect()
                } else {
                    sorted
                        .iter()
                        .filter(|f| ***f == with.file)
                        .copied()
                        .collect()
                };
                if hits.is_empty() {
                    return Err(format!("{}: no file fits {}", b.title, with.file));
                }
                if with.title.is_some() && hits.len() > 1 {
                    return Err(format!(
                        "{}: one title for {} files ({})",
                        b.title,
                        hits.len(),
                        with.file
                    ));
                }
                for file in hits {
                    taken.insert(file);
                    places.push(Place {
                        file: file.clone(),
                        title: with.title.clone(),
                        pages: with.pages,
                        found,
                    });
                }
            }
            let mut as_pages: BTreeMap<&str, bool> = BTreeMap::new();
            for p in &places {
                if as_pages
                    .insert(&p.file, p.pages)
                    .is_some_and(|b| b != p.pages)
                {
                    return Err(format!("{}: {} both as text and as pages", b.title, p.file));
                }
            }
            if places.len() > FILES {
                return Err(format!("{}: more than {FILES} files", b.title));
            }
            plan.books.push(places);
        }
        plan.left = sorted
            .into_iter()
            .filter(|f| !taken.contains(f.as_str()))
            .cloned()
            .collect();
        Ok(plan)
    }
}

/// A language by its short name: `de`, `pt-BR`, `zh-Hant`.
fn is_language(text: &str) -> bool {
    let mut parts = text.split('-');
    parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_lowercase()))
        && parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// A day that exists, as `2026-12-24`.
#[must_use]
pub fn is_date(text: &str) -> bool {
    let shape = text.len() == 10
        && text.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    let number = |range: std::ops::Range<usize>| {
        text.get(range)
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0)
    };
    if !shape {
        return false;
    }
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

/// `true` if `name` fits `pattern`, in which `*` stands for any letters.
fn fits(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some((_, after)) = rest.split_once(part) else {
            return false;
        };
        rest = after;
    }
    rest.ends_with(last)
}

/// The order in which people count: `lesson 2` before `lesson 10`, small
/// and capital letters alike.
#[must_use]
pub fn counted(a: &str, b: &str) -> Ordering {
    fn step(text: &str) -> Option<(&str, bool, &str)> {
        let digit = text.chars().next()?.is_ascii_digit();
        let end = text
            .find(|c: char| c.is_ascii_digit() != digit)
            .unwrap_or(text.len());
        let (piece, rest) = text.split_at(end);
        Some((piece, digit, rest))
    }
    let (mut x, mut y) = (a, b);
    loop {
        let (Some((p, p_digit, p_rest)), Some((q, q_digit, q_rest))) = (step(x), step(y)) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        let order = if p_digit && q_digit {
            let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
            p.len().cmp(&q.len()).then_with(|| p.cmp(q))
        } else {
            // a folder comes before what lies in it
            p.to_lowercase().cmp(&q.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
        (x, y) = (p_rest, q_rest);
    }
}

/// A first list for `files`, to be changed by the seller: all of them in
/// the order people count, `each` to a book.
#[must_use]
pub fn first(files: &[String], each: usize) -> String {
    let mut sorted: Vec<&String> = files.iter().collect();
    sorted.sort_by(|a, b| counted(a, b));
    // a text in JSON is a text in TOML too
    let quoted = |s: &str| serde_json::Value::from(s).to_string();
    let mut out = String::from("author = \"\"\nlanguage = \"\"\n# date = \"2026-12-24\"\n# imprint = \"Edition, rights\"\n");
    for (n, files) in (1usize..).zip(sorted.chunks(each.max(1))) {
        out.push_str(&format!("\n[[book]]\ntitle = \"Book {n}\"\nchapters = [\n"));
        for f in files {
            out.push_str(&format!("  {},\n", quoted(f)));
        }
        out.push_str("]\n");
    }
    out
}
