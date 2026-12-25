// SPDX-License-Identifier: AGPL-3.0-only
//! E-books (EPUB): pages that are read, not programs that run.
//!
//! An e-book is a small web site in an archive. Allowed is what a page to
//! read is made of; scripts, forms, frames and anything that loads from the
//! web while somebody reads (and so tells who reads what, and when) is not.

use crate::xml::{walk, without_types, Part, Tag};
use crate::zipped::Piece;
use crate::{gate, is_inside, link, quoted, svg, Refusal};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// The first bytes of the piece named `mimetype`.
pub const MIME: &[u8] = b"application/epub+zip";

/// Elements that run, load or send.
const CLOSED: &[&str] = &[
    "applet",
    "base",
    "button",
    "embed",
    "foreignobject",
    "form",
    "frame",
    "frameset",
    "iframe",
    "input",
    "object",
    "portal",
    "script",
    "select",
    "template",
    "textarea",
];

/// Endings of what is looked at as a page.
const PAGES: [&str; 7] = ["xhtml", "html", "htm", "xml", "opf", "ncx", "smil"];

/// What was found in a good e-book.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    /// Hosts its links lead to.
    pub hosts: BTreeSet<String>,
}

fn active(what: &str) -> Refusal {
    Refusal::new(
        "script",
        format!(
            "the e-book holds more than pages to read, something that can act: {}",
            quoted(what)
        ),
    )
}

fn outside(what: &str) -> Refusal {
    Refusal::new(
        "outside",
        format!(
            "the e-book loads something from outside while it is read: {}",
            quoted(what)
        ),
    )
}

/// `true` if the pieces are an e-book.
#[must_use]
pub fn is_epub(pieces: &[Piece]) -> bool {
    pieces
        .iter()
        .any(|p| p.name == "mimetype" && p.bytes.trim_ascii() == MIME)
}

/// Looks at every piece of an e-book.
///
/// # Errors
/// Why it is not taken.
pub fn check(pieces: &[Piece]) -> Result<Book, Refusal> {
    let has = |name: &str| pieces.iter().any(|p| p.name == name);
    if !is_epub(pieces) || !has("META-INF/container.xml") {
        return Err(Refusal::damaged("the e-book has no list of its pieces"));
    }
    if has("META-INF/encryption.xml") || has("META-INF/rights.xml") {
        return Err(Refusal::new(
            "locked",
            "the e-book is copy-protected, or its fonts are hidden; save it without",
        ));
    }
    let mut out = Book::default();
    for p in pieces {
        let ending = gate::ending(&p.name);
        match ending.as_str() {
            _ if p.name == "mimetype" => {}
            e if PAGES.contains(&e) => page(p, &mut out)?,
            "svg" => {
                svg::check(&p.bytes, &mut |b| gate::picture(b).map(|_| ()))?;
            }
            "css" => style(&String::from_utf8_lossy(&p.bytes))?,
            "png" | "jpg" | "jpeg" | "gif" | "webp" => {
                gate::picture(&p.bytes)?;
            }
            "ttf" | "otf" | "woff" | "woff2" => {
                let font = [
                    &b"\0\x01\0\0"[..],
                    b"true",
                    b"OTTO",
                    b"ttcf",
                    b"wOFF",
                    b"wOF2",
                ];
                if !font.iter().any(|f| p.bytes.starts_with(f)) {
                    return Err(unknown(&p.name));
                }
            }
            "mp3" | "m4a" | "mp4" | "vtt" => {
                gate::look(&p.name, &p.bytes)?;
            }
            // a note of who made it; read by nobody
            "txt" => {
                crate::table::letters(&p.bytes)?;
            }
            _ => return Err(unknown(&p.name)),
        }
    }
    Ok(out)
}

fn unknown(name: &str) -> Refusal {
    Refusal::new(
        "unknown-part",
        format!(
            "the e-book holds something that has no place in one: {}",
            quoted(name)
        ),
    )
}

/// HTML has names for letters that XML does not know. For a check any sign
/// does that is part of no address.
fn plain_letters(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        let (before, after) = rest.split_at(at);
        out.push_str(before);
        let name: &str = after
            .get(1..)
            .and_then(|a| a.split_once(';'))
            .map_or("", |(n, _)| n);
        let known = matches!(name, "lt" | "gt" | "amp" | "quot" | "apos");
        let word =
            !name.is_empty() && name.len() < 32 && name.bytes().all(|b| b.is_ascii_alphanumeric());
        if word && !known {
            out.push('\u{fffd}');
            let end = name.len().saturating_add(2);
            rest = after.get(end..).unwrap_or_default();
        } else {
            out.push('&');
            rest = after.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn page(piece: &Piece, out: &mut Book) -> Result<(), Refusal> {
    let text = crate::xml::text(&piece.bytes)?;
    // a style sheet named before the page begins
    if text.contains("<?xml-stylesheet") {
        return Err(outside("a style sheet named in an odd way"));
    }
    let text = without_types(text)?;
    let mut path: Vec<bool> = Vec::new();
    let mut css = String::new();
    walk(plain_letters(&text).as_bytes(), &mut |part| {
        match part {
            Part::Open(tag) => {
                let name = tag.local().to_ascii_lowercase();
                // a style is letters alone: something between them could
                // hide them from this look
                if path.last() == Some(&true) {
                    return Err(active("something inside a style"));
                }
                element(tag, &name, out)?;
                path.push(name == "style");
            }
            Part::Text(t) if path.last() == Some(&true) => css.push_str(t),
            Part::Text(_) => {}
            Part::Close => {
                if path.pop() == Some(true) {
                    style(&std::mem::take(&mut css))?;
                }
            }
        }
        Ok(())
    })
}

fn element(tag: &Tag, name: &str, out: &mut Book) -> Result<(), Refusal> {
    if CLOSED.contains(&name) {
        return Err(active(name));
    }
    let refresh = tag.plain().any(|(k, v)| {
        k.eq_ignore_ascii_case("http-equiv") && !v.eq_ignore_ascii_case("content-type")
    });
    if name == "meta" && refresh {
        return Err(active("a page that leads elsewhere by itself"));
    }
    // what a piece is says this list, not its name: a page must not hide
    // behind the name of something that is not looked at as one
    if let Some(kind) = tag.only("media-type")? {
        let kind = kind.to_ascii_lowercase();
        let to = tag.only("href")?.or(tag.only("full-path")?);
        let named = to.map(|t| gate::ending(t.split(['#', '?']).next().unwrap_or_default()));
        let named = named.unwrap_or_default();
        let fits = if kind.contains("script") {
            return Err(active(&kind));
        } else if kind.contains("css") {
            named == "css"
        } else if kind.contains("ml") {
            PAGES.contains(&named.as_str()) || named == "svg"
        } else {
            true
        };
        if !fits && (name == "item" || name == "rootfile") {
            return Err(unknown(to.unwrap_or_default()));
        }
    }
    // drawings that change an address while they move
    let moves = matches!(
        name,
        "animate" | "set" | "animatetransform" | "animatemotion"
    );
    for (key, value) in tag.plain() {
        let key = key.to_ascii_lowercase();
        match key.as_str() {
            k if k.starts_with("on") && !matches!(k, "one" | "only") => return Err(active(k)),
            "attributename" if moves && value.to_ascii_lowercase().contains("href") => {
                return Err(active(name));
            }
            "style" => style(value)?,
            // where all other addresses begin
            "base" if !is_inside(value) => return Err(outside(value)),
            // colours of a drawing
            _ if value.to_ascii_lowercase().contains("url(") => style(value)?,
            "srcdoc" | "formaction" | "action" | "ping" | "manifest" => return Err(active(&key)),
            "href" if name == "a" || name == "area" || name == "reference" => {
                if !is_inside(value) {
                    out.hosts.extend(link(value)?);
                }
            }
            // `link` in the package may name a web page about the book
            "href" if name == "link" && !is_inside(value) => {
                return Err(outside(value));
            }
            "href" | "src" | "poster" | "data" | "background" | "cite" | "longdesc"
                if !is_inside(value) && key != "cite" && key != "longdesc" =>
            {
                return Err(outside(value));
            }
            "srcset" | "imagesrcset" if value.split(',').any(|v| !is_inside(v.trim())) => {
                return Err(outside(value));
            }
            "properties"
                if value
                    .split_whitespace()
                    .any(|p| p == "scripted" || p == "remote-resources") =>
            {
                return Err(active(value));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Looks at a style sheet: addresses in it stay inside the book.
fn style(css: &str) -> Result<(), Refusal> {
    // notes may part a word; and what looks like one may stand in quotes
    // and hide what lies between: both readings have to be good
    let mut without = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        without.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, r)| r);
    }
    without.push_str(rest);
    style_as_read(css)?;
    style_as_read(&without)
}

fn style_as_read(css: &str) -> Result<(), Refusal> {
    // `\75rl(` is `url(` for a browser; capital letters written as numbers
    // become small ones as well
    let small = unescaped(&css.to_ascii_lowercase());
    for word in [
        "expression(",
        "behavior:",
        "-moz-binding",
        "javascript:",
        "vbscript:",
    ] {
        if small.contains(word) {
            return Err(active(word));
        }
    }
    let mut rest = small.as_str();
    while let Some((_, after)) = rest.split_once("url(") {
        let (to, tail) = after.split_once(')').unwrap_or((after, ""));
        inside_style(to)?;
        rest = tail;
    }
    // these take an address without `url(`
    let mut rest = small.as_str();
    while let Some((_, after)) = rest.split_once("@import") {
        let (to, tail) = after.split_once(';').unwrap_or((after, ""));
        if !to.contains("url(") {
            inside_style(to.split_whitespace().next().unwrap_or_default())?;
        }
        rest = tail;
    }
    for word in ["image-set(", "image(", "src("] {
        let mut rest = small.as_str();
        while let Some((_, after)) = rest.split_once(word) {
            let end = after.find([';', '}']).unwrap_or(after.len());
            let (all, tail) = after.split_at_checked(end).unwrap_or((after, ""));
            for quote in ['"', '\''] {
                // every second piece stands in quotes
                for said in all.split(quote).skip(1).step_by(2) {
                    // `type("image/png")`, and addresses in the book
                    inside_style(said)?;
                }
            }
            rest = tail;
        }
    }
    Ok(())
}

fn inside_style(to: &str) -> Result<(), Refusal> {
    let to = to.trim().trim_matches(['"', '\'']).trim();
    if is_inside(to) || to.starts_with("data:image/") || to.starts_with("data:font/") {
        Ok(())
    } else {
        Err(outside(to))
    }
}

/// Letters of a style sheet that are written as numbers.
fn unescaped(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut signs = css.chars().peekable();
    while let Some(c) = signs.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut number = String::new();
        while number.len() < 6 {
            match signs.next_if(char::is_ascii_hexdigit) {
                Some(d) => number.push(d),
                None => break,
            }
        }
        if number.is_empty() {
            out.extend(signs.next().filter(|c| *c != '\n'));
            continue;
        }
        signs.next_if(|c| c.is_whitespace());
        let sign = u32::from_str_radix(&number, 16)
            .ok()
            .and_then(char::from_u32);
        out.extend(sign.unwrap_or('\u{fffd}').to_lowercase());
    }
    out
}
