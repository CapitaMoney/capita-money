// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The PDF to print, set by Typst.
//!
//! Typst is a typesetter written in Rust: it breaks lines and pages, knows
//! where the words of each language may be divided, sets every script it has
//! a font for and marks headings, lists and tables for screen readers. It
//! gets one fixed template (`book.typ`) and the book as data.

use crate::model::{visit, Book, Run, Shown};
use crate::{MakeError, Paper};
use std::collections::BTreeSet;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Dict, Duration, Smart, Value};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_pdf::{PdfOptions, PdfStandard, PdfStandards};

/// The font a book is set in, as far as it goes.
const FONT: &str = "Libertinus Serif";
/// The program that made the file.
const CREATOR: &str = "Capita Money";

/// All a book may touch: its own text, its own pictures, the fonts. There
/// is no disk and no network behind it.
struct Desk<'a> {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: Source,
    json: Bytes,
    families: Bytes,
    of: &'a Book,
}

fn file(name: &str) -> Result<FileId, MakeError> {
    let path = VirtualPath::new(name).map_err(|_| MakeError("a bad name".into()))?;
    Ok(RootedPath::new(VirtualRoot::Project, path).intern())
}

impl World for Desk<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let path = id.get();
        if !matches!(path.root(), VirtualRoot::Project) {
            return Err(FileError::AccessDenied);
        }
        match path.vpath().get_without_slash() {
            "book.json" => Ok(self.json.clone()),
            "fonts.json" => Ok(self.families.clone()),
            name => name
                .strip_prefix('p')
                .and_then(|n| n.split('.').next())
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| self.of.pictures.get(n))
                .map(|p| Bytes::new(p.bytes.clone()))
                .ok_or(FileError::AccessDenied),
        }
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// The fonts that come with the program, then the seller's.
fn fonts(more: &[Vec<u8>]) -> Vec<Font> {
    let own = typst_assets::fonts().map(Bytes::new);
    own.chain(more.iter().map(|f| Bytes::new(f.clone())))
        .flat_map(Font::iter)
        .collect()
}

/// Letters of the book no font has a shape for, and their share of all
/// letters in parts of a thousand.
fn missing(book: &Book, fonts: &[Font]) -> (BTreeSet<char>, usize) {
    let mut seen = std::collections::BTreeMap::<char, usize>::new();
    let mut count = |text: &str| {
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            let n = seen.entry(c).or_default();
            *n = n.saturating_add(1);
        }
    };
    fn runs(list: &[Run], count: &mut dyn FnMut(&str)) {
        for r in list {
            count(&r.text);
            runs(&r.note, count);
        }
    }
    for t in [&book.title, &book.subtitle, &book.author, &book.imprint] {
        count(t);
    }
    for c in &book.chapters {
        count(&c.title);
        visit(
            &mut c.blocks.clone(),
            &mut |r| runs(r, &mut count),
            &mut |_: &mut Shown| {},
        );
    }
    let all: usize = seen.values().sum();
    // joiners, direction marks and the like have no shape and need none
    let shapeless = |c: char| matches!(u32::from(c), 0xad | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfe00..=0xfe0f | 0xfeff);
    seen.retain(|c, _| {
        !shapeless(*c)
            && !fonts
                .iter()
                .any(|f| f.info().coverage.contains(u32::from(*c)))
    });
    let gone: usize = seen.values().sum();
    let share = gone.saturating_mul(1000).checked_div(all).unwrap_or(0);
    (seen.into_keys().collect(), share)
}

/// The book as PDF, and the letters no font had.
///
/// # Errors
/// [`MakeError`] if more than one letter in a hundred would be a gap, or
/// the book cannot be set.
pub fn pdf(book: &Book, paper: Paper, more: &[Vec<u8>]) -> Result<(Vec<u8>, String), MakeError> {
    let fonts = fonts(more);
    let (gone, share) = missing(book, &fonts);
    let gone: String = gone.into_iter().take(60).collect();
    if share > 10 {
        return Err(MakeError(format!(
            "no font for these letters, so no PDF was made: {gone} – give a folder with fonts for this language (Noto is free)"
        )));
    }
    let mut families = vec![FONT.to_owned()];
    for f in &fonts {
        if !families.contains(&f.info().family) {
            families.push(f.info().family.clone());
        }
    }
    let json = |e: serde_json::Error| MakeError(e.to_string());
    let mut inputs = Dict::new();
    inputs.insert("paper".into(), Value::Str(paper.typst().into()));
    let desk = Desk {
        library: LazyHash::new(Library::builder().with_inputs(inputs).build()),
        book: LazyHash::new(FontBook::from_fonts(&fonts)),
        main: Source::new(file("book.typ")?, include_str!("book.typ").into()),
        json: Bytes::new(serde_json::to_vec(book).map_err(json)?),
        families: Bytes::new(serde_json::to_vec(&families).map_err(json)?),
        fonts,
        of: book,
    };
    let told = |errors: typst::ecow::EcoVec<typst::diag::SourceDiagnostic>| {
        let first = errors.first().map(|e| e.message.to_string());
        MakeError(format!("the PDF: {}", first.unwrap_or_default()))
    };
    let pages = typst::compile::<typst_layout::PagedDocument>(&desk)
        .output
        .map_err(told)?;
    let options = PdfOptions {
        ident: Smart::Custom(crate::ident(book)),
        creator: Smart::Custom(Some(CREATOR.into())),
        standards: PdfStandards::new(&[PdfStandard::V_1_7])
            .map_err(|e| MakeError(e.message().to_string()))?,
        ..PdfOptions::default()
    };
    let bytes = typst_pdf::pdf(&pages, &options).map_err(told)?;
    Ok((bytes, gone))
}
