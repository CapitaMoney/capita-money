// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! XML without its dangers: no list of types (DTD), so no entity that grows
//! or loads a file; no instructions for programs; UTF-8 only. What is
//! written is written anew from what was understood, so two programs cannot
//! understand it differently.

use crate::{index, quoted, Refusal};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::borrow::Cow;

/// Most elements inside each other.
const DEEPEST: usize = 256;
/// Most elements in one piece of XML.
const MOST: u64 = 8_000_000;
/// Most attributes of one element.
const ATTRIBUTES: usize = 1_000;

/// An element as it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Its name as written, with the prefix.
    pub name: String,
    /// Attributes as written, values without escapes.
    pub attributes: Vec<(String, String)>,
}

/// The name behind the prefix.
#[must_use]
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

impl Tag {
    /// The name without its prefix. Prefixes are chosen by the file, so a
    /// check that asks for them can be led astray.
    #[must_use]
    pub fn local(&self) -> &str {
        local(&self.name)
    }

    /// The first attribute of this name, whatever its prefix.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| local(n) == name && !n.starts_with("xmlns"))
            .map(|(_, v)| v.as_str())
    }

    /// The attribute of this name, whatever its prefix.
    ///
    /// # Errors
    /// Two of them, with other prefixes: this look and the program that
    /// opens the file could take different ones.
    pub fn only(&self, name: &str) -> Result<Option<&str>, Refusal> {
        let mut all = self.plain().filter(|(n, _)| *n == name);
        let first = all.next().map(|(_, v)| v);
        if all.next().is_some() {
            return Err(Refusal::new(
                "two-faced",
                format!(
                    "something in the file is said twice, in two ways: {}",
                    quoted(name)
                ),
            ));
        }
        Ok(first)
    }

    /// Attributes that are no names of namespaces: name without prefix,
    /// value.
    pub fn plain(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attributes
            .iter()
            .filter(|(n, _)| n != "xmlns" && !n.starts_with("xmlns:"))
            .map(|(n, v)| (local(n), v.as_str()))
    }
}

/// What comes next in a piece of XML.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// An element opens.
    Open(&'a Tag),
    /// The element opened last closes.
    Close,
    /// Letters.
    Text(&'a str),
}

/// What happens to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// It stays.
    Keep,
    /// It goes, with all that is in it.
    Drop,
    /// It goes, what is in it stays.
    Unwrap,
}

/// A name as XML knows it: what is written with it stays one name.
fn is_name(name: &str) -> bool {
    let mut parts = name.split(':');
    let good = |part: &str| {
        part.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '\u{b7}'))
    };
    parts.next().is_some_and(good) && parts.next().is_none_or(good) && parts.next().is_none()
}

fn tag(e: &BytesStart<'_>) -> Result<Tag, Refusal> {
    let named = |name: &str| {
        if is_name(name) {
            Ok(name.to_owned())
        } else {
            Err(Refusal::damaged(format!("no name: {}", quoted(name))))
        }
    };
    let mut attributes = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(Refusal::damaged)?;
        if attributes.len() >= ATTRIBUTES {
            return Err(Refusal::too_much("attributes of one element"));
        }
        let value = a
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(Refusal::damaged)?;
        attributes.push((named(a.key.as_ref())?, value.into_owned()));
    }
    Ok(Tag {
        name: named(e.name().as_ref())?,
        attributes,
    })
}

/// The letters of a piece of XML.
///
/// # Errors
/// If it is not UTF-8.
pub fn text(bytes: &[u8]) -> Result<&str, Refusal> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| Refusal::damaged("its letters are not UTF-8"))
}

/// The same without the usual line that names a list of types kept
/// elsewhere, as drawings and sheet music have it. No program needs it, and
/// here it would be refused.
///
/// # Errors
/// If the file brings a list of types of its own.
pub fn without_types(text: &str) -> Result<Cow<'_, str>, Refusal> {
    let mut reader = Reader::from_str(text);
    let mut before = 0u64;
    let mut found: Option<(u64, u64)> = None;
    loop {
        let event = reader.read_event().map_err(Refusal::damaged)?;
        let now = reader.buffer_position();
        match event {
            Event::DocType(line) if found.is_none() => {
                if line.contains(['[', '<']) {
                    return Err(types());
                }
                found = Some((before, now));
            }
            // before the first element: what `walk` reads there as well
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) | Event::Text(_) => {
                before_all(&event)?;
            }
            // a second one is refused by `walk`
            _ => break,
        }
        before = now;
    }
    let cut = |(from, to): (u64, u64)| {
        let (head, tail) = (text.get(..index(from))?, text.get(index(to)..)?);
        Some(Cow::Owned(format!("{head}{tail}")))
    };
    match found {
        None => Ok(Cow::Borrowed(text)),
        Some(at) => cut(at).ok_or_else(|| Refusal::damaged("it ends in the middle")),
    }
}

fn types() -> Refusal {
    Refusal::new(
        "types",
        "the file brings its own list of types (DTD), with which a file can be made to load others or to grow without end",
    )
}

/// Remarks and orders whose end browsers and strict readers could see at
/// different places.
fn before_all(event: &Event<'_>) -> Result<(), Refusal> {
    let odd = match event {
        Event::Comment(c) => c.contains("--") || c.starts_with(['>', '-']) || c.ends_with('-'),
        Event::PI(p) => p.contains('>'),
        _ => false,
    };
    if odd {
        return Err(two_ends());
    }
    Ok(())
}

fn two_ends() -> Refusal {
    Refusal::new(
        "two-faced",
        "a remark in the file ends at two places, so that two programs could show two things",
    )
}

/// `true` if there is nothing in it but elements and letters: no remarks,
/// no orders to a program, no letters in brackets of their own.
///
/// # Errors
/// If it cannot be read.
pub fn is_bare(text: &str) -> Result<bool, Refusal> {
    let mut reader = Reader::from_str(text);
    loop {
        match reader.read_event().map_err(Refusal::damaged)? {
            Event::Eof => return Ok(true),
            Event::Comment(_) | Event::PI(_) | Event::CData(_) => return Ok(false),
            _ => {}
        }
    }
}

/// Goes through a piece of XML from the beginning to its end.
///
/// # Errors
/// XML that is damaged, too large or has a list of types; what `see` says.
pub fn walk(
    bytes: &[u8],
    see: &mut dyn FnMut(Part<'_>) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let mut reader = Reader::from_str(text(bytes)?);
    let mut depth = 0usize;
    let mut seen = 0u64;
    let mut begun = false;
    let mut first = true;
    loop {
        let event = reader.read_event().map_err(Refusal::damaged)?;
        let begins = std::mem::take(&mut first);
        match event {
            Event::Start(e) => {
                if depth == 0 && begun {
                    return Err(Refusal::damaged("something follows its end"));
                }
                begun = true;
                depth = depth.saturating_add(1);
                if depth > DEEPEST {
                    return Err(Refusal::too_much("elements inside each other"));
                }
                see(Part::Open(&tag(&e)?))?;
            }
            Event::Empty(e) => {
                if depth == 0 && begun {
                    return Err(Refusal::damaged("something follows its end"));
                }
                begun = true;
                see(Part::Open(&tag(&e)?))?;
                see(Part::Close)?;
            }
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| Refusal::damaged("an element closes that never opened"))?;
                see(Part::Close)?;
            }
            Event::Text(t) => {
                let t = t.xml10_content();
                if depth > 0 {
                    see(Part::Text(&t))?;
                } else if !t.trim().is_empty() {
                    return Err(Refusal::damaged("letters outside of it"));
                }
            }
            Event::CData(t) if depth > 0 => see(Part::Text(&t.xml10_content()))?,
            Event::GeneralRef(r) if depth > 0 => {
                let sign = match r.as_ref() {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    other => r
                        .resolve_char_ref()
                        .map_err(Refusal::damaged)?
                        .ok_or_else(|| {
                            Refusal::damaged(format!("an unknown sign &{};", quoted(other)))
                        })?,
                };
                see(Part::Text(sign.encode_utf8(&mut [0; 4])))?;
            }
            Event::CData(_) | Event::GeneralRef(_) => {
                return Err(Refusal::damaged("letters outside of it"))
            }
            Event::Decl(d) => {
                // a reader that takes the file for a page of the web ends
                // this line at its first `>`
                let usual = d.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(
                            c,
                            ' ' | '\t' | '\r' | '\n' | '=' | '.' | '-' | '_' | '"' | '\''
                        )
                });
                if !begins || !usual {
                    return Err(two_ends());
                }
                let named = d.encoding().transpose().map_err(Refusal::damaged)?;
                let known = named.is_none_or(|n| {
                    n.eq_ignore_ascii_case("utf-8") || n.eq_ignore_ascii_case("us-ascii")
                });
                if !known {
                    return Err(Refusal::damaged("its letters are not UTF-8"));
                }
            }
            Event::DocType(_) => return Err(types()),
            Event::Comment(_) | Event::PI(_) => before_all(&event)?,
            Event::Eof => {
                if depth > 0 || !begun {
                    return Err(Refusal::damaged("it ends in the middle"));
                }
                return Ok(());
            }
        }
        seen = seen.saturating_add(1);
        if seen > MOST {
            return Err(Refusal::too_much("elements"));
        }
    }
}

/// `true` for signs that XML 1.0 can hold.
const fn is_sign(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

/// Writes letters so that every program reads them the same way.
pub fn escape(text: &str, out: &mut String) {
    for c in text.chars().filter(|c| is_sign(*c)) {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// The same for the value of an attribute between `"` and `"`.
pub fn escape_value(text: &str, out: &mut String) {
    for c in text.chars().filter(|c| is_sign(*c)) {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// Writes XML.
#[derive(Debug, Default)]
pub struct Writer {
    out: String,
    /// The last tag has no `>` yet: it may turn out empty.
    open: bool,
    names: Vec<String>,
}

impl Writer {
    /// An empty piece of XML, with its first line.
    #[must_use]
    pub fn new() -> Self {
        Self {
            out: "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n".into(),
            ..Self::default()
        }
    }

    fn end_tag(&mut self) {
        if std::mem::take(&mut self.open) {
            self.out.push('>');
        }
    }

    /// An element opens.
    pub fn open<'a>(
        &mut self,
        name: &str,
        attributes: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) {
        self.end_tag();
        self.out.push('<');
        self.out.push_str(name);
        for (name, value) in attributes {
            self.out.push(' ');
            self.out.push_str(name);
            self.out.push_str("=\"");
            escape_value(value, &mut self.out);
            self.out.push('"');
        }
        self.open = true;
        self.names.push(name.to_owned());
    }

    /// The element opened last closes.
    pub fn close(&mut self) {
        let Some(name) = self.names.pop() else { return };
        if std::mem::take(&mut self.open) {
            self.out.push_str("/>");
        } else {
            self.out.push_str("</");
            self.out.push_str(&name);
            self.out.push('>');
        }
    }

    /// Letters.
    pub fn text(&mut self, text: &str) {
        if !text.is_empty() {
            self.end_tag();
            escape(text, &mut self.out);
        }
    }

    /// An element with nothing but letters in it.
    pub fn leaf<'a>(
        &mut self,
        name: &str,
        attributes: impl IntoIterator<Item = (&'a str, &'a str)>,
        text: &str,
    ) {
        self.open(name, attributes);
        self.text(text);
        self.close();
    }

    /// All that was written.
    #[must_use]
    pub fn done(mut self) -> Vec<u8> {
        while !self.names.is_empty() {
            self.close();
        }
        self.out.into_bytes()
    }
}

/// Writes a piece of XML anew. `judge` sees every element, may change its
/// attributes, and says what becomes of it. Comments and instructions for
/// programs go.
///
/// # Errors
/// As [`walk`]; what `judge` says.
pub fn rewrite(
    bytes: &[u8],
    judge: &mut dyn FnMut(&mut Tag) -> Result<Fate, Refusal>,
) -> Result<Vec<u8>, Refusal> {
    let mut out = Writer::new();
    let mut fates: Vec<Fate> = Vec::new();
    // elements open inside a dropped one, that one included
    let mut gone = 0usize;
    walk(bytes, &mut |part| {
        match part {
            Part::Open(_) if gone > 0 => gone = gone.saturating_add(1),
            Part::Open(tag) => {
                let mut tag = tag.clone();
                match judge(&mut tag)? {
                    Fate::Drop => gone = 1,
                    fate => {
                        if fate == Fate::Keep {
                            let attributes = tag.attributes.iter();
                            out.open(&tag.name, attributes.map(|(n, v)| (n.as_str(), v.as_str())));
                        }
                        fates.push(fate);
                    }
                }
            }
            Part::Close if gone > 0 => gone = gone.saturating_sub(1),
            Part::Close => {
                if fates.pop() == Some(Fate::Keep) {
                    out.close();
                }
            }
            Part::Text(text) if gone == 0 => out.text(text),
            Part::Text(_) => {}
        }
        Ok(())
    })?;
    Ok(out.done())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn same(text: &str) -> String {
        let out = rewrite(text.as_bytes(), &mut |_| Ok(Fate::Keep)).unwrap();
        let out = String::from_utf8(out).unwrap();
        out.split_once("?>\n").unwrap().1.to_owned()
    }

    #[test]
    fn written_anew_it_says_the_same() {
        assert_eq!(
            same("<a b='1 &lt; \"2\"&#10;'><!-- no --><c/>x &amp; &#x79;<![CDATA[<z>]]></a>"),
            "<a b=\"1 &lt; &quot;2&quot;&#10;\"><c/>x &amp; y&lt;z&gt;</a>"
        );
        // what is written is a fixed point
        let once = same("<a xmlns:q='u'><q:b/>\r\n</a>");
        assert_eq!(same(&once), once);
    }

    #[test]
    fn some_go_some_leave_their_contents() {
        let out = rewrite(b"<a><b>1<c>2</c></b><d>3<b>4</b></d></a>", &mut |t| {
            Ok(match t.local() {
                "b" => Fate::Drop,
                "d" => Fate::Unwrap,
                _ => Fate::Keep,
            })
        });
        assert!(String::from_utf8(out.unwrap())
            .unwrap()
            .ends_with("<a>3</a>"));
    }

    #[test]
    fn dangers_are_refused() {
        let code = |text: &str| walk(text.as_bytes(), &mut |_| Ok(())).unwrap_err().code;
        assert_eq!(code("<!DOCTYPE a [<!ENTITY b 'c'>]><a>&b;</a>"), "types");
        assert_eq!(code("<!DOCTYPE a SYSTEM 'http://x/y'><a/>"), "types");
        assert_eq!(code("<a>&b;</a>"), "damaged");
        assert_eq!(code("<a b='&c;'/>"), "damaged");
        assert_eq!(code("<a b='1' b='2'/>"), "damaged");
        assert_eq!(code("<a></b>"), "damaged");
        assert_eq!(code("<a/><b/>"), "damaged");
        assert_eq!(code("<a>"), "damaged");
        assert_eq!(code(""), "damaged");
        assert_eq!(code("<a\"b/>"), "damaged");
        assert_eq!(code("<a:b:c/>"), "damaged");
        assert_eq!(
            code("<?xml version='1.0' encoding='utf-7'?><a/>"),
            "damaged"
        );
        assert_eq!(code(&"<a>".repeat(300)), "too-much");
        let many: String = (0..1_200).map(|n| format!(" a{n}='1'")).collect();
        assert_eq!(code(&format!("<a{many}/>")), "too-much");
    }
}
