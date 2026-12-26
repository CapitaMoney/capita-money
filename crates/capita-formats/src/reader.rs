// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Books and pages for the reader of the app (ADR 0188).
//!
//! The one way in: a stranger's file is asked by the safety check first,
//! here and not by the caller, so nobody can forget it.

use std::panic::{catch_unwind, AssertUnwindSafe};

use capita_safe::gate::{nameless, What};
use capita_safe::Refusal;

use crate::book::{book, Book};
use crate::leaf::{Leaf, Leaves};
use crate::Said;

/// What the reader can show.
pub enum Opened {
    /// An e-book.
    Book(Box<Book>),
    /// A PDF.
    Leaves(Leaves),
}

fn guarded<T>(run: impl FnOnce() -> Result<T, Refusal>) -> Result<T, Said> {
    catch_unwind(AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err(Refusal::damaged("its reader gave up")))
        .map_err(Said::from)
}

/// Opens an e-book or a PDF that passes the safety check.
///
/// # Errors
/// It does not pass, is damaged, or is neither of them.
pub fn open(bytes: &[u8]) -> Result<Opened, Said> {
    guarded(|| match nameless(bytes)?.what {
        What::Epub => Ok(Opened::Book(Box::new(book(bytes)?))),
        What::Pdf => Ok(Opened::Leaves(Leaves::open(bytes)?)),
        _ => Err(Refusal::damaged("neither an e-book nor a PDF")),
    })
}

/// [`Leaves::draw`], and a page that brings its reader to a halt is only a
/// page that cannot be shown.
///
/// # Errors
/// The page cannot be shown.
pub fn draw(leaves: &Leaves, nr: usize, wide: u32) -> Result<Leaf, Said> {
    guarded(|| leaves.draw(nr, wide))
}
