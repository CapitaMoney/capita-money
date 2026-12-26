// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! An e-book for the reader of the app (ADR 0188).
//!
//! Nothing a stranger wrote into a page goes to the screen as it is: the
//! page is read, and a new one is written from a short list of elements that
//! only set words. Its own looks, addresses, films and sounds stay behind; a
//! picture becomes a number, and the app puts it in. The app shows the
//! result in a closed-off frame all the same.

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

use capita_safe::epub::readable;
use capita_safe::xml::{escape, escape_value, walk, Part, Tag};
use capita_safe::zipped::{unzip, Piece, USUAL};
use capita_safe::{gate, Refusal};
use image::ImageReader;
use serde::Serialize;

/// A page is ended behind the next paragraph once it has so many letters:
/// an old phone sets no whole novel at once.
const LONG: usize = 60_000;
/// It is ended in the middle of whatever stands there once it has so many:
/// one endless paragraph would hold up the whole app.
const FULL: usize = 4 * LONG;
/// Elements of a page, in the same two steps.
const MANY: usize = 5_000;
const CROWDED: usize = 4 * MANY;
/// Columns of a table; what stands further to the side keeps its words.
const COLUMNS: u32 = 100;
/// Cells after which a table goes on in another one, at the end of a row: a
/// browser counts every column against every row.
const CELLS: usize = 2_000;
/// Longest page after all that.
const LONGEST: usize = 8 * 1024 * 1024;
/// All pages together.
const ALL: usize = 64 * 1024 * 1024;
/// Most lines in the list of contents.
const LINES: usize = 5_000;
/// Deepest line in it.
const DEEPEST: u8 = 6;
/// Longest title (letters).
const TITLE: usize = 200;
/// Most dots of one picture in a book, and those of a page after which it is
/// ended: an open picture takes four bytes for each.
const DOTS: u64 = 32 * 1024 * 1024;
/// Most pictures of a book.
const PICTURES: usize = 5_000;

/// A line of the list of contents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    /// Its words.
    pub title: String,
    /// How deep it stands, from 0.
    pub depth: u8,
    /// The page it leads to, from 0.
    pub part: usize,
    /// The place on it: the element with the id `m` and this number.
    pub mark: Option<usize>,
}

/// A picture of a book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// What it is.
    pub mime: &'static str,
    /// The file.
    pub bytes: Vec<u8>,
}

/// An e-book, ready for the frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    /// Its title.
    pub title: Option<String>,
    /// Who wrote it, as it says.
    pub author: Option<String>,
    /// Its language, if it is written as one.
    pub lang: Option<String>,
    /// Its pages turn from right to left.
    pub rtl: bool,
    /// The list of contents.
    pub contents: Vec<Line>,
    /// The pages: HTML of our own, what belongs between `<body>` and its end.
    pub parts: Vec<String>,
    /// The pictures: `<img data-n="3">` shows the fourth.
    pub pictures: Vec<Picture>,
    /// Sounds, films or pictures of it are not shown.
    pub left_out: bool,
}

/// Elements that stay, and as what. Whatever is not here goes, its words
/// stay.
fn kept(name: &str) -> Option<&'static str> {
    const SAME: &[&str] = &[
        "b",
        "blockquote",
        "br",
        "caption",
        "cite",
        "code",
        "dd",
        "del",
        "div",
        "dl",
        "dt",
        "em",
        "figcaption",
        "figure",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "hr",
        "i",
        "ins",
        "kbd",
        "li",
        "mark",
        "ol",
        "p",
        "pre",
        "q",
        "rp",
        "rt",
        "ruby",
        "s",
        "samp",
        "small",
        "strong",
        "sub",
        "sup",
        "table",
        "tbody",
        "td",
        "tfoot",
        "th",
        "thead",
        "tr",
        "u",
        "ul",
        "var",
        // formulas
        "math",
        "mfrac",
        "mi",
        "mn",
        "mo",
        "mover",
        "mroot",
        "mrow",
        "msqrt",
        "msub",
        "msubsup",
        "msup",
        "mtable",
        "mtd",
        "mtext",
        "mtr",
        "munder",
        "munderover",
    ];
    match name {
        "article" | "aside" | "footer" | "header" | "main" | "section" | "nav" => Some("div"),
        _ => SAME.iter().find(|n| **n == name).copied(),
    }
}

/// Elements that go with all that is in them.
const GONE: &[&str] = &[
    "annotation",
    "annotation-xml",
    "head",
    "metadata",
    "style",
    "title",
];
/// The same, and the reader is told that something is missing.
const PLAYED: &[&str] = &["audio", "video"];

fn small(tag: &Tag) -> String {
    tag.local().to_ascii_lowercase()
}

/// The code of a language, if it is written as one.
fn language(code: &str) -> Option<String> {
    let code = code.trim();
    let good = (2..=35).contains(&code.len())
        && code.starts_with(|c: char| c.is_ascii_alphabetic())
        && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    good.then(|| code.to_owned())
}

/// Words for a title: one line, not endless.
fn title(words: &str) -> Option<String> {
    let all: Vec<&str> = words.split_whitespace().collect();
    let plain = all.join(" ");
    let plain: String = plain
        .chars()
        .filter(|c| !c.is_control())
        .take(TITLE)
        .collect();
    Some(plain).filter(|t| !t.is_empty())
}

fn number(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

/// The piece an address leads to, seen from the piece `from`, and the place
/// in it.
fn place(from: &str, to: &str) -> (String, Option<String>) {
    let (path, mark) = match to.split_once('#') {
        Some((path, mark)) => (path, Some(unwritten(mark)).filter(|m| !m.is_empty())),
        None => (to, None),
    };
    let path = path.split('?').next().unwrap_or_default().trim();
    if path.is_empty() {
        return (from.to_owned(), mark);
    }
    let mut way: Vec<&str> = from.split('/').collect();
    way.pop();
    let path = unwritten(path);
    for step in path.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                way.pop();
            }
            step => way.push(step),
        }
    }
    (way.join("/"), mark)
}

/// An address without letters written as numbers (`%20`).
fn unwritten(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        let two = more.get(..2).and_then(|h| core::str::from_utf8(h).ok());
        let byte = two.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match byte.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) if *first == b'%' => {
                out.push(b);
                rest = more.get(2..).unwrap_or_default();
            }
            _ => {
                out.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What stands in the list of the package.
#[derive(Default)]
struct Package {
    title: Option<String>,
    author: Option<String>,
    lang: Option<String>,
    rtl: bool,
    /// Pieces in the order they are read.
    order: Vec<String>,
    /// The list of contents, new and old way.
    nav: Option<String>,
    ncx: Option<String>,
}

fn package(path: &str, bytes: &[u8]) -> Result<Package, Refusal> {
    let mut out = Package::default();
    let mut items: HashMap<String, String> = HashMap::new();
    let (mut order, mut old) = (Vec::new(), None);
    let mut words: Option<(String, String)> = None;
    walk(readable(bytes)?.as_bytes(), &mut |part| {
        match part {
            Part::Open(tag) => {
                let name = small(tag);
                match name.as_str() {
                    "title" | "creator" | "language" => words = Some((name, String::new())),
                    "item" => {
                        let (Some(id), Some(to)) = (tag.get("id"), tag.get("href")) else {
                            return Ok(());
                        };
                        let to = place(path, to).0;
                        let is = |what: &str| {
                            let all = tag.get("properties").unwrap_or_default();
                            all.split_whitespace().any(|p| p == what)
                        };
                        if is("nav") {
                            out.nav = Some(to.clone());
                        }
                        if tag.get("media-type") == Some("application/x-dtbncx+xml") {
                            out.ncx.get_or_insert_with(|| to.clone());
                        }
                        items.insert(id.to_owned(), to);
                    }
                    "spine" => {
                        out.rtl = tag.get("page-progression-direction") == Some("rtl");
                        old = tag.get("toc").map(str::to_owned);
                    }
                    "itemref" => order.extend(tag.get("idref").map(str::to_owned)),
                    _ => {}
                }
            }
            Part::Text(t) => {
                if let Some((_, w)) = &mut words {
                    w.push_str(t);
                }
            }
            Part::Close => {
                if let Some((name, w)) = words.take() {
                    match name.as_str() {
                        "title" if out.title.is_none() => out.title = title(&w),
                        "creator" if out.author.is_none() => out.author = title(&w),
                        "language" if out.lang.is_none() => out.lang = language(&w),
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })?;
    if let Some(ncx) = old.and_then(|id| items.get(&id)) {
        out.ncx = Some(ncx.clone());
    }
    out.order = order
        .iter()
        .filter_map(|id| items.get(id).cloned())
        .collect();
    Ok(out)
}

/// A line of the list of contents, as the book writes it.
struct Entry {
    title: String,
    depth: u8,
    to: (String, Option<String>),
}

/// The list of contents: the new way (`nav`) or the old one (`navMap`).
fn contents(path: &str, bytes: &[u8]) -> Result<Vec<Entry>, Refusal> {
    let mut out: Vec<Entry> = Vec::new();
    let mut path_to: Vec<String> = Vec::new();
    // in the list itself, and not in one of pages or pictures beside it
    let mut inside: Option<usize> = None;
    let mut depth = 0u8;
    let mut words = String::new();
    let mut to: Option<String> = None;
    walk(readable(bytes)?.as_bytes(), &mut |part| {
        match part {
            Part::Open(tag) => {
                let name = small(tag);
                let toc = || {
                    let kind = tag.get("type").or(tag.get("role")).unwrap_or_default();
                    kind.split_whitespace()
                        .any(|k| k == "toc" || k == "doc-toc")
                };
                if inside.is_none() && (name == "navmap" || (name == "nav" && toc())) {
                    inside = Some(path_to.len());
                } else if inside.is_some() {
                    match name.as_str() {
                        "ol" | "ul" | "navpoint" => depth = depth.saturating_add(1),
                        "a" => {
                            words.clear();
                            to = tag.get("href").map(str::to_owned);
                        }
                        "navlabel" => words.clear(),
                        "content" => {
                            let title = title(&words);
                            if let (Some(to), Some(title)) = (tag.get("src"), title) {
                                out.push(Entry {
                                    title,
                                    depth: depth.saturating_sub(1).min(DEEPEST),
                                    to: place(path, to),
                                });
                            }
                        }
                        _ => {}
                    }
                }
                path_to.push(name);
            }
            Part::Text(t) if inside.is_some() && words.len() < 4 * TITLE => words.push_str(t),
            Part::Text(_) => {}
            Part::Close => {
                let name = path_to.pop().unwrap_or_default();
                match name.as_str() {
                    _ if inside == Some(path_to.len()) => {
                        inside = None;
                        depth = 0;
                    }
                    "ol" | "ul" | "navpoint" => depth = depth.saturating_sub(1),
                    "a" => {
                        if let (Some(to), Some(title)) = (to.take(), title(&words)) {
                            out.push(Entry {
                                title,
                                depth: depth.saturating_sub(1).min(DEEPEST),
                                to: place(path, &to),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        if out.len() > LINES {
            return Err(Refusal::too_much("lines in the list of contents"));
        }
        Ok(())
    })?;
    Ok(out)
}

/// What becomes of an element that is open.
enum Open {
    /// It is written.
    Kept(&'static str),
    /// It is not, its words are.
    Passed,
    /// The same, and it was a table in a table.
    Inner,
}

/// The parts of a table.
const TABLED: &[&str] = &["caption", "tbody", "td", "tfoot", "th", "thead", "tr"];

/// A drawing among the words, while it is read.
struct Svg {
    deep: usize,
    out: String,
    /// The elements that are open: their short names, and as written.
    names: Vec<String>,
    ends: Vec<String>,
    /// Names before a colon that it says itself.
    known: Vec<String>,
    /// Pictures it only holds, as many covers do.
    holds: Vec<String>,
    words: String,
}

/// Writes the pages.
struct Pen<'a> {
    pieces: &'a BTreeMap<String, Vec<u8>>,
    book: Book,
    /// The places the list of contents leads to, with their numbers.
    marks: HashMap<(String, String), usize>,
    /// Where each of them came to stand.
    stands: HashMap<usize, usize>,
    /// The pictures that are in, by the name of their piece.
    shown: HashMap<String, Option<usize>>,
    /// How many dots each of them has.
    sizes: HashMap<usize, u64>,
    page: String,
    /// The page has words or a picture.
    filled: bool,
    all: usize,
    /// Elements and dots of pictures on this page.
    tags: usize,
    dots: u64,
    /// Tables that are open, columns in this row, cells in this table.
    tables: usize,
    columns: u32,
    cells: usize,
}

impl Pen<'_> {
    /// The number of a picture, or none if it cannot be shown.
    fn picture(&mut self, name: &str) -> Option<usize> {
        if let Some(n) = self.shown.get(name) {
            return *n;
        }
        let room = self.book.pictures.len() < PICTURES;
        let n = self.pieces.get(name).filter(|_| room).and_then(|b| {
            let mut dots = 0;
            let mime = match gate::ending(name).as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "png" => "image/png",
                "gif" => "image/gif",
                "webp" => "image/webp",
                "svg" => "image/svg+xml",
                _ => return None,
            };
            // A small file can say any size.
            if mime != "image/svg+xml" {
                let shape = ImageReader::new(Cursor::new(b)).with_guessed_format();
                let (w, h) = shape.ok()?.into_dimensions().ok()?;
                dots = u64::from(w).saturating_mul(h.into());
                if dots > DOTS {
                    return None;
                }
            }
            self.sizes.insert(self.book.pictures.len(), dots);
            self.book.pictures.push(Picture {
                mime,
                bytes: b.clone(),
            });
            self.book.pictures.len().checked_sub(1)
        });
        self.book.left_out |= n.is_none();
        self.shown.insert(name.to_owned(), n);
        n
    }

    fn img(&mut self, n: Option<usize>, alt: &str) {
        let Some(n) = n else {
            self.words(alt, false);
            return;
        };
        self.filled = true;
        self.tags = self.tags.saturating_add(1);
        let dots = self.sizes.get(&n).copied().unwrap_or_default();
        self.dots = self.dots.saturating_add(dots);
        self.page.push_str(&format!("<img data-n=\"{n}\" alt=\""));
        escape_value(alt, &mut self.page);
        self.page.push_str("\">");
    }

    fn words(&mut self, text: &str, as_it_is: bool) {
        self.filled |= !text.trim().is_empty();
        if as_it_is {
            return escape(text, &mut self.page);
        }
        // many blanks are one
        let mut blank = false;
        let plain: String = text
            .chars()
            .filter(|c| {
                let was = core::mem::replace(&mut blank, c.is_ascii_whitespace());
                !(was && blank)
            })
            .collect();
        escape(&plain, &mut self.page);
    }

    /// The page is over: it counts if there is something on it.
    fn turn(&mut self) -> Result<(), Refusal> {
        let page = core::mem::take(&mut self.page);
        (self.tags, self.dots, self.cells) = (0, 0, 0);
        self.all = self.all.saturating_add(page.len());
        if page.len() > LONGEST || self.all > ALL {
            return Err(Refusal::too_much("letters in a book"));
        }
        if core::mem::take(&mut self.filled) {
            self.book.parts.push(page);
        }
        Ok(())
    }

    /// The page ends here, in the middle of all that is open, and the next
    /// one goes on in the same.
    fn cut(&mut self, open: &[Open]) -> Result<(), Refusal> {
        self.shut(open);
        self.turn()?;
        self.again(open);
        Ok(())
    }

    fn shut(&mut self, open: &[Open]) {
        for o in open.iter().rev() {
            if let Open::Kept(name) = o {
                self.page.push_str(&format!("</{name}>"));
            }
        }
    }

    fn again(&mut self, open: &[Open]) {
        for o in open {
            if let Open::Kept(name) = o {
                self.page.push_str(&format!("<{name}>"));
            }
        }
    }

    fn is_full(&self) -> bool {
        self.page.len() > FULL || self.tags > CROWDED || self.dots > DOTS
    }

    /// Words among the words, a piece at a time: one can be a whole book.
    fn long_words(&mut self, text: &str, pre: bool, open: &[Open]) -> Result<(), Refusal> {
        let mut rest = text;
        while rest.len() > LONG {
            let near = rest.floor_char_boundary(LONG);
            let (piece, _) = rest.split_at(near);
            let end = piece.rfind(char::is_whitespace).filter(|n| *n > 0);
            let (piece, more) = rest.split_at(end.unwrap_or(near));
            self.words(piece, pre);
            if self.is_full() {
                self.cut(open)?;
            }
            rest = more;
        }
        self.words(rest, pre);
        Ok(())
    }

    /// Whether a part of a table stays one: not in a table within a table,
    /// and not too far to the side.
    fn in_grid(&mut self, tag: &Tag, name: &str) -> bool {
        if !TABLED.contains(&name) || self.tables == 0 {
            return true;
        }
        if name == "tr" {
            self.columns = 0;
        }
        if matches!(name, "td" | "th") {
            let wide = tag.get("colspan").and_then(number).unwrap_or(1).max(1);
            self.columns = self.columns.saturating_add(wide);
            self.cells = self.cells.saturating_add(1);
        }
        self.tables == 1 && self.columns <= COLUMNS
    }

    /// The attributes that stay: what language it is, which way it runs,
    /// how a table and a list go.
    fn attributes(&mut self, tag: &Tag, name: &str, path: &str) {
        let mut say = |key: &str, value: &str| {
            self.page.push_str(&format!(" {key}=\""));
            escape_value(value, &mut self.page);
            self.page.push('"');
        };
        if let Some(lang) = tag.get("lang").and_then(language) {
            say("lang", &lang);
        }
        if let Some(dir @ ("ltr" | "rtl" | "auto")) = tag.get("dir") {
            say("dir", dir);
        }
        let numbers: &[&str] = match name {
            "td" | "th" => &["colspan", "rowspan"],
            "ol" => &["start"],
            "li" => &["value"],
            _ => &[],
        };
        for key in numbers {
            if let Some(n) = tag.get(key).and_then(number).filter(|n| *n <= 1_000) {
                say(key, &n.to_string());
            }
        }
        if let Some(n) = self.mark(tag, path) {
            self.page.push_str(&format!(" id=\"m{n}\""));
        }
    }

    /// The number of the place, if the list of contents leads here.
    fn mark(&mut self, tag: &Tag, path: &str) -> Option<usize> {
        let id = tag.get("id")?;
        let n = *self.marks.get(&(path.to_owned(), id.to_owned()))?;
        // Only once: a second one of the same name is nobody's place.
        if self.stands.contains_key(&n) {
            return None;
        }
        self.stands.insert(n, self.book.parts.len());
        Some(n)
    }

    fn read(&mut self, path: &str, bytes: &[u8]) -> Result<(), Refusal> {
        let mut open: Vec<Open> = Vec::new();
        let mut body = false;
        // how deep something stands that goes with all that is in it
        let mut gone = 0usize;
        let mut pre = 0usize;
        let mut svg: Option<Svg> = None;
        self.tables = 0;
        walk(readable(bytes)?.as_bytes(), &mut |part| {
            if svg.is_none() && self.is_full() {
                self.cut(&open)?;
            }
            if svg.is_some() {
                return self.draw(&mut svg, part, path);
            }
            match part {
                Part::Open(_) if gone > 0 => gone = gone.saturating_add(1),
                Part::Close if gone > 0 => gone = gone.saturating_sub(1),
                Part::Text(_) if gone > 0 => {}
                Part::Text(t) => {
                    if body {
                        self.long_words(t, pre > 0, &open)?;
                    }
                }
                Part::Open(tag) => {
                    let name = small(tag);
                    let played = PLAYED.contains(&name.as_str());
                    if played || GONE.contains(&name.as_str()) || tag.get("hidden").is_some() {
                        self.book.left_out |= played;
                        gone = 1;
                        return Ok(());
                    }
                    match name.as_str() {
                        "body" => {
                            body = true;
                            open.push(Open::Passed);
                        }
                        "svg" if body => svg = Some(Svg::begin(tag)),
                        "img" if body => {
                            let to = place(path, tag.get("src").unwrap_or_default()).0;
                            let n = self.picture(&to);
                            self.img(n, tag.get("alt").unwrap_or_default());
                            open.push(Open::Passed);
                        }
                        _ => match kept(&name).filter(|_| body) {
                            Some("table") if self.tables > 0 => {
                                self.tables = self.tables.saturating_add(1);
                                self.page.push(' ');
                                open.push(Open::Inner);
                            }
                            Some(kept) if !self.in_grid(tag, kept) => {
                                self.page.push(' ');
                                open.push(Open::Passed);
                            }
                            Some(kept) => {
                                self.tags = self.tags.saturating_add(1);
                                if kept == "table" {
                                    self.tables = 1;
                                    (self.columns, self.cells) = (0, 0);
                                }
                                self.page.push('<');
                                self.page.push_str(kept);
                                self.attributes(tag, kept, path);
                                self.page.push('>');
                                pre = pre.saturating_add(usize::from(kept == "pre"));
                                open.push(Open::Kept(kept));
                            }
                            None => {
                                // a place that is only an empty anchor
                                if let Some(n) = self.mark(tag, path) {
                                    self.page.push_str(&format!("<span id=\"m{n}\"></span>"));
                                }
                                open.push(Open::Passed);
                            }
                        },
                    }
                }
                Part::Close => {
                    let name = match open.pop() {
                        Some(Open::Kept(name)) => name,
                        Some(Open::Inner) => {
                            self.tables = self.tables.saturating_sub(1);
                            return Ok(());
                        }
                        _ => return Ok(()),
                    };
                    if !matches!(name, "br" | "hr") {
                        self.page.push_str(&format!("</{name}>"));
                    }
                    pre = pre.saturating_sub(usize::from(name == "pre"));
                    if name == "table" {
                        self.tables = 0;
                    }
                    let from = open.iter().rposition(|o| matches!(o, Open::Kept("table")));
                    if let Some(table) = from.and_then(|n| open.get(n..)) {
                        // The rest of the rows stand in a table of their own.
                        if name == "tr" && self.cells > CELLS {
                            self.shut(table);
                            self.again(table);
                            self.cells = 0;
                        }
                    }
                    let loose = |o: &Open| matches!(o, Open::Passed | Open::Kept("div"));
                    let ends = matches!(name, "p" | "div" | "ul" | "ol" | "table" | "blockquote");
                    if ends
                        && (self.page.len() > LONG || self.tags > MANY)
                        && open.iter().all(loose)
                    {
                        let boxes = open.iter().filter(|o| matches!(o, Open::Kept(_))).count();
                        self.page.push_str(&"</div>".repeat(boxes));
                        self.turn()?;
                        self.page.push_str(&"<div>".repeat(boxes));
                    }
                }
            }
            Ok(())
        })?;
        self.turn()
    }

    /// One more part of a drawing among the words; at its end it becomes a
    /// picture like all others.
    fn draw(&mut self, svg: &mut Option<Svg>, part: Part<'_>, path: &str) -> Result<(), Refusal> {
        let Some(s) = svg else { return Ok(()) };
        match part {
            Part::Open(tag) => s.open(tag, path),
            Part::Text(t) => {
                escape(t, &mut s.out);
                let named = s.names.last().map(String::as_str);
                if matches!(named, Some("title" | "desc")) && s.words.len() < 4 * TITLE {
                    s.words.push_str(t);
                }
            }
            Part::Close => {
                s.close();
                if s.deep > 0 {
                    return Ok(());
                }
                let Some(done) = svg.take() else {
                    return Ok(());
                };
                let alt = title(&done.words).unwrap_or_default();
                if done.holds.is_empty() {
                    self.all = self.all.saturating_add(done.out.len());
                    if self.all > ALL {
                        return Err(Refusal::too_much("drawings in a book"));
                    }
                    let room = self.book.pictures.len() < PICTURES;
                    self.book.left_out |= !room;
                    let n = room.then_some(self.book.pictures.len());
                    if room {
                        self.book.pictures.push(Picture {
                            mime: "image/svg+xml",
                            bytes: done.out.into_bytes(),
                        });
                    }
                    self.img(n, &alt);
                    return Ok(());
                }
                for name in done.holds {
                    let n = self.picture(&name);
                    self.img(n, &alt);
                }
            }
        }
        Ok(())
    }
}

impl Svg {
    fn begin(tag: &Tag) -> Self {
        let mut out = Self {
            deep: 0,
            out: String::new(),
            names: Vec::new(),
            ends: Vec::new(),
            known: vec!["xml".into(), "xmlns".into()],
            holds: Vec::new(),
            words: String::new(),
        };
        // The names a drawing needs may stand further up in the page.
        let mut tag = tag.clone();
        let own = tag
            .name
            .split_once(':')
            .map_or("xmlns".to_owned(), |(p, _)| format!("xmlns:{p}"));
        for (key, value) in [
            (own.as_str(), "http://www.w3.org/2000/svg"),
            ("xmlns:xlink", "http://www.w3.org/1999/xlink"),
        ] {
            if !tag.attributes.iter().any(|(k, _)| k == key) {
                tag.attributes.push((key.to_owned(), value.to_owned()));
            }
        }
        out.open(&tag, "");
        out
    }

    fn open(&mut self, tag: &Tag, path: &str) {
        self.deep = self.deep.saturating_add(1);
        let name = small(tag);
        if name == "image" {
            self.holds
                .extend(tag.get("href").map(|to| place(path, to).0));
        }
        self.out.push('<');
        self.out.push_str(&tag.name);
        let named = tag
            .attributes
            .iter()
            .filter_map(|(k, _)| k.strip_prefix("xmlns:"));
        self.known.extend(named.map(str::to_owned));
        for (key, value) in &tag.attributes {
            // A name the page said further up, and the drawing does not.
            let before = key.split_once(':').map(|(p, _)| p);
            if before.is_some_and(|p| !self.known.iter().any(|k| k == p)) {
                continue;
            }
            self.out.push_str(&format!(" {key}=\""));
            escape_value(value, &mut self.out);
            self.out.push('"');
        }
        self.out.push('>');
        self.names.push(name);
        self.ends.push(tag.name.clone());
    }

    fn close(&mut self) {
        self.deep = self.deep.saturating_sub(1);
        self.names.pop();
        if let Some(name) = self.ends.pop() {
            self.out.push_str(&format!("</{name}>"));
        }
    }
}

/// The pieces of a book by name, and the name of its package.
fn pieces(bytes: &[u8]) -> Result<(BTreeMap<String, Vec<u8>>, String), Refusal> {
    let all = unzip(bytes, &USUAL)?;
    let all: BTreeMap<_, _> = all
        .into_iter()
        .map(|Piece { name, bytes }| (name, bytes))
        .collect();
    let list = all
        .get("META-INF/container.xml")
        .ok_or_else(|| Refusal::damaged("the e-book has no list of its pieces"))?;
    let mut main = None;
    walk(readable(list)?.as_bytes(), &mut |part| {
        if let Part::Open(tag) = part {
            if main.is_none() && small(tag) == "rootfile" {
                main = tag.get("full-path").map(|p| place("", p).0);
            }
        }
        Ok(())
    })?;
    main.map(|m| (all, m))
        .ok_or_else(|| Refusal::damaged("the e-book does not say where it begins"))
}

fn package_of(all: &BTreeMap<String, Vec<u8>>, main: &str) -> Result<Package, Refusal> {
    let missing = || Refusal::damaged("the e-book lacks its own list");
    package(main, all.get(main).ok_or_else(missing)?)
}

/// Reads an e-book. The caller has asked the safety check
/// ([`crate::reader`]).
pub(crate) fn book(bytes: &[u8]) -> Result<Book, Refusal> {
    let (all, main) = pieces(bytes)?;
    let about = package_of(&all, &main)?;
    // A list that cannot be read costs the list, not the book.
    let list = [&about.nav, &about.ncx].into_iter().flatten();
    let entries = list
        .filter_map(|name| contents(name, all.get(name)?).ok())
        .find(|e| !e.is_empty())
        .unwrap_or_default();
    let mut marks = HashMap::new();
    for e in &entries {
        if let (path, Some(id)) = &e.to {
            let next = marks.len();
            marks.entry((path.clone(), id.clone())).or_insert(next);
        }
    }
    let mut pen = Pen {
        pieces: &all,
        book: Book {
            title: about.title,
            author: about.author,
            lang: about.lang,
            rtl: about.rtl,
            ..Book::default()
        },
        marks,
        stands: HashMap::new(),
        shown: HashMap::new(),
        sizes: HashMap::new(),
        page: String::new(),
        filled: false,
        all: 0,
        tags: 0,
        dots: 0,
        tables: 0,
        columns: 0,
        cells: 0,
    };
    let mut begins: HashMap<&str, usize> = HashMap::new();
    for name in &about.order {
        if begins.contains_key(name.as_str()) {
            continue;
        }
        begins.insert(name, pen.book.parts.len());
        let Some(bytes) = all.get(name) else { continue };
        if gate::ending(name) == "xhtml" {
            pen.read(name, bytes)?;
        } else {
            let n = pen.picture(name);
            pen.img(n, "");
            pen.turn()?;
        }
    }
    let last = pen.book.parts.len().checked_sub(1);
    let last = last.ok_or_else(|| Refusal::damaged("the e-book has no pages"))?;
    let line = |e: Entry| {
        let (path, id) = e.to;
        let begins = *begins.get(path.as_str())?;
        let mark = id.and_then(|id| pen.marks.get(&(path, id)).copied());
        let stands = mark.and_then(|n| Some((n, *pen.stands.get(&n)?)));
        Some(Line {
            title: e.title,
            depth: e.depth,
            part: stands.map_or(begins, |(_, part)| part).min(last),
            mark: stands.map(|(n, _)| n),
        })
    };
    let contents = entries.into_iter().filter_map(line).collect();
    Ok(Book {
        contents,
        ..pen.book
    })
}
