// SPDX-License-Identifier: AGPL-3.0-only
//! PDF: what a page needs, and nothing that starts, sends or hides.
//!
//! A PDF reader may run JavaScript, start programs, send forms, open other
//! files and play films. A book, a pattern or sheet music needs none of it.

use crate::{count, quoted, Refusal};
use lopdf::xref::{XrefEntry, XrefType};
use lopdf::{Dictionary, Document, LoadOptions, Object};
use std::collections::BTreeSet;

/// Most unpacked bytes of one part.
const PART: usize = 128 * 1024 * 1024;
/// The same for the list of pieces, which is unpacked while the file opens.
const LIST: usize = 16 * 1024 * 1024;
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

/// Everything else a PDF can be told to do.
const ACTS: &[&[u8]] = &[
    b"GoTo3DView",
    b"GoToDp",
    b"GoToE",
    b"GoToR",
    b"Hide",
    b"ImportData",
    b"JavaScript",
    b"Launch",
    b"Movie",
    b"Rendition",
    b"ResetForm",
    b"RichMediaExecute",
    b"SetOCGState",
    b"Sound",
    b"SubmitForm",
    b"Thread",
    b"Trans",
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
    /// Its photos, each as the file it was.
    pub hashes: Vec<crate::forbidden::Hash>,
}

/// Looks at every piece of a PDF.
///
/// # Errors
/// Why it is not taken.
pub fn check(bytes: &[u8]) -> Result<Pdf, Refusal> {
    let mut doc = open(bytes)?;
    // sign for sign what is written here. A PDF can be read in several ways:
    // from its list of pieces, from older lists behind it, or, if a list is
    // wrong, by looking for pieces in the whole file
    if saved(&mut doc)? != bytes {
        return Err(Refusal::new(
            "two-faced",
            "the PDF is not written the way finished ones are; make it ready first",
        ));
    }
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
            if s.filters()
                .is_ok_and(|f| matches!(f.as_slice(), [b"DCTDecode" | b"DCT"]))
            {
                out.hashes.push(crate::forbidden::hash(&s.content));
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

fn saved(doc: &mut Document) -> Result<Vec<u8>, Refusal> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(Refusal::damaged)?;
    Ok(out)
}

/// Writes a PDF of our own making the way [`check`] wants it: one plain list
/// of pieces, nothing beside them.
///
/// # Errors
/// Bytes that are no PDF.
pub fn written(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let options = LoadOptions {
        max_decompressed_size: Some(PART),
        strict: true,
        ..LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(bytes, options).map_err(Refusal::damaged)?;
    doc.reference_table.cross_reference_type = XrefType::CrossReferenceTable;
    // what only packed lists need
    doc.objects.retain(|_, o| {
        !o.as_stream()
            .is_ok_and(|s| matches!(s.dict.get_type(), Ok(b"ObjStm" | b"XRef")))
    });
    for key in [
        &b"Type"[..],
        b"W",
        b"Index",
        b"Filter",
        b"DecodeParms",
        b"Length",
        b"Prev",
        b"XRefStm",
    ] {
        doc.trailer.remove(key);
    }
    // names of pieces that are not there, before the numbers change
    let there: BTreeSet<lopdf::ObjectId> = doc.objects.keys().copied().collect();
    doc.traverse_objects(|o| {
        if o.as_reference().is_ok_and(|id| !there.contains(&id)) {
            *o = Object::Null;
        }
    });
    doc.renumber_objects();
    let first = saved(&mut doc)?;
    // read once more, so that numbers and names stand as they will be read
    let options = LoadOptions {
        strict: true,
        ..LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(&first, options).map_err(Refusal::damaged)?;
    saved(&mut doc)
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
    // other programs could begin at another list of pieces than this one
    if bytes.windows(9).filter(|w| *w == b"startxref").count() != 1 {
        return Err(Refusal::new(
            "two-faced",
            "the PDF was changed after it was finished, so that two programs could show two things; save it anew",
        ));
    }
    // packed lists of pieces: a small one becomes a computer's whole memory
    if names_packed_pieces(bytes) {
        return Err(Refusal::new(
            "packed",
            "the PDF packs its pieces together; make it ready first",
        ));
    }
    let options = LoadOptions {
        max_decompressed_size: Some(LIST),
        // what this program cannot read is an error, not left out: another
        // program might read it
        strict: true,
        ..LoadOptions::default()
    };
    let doc = Document::load_mem_with_options(bytes, options).map_err(|e| match e {
        lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. }) => bomb(),
        other => Refusal::damaged(other),
    })?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(Refusal::new(
            "locked",
            "the PDF is locked; save it without a password",
        ));
    }
    let all_read = doc
        .reference_table
        .entries
        .iter()
        .all(|(number, entry)| match entry {
            XrefEntry::Normal { generation, .. } => {
                *number == 0 || doc.objects.contains_key(&(*number, *generation))
            }
            XrefEntry::Compressed { .. } => false,
            _ => true,
        });
    if !all_read {
        return Err(Refusal::damaged("a piece of the PDF cannot be read"));
    }
    Ok(doc)
}

/// `true` if the word `ObjStm` stands in the file, also with letters written
/// as numbers.
fn names_packed_pieces(bytes: &[u8]) -> bool {
    const WORD: &[u8] = b"ObjStm";
    bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'/')
        .any(|(at, _)| {
            let mut rest = bytes.get(at.saturating_add(1)..).unwrap_or_default();
            WORD.iter().all(|letter| {
                let number = rest
                    .strip_prefix(b"#")
                    .and_then(|r| std::str::from_utf8(r.get(..2)?).ok())
                    .and_then(|two| u8::from_str_radix(two, 16).ok());
                let (sign, long) = match number {
                    Some(sign) => (Some(sign), 3),
                    None => (rest.first().copied(), 1),
                };
                rest = rest.get(long..).unwrap_or_default();
                sign == Some(*letter)
            })
        })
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
    // packed twice: what lies between the two could be anything
    let packs = |f: &&&[u8]| {
        matches!(
            **f,
            b"FlateDecode" | b"LZWDecode" | b"RunLengthDecode" | b"Fl" | b"LZW" | b"RL"
        )
    };
    if filters.iter().filter(packs).count() > 1 || filters.len() > 3 {
        return Err(bomb());
    }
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
        // a second or third issue of a piece: some programs take the piece
        // whatever its issue, others find nothing
        Object::Reference((_, issue)) if *issue != 0 => Err(Refusal::new(
            "two-faced",
            "the PDF names an older issue of one of its pieces; make it ready first",
        )),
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
    // an order is one wherever it stands, whether anybody seems to use it
    // or not
    if let Some(kind) = name(b"S") {
        if ACTS.contains(&kind) {
            let other_file = [&b"GoToR"[..], b"GoToE", b"GoToDp", b"Thread"].contains(&kind);
            return Err(if other_file {
                outside(&String::from_utf8_lossy(kind))
            } else {
                starts(kind)
            });
        }
        if kind == b"URI" {
            let to = get(b"URI")
                .and_then(|(_, o)| o.as_str().ok())
                .unwrap_or_default();
            out.hosts.extend(crate::link(&String::from_utf8_lossy(to))?);
        }
    }
    for (key, clicked) in [(&b"A"[..], true), (b"PA", true), (b"OpenAction", false)] {
        if let Some((_, act)) = get(key) {
            orders(doc, act, clicked, &mut 0)?;
        }
    }
    Ok(())
}

/// The orders of a click or of opening the file, each with those that
/// follow it: only known ones, and nothing goes to the web by itself.
fn orders(doc: &Document, act: &Object, clicked: bool, seen: &mut usize) -> Result<(), Refusal> {
    *seen = seen.saturating_add(1);
    if *seen > DEEPEST {
        return Err(Refusal::too_much("orders behind each other"));
    }
    let act = doc.dereference(act).map_or(act, |(_, o)| o);
    let d = match act {
        // a place to go to is a list as well: it holds no orders
        Object::Array(all) => return all.iter().try_for_each(|o| orders(doc, o, clicked, seen)),
        Object::Dictionary(d) => d,
        _ => return Ok(()),
    };
    let get = |key: &[u8]| d.get(key).ok().and_then(|o| doc.dereference(o).ok());
    // `A` has other meanings in a list of looks
    if let Some(kind) = get(b"S").and_then(|(_, o)| o.as_name().ok()) {
        if !ACTIONS.contains(&kind) {
            return Err(starts(kind));
        }
        if kind == b"URI" && !clicked {
            return Err(outside("a web page that opens by itself"));
        }
    }
    match d.get(b"Next") {
        Ok(next) => orders(doc, next, clicked, seen),
        Err(_) => Ok(()),
    }
}
