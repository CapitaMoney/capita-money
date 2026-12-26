// Capita Money – capita-goods-wasm
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! # capita-goods-wasm
//!
//! A seller's files made ready on the phone (ADR 0151): the same code as
//! `tools/formats` on a computer. The app runs it in a worker of its own
//! (`app/features/market/goods.js`) and ends the worker when a file takes
//! too long or too much: a file made to harm stops the worker, not the app.
//!
//! One message in, one out ([`run`]). A message is the length of a JSON
//! text (4 bytes, lowest first), the text, then the bytes of the files it
//! names, one behind the other.
//!
//! | op | request | files | answer |
//! |---|---|---|---|
//! | `ready` | `name`, `beside`, `subtitles` (lengths), `rules` | the file, its subtitles | `good`: `kind`, `facts`, `notes`, `files` with `role`, `ending`, `mime`, `bytes`, `sha256`; then their bytes |
//! | `listen` | `rules` | the MP3 on sale | as `ready`: the copy for listening tickets (ADR 0154) |
//! | `inside` | – | the file, bought | `inside`: as `pass`, and what a player shows ([`capita_formats::inside`]) |
//! | `read` | – | an e-book or a PDF, bought | `book`: the e-book written anew ([`capita_formats::book`]), `parts` and `pictures` with `bytes`; then their bytes. Or `leaves`: the sizes of the pages; the PDF stays open |
//! | `leaf` | `nr`, `wide` | – | `leaf`: a page of the open PDF, its `words`; then its dots |
//! | `pass` | `name` | the file | `seen`: `sha256`, `hosts` its links lead to |
//!
//! A file that is not taken: `refused` with `code` and `words`. A message
//! that is none: `error`.

#![allow(unsafe_code)]

use capita_formats::book::Picture;
use capita_formats::leaf::Leaves;
use capita_formats::reader::{self, Opened};
use capita_formats::{Beside, Good, Kind, Made, Role, Rules, Said};
use capita_safe::forbidden::NoList;
use capita_safe::gate;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;

thread_local! {
    /// The PDF that is being read. The app keeps one worker for each.
    static OPEN: RefCell<Option<Leaves>> = const { RefCell::new(None) };
}

/// Kinds of writing that go out as they came: their readers let nothing
/// through that acts, and pages are not set anew here (`tools/book` does).
const AS_IT_IS: [&str; 3] = ["epub", "txt", "md"];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Ask {
    Ready {
        name: String,
        #[serde(default)]
        beside: Beside,
        #[serde(default)]
        subtitles: Vec<usize>,
        rules: Rules,
    },
    Listen {
        rules: Rules,
    },
    Inside,
    Read,
    Leaf {
        nr: usize,
        wide: u32,
    },
    Pass {
        name: String,
    },
}

fn sha256(bytes: &[u8]) -> String {
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn look(name: &str, bytes: &[u8]) -> Result<gate::Seen, Said> {
    gate::pass(name, bytes, &NoList).map_err(Said::from)
}

fn plain(name: &str, bytes: &[u8], rules: &Rules) -> Result<Good, Said> {
    look(name, bytes)?;
    if bytes.len() > usize::try_from(rules.file_bytes).unwrap_or(usize::MAX) {
        return Err(Said::new("too-large", "larger than the market takes"));
    }
    let (ending, mime) = match gate::ending(name).as_str() {
        "epub" => ("epub", "application/epub+zip"),
        "md" => ("md", "text/markdown"),
        _ => ("txt", "text/plain"),
    };
    Ok(Good {
        kind: Kind::Practical,
        files: vec![Made {
            role: Role::Work,
            ending: ending.into(),
            mime: mime.into(),
            bytes: bytes.to_vec(),
        }],
        facts: Vec::new(),
        notes: Vec::new(),
    })
}

fn ready(
    name: &str,
    beside: &Beside,
    subtitles: &[usize],
    rules: &Rules,
    files: &[u8],
) -> Result<Good, Said> {
    let short = || Said::new("damaged", "fewer bytes than were announced");
    let behind: usize = subtitles
        .iter()
        .try_fold(0usize, |sum, n| sum.checked_add(*n))
        .ok_or_else(short)?;
    let at = files.len().checked_sub(behind).ok_or_else(short)?;
    let (work, mut rest) = files.split_at(at);
    let mut beside_it = Vec::new();
    for n in subtitles {
        let (one, more) = rest.split_at(*n);
        beside_it.push(one);
        rest = more;
    }
    if AS_IT_IS.contains(&gate::ending(name).as_str()) {
        return plain(name, work, rules);
    }
    let good = capita_formats::make(name, work, beside, &beside_it, rules)?;
    // What leaves the seller has passed the question every buyer asks.
    for f in &good.files {
        look(&format!("work.{}", f.ending), &f.bytes)?;
    }
    Ok(good)
}

fn made(good: Good) -> Vec<u8> {
    let one = |f: &Made| {
        json!({
            "role": f.role,
            "ending": f.ending,
            "mime": f.mime,
            "bytes": f.bytes.len(),
            "sha256": sha256(&f.bytes),
        })
    };
    let head = json!({ "good": {
        "kind": good.kind,
        "facts": good.facts,
        "notes": good.notes,
        "files": good.files.iter().map(one).collect::<Value>(),
    } });
    answer(&head, good.files.into_iter().map(|f| f.bytes))
}

/// Opens a book for the reader.
fn read(bytes: &[u8]) -> Result<Vec<u8>, Said> {
    match reader::open(bytes)? {
        Opened::Leaves(leaves) => {
            let head = json!({ "leaves": leaves.sizes() });
            OPEN.set(Some(leaves));
            Ok(answer(&head, []))
        }
        Opened::Book(book) => {
            let parts: Vec<usize> = book.parts.iter().map(String::len).collect();
            let picture = |p: &Picture| json!({ "mime": p.mime, "bytes": p.bytes.len() });
            let head = json!({ "book": {
                "title": book.title,
                "author": book.author,
                "lang": book.lang,
                "rtl": book.rtl,
                "contents": book.contents,
                "leftOut": book.left_out,
                "parts": parts,
                "pictures": book.pictures.iter().map(picture).collect::<Value>(),
            } });
            let pictures = book.pictures.into_iter().map(|p| p.bytes);
            let parts = book.parts.into_iter().map(String::into_bytes);
            Ok(answer(&head, parts.chain(pictures)))
        }
    }
}

/// One page of the open PDF.
fn leaf(nr: usize, wide: u32) -> Result<Vec<u8>, Said> {
    OPEN.with_borrow(|open| {
        let leaves = open.as_ref();
        let leaves = leaves.ok_or_else(|| Said::new("damaged", "no PDF is open"))?;
        let leaf = reader::draw(leaves, nr, wide)?;
        let head = json!({ "leaf": {
            "wide": leaf.wide,
            "high": leaf.high,
            "words": leaf.words,
        } });
        Ok(answer(&head, [leaf.dots]))
    })
}

fn answer(head: &Value, files: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let head = head.to_string();
    let files: Vec<Vec<u8>> = files.into_iter().collect();
    let all = files
        .iter()
        .map(Vec::len)
        .fold(head.len(), usize::saturating_add);
    let mut out = Vec::with_capacity(all.saturating_add(4));
    out.extend_from_slice(&u32::try_from(head.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    for f in files {
        out.extend_from_slice(&f);
    }
    out
}

/// Runs one message; see the crate.
#[must_use]
pub fn run(message: &[u8]) -> Vec<u8> {
    let none = |why: &str| answer(&json!({ "error": why }), []);
    let Some((len, rest)) = message.split_first_chunk::<4>() else {
        return none("no message");
    };
    let len = usize::try_from(u32::from_le_bytes(*len)).unwrap_or(usize::MAX);
    let Some((head, files)) = rest.split_at_checked(len) else {
        return none("no message");
    };
    let ask: Ask = match serde_json::from_slice(head) {
        Ok(ask) => ask,
        Err(e) => return none(&e.to_string()),
    };
    let done = match ask {
        Ask::Pass { name } => look(&name, files).map(|seen| {
            let head = json!({ "seen": { "sha256": sha256(files), "hosts": seen.hosts } });
            answer(&head, [])
        }),
        Ask::Inside => capita_formats::inside::inside(files)
            .map(|found| answer(&json!({ "inside": found }), [])),
        Ask::Read => read(files),
        Ask::Leaf { nr, wide } => leaf(nr, wide),
        Ask::Ready {
            name,
            beside,
            subtitles,
            rules,
        } => ready(&name, &beside, &subtitles, &rules, files).map(made),
        Ask::Listen { rules } => capita_formats::listening(files, &rules).map(made),
    };
    done.unwrap_or_else(|said| answer(&json!({ "refused": said }), []))
}

// ------------------------------------------------------------ the doors of the module

/// Memory for `len` bytes the caller writes into.
#[no_mangle]
pub extern "C" fn goods_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// Gives back memory from [`goods_alloc`] or an answer of [`goods_run`].
///
/// # Safety
/// `ptr` and `len` must come from `goods_alloc(len)` or from an answer.
#[no_mangle]
pub unsafe extern "C" fn goods_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// [`run`]. Answers the place of the answer: address in the high 32 bits,
/// length in the low ones.
///
/// # Safety
/// `ptr` must point to `len` bytes written after `goods_alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn goods_run(ptr: *const u8, len: usize) -> u64 {
    let mut bytes = run(std::slice::from_raw_parts(ptr, len));
    bytes.shrink_to_fit();
    let (p, n) = (bytes.as_mut_ptr(), bytes.len());
    std::mem::forget(bytes);
    ((p as u64) << 32) | (n as u64)
}
