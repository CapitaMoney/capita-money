// Capita Money – capita-books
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

//! # capita-books
//!
//! Many single files become one book (`docs/adr/0140-reading-formats.md`):
//! an EPUB to read on a phone and a PDF to print, on A4 and Letter.
//!
//! ```text
//! files ──read──► parts ──bind──► book ──┬─epub──► book.epub
//!                  ▲                     └─pdf───► book-a4.pdf, book-letter.pdf
//!   the seller's list (list.rs)
//! ```
//!
//! | file | taken over |
//! |---|---|
//! | text, Markdown, HTML | words, headings, lists, tables, pictures, links |
//! | DOCX, ODT | the same, footnotes |
//! | PDF with text | words, headings, pictures; the layout is gone |
//! | PDF without text (scans) | the pages as pictures, and the seller is told |
//! | JPEG, PNG, GIF, WebP | the picture, drawn anew without camera notes |
//!
//! Pure: bytes in, bytes out, no disk, no network, no clock. So it runs on
//! the seller's own device, on a computer (`tools/book`) and as WebAssembly
//! in the app. The files are strangers' files all the same: `tools/book`
//! reads each in a process of its own.

#![forbid(unsafe_code)]

pub mod bind;
mod draft;
pub mod epub;
mod html;
pub mod list;
pub mod model;
mod office;
mod pdf;
mod picture;
pub mod print;
pub mod read;

use model::Book;
use sha2::{Digest, Sha256};
use std::fmt;

/// The book could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeError(pub String);

impl fmt::Display for MakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MakeError {}

/// What the book is printed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Paper {
    /// Most of the world.
    A4,
    /// North America, parts of Latin America, the Philippines.
    Letter,
}

impl Paper {
    /// Its name in Typst.
    fn typst(self) -> &'static str {
        match self {
            Self::A4 => "a4",
            Self::Letter => "us-letter",
        }
    }
}

/// The number of a book, made from all that is in it: the same book has the
/// same number, a changed one another.
#[must_use]
pub fn ident(book: &Book) -> String {
    let mut hash = Sha256::new();
    hash.update(b"capita-books-v1");
    hash.update(serde_json::to_vec(book).unwrap_or_default());
    for p in &book.pictures {
        hash.update(Sha256::digest(&p.bytes));
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    // the shape of a version 8 UUID: made by a rule of its own
    let part = |from: usize, to: usize| hex.get(from..to).unwrap_or("");
    format!(
        "{}-{}-8{}-8{}-{}",
        part(0, 8),
        part(8, 12),
        part(13, 16),
        part(17, 20),
        part(20, 32)
    )
}
