// SPDX-License-Identifier: AGPL-3.0-only
//! E-books (EPUB): pages that are read, not programs that run.
//!
//! An e-book is a small web site in an archive. Allowed is what a page to
//! read is made of; scripts, forms, frames and anything that loads from the
//! web while somebody reads (and so tells who reads what, and when) is not.

use crate::forbidden::{hash, Hash};
use crate::xml::{is_bare, walk, without_types, Part, Tag};
use crate::zipped::Piece;
use crate::{be16, be32, gate, index, is_inside, link, quoted, svg, Refusal};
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

/// Endings of what is looked at as a page. `html` is none: programs read it
/// by looser rules, and see other things in it than this one.
const PAGES: [&str; 4] = ["xhtml", "xml", "opf", "ncx"];

/// What a piece may say it is, and the endings that go with it. Whatever
/// says something else could be opened as something else.
const KINDS: &[(&str, &[&str])] = &[
    ("application/xhtml+xml", &["xhtml"]),
    ("application/oebps-package+xml", &["opf"]),
    ("application/x-dtbncx+xml", &["ncx"]),
    ("text/css", &["css"]),
    ("text/plain", &["txt"]),
    ("text/vtt", &["vtt"]),
    ("image/svg+xml", &["svg"]),
    ("image/png", &["png"]),
    ("image/jpeg", &["jpg", "jpeg"]),
    ("image/gif", &["gif"]),
    ("image/webp", &["webp"]),
    ("audio/mpeg", &["mp3"]),
    ("audio/mp4", &["m4a", "mp4"]),
    ("video/mp4", &["mp4"]),
    ("font/ttf", &["ttf"]),
    ("font/otf", &["otf"]),
    ("font/woff", &["woff"]),
    ("font/woff2", &["woff2"]),
    ("application/font-sfnt", &["ttf", "otf"]),
    ("application/vnd.ms-opentype", &["ttf", "otf"]),
    ("application/font-woff", &["woff"]),
];

/// Names of letters HTML knows and XML does not, as far as books use them.
const LETTERS: &[(&str, char)] = &[
    ("nbsp", '\u{a0}'),
    ("shy", '\u{ad}'),
    ("ensp", '\u{2002}'),
    ("emsp", '\u{2003}'),
    ("thinsp", '\u{2009}'),
    ("zwnj", '\u{200c}'),
    ("zwj", '\u{200d}'),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("hellip", '\u{2026}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201a}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("bdquo", '\u{201e}'),
    ("laquo", '\u{ab}'),
    ("raquo", '\u{bb}'),
    ("auml", '\u{e4}'),
    ("ouml", '\u{f6}'),
    ("uuml", '\u{fc}'),
    ("Auml", '\u{c4}'),
    ("Ouml", '\u{d6}'),
    ("Uuml", '\u{dc}'),
    ("szlig", '\u{df}'),
    ("eacute", '\u{e9}'),
    ("egrave", '\u{e8}'),
    ("agrave", '\u{e0}'),
    ("ccedil", '\u{e7}'),
    ("copy", '\u{a9}'),
    ("reg", '\u{ae}'),
    ("trade", '\u{2122}'),
    ("deg", '\u{b0}'),
    ("euro", '\u{20ac}'),
    ("times", '\u{d7}'),
    ("bull", '\u{2022}'),
];

/// What was found in a good e-book.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    /// Hosts its links lead to.
    pub hosts: BTreeSet<String>,
    /// Pictures inside its drawings.
    pub hashes: Vec<Hash>,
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
                svg::check(&p.bytes, &mut |b| {
                    out.hashes.push(hash(b));
                    gate::picture(b).map(|_| ())
                })?;
            }
            "css" => style(crate::xml::text(&p.bytes)?)?,
            "png" | "jpg" | "jpeg" | "gif" | "webp" => {
                gate::picture(&p.bytes)?;
            }
            "ttf" | "otf" | "woff" | "woff2" => {
                if !is_font(&p.bytes) {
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

/// `true` for the letters of a font: its pieces fill the file.
fn is_font(bytes: &[u8]) -> bool {
    let at = |at: usize| be32(bytes, at).map(|n| index(n.into()));
    if bytes.starts_with(b"wOFF") || bytes.starts_with(b"wOF2") {
        return at(8) == Some(bytes.len());
    }
    if ![&b"\0\x01\0\0"[..], b"true", b"OTTO"]
        .iter()
        .any(|f| bytes.starts_with(f))
    {
        return false;
    }
    let ends = (0..usize::from(be16(bytes, 4).unwrap_or(0))).map(|n| {
        let row = n.saturating_mul(16).saturating_add(12);
        Some(at(row.saturating_add(8))?.saturating_add(at(row.saturating_add(12))?))
    });
    let end = ends
        .collect::<Option<Vec<_>>>()
        .and_then(|e| e.into_iter().max());
    end.is_some_and(|end| end <= bytes.len() && bytes.len() <= end.saturating_add(3))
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

/// Names of letters that XML does not know, as the letters themselves.
fn plain_letters(text: &str) -> Result<Cow<'_, str>, Refusal> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        // the longest name has six signs
        let near = after.as_bytes().iter().take(9).position(|b| *b == b';');
        let name = near.and_then(|n| after.get(..n)).unwrap_or_default();
        if let Some((_, letter)) = LETTERS.iter().find(|(n, _)| *n == name) {
            out.push(*letter);
            rest = after
                .get(name.len().saturating_add(1)..)
                .unwrap_or_default();
        } else if matches!(name, "lt" | "gt" | "amp" | "quot" | "apos") || after.starts_with('#') {
            out.push('&');
            rest = after;
        } else {
            return Err(Refusal::damaged(format!(
                "a sign nobody knows: &{}",
                quoted(name)
            )));
        }
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

/// A page as [`crate::xml::walk`] reads it: without its list of types, with
/// the letters HTML has names for.
///
/// # Errors
/// Letters or signs nobody knows.
pub fn readable(bytes: &[u8]) -> Result<String, Refusal> {
    let text = without_types(crate::xml::text(bytes)?)?;
    Ok(plain_letters(&text)?.into_owned())
}

fn page(piece: &Piece, out: &mut Book) -> Result<(), Refusal> {
    let text = readable(&piece.bytes)?;
    // finished pages hold no remarks and no orders to a program, one of
    // which names a style sheet
    if !is_bare(&text)? {
        return Err(active("remarks or orders to a program"));
    }
    let mut path: Vec<bool> = Vec::new();
    let mut css = String::new();
    // drawings that show themselves again and again
    if text.contains("svg") {
        svg::grows(text.as_bytes())?;
    }
    walk(text.as_bytes(), &mut |part| {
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
    let kind = tag.only("media-type")?;
    if name == "item" && kind.is_none() {
        return Err(unknown("something that does not say what it is"));
    }
    if let Some(kind) = kind {
        let kind = kind.to_ascii_lowercase();
        let to = tag.only("href")?.or(tag.only("full-path")?);
        let named = to.map(|t| gate::ending(t.split(['#', '?']).next().unwrap_or_default()));
        let named = named.unwrap_or_default();
        if kind.contains("script") {
            return Err(active(&kind));
        }
        let fits = KINDS
            .iter()
            .any(|(k, endings)| *k == kind && endings.contains(&named.as_str()));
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
            // names another writing, in which other words may stand there
            "charset" | "encoding" if !value.eq_ignore_ascii_case("utf-8") => {
                return Err(active(value));
            }
            "content" if !charset_fits(value) => return Err(active(value)),
            // where all other addresses begin
            "base" if !is_inside(value) => return Err(outside(value)),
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
        // whatever is no text and no plain address could be read as a style:
        // colours, masks and pointers of a drawing, steps of a movement
        if !WORDS.contains(&key.as_str()) {
            style(value)?;
        }
    }
    let sheet = tag
        .plain()
        .any(|(k, v)| k.eq_ignore_ascii_case("rel") && v.to_ascii_lowercase().contains("style"));
    if name == "link" && sheet {
        let to = tag.only("href")?.unwrap_or_default();
        if gate::ending(to) != "css" {
            return Err(unknown(to));
        }
    }
    Ok(())
}

/// Attributes that hold words or addresses, never a style.
const WORDS: &[&str] = &[
    "alt",
    "aria-label",
    "background",
    "cite",
    "content",
    "data",
    "href",
    "id",
    "longdesc",
    "poster",
    "src",
    "srcset",
    "summary",
    "title",
];

fn charset_fits(content: &str) -> bool {
    let small = content.to_ascii_lowercase();
    small
        .split_once("charset")
        .is_none_or(|(_, set)| set.trim_matches(|c: char| !c.is_ascii_alphanumeric()) == "utf-8")
}

/// Looks at a style sheet: addresses in it stay inside the book. Other
/// ways to an address than `url(` are not taken, so that there is one thing
/// to look for: it stands in one piece, whatever is around it.
fn style(css: &str) -> Result<(), Refusal> {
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
    for word in ["@import", "image-set(", "image(", "src(", "cross-fade("] {
        if small.contains(word) {
            return Err(outside(word));
        }
    }
    // letters in another writing
    let steers = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r');
    if small.contains("@charset") && !small.starts_with("@charset \"utf-8\";")
        || css.contains(steers)
        || small.contains(steers)
    {
        return Err(active("@charset"));
    }
    let mut rest = small.as_str();
    while let Some((_, after)) = rest.split_once("url(") {
        let after = after.trim_start();
        let (end, after) = match after.chars().next() {
            Some(q @ ('"' | '\'')) => (q, after.get(1..).unwrap_or_default()),
            _ => (')', after),
        };
        let Some((to, behind)) = after.split_once(end) else {
            return Err(outside("an address without an end"));
        };
        let to = to.trim();
        let data = to.starts_with("data:image/") || to.starts_with("data:font/");
        // no brackets and no quotes: so no other address hides in this one
        let plain = to.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(c, '.' | '/' | '-' | '_' | '#' | '%' | '+' | '=' | ' ')
                || (data && matches!(c, ':' | ';' | ','))
        });
        if !plain || !(data || is_inside(to)) {
            return Err(outside(to.get(..80).unwrap_or(to)));
        }
        rest = behind;
    }
    Ok(())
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
