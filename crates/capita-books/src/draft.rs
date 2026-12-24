// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! What the readers write into while they go through a file.

use crate::model::{letters, words, Block, Dress, Finding, Lost, Part, Picture, Run, Shown};
use crate::picture;
use base64::Engine;
use std::collections::BTreeSet;
use url::Url;

/// Deepest that elements of a file may lie in each other; what lies deeper
/// is taken as plain words.
pub(crate) const DEEPEST: usize = 100;
/// Deepest that lists and quotes lie in each other in a book.
const NESTED: usize = 6;
/// Widest table; a wider one is written row by row.
const COLUMNS: usize = 12;
/// Most pictures inside one file.
const PICTURES: usize = 2_000;
/// Most that one file may weigh ([`crate::model::weight`]): three thick
/// novels. A small file can say the same note a million times.
pub(crate) const HEAVIEST: usize = 3_000_000;
/// Missing pictures that are named one by one.
const NAMED: usize = 200;

/// A part that is being written.
#[derive(Default)]
pub(crate) struct Draft {
    /// The name of the file: links and pictures start from its folder.
    name: String,
    blocks: Vec<Block>,
    runs: Vec<Run>,
    nested: usize,
    /// The title the file gives itself outside its text.
    pub title: Option<String>,
    pictures: Vec<Picture>,
    findings: Vec<Finding>,
    hosts: BTreeSet<String>,
    formulas: u32,
    /// The title is a line of the text.
    pub title_is_line: bool,
    /// missing pictures that are not named any more
    more: u32,
    /// all letters so far
    said: usize,
}

impl Draft {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }

    /// Words in the paragraph that is being written. Spaces and new lines
    /// count as one space; a wanted new line is [`Self::new_line`].
    pub fn say(&mut self, text: &str, dress: &Dress) {
        let mut out = String::with_capacity(text.len());
        let mut space = self
            .runs
            .last()
            .is_none_or(|r| r.text.ends_with([' ', '\n']));
        for c in text.chars() {
            if c == ' ' || c == '\n' || c == '\t' || c == '\r' || c == '\x0c' {
                if !space {
                    out.push(' ');
                }
                space = true;
            } else if !c.is_control() && c != '\u{feff}' {
                out.push(c);
                space = false;
            }
        }
        self.put(&out, dress);
    }

    /// A new line in the paragraph.
    pub fn new_line(&mut self) {
        if !self.runs.is_empty() {
            let dress = Dress::default();
            self.put("\n", &dress);
        }
    }

    fn put(&mut self, text: &str, dress: &Dress) {
        if text.is_empty() || !self.room(text.chars().count()) {
            return;
        }
        match self.runs.last_mut() {
            Some(last) if last.dress == *dress && last.note.is_empty() => last.text.push_str(text),
            _ => self.runs.push(Run {
                text: text.to_owned(),
                dress: dress.clone(),
                note: Vec::new(),
            }),
        }
    }

    /// Counts letters; `false` if there are too many ([`Self::too_long`]).
    fn room(&mut self, more: usize) -> bool {
        self.said = self.said.saturating_add(more);
        !self.too_long()
    }

    /// `true` if the file holds more letters than a book can take.
    pub fn too_long(&self) -> bool {
        self.said > HEAVIEST
    }

    /// `true` if nothing was written yet.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.runs.is_empty()
    }

    /// Words with their dress behind the ones that are there.
    pub fn extend_runs(&mut self, runs: &[Run]) {
        for r in runs {
            self.put(&r.text, &r.dress);
        }
    }

    /// A footnote at this place.
    pub fn note(&mut self, note: Vec<Run>) {
        let long = note.iter().map(|r| r.text.chars().count()).sum();
        if self.room(long) && !words(&note).is_empty() {
            self.runs.push(Run {
                note,
                ..Run::default()
            });
        }
    }

    fn take_runs(&mut self) -> Vec<Run> {
        let mut runs = std::mem::take(&mut self.runs);
        tidy(&mut runs);
        runs
    }

    /// Ends the paragraph.
    pub fn end(&mut self) {
        let runs = self.take_runs();
        if !runs.is_empty() {
            self.blocks.push(Block::Paragraph { runs });
        }
    }

    /// Ends the paragraph as a heading; 1 is the greatest.
    pub fn end_heading(&mut self, level: u8) {
        let runs = self.take_runs();
        if !runs.is_empty() {
            self.blocks.push(Block::Heading { level, runs });
        }
    }

    /// Something that is no paragraph.
    pub fn add(&mut self, block: Block) {
        self.end();
        let long = match &block {
            Block::Code { text } => text.chars().count(),
            Block::Paragraph { runs } | Block::Heading { runs, .. } => {
                runs.iter().map(|r| r.text.chars().count()).sum()
            }
            _ => 0,
        };
        if self.room(long) {
            self.blocks.push(block);
        }
    }

    /// Blocks written by another reader.
    pub fn extend(&mut self, blocks: Vec<Block>) {
        self.end();
        self.blocks.extend(blocks);
    }

    /// What `write` writes, apart from the rest.
    pub fn apart(&mut self, write: impl FnOnce(&mut Self)) -> Vec<Block> {
        self.end();
        let before = std::mem::take(&mut self.blocks);
        write(self);
        self.end();
        std::mem::replace(&mut self.blocks, before)
    }

    /// What `write` writes, as the words of a note.
    pub fn apart_as_runs(&mut self, write: impl FnOnce(&mut Self)) -> Vec<Run> {
        let runs = std::mem::take(&mut self.runs);
        let blocks = self.apart(write);
        self.runs = runs;
        let mut out = self.flat(blocks);
        // a note inside a note is only its words
        for r in &mut out {
            r.text.push_str(&words(&std::mem::take(&mut r.note)));
        }
        out.retain(|r| !r.text.is_empty());
        out
    }

    /// The words of `blocks`, a new line between two.
    fn flat(&mut self, blocks: Vec<Block>) -> Vec<Run> {
        let mut out: Vec<Run> = Vec::new();
        for block in blocks {
            let more = match block {
                Block::Paragraph { runs } | Block::Heading { runs, .. } => runs,
                Block::Quote { blocks } => self.flat(blocks),
                Block::List { items, .. } => self.flat(items.into_iter().flatten().collect()),
                Block::Table { rows, .. } => {
                    let cells = rows.into_iter().flatten();
                    self.flat(cells.map(|runs| Block::Paragraph { runs }).collect())
                }
                Block::Code { text } => vec![Run::plain(text)],
                Block::Picture { alt, .. } | Block::Page { alt, .. } => {
                    self.no_picture(&alt, "a note has no place for it");
                    Vec::new()
                }
                Block::Rule => Vec::new(),
            };
            if !out.is_empty() && !more.is_empty() {
                out.push(Run::plain("\n"));
            }
            out.extend(more);
        }
        out
    }

    /// A list or a quote made of what `write` writes; too deep, its
    /// contents stand by themselves.
    pub fn nest(&mut self, write: impl FnOnce(&mut Self), wrap: impl FnOnce(Vec<Block>) -> Block) {
        self.nested = self.nested.saturating_add(1);
        let blocks = self.apart(write);
        self.nested = self.nested.saturating_sub(1);
        if blocks.is_empty() {
        } else if self.nested < NESTED {
            self.blocks.push(wrap(blocks));
        } else {
            self.blocks.extend(blocks);
        }
    }

    /// A list; each item is what one call writes.
    pub fn list<T>(
        &mut self,
        from: Option<u32>,
        items: impl IntoIterator<Item = T>,
        mut write: impl FnMut(&mut Self, T),
    ) {
        self.nested = self.nested.saturating_add(1);
        let items: Vec<_> = items
            .into_iter()
            .map(|item| self.apart(|d| write(d, item)))
            .filter(|blocks| !blocks.is_empty())
            .collect();
        self.nested = self.nested.saturating_sub(1);
        // LibreOffice numbers its chapters with a list of headings
        let heading = |b: &Block| matches!(b, Block::Heading { .. });
        if items.is_empty() {
        } else if self.nested < NESTED && !items.iter().flatten().all(heading) {
            self.blocks.push(Block::List { from, items });
        } else {
            self.blocks.extend(items.into_iter().flatten());
        }
    }

    /// A table, if its cells hold words and nothing else. Old pages and
    /// letters use tables to place things: these are written in order.
    pub fn table(&mut self, header: bool, rows: Vec<Vec<Vec<Block>>>) {
        self.end();
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        let simple = (2..=COLUMNS).contains(&wide)
            && rows.len() > 1
            && rows
                .iter()
                .flatten()
                .flatten()
                .all(|b| matches!(b, Block::Paragraph { .. }));
        if !simple {
            self.blocks.extend(rows.into_iter().flatten().flatten());
            return;
        }
        let rows = rows
            .into_iter()
            .map(|row| {
                let mut cells: Vec<Vec<Run>> = row.into_iter().map(|c| self.flat(c)).collect();
                cells.resize(wide, Vec::new());
                cells
            })
            .collect();
        self.blocks.push(Block::Table { header, rows });
    }

    /// A picture that comes inside the file.
    pub fn picture(&mut self, bytes: &[u8], name: &str, alt: &str) {
        match picture::clean(bytes) {
            Ok(p) => self.drawn(p, alt),
            Err(why) => self.no_picture(name, &why),
        }
    }

    /// A picture that is drawn already.
    pub fn drawn(&mut self, picture: Picture, alt: &str) {
        let block = self.keep(picture).map(|picture| Block::Picture {
            picture,
            alt: line(alt),
        });
        if let Some(block) = block {
            self.add(block);
        }
    }

    /// A page that stays a picture.
    pub fn page(&mut self, picture: Picture, alt: &str) {
        if let Some(picture) = self.keep(picture) {
            let alt = line(alt);
            self.add(Block::Page { picture, alt });
        }
    }

    fn keep(&mut self, picture: Picture) -> Option<Shown> {
        let place = self.pictures.len();
        if place >= PICTURES {
            self.no_picture("", "too many pictures in one file");
            return None;
        }
        self.pictures.push(picture);
        Some(Shown::Here(place))
    }

    /// A picture the text names: inside the address itself, another file
    /// of the seller, or somewhere outside (never fetched).
    pub fn named_picture(&mut self, address: &str, alt: &str) {
        let address = address.trim();
        if let Some(data) = strip_word(address, "data:") {
            let bytes = data
                .split_once(',')
                .filter(|(kind, _)| kind.ends_with(";base64"))
                .and_then(|(_, d)| {
                    let d: String = d.chars().filter(|c| !c.is_whitespace()).collect();
                    base64::engine::general_purpose::STANDARD.decode(d).ok()
                });
            return match bytes {
                Some(bytes) => self.picture(&bytes, "in the text", alt),
                None => self.no_picture("in the text", "not a picture"),
            };
        }
        match beside(&self.name, address) {
            Some(file) => {
                let alt = line(alt);
                let picture = Shown::File(file);
                self.add(Block::Picture { picture, alt });
            }
            None => self.no_picture(address, "it lies outside, and nothing is fetched"),
        }
    }

    /// A picture is missing.
    pub fn no_picture(&mut self, name: &str, why: &str) {
        let name: String = line(name).chars().take(200).collect();
        let why = why.to_owned();
        self.find(Finding::PictureMissing { name, why });
    }

    /// Something the seller should know.
    pub fn find(&mut self, finding: Finding) {
        if self.findings.contains(&finding) {
        } else if self.findings.len() >= NAMED && matches!(finding, Finding::PictureMissing { .. })
        {
            self.more = self.more.saturating_add(1);
        } else {
            self.findings.push(finding);
        }
    }

    /// Something in a file without pages has no place in the book.
    pub fn lose(&mut self, what: Lost) {
        let pages = Vec::new();
        self.find(Finding::NotTaken { what, pages });
    }

    /// A formula became words.
    pub fn formula(&mut self) {
        self.formulas = self.formulas.saturating_add(1);
    }

    /// Where a link may lead: a web page, a mailbox, a file of the seller.
    /// Everything else (scripts, places on the own disk) leads nowhere.
    pub fn link(&mut self, address: &str) -> Option<String> {
        let address = address.trim();
        if address.is_empty() || address.starts_with('#') || address.len() > 2_000 {
            return None;
        }
        match Url::parse(address) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => {
                self.hosts.insert(url.host_str()?.to_owned());
                Some(url.into())
            }
            Ok(url) if url.scheme() == "mailto" => Some(url.into()),
            Ok(_) => None,
            Err(_) => beside(&self.name, address),
        }
    }

    /// The finished part.
    pub fn done(mut self) -> Part {
        self.end();
        if !self.hosts.is_empty() {
            let all = std::mem::take(&mut self.hosts);
            let more = all.len().saturating_sub(50);
            let mut hosts: Vec<String> = all.into_iter().take(50).collect();
            if more > 0 {
                hosts.push(format!("and {more} more"));
            }
            self.find(Finding::LinksOutside { hosts });
        }
        if self.formulas > 0 {
            let count = self.formulas;
            self.find(Finding::FormulasAsText { count });
        }
        if self.more > 0 {
            let count = self.more;
            self.find(Finding::MoreMissing { count });
        }
        let mut blocks = self.blocks;
        // The first heading, if the text begins with it, is the title.
        let mut title = self.title.map(|t| line(&t)).filter(|t| !t.is_empty());
        if let Some(Block::Heading { runs, .. }) = blocks.first() {
            let own = words(runs);
            if !own.is_empty() {
                title = Some(own);
                blocks.remove(0);
            }
        }
        levels(&mut blocks);
        Part {
            title,
            title_is_line: self.title_is_line,
            blocks,
            pictures: self.pictures,
            findings: self.findings,
        }
    }
}

/// `text` on one line, without signs that are no letters.
pub(crate) fn line(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| *c != '\u{feff}')
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The rest of `text` after `word`, whatever its case.
pub(crate) fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    text.get(..word.len())
        .filter(|start| start.eq_ignore_ascii_case(word))
        .and_then(|_| text.get(word.len()..))
}

/// No spaces at the ends, none before a new line, no empty words.
fn tidy(runs: &mut Vec<Run>) {
    while let Some(first) = runs.first_mut().filter(|r| r.note.is_empty()) {
        first.text = first.text.trim_start_matches([' ', '\n']).to_owned();
        if !first.text.is_empty() {
            break;
        }
        runs.remove(0);
    }
    while let Some(last) = runs.last_mut().filter(|r| r.note.is_empty()) {
        last.text = last.text.trim_end_matches([' ', '\n']).to_owned();
        if !last.text.is_empty() {
            break;
        }
        runs.pop();
    }
}

/// The headings that are there become 2, 3, 4 …, without gaps.
fn levels(blocks: &mut [Block]) {
    fn each(blocks: &mut [Block], f: &mut dyn FnMut(&mut u8)) {
        for b in blocks {
            match b {
                Block::Heading { level, .. } => f(level),
                Block::Quote { blocks } => each(blocks, f),
                Block::List { items, .. } => items.iter_mut().for_each(|i| each(i, f)),
                _ => {}
            }
        }
    }
    let mut used = BTreeSet::new();
    each(blocks, &mut |l| {
        used.insert(*l);
    });
    each(blocks, &mut |l| {
        let rank = used.iter().position(|u| u == l).unwrap_or(0);
        *l = u8::try_from(rank).unwrap_or(4).min(4).saturating_add(2);
    });
}

/// `address` as the name of another file of the seller, seen from the file
/// `from`; `None` if it leads out of the seller's folder or is an address
/// elsewhere.
pub(crate) fn beside(from: &str, address: &str) -> Option<String> {
    let address = address.split(['#', '?']).next().unwrap_or("");
    if address.is_empty() || address.starts_with(['/', '\\']) || Url::parse(address).is_ok() {
        return None;
    }
    let address = percent(address).replace('\\', "/");
    let mut path: Vec<&str> = from.split('/').collect();
    path.pop();
    for step in address.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            s => path.push(s),
        }
    }
    (!path.is_empty()).then(|| path.join("/"))
}

/// `%20` and the like as the letters they stand for.
fn percent(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = (first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(first));
        rest = if code.is_some() {
            after.get(2..).unwrap_or_default()
        } else {
            after
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every word of a part, for a look at what is hidden in them.
pub(crate) fn all_words(part: &Part) -> String {
    let mut out = part.title.clone().unwrap_or_default();
    letters(&part.blocks, &mut |text| {
        out.push('\n');
        out.push_str(text);
    });
    out
}
