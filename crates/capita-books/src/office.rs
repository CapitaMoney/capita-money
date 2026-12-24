// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Letters and manuscripts: DOCX (Word) and ODT (LibreOffice).
//!
//! Both are ZIP archives of XML. Taken over: words, headings, lists,
//! tables, footnotes, pictures, links. Left aside: page layout, headers and
//! footers, comments, deleted text of tracked changes, a table of contents
//! (the book gets its own). A file with macros is refused.

use crate::draft::{Draft, DEEPEST};
use crate::model::{Block, Dress, Lost};
use crate::picture;
use crate::read::{marked, SOLD};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

/// Most one piece of the archive may unpack to.
const PIECE: u64 = 128 * 1024 * 1024;
/// Most pieces of XML in one document.
const NODES: u32 = 4_000_000;
/// The main piece of a DOCX.
const TEXT: &str = "text";
/// Said of a file with macros.
const MACROS: &str = "it carries macros (small programs); save it without them";

pub(crate) struct Archive<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        ZipArchive::new(Cursor::new(bytes))
            .map(Self)
            .map_err(|e| format!("a damaged archive: {e}"))
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.index_for_name(name).is_some()
    }

    fn get(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let file = self
            .0
            .by_name(name)
            .map_err(|_| format!("{name} is missing"))?;
        let mut out = Vec::new();
        file.take(PIECE.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| format!("{name}: {e}"))?;
        if u64::try_from(out.len()).unwrap_or(u64::MAX) > PIECE {
            return Err(format!("{name} is too large"));
        }
        Ok(out)
    }

    fn text(&mut self, name: &str) -> Result<String, String> {
        String::from_utf8(self.get(name)?).map_err(|_| format!("{name} is not UTF-8"))
    }

    /// The first bytes of `mimetype`, which says what an ODT or EPUB is.
    pub fn mimetype(&mut self) -> String {
        self.text("mimetype").unwrap_or_default().trim().to_owned()
    }
}

fn xml(text: &str) -> Result<Document<'_>, String> {
    let options = ParsingOptions {
        nodes_limit: NODES,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options).map_err(|e| format!("damaged: {e}"))
}

type El<'a> = Node<'a, 'a>;

fn name<'a>(n: El<'a>) -> &'a str {
    n.tag_name().name()
}

/// An attribute by its name, whatever its namespace.
fn attr<'a>(n: El<'a>, key: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == key).map(|a| a.value())
}

fn child<'a>(n: El<'a>, key: &str) -> Option<El<'a>> {
    n.children().find(|c| name(*c) == key)
}

fn text_of(n: El<'_>) -> String {
    n.descendants()
        .filter_map(|d| d.text().filter(|_| d.is_text()))
        .collect()
}

// ---------------------------------------------------------------- DOCX

/// What a paragraph style of Word says.
#[derive(Clone, Default)]
struct Style {
    based_on: Option<String>,
    heading: Option<u8>,
    contents: bool,
    list: Option<(String, u8)>,
}

struct Word<'a> {
    styles: BTreeMap<String, Style>,
    /// list number and level → first number; dots are not in here
    numbers: BTreeMap<(String, u8), u32>,
    /// number of the next item, for a list that goes on after a paragraph
    counts: BTreeMap<(String, u8), u32>,
    /// piece of the file and id → where it leads
    links: BTreeMap<(&'static str, String), String>,
    /// The piece that is being read.
    piece: &'static str,
    notes: BTreeMap<(&'static str, String), El<'a>>,
    archive: Archive<'a>,
}

/// A paragraph of a list waits here until the whole list is seen.
struct Item {
    level: u8,
    from: Option<u32>,
    blocks: Vec<Block>,
}

/// `true` unless the switch says off.
fn on(n: Option<El<'_>>) -> bool {
    n.is_some_and(|n| !matches!(attr(n, "val"), Some("0" | "false" | "off" | "none")))
}

fn level(text: &str) -> Option<u8> {
    text.parse::<u8>().ok().filter(|l| *l < 9)
}

fn word_styles(doc: &Document<'_>) -> BTreeMap<String, Style> {
    let mut out = BTreeMap::new();
    for s in doc
        .root_element()
        .children()
        .filter(|n| name(*n) == "style")
    {
        let Some(id) = attr(s, "styleId") else {
            continue;
        };
        let called = child(s, "name")
            .and_then(|n| attr(n, "val"))
            .unwrap_or("")
            .to_ascii_lowercase();
        let look = child(s, "pPr");
        let outline = look
            .and_then(|p| child(p, "outlineLvl"))
            .and_then(|n| attr(n, "val"))
            .and_then(level)
            .map(|l| l.saturating_add(1));
        let by_name = match called.as_str() {
            "title" => Some(0),
            _ => called.strip_prefix("heading ").and_then(level),
        };
        out.insert(
            id.to_owned(),
            Style {
                based_on: child(s, "basedOn")
                    .and_then(|n| attr(n, "val"))
                    .map(str::to_owned),
                heading: by_name.or(outline),
                contents: called.starts_with("toc ") || called == "toc heading",
                list: look.and_then(list_of),
            },
        );
    }
    out
}

fn list_of(look: El<'_>) -> Option<(String, u8)> {
    let list = child(look, "numPr")?;
    let id = child(list, "numId").and_then(|n| attr(n, "val"))?;
    let at = child(list, "ilvl")
        .and_then(|n| attr(n, "val"))
        .and_then(level)
        .unwrap_or(0);
    Some((id.to_owned(), at))
}

fn word_numbers(doc: &Document<'_>) -> BTreeMap<(String, u8), u32> {
    let root = doc.root_element();
    let mut kinds: BTreeMap<&str, Vec<(u8, u32)>> = BTreeMap::new();
    for a in root.children().filter(|n| name(*n) == "abstractNum") {
        let levels = a
            .children()
            .filter(|n| name(*n) == "lvl")
            .filter_map(|l| {
                let kind = child(l, "numFmt").and_then(|n| attr(n, "val"))?;
                let first = child(l, "start")
                    .and_then(|n| attr(n, "val"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1);
                (!matches!(kind, "bullet" | "none"))
                    .then(|| attr(l, "ilvl").and_then(level).map(|at| (at, first)))
                    .flatten()
            })
            .collect();
        kinds.insert(attr(a, "abstractNumId").unwrap_or(""), levels);
    }
    let mut out = BTreeMap::new();
    for n in root.children().filter(|n| name(*n) == "num") {
        let levels = child(n, "abstractNumId")
            .and_then(|a| attr(a, "val"))
            .and_then(|a| kinds.get(a));
        for (at, first) in levels.into_iter().flatten() {
            // this list begins elsewhere
            let own = n
                .children()
                .filter(|o| name(*o) == "lvlOverride")
                .find(|o| attr(*o, "ilvl").and_then(level) == Some(*at))
                .and_then(|o| child(o, "startOverride"))
                .and_then(|s| attr(s, "val")?.parse().ok());
            let id = attr(n, "numId").unwrap_or("").to_owned();
            out.insert((id, *at), own.unwrap_or(*first));
        }
    }
    out
}

/// Reads a DOCX into `draft`.
pub(crate) fn docx(mut archive: Archive<'_>, draft: &mut Draft) -> Result<(), String> {
    let macros = archive
        .0
        .file_names()
        .flatten()
        .any(|n| n.to_ascii_lowercase().contains("vbaproject"));
    let kinds = archive.text("[Content_Types].xml").unwrap_or_default();
    if macros || kinds.to_ascii_lowercase().contains("macroenabled") {
        return Err(MACROS.into());
    }
    let body = archive.text("word/document.xml")?;
    if marked(&body) {
        return Err(SOLD.into());
    }
    let body = xml(&body)?;
    let mut optional = |name: &str| archive.text(name).unwrap_or_else(|_| "<none/>".into());
    let styles = optional("word/styles.xml");
    let numbers = optional("word/numbering.xml");
    let mut links = BTreeMap::new();
    for (piece, rels) in [
        (TEXT, "word/_rels/document.xml.rels"),
        ("footnote", "word/_rels/footnotes.xml.rels"),
        ("endnote", "word/_rels/endnotes.xml.rels"),
    ] {
        let rels = optional(rels);
        let all = xml(&rels)?;
        for r in all.root_element().children() {
            if let (Some(id), Some(to)) = (attr(r, "Id"), attr(r, "Target")) {
                links.insert((piece, id.to_owned()), to.to_owned());
            }
        }
    }
    let feet = optional("word/footnotes.xml");
    let ends = optional("word/endnotes.xml");
    let (feet, ends) = (xml(&feet)?, xml(&ends)?);
    let mut notes = BTreeMap::new();
    for (kind, doc) in [("footnote", &feet), ("endnote", &ends)] {
        for n in doc.root_element().children().filter(|n| name(*n) == kind) {
            // the lines above the notes count as notes too
            if attr(n, "type").is_none_or(|t| t == "normal") {
                notes.insert((kind, attr(n, "id").unwrap_or("").to_owned()), n);
            }
        }
    }
    let mut word = Word {
        styles: word_styles(&xml(&styles)?),
        numbers: word_numbers(&xml(&numbers)?),
        counts: BTreeMap::new(),
        links,
        piece: TEXT,
        notes,
        archive,
    };
    word.blocks(body.root_element(), draft, 0);
    Ok(())
}

impl Word<'_> {
    /// What the style chain of a paragraph says first.
    fn style<T>(&self, id: Option<&str>, get: impl Fn(&Style) -> Option<T>) -> Option<T> {
        let mut style = self.styles.get(id?)?;
        for _ in 0..20 {
            if let Some(found) = get(style) {
                return Some(found);
            }
            style = self.styles.get(style.based_on.as_deref()?)?;
        }
        None
    }

    fn blocks(&mut self, parent: El<'_>, draft: &mut Draft, depth: usize) {
        if depth > DEEPEST {
            return draft.say(&text_of(parent), &Dress::default());
        }
        let deeper = depth.saturating_add(1);
        let mut items: Vec<Item> = Vec::new();
        for n in parent.children().filter(Node::is_element) {
            match name(n) {
                "p" => {
                    match self.paragraph(n, draft, deeper) {
                        Some(Ok(item)) => items.push(item),
                        Some(Err(blocks)) => {
                            write_lists(std::mem::take(&mut items), draft);
                            draft.extend(blocks);
                        }
                        None => {}
                    }
                    continue;
                }
                "tbl" | "sdt" | "body" | "sdtContent" | "ins" | "moveTo" | "customXml"
                | "smartTag" | "altChunk" => write_lists(std::mem::take(&mut items), draft),
                _ => {}
            }
            match name(n) {
                "altChunk" => draft.lose(Lost::Inside),
                "tbl" => {
                    let mut rows = Vec::new();
                    let mut header = false;
                    for row in n.children().filter(|n| name(*n) == "tr") {
                        let marked = child(row, "trPr").and_then(|p| child(p, "tblHeader"));
                        header |= rows.is_empty() && on(marked);
                        rows.push(
                            row.children()
                                .filter(|n| name(*n) == "tc")
                                .map(|cell| draft.apart(|d| self.blocks(cell, d, deeper)))
                                .collect(),
                        );
                    }
                    draft.table(header, rows);
                }
                "sdt" => {
                    let made = n
                        .descendants()
                        .find(|d| name(*d) == "docPartGallery")
                        .and_then(|d| attr(d, "val"));
                    if made != Some("Table of Contents") {
                        self.blocks(n, draft, deeper);
                    }
                }
                "body" | "sdtContent" | "ins" | "moveTo" | "customXml" | "smartTag" => {
                    self.blocks(n, draft, deeper);
                }
                _ => {}
            }
        }
        write_lists(items, draft);
    }

    /// One paragraph: an item of a list, or what else it holds; `None` if
    /// that is nothing.
    fn paragraph(
        &mut self,
        p: El<'_>,
        draft: &mut Draft,
        depth: usize,
    ) -> Option<Result<Item, Vec<Block>>> {
        let look = child(p, "pPr");
        let style = look
            .and_then(|l| child(l, "pStyle"))
            .and_then(|n| attr(n, "val"));
        if self.style(style, |s| s.contents.then_some(())).is_some() {
            return None;
        }
        let own = look
            .and_then(|l| child(l, "outlineLvl"))
            .and_then(|n| attr(n, "val"))
            .and_then(level)
            .map(|l| l.saturating_add(1));
        let heading = own.or_else(|| self.style(style, |s| s.heading));
        let list = look
            .and_then(list_of)
            .or_else(|| self.style(style, |s| s.list.clone()))
            .filter(|(id, _)| id != "0");
        let blocks = draft.apart(|d| {
            self.runs(p, d, &Dress::default(), depth);
            if let Some(level) = heading {
                d.end_heading(level);
            }
        });
        if blocks.is_empty() {
            return None;
        }
        let Some((id, level)) = list.filter(|_| heading.is_none()) else {
            return Some(Err(blocks));
        };
        // what lies deeper is counted anew
        self.counts.retain(|(i, l), _| *i != id || *l <= level);
        let key = (id, level);
        let from = self.numbers.get(&key).map(|first| {
            let next = self.counts.entry(key).or_insert(*first);
            let this = *next;
            *next = this.saturating_add(1);
            this
        });
        Some(Ok(Item {
            level,
            from,
            blocks,
        }))
    }

    fn runs(&mut self, parent: El<'_>, draft: &mut Draft, dress: &Dress, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let deeper = depth.saturating_add(1);
        for n in parent.children().filter(Node::is_element) {
            match name(n) {
                "r" => {
                    let mut dress = dress.clone();
                    if let Some(look) = child(n, "rPr") {
                        if on(child(look, "vanish")) {
                            continue;
                        }
                        dress.bold = on(child(look, "b"));
                        dress.italic = on(child(look, "i"));
                        let height = child(look, "vertAlign").and_then(|v| attr(v, "val"));
                        dress.raised = height == Some("superscript");
                        dress.lowered = height == Some("subscript");
                    }
                    self.runs(n, draft, &dress, deeper);
                }
                "t" => draft.say(&text_of(n), dress),
                "tab" | "ptab" => draft.say(" ", dress),
                // a sign of a special font: its lists' dots are known
                "sym" => match attr(n, "char") {
                    Some("F0B7" | "F0A7" | "00B7") => draft.say("•", dress),
                    _ => draft.lose(Lost::Letters),
                },
                "noBreakHyphen" => draft.say("\u{2011}", dress),
                "softHyphen" => draft.say("\u{ad}", dress),
                "br" | "cr" if attr(n, "type").is_none_or(|t| t == "textWrapping") => {
                    draft.new_line();
                }
                "hyperlink" => {
                    let mut dress = dress.clone();
                    dress.to = attr(n, "id")
                        .and_then(|id| self.links.get(&(self.piece, id.to_owned())))
                        .and_then(|to| draft.link(to));
                    self.runs(n, draft, &dress, deeper);
                }
                kind @ ("footnoteReference" | "endnoteReference") => {
                    let kind = if kind.starts_with('f') {
                        "footnote"
                    } else {
                        "endnote"
                    };
                    let id = attr(n, "id").unwrap_or("").to_owned();
                    // taken out: a note is written once, never inside itself
                    if let Some(note) = self.notes.remove(&(kind, id)) {
                        let around = std::mem::replace(&mut self.piece, kind);
                        let runs = draft.apart_as_runs(|d| self.blocks(note, d, deeper));
                        self.piece = around;
                        draft.note(runs);
                    }
                }
                "drawing" | "pict" | "object" => {
                    let alt = n
                        .descendants()
                        .find(|d| name(*d) == "docPr")
                        .and_then(|d| attr(d, "descr"))
                        .unwrap_or("");
                    if !self.drawing(n, draft, alt, deeper) {
                        draft.lose(Lost::Drawing);
                    }
                }
                // how a word is spoken, above it
                "ruby" => {
                    for (piece, before, after) in [("rubyBase", "", ""), ("rt", "(", ")")] {
                        if let Some(piece) = child(n, piece) {
                            draft.say(before, dress);
                            self.runs(piece, draft, dress, deeper);
                            draft.say(after, dress);
                        }
                    }
                }
                "AlternateContent" => {
                    if let Some(first) = child(n, "Choice") {
                        self.runs(first, draft, dress, deeper);
                    }
                }
                "oMath" => {
                    draft.formula();
                    draft.say(&text_of(n), dress);
                }
                "ins" | "moveTo" | "smartTag" | "sdt" | "sdtContent" | "fldSimple" | "bdo"
                | "dir" | "customXml" | "oMathPara" => {
                    self.runs(n, draft, dress, deeper);
                }
                _ => {}
            }
        }
    }

    /// The pictures and the text in a drawing; `false` if there are none.
    fn drawing(&mut self, parent: El<'_>, draft: &mut Draft, alt: &str, depth: usize) -> bool {
        if depth > DEEPEST {
            return false;
        }
        let deeper = depth.saturating_add(1);
        let mut any = false;
        for d in parent.children().filter(Node::is_element) {
            let id = match name(d) {
                "blip" => attr(d, "embed"),
                "imagedata" => attr(d, "id"),
                // a box with text of its own
                "txbxContent" => {
                    let boxed = draft.apart(|draft| self.blocks(d, draft, deeper));
                    any |= !boxed.is_empty();
                    draft.extend(boxed);
                    continue;
                }
                // the same once more, for old programs
                "Fallback" => continue,
                _ => {
                    any |= self.drawing(d, draft, alt, deeper);
                    continue;
                }
            };
            let id = id.unwrap_or("").to_owned();
            let Some(target) = self.links.get(&(self.piece, id)) else {
                continue;
            };
            any = true;
            let target = target.trim_start_matches('/');
            let inside = match target.strip_prefix("word/") {
                Some(_) => target.to_owned(),
                None => format!("word/{target}"),
            };
            match self.archive.get(&inside) {
                Ok(bytes) => draft.picture(&bytes, target, alt),
                Err(_) => draft.no_picture(target, "it is not in the file"),
            }
        }
        any
    }
}

/// Paragraphs with levels become lists inside lists.
fn write_lists(items: Vec<Item>, draft: &mut Draft) {
    let mut rest = items.into_iter().peekable();
    while let Some(first) = rest.peek() {
        // one list goes on while its items lie as deep or deeper
        let (level, from) = (first.level, first.from);
        // and are counted on
        let mut next = from;
        let mut groups: Vec<(Vec<Block>, Vec<Item>)> = Vec::new();
        while let Some(item) =
            rest.next_if(|i| i.level > level || (i.level == level && i.from == next))
        {
            match groups.last_mut() {
                Some((_, below)) if item.level > level => below.push(item),
                _ => {
                    next = item.from.map(|n| n.saturating_add(1));
                    groups.push((item.blocks, Vec::new()));
                }
            }
        }
        draft.list(from, groups, |d, (blocks, below)| {
            d.extend(blocks);
            write_lists(below, d);
        });
    }
}

// ----------------------------------------------------------------- ODT

struct Writer<'a> {
    /// style → bold, italic, raised, lowered
    looks: BTreeMap<String, Dress>,
    /// styles that make a title
    titles: Vec<String>,
    /// list style → first number of its first level
    numbered: BTreeMap<String, u32>,
    /// list style → number of the next item, for a list that goes on
    counts: BTreeMap<String, u32>,
    archive: Archive<'a>,
}

/// Drawings of LibreOffice; some hold text.
fn is_drawing(name: &str) -> bool {
    matches!(
        name,
        "custom-shape"
            | "g"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "regular-polygon"
            | "path"
            | "connector"
            | "caption"
            | "measure"
    )
}

/// Reads an ODT into `draft`.
pub(crate) fn odt(mut archive: Archive<'_>, draft: &mut Draft) -> Result<(), String> {
    let macros = archive.0.file_names().flatten().any(|n| {
        let empty_list = n.ends_with("script-lc.xml") || n.ends_with("script-lb.xml");
        (n.starts_with("Basic/") || n.starts_with("Scripts/")) && !empty_list && !n.ends_with('/')
    });
    if macros {
        return Err(MACROS.into());
    }
    if archive
        .text("META-INF/manifest.xml")
        .is_ok_and(|m| m.contains("encryption-data"))
    {
        return Err("it is locked with a password".into());
    }
    let content = archive.text("content.xml")?;
    if marked(&content) {
        return Err(SOLD.into());
    }
    let content = xml(&content)?;
    let common = archive
        .text("styles.xml")
        .unwrap_or_else(|_| "<none/>".into());
    let common = xml(&common)?;
    let mut writer = Writer {
        looks: BTreeMap::new(),
        titles: vec!["Title".into()],
        numbered: BTreeMap::new(),
        counts: BTreeMap::new(),
        archive,
    };
    for doc in [&common, &content] {
        for s in doc.descendants() {
            let Some(called) = attr(s, "name") else {
                continue;
            };
            match name(s) {
                "style" => writer.style(s, called),
                "list-style" => {
                    let first = s.children().find(Node::is_element);
                    if let Some(n) = first.filter(|n| name(*n) == "list-level-style-number") {
                        let from = attr(n, "start-value").and_then(|v| v.parse().ok());
                        // without a form of number there is none to see
                        if attr(n, "num-format").is_some_and(|f| !f.is_empty()) {
                            writer.numbered.insert(called.to_owned(), from.unwrap_or(1));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // styles for numbers and dates have pieces called "text" too
    let body = child(content.root_element(), "body").and_then(|b| child(b, "text"));
    if let Some(body) = body {
        writer.blocks(body, draft, None, 0);
    }
    Ok(())
}

impl Writer<'_> {
    fn style(&mut self, s: El<'_>, called: &str) {
        let parent = attr(s, "parent-style-name").unwrap_or("");
        if self.titles.iter().any(|t| t == parent) {
            self.titles.push(called.to_owned());
        }
        // only words have a look of their own; paragraphs are plain
        if attr(s, "family") != Some("text") {
            return;
        }
        let mut dress = self.looks.get(parent).cloned().unwrap_or_default();
        if let Some(look) = child(s, "text-properties") {
            if let Some(weight) = attr(look, "font-weight") {
                dress.bold = weight != "normal";
            }
            if let Some(slant) = attr(look, "font-style") {
                dress.italic = slant != "normal";
            }
            if let Some(place) = attr(look, "text-position") {
                dress.raised = place.starts_with("super");
                dress.lowered = place.starts_with("sub");
            }
        }
        self.looks.insert(called.to_owned(), dress);
    }

    /// `list`: the style of the list around, for lists inside it.
    fn blocks(&mut self, parent: El<'_>, draft: &mut Draft, list: Option<&str>, depth: usize) {
        if depth > DEEPEST {
            return draft.say(&text_of(parent), &Dress::default());
        }
        let deeper = depth.saturating_add(1);
        for n in parent.children().filter(Node::is_element) {
            match name(n) {
                what @ ("p" | "h") => {
                    let title =
                        attr(n, "style-name").is_some_and(|s| self.titles.iter().any(|t| t == s));
                    draft.end();
                    self.runs(n, draft, &Dress::default(), deeper);
                    if what == "h" {
                        let level = attr(n, "outline-level").and_then(level);
                        draft.end_heading(level.unwrap_or(1));
                    } else if title {
                        draft.end_heading(0);
                    } else {
                        draft.end();
                    }
                }
                "list" => {
                    let style = attr(n, "style-name").or(list);
                    let first = style.and_then(|s| self.numbered.get(s)).copied();
                    let items: Vec<_> = n
                        .children()
                        .filter(|n| matches!(name(*n), "list-item" | "list-header"))
                        .collect();
                    let goes_on = attr(n, "continue-numbering") == Some("true")
                        || attr(n, "continue-list").is_some();
                    let from = first.map(|first| {
                        let next = self.counts.get(style.unwrap_or("")).copied();
                        next.filter(|_| goes_on).unwrap_or(first)
                    });
                    let many = u32::try_from(items.len()).unwrap_or(u32::MAX);
                    draft.end();
                    draft.list(from, items, |d, item| self.blocks(item, d, style, deeper));
                    // afterwards: a list inside this one has the same style
                    if let (Some(from), Some(style)) = (from, style) {
                        self.counts
                            .insert(style.to_owned(), from.saturating_add(many));
                    }
                }
                "table" => {
                    let mut rows = Vec::new();
                    let mut header = false;
                    self.rows(n, draft, &mut rows, &mut header, deeper);
                    draft.table(header, rows);
                }
                "section" | "numbered-paragraph" | "index-body" | "bibliography" => {
                    self.blocks(n, draft, list, deeper);
                }
                shape if is_drawing(shape) => {
                    draft.lose(Lost::Drawing);
                    self.blocks(n, draft, list, deeper);
                }
                "frame" => {
                    draft.end();
                    self.frame(n, draft, deeper);
                }
                _ => {}
            }
        }
    }

    fn rows(
        &mut self,
        parent: El<'_>,
        draft: &mut Draft,
        rows: &mut Vec<Vec<Vec<Block>>>,
        header: &mut bool,
        depth: usize,
    ) {
        if depth > DEEPEST {
            return;
        }
        let deeper = depth.saturating_add(1);
        for n in parent.children() {
            match name(n) {
                "table-header-rows" => {
                    *header |= rows.is_empty();
                    self.rows(n, draft, rows, header, deeper);
                }
                "table-rows" | "table-row-group" => self.rows(n, draft, rows, header, deeper),
                "table-row" => rows.push(
                    n.children()
                        .filter(|n| matches!(name(*n), "table-cell" | "covered-table-cell"))
                        .map(|cell| draft.apart(|d| self.blocks(cell, d, None, deeper)))
                        .collect(),
                ),
                _ => {}
            }
        }
    }

    fn runs(&mut self, parent: El<'_>, draft: &mut Draft, dress: &Dress, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let deeper = depth.saturating_add(1);
        for n in parent.children() {
            if let Some(text) = n.text().filter(|_| n.is_text()) {
                draft.say(text, dress);
                continue;
            }
            match name(n) {
                "span" => {
                    let mut own = attr(n, "style-name")
                        .and_then(|s| self.looks.get(s))
                        .cloned()
                        .unwrap_or_default();
                    own.bold |= dress.bold;
                    own.italic |= dress.italic;
                    own.to.clone_from(&dress.to);
                    self.runs(n, draft, &own, deeper);
                }
                "a" => {
                    let mut dress = dress.clone();
                    // seen from inside the archive, one step further down
                    dress.to = attr(n, "href")
                        .map(|to| to.strip_prefix("../").unwrap_or(to))
                        .and_then(|to| draft.link(to));
                    self.runs(n, draft, &dress, deeper);
                }
                "s" | "tab" => draft.say(" ", dress),
                "line-break" => draft.new_line(),
                "note" => {
                    if let Some(body) = child(n, "note-body") {
                        let runs = draft.apart_as_runs(|d| self.blocks(body, d, None, deeper));
                        draft.note(runs);
                    }
                }
                "frame" => self.frame(n, draft, deeper),
                shape if is_drawing(shape) => {
                    draft.lose(Lost::Drawing);
                    let boxed = draft.apart(|d| self.blocks(n, d, None, deeper));
                    draft.extend(boxed);
                }
                "soft-page-break" | "annotation" | "annotation-end" | "tracked-changes"
                | "change" | "bookmark" => {}
                _ => self.runs(n, draft, dress, deeper),
            }
        }
    }

    fn frame(&mut self, n: El<'_>, draft: &mut Draft, depth: usize) {
        let alt = ["desc", "title"]
            .iter()
            .find_map(|k| child(n, k))
            .map(text_of)
            .unwrap_or_default();
        // several forms of one thing: the first that can be read
        let mut why = None;
        for c in n.children() {
            let href = attr(c, "href").unwrap_or("").trim_start_matches("./");
            match name(c) {
                "image" => match self.archive.get(href).map(|b| picture::clean(&b)) {
                    Ok(Ok(picture)) => return draft.drawn(picture, &alt),
                    Ok(Err(no)) => why = Some((href, no)),
                    Err(_) => why = Some((href, "it is not in the file".into())),
                },
                "text-box" => {
                    let boxed = draft.apart(|d| self.blocks(c, d, None, depth));
                    return draft.extend(boxed);
                }
                "object" => {
                    if let Some(words) = self.formula(c, href) {
                        draft.formula();
                        return draft.say(&words, &Dress::default());
                    }
                }
                _ => {}
            }
        }
        match why {
            Some((name, why)) => draft.no_picture(name, &why),
            None => draft.lose(Lost::Drawing),
        }
    }

    /// The words of a formula, in the file or in a file inside it; `None`
    /// if the object is something else, like a diagram.
    fn formula(&mut self, object: El<'_>, href: &str) -> Option<String> {
        fn said(math: El<'_>) -> String {
            // what the writer typed, if it comes along
            let typed = math.descendants().find(|n| name(*n) == "annotation");
            text_of(typed.unwrap_or(math))
        }
        if let Some(math) = child(object, "math") {
            return Some(said(math));
        }
        let inside = self.archive.text(&format!("{href}/content.xml")).ok()?;
        let inside = xml(&inside).ok()?;
        let root = inside.root_element();
        (name(root) == "math").then(|| said(root))
    }
}
