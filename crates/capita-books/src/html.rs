// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Web pages, and Markdown by way of a web page.
//!
//! A page is read with the rules of browsers (html5ever), so it is as
//! forgiving as they are. Taken over: words, headings, lists, tables,
//! pictures, links. Scripts, styles, buttons, frames and hidden parts are
//! left aside, and nothing is fetched.

use crate::draft::{strip_word, Draft, DEEPEST};
use crate::model::{Block, Dress, Lost, Run};
use ego_tree::{NodeId, NodeRef};
use html5ever::driver::{parse_document, ParseOpts};
use html5ever::tendril::TendrilSink;
use pulldown_cmark::{html::push_html, Options, Parser};
use scraper::node::{Element, Node};
use scraper::{Html, HtmlTreeSink};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// Deepest that elements lie in each other. In a page of people it is some
/// dozens; the rules of browsers take the square of the time for each more.
const DEEP: u32 = 1_000;
/// Most elements and pieces of text of one page.
const PIECES: usize = 3_000_000;
/// The page is read in pieces of this size, in letters; between two of them
/// is a look at what came out.
const STEP: usize = 4_096;

/// The page as browsers understand it.
fn tree(page: &str) -> Result<Html, String> {
    let sink = HtmlTreeSink::new(Html::new_document());
    let mut parser = parse_document(sink, ParseOpts::default());
    let mut depth: HashMap<NodeId, u32> = HashMap::new();
    let mut rest = page;
    while !rest.is_empty() {
        let end = (STEP..rest.len())
            .find(|i| rest.is_char_boundary(*i))
            .unwrap_or(rest.len());
        let (piece, after) = rest.split_at(end);
        rest = after;
        parser.process(piece.into());
        let html = parser.tokenizer.sink.sink.0.borrow();
        let new = html.tree.nodes().len().saturating_sub(depth.len());
        let mut fresh: Vec<_> = html.tree.nodes().rev().take(new).collect();
        fresh.reverse();
        for node in fresh {
            // what lies around was made before, or is looked for
            let around = node.parent().map_or(0, |p| {
                let deep = || p.ancestors().count().try_into().unwrap_or(u32::MAX);
                depth.get(&p.id()).copied().unwrap_or_else(deep)
            });
            depth.insert(node.id(), around.saturating_add(1));
            if around > DEEP {
                return Err("its parts lie too deep in each other".into());
            }
        }
        if depth.len() > PIECES {
            return Err("too many pieces in one page; split it".into());
        }
    }
    Ok(parser.finish())
}

/// Reads a page into `draft`.
///
/// # Errors
/// If its elements lie too deep in each other, or nothing is in it.
pub(crate) fn read(page: &str, draft: &mut Draft) -> Result<(), String> {
    let page = tree(page)?;
    let mut notes = BTreeMap::new();
    // Markdown's footnotes stand somewhere in the text, each under its name.
    for node in page.tree.root().descendants() {
        if let Some(e) = node.value().as_element() {
            if e.name() == "title" && draft.title.is_none() {
                draft.title = Some(text_of(node));
            }
            if let Some(id) = e.id().filter(|_| is_note(e)) {
                let runs = draft.apart_as_runs(|d| {
                    let mut inner = Walk {
                        draft: d,
                        notes: Rc::default(),
                        told: Rc::default(),
                    };
                    inner.children(node, &Dress::default(), 0);
                });
                notes.insert(id.to_owned(), runs);
            }
        }
    }
    let notes = Rc::new(notes);
    let told = Rc::new(RefCell::new(BTreeSet::new()));
    let mut walk = Walk {
        draft,
        notes: Rc::clone(&notes),
        told: Rc::clone(&told),
    };
    walk.children(page.tree.root(), &Dress::default(), 0);
    draft.end();
    // notes that nothing in the text leads to, or only another note
    for (id, note) in notes.iter().filter(|(id, _)| !told.borrow().contains(*id)) {
        draft.say(&format!("[{id}] "), &Dress::default());
        draft.extend_runs(note);
        draft.end();
    }
    // the name of a page is not its text
    if draft.is_empty() {
        return Err("nothing to read in it".into());
    }
    Ok(())
}

/// Reads Markdown into `draft`.
///
/// # Errors
/// As [`read`].
pub(crate) fn markdown(text: &str, draft: &mut Draft) -> Result<(), String> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut page = String::new();
    push_html(&mut page, Parser::new_ext(text, options));
    read(&page, draft)
}

struct Walk<'a> {
    draft: &'a mut Draft,
    notes: Rc<BTreeMap<String, Vec<Run>>>,
    /// Names of the notes that stand in the text.
    told: Rc<RefCell<BTreeSet<String>>>,
}

/// All words below `node`, however deep.
fn text_of(node: NodeRef<'_, Node>) -> String {
    node.descendants()
        .filter_map(|n| n.value().as_text().map(|t| &**t))
        .collect()
}

fn is_note(e: &Element) -> bool {
    e.attr("class") == Some("footnote-definition")
}

fn hidden(e: &Element) -> bool {
    let style: String = e
        .attr("style")
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    e.attr("hidden").is_some()
        || style.contains("display:none")
        || style.contains("visibility:hidden")
}

/// The dress an element gives its words by its `style`.
fn styled(e: &Element, dress: &mut Dress) {
    let style = e.attr("style").unwrap_or("").to_ascii_lowercase();
    for rule in style.split(';') {
        let Some((what, how)) = rule.split_once(':') else {
            continue;
        };
        match (what.trim(), how.trim()) {
            ("font-weight", "bold" | "bolder" | "600" | "700" | "800" | "900") => dress.bold = true,
            ("font-style", "italic" | "oblique") => dress.italic = true,
            _ => {}
        }
    }
}

impl Walk<'_> {
    fn children(&mut self, node: NodeRef<'_, Node>, dress: &Dress, depth: usize) {
        for child in node.children() {
            self.node(child, dress, depth.saturating_add(1));
        }
    }

    fn block(&mut self, node: NodeRef<'_, Node>, dress: &Dress, depth: usize) {
        self.draft.end();
        self.children(node, dress, depth);
        self.draft.end();
    }

    fn node(&mut self, node: NodeRef<'_, Node>, dress: &Dress, depth: usize) {
        let e = match node.value() {
            Node::Text(text) => return self.draft.say(text, dress),
            Node::Element(e) => e,
            _ => return,
        };
        if depth > DEEPEST {
            return self.draft.say(&text_of(node), dress);
        }
        if hidden(e) || is_note(e) {
            return;
        }
        let mut dress = dress.clone();
        styled(e, &mut dress);
        match e.name() {
            // not for readers, or nothing a book can show
            "iframe" | "frame" | "object" | "embed" | "applet" => self.draft.lose(Lost::Inside),
            "head" | "script" | "style" | "template" | "noscript" | "nav" | "button" | "select"
            | "textarea" | "input" | "dialog" | "link" | "meta" => {}
            what @ ("svg" | "canvas" | "video" | "audio") => {
                self.draft
                    .no_picture(what, "only JPEG, PNG, GIF and WebP go into a book");
            }
            "math" => {
                self.draft.formula();
                // the same formula often comes along as TeX
                let named = |n: &NodeRef<'_, Node>| {
                    let e = n.value().as_element();
                    e.is_some_and(|e| e.name() == "annotation")
                };
                let words = node.descendants().find(named).unwrap_or(node);
                self.draft.say(&text_of(words), &dress);
            }
            name @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                let level = name.bytes().last().map_or(1, |b| b.saturating_sub(b'0'));
                // a picture inside a heading stands before it
                self.draft.end();
                self.children(node, &dress, depth);
                self.draft.end_heading(level);
            }
            "br" => self.draft.new_line(),
            "hr" => self.draft.add(Block::Rule),
            "b" | "strong" => {
                dress.bold = true;
                self.children(node, &dress, depth);
            }
            "i" | "em" | "cite" | "dfn" | "var" => {
                dress.italic = true;
                self.children(node, &dress, depth);
            }
            "code" | "kbd" | "samp" | "tt" => {
                dress.code = true;
                self.children(node, &dress, depth);
            }
            "sup" if e.attr("class") == Some("footnote-reference") => {
                let id = node
                    .descendants()
                    .filter_map(|n| n.value().as_element()?.attr("href"))
                    .find_map(|h| h.strip_prefix('#'));
                if let Some((id, note)) = id.and_then(|id| self.notes.get_key_value(id)) {
                    self.told.borrow_mut().insert(id.clone());
                    self.draft.note(note.clone());
                }
            }
            // the number before a footnote's own text
            "sup" if e.attr("class") == Some("footnote-definition-label") => {}
            "sup" => {
                dress.raised = true;
                self.children(node, &dress, depth);
            }
            "sub" => {
                dress.lowered = true;
                self.children(node, &dress, depth);
            }
            "a" => {
                dress.to = e.attr("href").and_then(|to| self.draft.link(to));
                self.children(node, &dress, depth);
            }
            "img" => {
                let alt = e.attr("alt").unwrap_or("");
                // pages that load late keep the address elsewhere, and show
                // an empty picture until then
                let late = e.attr("data-src");
                let src = e
                    .attr("src")
                    .filter(|s| late.is_none() || strip_word(s.trim(), "data:").is_none());
                match src.or(late) {
                    Some(src) => self.draft.named_picture(src, alt),
                    None => self
                        .draft
                        .no_picture(alt, "the page does not say where it is"),
                }
            }
            "ul" | "ol" | "menu" => {
                let from = (e.name() == "ol")
                    .then(|| e.attr("start").and_then(|s| s.parse().ok()).unwrap_or(1));
                let items: Vec<_> = node.children().filter(|n| !is_space(*n)).collect();
                self.draft.end();
                let (notes, told) = (&self.notes, &self.told);
                self.draft.list(from, items, |draft, item| {
                    let (notes, told) = (Rc::clone(notes), Rc::clone(told));
                    Walk { draft, notes, told }.node(item, &dress, depth.saturating_add(1));
                });
            }
            "blockquote" => {
                let (notes, told) = (Rc::clone(&self.notes), Rc::clone(&self.told));
                self.draft.nest(
                    |draft| Walk { draft, notes, told }.children(node, &dress, depth),
                    |blocks| Block::Quote { blocks },
                );
            }
            "dt" => {
                dress.bold = true;
                self.block(node, &dress, depth);
            }
            "pre" => {
                let text = text_of(node);
                self.draft.add(Block::Code { text: code(&text) });
            }
            "table" => self.table(node, &dress, depth),
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "aside"
            | "address" | "figure" | "figcaption" | "center" | "body" | "li" | "dd" | "dl"
            | "details" | "summary" | "caption" | "form" | "fieldset" => {
                self.block(node, &dress, depth)
            }
            _ => self.children(node, &dress, depth),
        }
    }

    fn table(&mut self, table: NodeRef<'_, Node>, dress: &Dress, depth: usize) {
        self.draft.end();
        let named = |n: &NodeRef<'_, Node>, names: &[&str]| {
            n.value()
                .as_element()
                .is_some_and(|e| names.contains(&e.name()))
        };
        for caption in table.children().filter(|n| named(n, &["caption"])) {
            self.node(caption, dress, depth);
        }
        let mut lines = Vec::new();
        for part in table.children() {
            if named(&part, &["tr"]) {
                lines.push(part);
            } else if named(&part, &["thead", "tbody", "tfoot"]) {
                lines.extend(part.children().filter(|n| named(n, &["tr"])));
            }
        }
        let header = lines.first().is_some_and(|line| {
            let mut cells = line.children().filter(|n| named(n, &["td", "th"]));
            cells.clone().next().is_some() && cells.all(|c| named(&c, &["th"]))
        });
        let rows = lines
            .into_iter()
            .map(|line| {
                line.children()
                    .filter(|n| named(n, &["td", "th"]))
                    .map(|cell| {
                        let (notes, told) = (Rc::clone(&self.notes), Rc::clone(&self.told));
                        self.draft
                            .apart(|draft| Walk { draft, notes, told }.children(cell, dress, depth))
                    })
                    .collect()
            })
            .collect();
        self.draft.table(header, rows);
    }
}

fn is_space(node: NodeRef<'_, Node>) -> bool {
    match node.value() {
        Node::Text(t) => t.trim().is_empty(),
        Node::Element(_) => false,
        _ => true,
    }
}

/// Text whose spaces count, without signs that are no letters.
pub(crate) fn code(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\t', "    ");
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || (!c.is_control() && *c != '\u{feff}'))
        .collect();
    text.trim_matches('\n').trim_end().to_owned()
}

/// `true` if `text` begins like a web page.
pub(crate) fn is_page(text: &str) -> bool {
    let start = text.trim_start_matches(['\u{feff}', ' ', '\n', '\r', '\t']);
    ["<!doctype html", "<html", "<?xml"]
        .iter()
        .any(|w| strip_word(start, w).is_some())
}
