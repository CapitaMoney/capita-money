// SPDX-License-Identifier: AGPL-3.0-only
//! PDF: what a page needs, and nothing that starts, sends or hides.
//!
//! A PDF reader may run JavaScript, start programs, send forms, open other
//! files and play films. A book, a pattern or sheet music needs none of it.

use crate::{count, quoted, Refusal};
use lopdf::{Dictionary, Document, LoadOptions, Object};
use std::collections::BTreeSet;

/// Most unpacked bytes of one part while the file is opened.
const PART: usize = 128 * 1024 * 1024;
/// Most unpacked bytes of all parts.
const ALL: u64 = 1024 * 1024 * 1024;
/// Most pieces.
const OBJECTS: usize = 1_000_000;
/// Deepest lists inside each other.
const DEEPEST: usize = 100;

/// Keys that carry something else than pages: scripts, other files, forms
/// that are programs, films, pages from other files.
const CLOSED: &[&[u8]] = &[
    b"AA",
    b"EF",
    b"EmbeddedFiles",
    b"JS",
    b"JavaScript",
    b"RichMedia",
    b"RichMediaContent",
    b"XFA",
];

/// Lists whose keys are names somebody chose: a letter may be called `AA`.
const LISTS_OF_NAMES: &[&[u8]] = &[
    b"CharProcs",
    b"ColorSpace",
    b"Colorants",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];

/// What a click or opening the file may do: go to a page, or to the web if
/// somebody clicks.
const ACTIONS: &[&[u8]] = &[b"GoTo", b"Named", b"URI"];

/// Things on a page that hold more than letters and lines.
const THINGS: &[&[u8]] = &[
    b"3D",
    b"FileAttachment",
    b"Movie",
    b"RichMedia",
    b"Screen",
    b"Sound",
];

/// What was found in a good file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pdf {
    /// Pages.
    pub pages: usize,
    /// Hosts its links lead to.
    pub hosts: BTreeSet<String>,
}

/// Looks at every piece of a PDF.
///
/// # Errors
/// Why it is not taken.
pub fn check(bytes: &[u8]) -> Result<Pdf, Refusal> {
    let doc = open(bytes)?;
    let mut out = Pdf {
        pages: doc.page_iter().count(),
        ..Pdf::default()
    };
    if out.pages == 0 {
        return Err(Refusal::new("empty", "the PDF has no pages"));
    }
    if doc.objects.len() > OBJECTS {
        return Err(Refusal::too_much("pieces of a PDF"));
    }
    let mut all = 0u64;
    let trailer = Object::Dictionary(doc.trailer.clone());
    let names = lists_of_names(&doc);
    for (id, object) in doc
        .objects
        .iter()
        .map(|(i, o)| (Some(i), o))
        .chain([(None, &trailer)])
    {
        match object {
            // nothing in it is an order, only what the names stand for
            Object::Dictionary(d) if id.is_some_and(|i| names.contains(i)) => d
                .iter()
                .try_for_each(|(_, value)| look(&doc, value, &mut out, 0))?,
            other => look(&doc, other, &mut out, 0)?,
        }
        if let Object::Stream(s) = object {
            // a stream in another file
            if s.dict.has(b"F") {
                return Err(outside("a part in another file"));
            }
            all = all.saturating_add(unpacked(s)?);
            if all > ALL {
                return Err(bomb());
            }
        }
    }
    crate::drawn::check(&doc)?;
    Ok(out)
}

/// Pieces that are nothing but such a list: never a page, a form or an act.
fn lists_of_names(doc: &Document) -> BTreeSet<lopdf::ObjectId> {
    let mut lists = BTreeSet::new();
    let mut others = BTreeSet::new();
    for object in doc.objects.values() {
        let mut open = vec![(object, 0usize)];
        while let Some((object, deep)) = open.pop() {
            let deeper = deep.saturating_add(1);
            if deep > DEEPEST {
                continue;
            }
            let dict = match object {
                Object::Array(all) => {
                    others.extend(all.iter().filter_map(|o| o.as_reference().ok()));
                    open.extend(all.iter().map(|o| (o, deeper)));
                    continue;
                }
                Object::Dictionary(d) => d,
                Object::Stream(s) => &s.dict,
                _ => continue,
            };
            for (key, value) in dict {
                if let Ok(id) = value.as_reference() {
                    if LISTS_OF_NAMES.contains(&key.as_slice()) {
                        lists.insert(id);
                    } else {
                        others.insert(id);
                    }
                }
                open.push((value, deeper));
            }
        }
    }
    others.extend(
        doc.trailer
            .iter()
            .filter_map(|(_, o)| o.as_reference().ok()),
    );
    lists.difference(&others).copied().collect()
}

fn open(bytes: &[u8]) -> Result<Document, Refusal> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(Refusal::damaged("it does not begin like a PDF"));
    }
    let options = LoadOptions {
        max_decompressed_size: Some(PART),
        ..LoadOptions::default()
    };
    let doc = Document::load_mem_with_options(bytes, options).map_err(|e| match e {
        lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. }) => bomb(),
        other => Refusal::damaged(other),
    })?;
    if doc.is_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(Refusal::new(
            "locked",
            "the PDF is locked; save it without a password",
        ));
    }
    Ok(doc)
}

fn bomb() -> Refusal {
    Refusal::new(
        "bomb",
        "the file unpacks to far more than a file of its kind needs",
    )
}

fn outside(what: &str) -> Refusal {
    Refusal::new(
        "outside",
        format!(
            "the PDF loads something from outside or leads to another file: {}",
            quoted(what)
        ),
    )
}

fn starts(what: &[u8]) -> Refusal {
    Refusal::new(
        "starts-programs",
        format!(
            "the PDF holds more than pages, something that can act by itself: {}",
            quoted(&String::from_utf8_lossy(what))
        ),
    )
}

/// How large a stream is, unpacked. A picture as JPEG or fax has a reader
/// with limits of its own; what is packed around it counts.
fn unpacked(stream: &lopdf::Stream) -> Result<u64, Refusal> {
    let filters = stream.filters().unwrap_or_default();
    let usual: Vec<Object> = filters
        .iter()
        .take_while(|f| {
            matches!(
                **f,
                b"FlateDecode"
                    | b"LZWDecode"
                    | b"ASCII85Decode"
                    | b"ASCIIHexDecode"
                    | b"RunLengthDecode"
                    | b"Fl"
                    | b"LZW"
                    | b"A85"
                    | b"AHx"
                    | b"RL"
            )
        })
        .map(|f| Object::Name(f.to_vec()))
        .collect();
    if usual.is_empty() {
        return Ok(count(stream.content.len()));
    }
    let mut plain = stream.clone();
    if usual.len() < filters.len() {
        plain.dict.set("Filter", usual);
        plain.dict.remove(b"DecodeParms");
    }
    match plain.decompressed_content_with_limit(PART) {
        Ok(content) => Ok(count(content.len())),
        Err(lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. })) => {
            Err(bomb())
        }
        // a part nobody can read shows nothing and does nothing
        Err(_) => Ok(0),
    }
}

fn look(doc: &Document, object: &Object, out: &mut Pdf, deep: usize) -> Result<(), Refusal> {
    if deep > DEEPEST {
        return Err(Refusal::too_much("lists inside each other"));
    }
    let deeper = deep.saturating_add(1);
    match object {
        Object::Array(all) => all.iter().try_for_each(|o| look(doc, o, out, deeper)),
        Object::Dictionary(d) => dictionary(doc, d, out, deeper),
        Object::Stream(s) => dictionary(doc, &s.dict, out, deeper),
        _ => Ok(()),
    }
}

fn dictionary(doc: &Document, d: &Dictionary, out: &mut Pdf, deep: usize) -> Result<(), Refusal> {
    let get = |key: &[u8]| d.get(key).ok().and_then(|o| doc.dereference(o).ok());
    let name = |key: &[u8]| get(key).and_then(|(_, o)| o.as_name().ok());
    for (key, value) in d {
        if let Some(closed) = CLOSED.iter().find(|c| **c == key.as_slice()) {
            return Err(starts(closed));
        }
        match value {
            Object::Dictionary(d) if LISTS_OF_NAMES.contains(&key.as_slice()) => d
                .iter()
                .try_for_each(|(_, value)| look(doc, value, out, deep))?,
            other => look(doc, other, out, deep)?,
        }
    }
    if name(b"Subtype").is_some_and(|n| THINGS.contains(&n)) {
        return Err(starts(name(b"Subtype").unwrap_or_default()));
    }
    // PostScript inside a PDF: a program for old printers
    if name(b"Subtype") == Some(b"PS") || name(b"Subtype2") == Some(b"PS") {
        return Err(starts(b"PostScript"));
    }
    // a page of another file
    if d.has(b"Ref") && name(b"Subtype") == Some(b"Form") {
        return Err(outside("a page of another file"));
    }
    // what a click does; and what opening does
    for key in [&b"A"[..], b"OpenAction", b"Next", b"PA"] {
        let Some((_, Object::Dictionary(act))) = get(key) else {
            continue;
        };
        action(doc, act, key == b"A" || key == b"PA", out)?;
    }
    // an action that nobody seems to use is one all the same
    if name(b"Type") == Some(b"Action") {
        action(doc, d, true, out)?;
    }
    Ok(())
}

fn action(doc: &Document, d: &Dictionary, clicked: bool, out: &mut Pdf) -> Result<(), Refusal> {
    let get = |key: &[u8]| d.get(key).ok().and_then(|o| doc.dereference(o).ok());
    let Some(kind) = get(b"S").and_then(|(_, o)| o.as_name().ok()) else {
        // `A` has other meanings in a list of looks
        return Ok(());
    };
    if !ACTIONS.contains(&kind) {
        let other_file = [&b"GoToR"[..], b"GoToE", b"Thread"].contains(&kind);
        return Err(if other_file {
            outside(&String::from_utf8_lossy(kind))
        } else {
            starts(kind)
        });
    }
    if kind == b"URI" {
        if !clicked {
            return Err(outside("a web page that opens by itself"));
        }
        let to = get(b"URI")
            .and_then(|(_, o)| o.as_str().ok())
            .unwrap_or_default();
        out.hosts.extend(crate::link(&String::from_utf8_lossy(to))?);
    }
    Ok(())
}
