// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! One file of the seller becomes one [`Part`].

use crate::draft::{all_words, Draft, HEAVIEST};
use crate::model::{weight, Part};
use crate::office::Archive;
use crate::{draft, html, office, pdf, picture};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Largest single file.
pub const LARGEST: usize = 100 * 1024 * 1024;

/// Reads the file `name`. `pages`: a PDF keeps its pages as they look.
///
/// # Errors
/// Why the file cannot be in a book. No file, however broken, makes this
/// panic; one made to harm may still take long or ask for much memory, so
/// strangers' files belong into a process of their own (`tools/book`).
pub fn read(name: &str, bytes: &[u8], pages: bool) -> Result<Part, String> {
    if bytes.len() > LARGEST {
        return Err("larger than 100 MB".into());
    }
    catch_unwind(AssertUnwindSafe(|| one(name, bytes, pages)))
        .unwrap_or_else(|_| Err("its reader gave up".into()))
}

/// The ending of a name, in small letters.
fn ending(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// `true` if the file is a picture and nothing else.
#[must_use]
pub fn is_picture(bytes: &[u8]) -> bool {
    picture::is_picture(bytes)
}

fn one(name: &str, bytes: &[u8], pages: bool) -> Result<Part, String> {
    let mut d = Draft::new(name);
    let start = bytes.get(..1024.min(bytes.len())).unwrap_or(bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err("it is empty".into());
    } else if let Some(at) = start.windows(5).position(|w| w == b"%PDF-") {
        let bytes = bytes.get(at..).unwrap_or(bytes);
        // a mark can lie where no reader of words looks
        match capita_marks::read(bytes) {
            Ok(found) if found.payload.is_some() => return Err(SOLD.into()),
            Ok(_) => {}
            Err(_) => return Err(UNSURE.into()),
        }
        let file = name.rsplit('/').next().unwrap_or(name);
        pdf::read(bytes, pages, file, &mut d)?;
    } else if start.starts_with(b"PK\x03\x04") {
        let mut archive = Archive::open(bytes)?;
        let kind = archive.mimetype();
        if archive.has("word/document.xml") {
            office::docx(archive, &mut d)?;
        } else if kind == "application/vnd.oasis.opendocument.text" {
            office::odt(archive, &mut d)?;
        } else if kind == "application/epub+zip" {
            return Err("it is an e-book already".into());
        } else {
            return Err("only DOCX and ODT of this kind of file can be read".into());
        }
    } else if start.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err("an old or locked Office file; save it as DOCX or ODT".into());
    } else if start.starts_with(b"{\\rtf") {
        return Err("RTF; save it as DOCX or ODT".into());
    } else if is_picture(bytes) {
        d.drawn(picture::clean(bytes)?, "");
    } else {
        words(name, bytes, &mut d)?;
    }
    if d.too_long() {
        return Err(TOO_LONG.into());
    }
    let part = d.done();
    if weight(&part.blocks) > HEAVIEST {
        return Err(TOO_LONG.into());
    }
    if marked(&all_words(&part)) {
        return Err(SOLD.into());
    }
    if part.blocks.is_empty() && part.title.is_none() {
        return Err("nothing to read in it".into());
    }
    Ok(part)
}

/// `true` if there is the mark of a sale in `text`.
pub(crate) fn marked(text: &str) -> bool {
    let frames = capita_marks::text::find_frames(text);
    frames.iter().any(|f| f.payload().is_some())
}

/// Said of a file no book can take.
const TOO_LONG: &str = "too long (three million letters, or fewer in many small pieces, like the cells of a table); split it";

/// Said of a PDF that some readers open and others do not.
const UNSURE: &str = "a damaged or locked PDF: nobody can tell if it is somebody's personal copy; print it into a new PDF";

/// Said of a file that carries the mark of a sale (ADR 0019): making it
/// into a new book would wash the mark off.
pub(crate) const SOLD: &str = "it is somebody's personal copy, sold on the market";

/// A file of letters.
fn text(bytes: &[u8]) -> Result<String, String> {
    let (known, begin) = Encoding::for_bom(bytes).unwrap_or((UTF_8, 0));
    let rest = bytes.get(begin..).unwrap_or_default();
    if known == UTF_16LE || known == UTF_16BE {
        return Ok(known.decode_without_bom_handling(rest).0.into_owned());
    }
    if rest.contains(&0) {
        return Err("not a kind of file this program can read".into());
    }
    if let Ok(text) = std::str::from_utf8(rest) {
        return Ok(text.to_owned());
    }
    // what the page says of itself, else what old Windows programs wrote
    let start = rest.get(..2048.min(rest.len())).unwrap_or(rest);
    let start = String::from_utf8_lossy(start).to_ascii_lowercase();
    let said = start
        .split_once("charset=")
        .map(|(_, after)| after.trim_start_matches(['"', '\'']))
        .and_then(|after| {
            let end = after
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .unwrap_or(after.len());
            Encoding::for_label(after.get(..end)?.as_bytes())
        })
        .filter(|e| *e != UTF_8)
        .unwrap_or(WINDOWS_1252);
    Ok(said.decode_without_bom_handling(rest).0.into_owned())
}

fn words(name: &str, bytes: &[u8], d: &mut Draft) -> Result<(), String> {
    let ending = ending(name);
    let text = text(bytes)?;
    // also in what is not taken over, like the styles of a page
    if marked(&text) {
        return Err(SOLD.into());
    }
    match ending.as_str() {
        "md" | "markdown" => html::markdown(&text, d)?,
        "html" | "htm" | "xhtml" => html::read(&text, d)?,
        "txt" | "text" | "" if html::is_page(&text) => html::read(&text, d)?,
        "txt" | "text" | "" => plain(&text, d),
        other => return Err(format!("no reader for .{other} files")),
    }
    Ok(())
}

/// Plain text: an empty line ends a paragraph. Lines that fill the width
/// were broken by a program and are joined; short ones were meant (a poem,
/// a list of ingredients).
fn plain(text: &str, d: &mut Draft) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut first = true;
    let mut paragraph: Vec<&str> = Vec::new();
    for l in text.split('\n').map(str::trim).chain([""]) {
        if !l.is_empty() {
            paragraph.push(l);
            continue;
        }
        let Some((last, before)) = paragraph.split_last() else {
            continue;
        };
        if first && before.is_empty() && last.chars().count() < 80 && !last.ends_with(['.', ',']) {
            d.title = Some(draft::line(last));
            d.title_is_line = true;
        } else {
            let filled = before.iter().filter(|l| l.chars().count() >= 55).count();
            let wrapped = filled.saturating_mul(2) > before.len();
            for l in &paragraph {
                d.say(l, &crate::model::Dress::default());
                if wrapped {
                    d.say(" ", &crate::model::Dress::default());
                } else {
                    d.new_line();
                }
            }
            d.end();
        }
        first = false;
        paragraph.clear();
    }
}
