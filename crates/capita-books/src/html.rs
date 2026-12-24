// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Web pages, and Markdown by way of a web page.
//!
//! A page is read with the rules of browsers (html5ever), so it is as
//! forgiving as they are. Taken over: words, headings, lists, tables,
//! pictures, links. Scripts, styles, forms, frames and hidden parts are not
//! even looked at, and nothing is fetched.

use crate::draft::{strip_word, Draft, DEEPEST};
use crate::model::{Block, Dress, Run};
use capita_marks::xml::{scan, Tok};
use ego_tree::NodeRef;
use pulldown_cmark::{html::push_html, Options, Parser};
use scraper::node::{Element, Node};
use scraper::Html;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Most elements open at once. A page of people has some dozens; the rules
/// of browsers take the square of the time for each more.
const OPEN: usize = 1_000;

/// `true` if more than [`OPEN`] elements lie in each other. Those that
/// people leave open without harm do not count.
fn too_deep(page: &str) -> bool {
    let mut open = 0usize;
    scan(page).into_iter().any(|piece| {
        match piece.tok {
            Tok::Open { name, .. } if !left_open(name) => open = open.saturating_add(1),
            Tok::Close { name, .. } if !left_open(name) => open = open.saturating_sub(1),
            _ => {}
        }
        open > OPEN
    })
}

fn left_open(name: &str) -> bool {
    const NAMES: [&str; 24] = [
        "p", "li", "dt", "dd", "tr", "td", "th", "thead", "tbody", "tfoot", "option", "br", "hr",
        "img", "input", "meta", "link", "col", "area", "base", "wbr", "source", "param", "embed",
    ];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Reads a page into `draft`.
///
/// # Errors
/// If its elements lie too deep in each other.
pub(crate) fn read(page: &str, draft: &mut Draft) -> Result<(), String> {
    if too_deep(page) {
        return Err("its parts lie too deep in each other".into());
    }
    let page = Html::parse_document(page);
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
                    };
                    inner.children(node, &Dress::default(), 0);
                });
                notes.insert(id.to_owned(), runs);
            }
        }
    }
    let notes = Rc::new(notes);
    Walk { draft, notes }.children(page.tree.root(), &Dress::default(), 0);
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
            "head" | "script" | "style" | "template" | "noscript" | "iframe" | "frame"
            | "object" | "embed" | "applet" | "nav" | "form" | "button" | "select" | "textarea"
            | "input" | "dialog" | "link" | "meta" => {}
            what @ ("svg" | "canvas" | "video" | "audio") => {
                self.draft
                    .no_picture(what, "only JPEG, PNG, GIF and WebP go into a book");
            }
            "math" => {
                self.draft.formula();
                self.draft.say(&text_of(node), &dress);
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
                if let Some(note) = id.and_then(|id| self.notes.get(id)) {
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
                if let Some(src) = e.attr("src") {
                    self.draft.named_picture(src, alt);
                }
            }
            "ul" | "ol" | "menu" => {
                let from = (e.name() == "ol")
                    .then(|| e.attr("start").and_then(|s| s.parse().ok()).unwrap_or(1));
                let items: Vec<_> = node.children().filter(|n| !is_space(*n)).collect();
                self.draft.end();
                let notes = &self.notes;
                self.draft.list(from, items, |draft, item| {
                    let notes = Rc::clone(notes);
                    Walk { draft, notes }.node(item, &dress, depth.saturating_add(1));
                });
            }
            "blockquote" => {
                let notes = Rc::clone(&self.notes);
                self.draft.nest(
                    |draft| Walk { draft, notes }.children(node, &dress, depth),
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
            | "details" | "summary" | "caption" | "fieldset" => self.block(node, &dress, depth),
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
                        let notes = Rc::clone(&self.notes);
                        self.draft
                            .apart(|draft| Walk { draft, notes }.children(cell, dress, depth))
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
