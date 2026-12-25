// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Archives (ZIP): everything unpacked at once, inside limits, or nothing.
//!
//! An archive says of itself how large its pieces are and may lie; here the
//! bytes are counted while they come.

use crate::{count, quoted, Refusal};
use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// What an archive may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Most pieces.
    pub pieces: usize,
    /// Largest piece, unpacked.
    pub piece: u64,
    /// All pieces together, unpacked.
    pub all: u64,
}

/// Enough for a document with many pictures.
pub const USUAL: Limits = Limits {
    pieces: 5_000,
    piece: 128 * 1024 * 1024,
    all: 512 * 1024 * 1024,
};

/// One piece of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Its name, with folders.
    pub name: String,
    /// What is in it.
    pub bytes: Vec<u8>,
}

/// `true` if the bytes begin like an archive.
#[must_use]
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// A name that stays inside the folder it is unpacked to, on every system.
fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('/')
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        && name.split('/').all(|part| part != ".." && part != ".")
}

/// Every piece of an archive, in the order of its list. Folders are left out.
///
/// # Errors
/// A damaged or locked archive, one with names that lead elsewhere or come
/// twice, one that unpacks to more than `limits`.
pub fn unzip(bytes: &[u8], limits: &Limits) -> Result<Vec<Piece>, Refusal> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(Refusal::damaged)?;
    if archive.len() > limits.pieces {
        return Err(Refusal::too_much("pieces in an archive"));
    }
    // the archive's reader keeps one of two pieces with the same name
    if archive.has_duplicate_names() {
        return Err(Refusal::new(
            "two-faced",
            "two pieces of the file have the same name, so that two programs could show two things",
        ));
    }
    let mut names = BTreeSet::new();
    let mut out = Vec::with_capacity(archive.len());
    let mut all = 0u64;
    for at in 0..archive.len() {
        let raw = archive.by_index_raw(at).map_err(Refusal::damaged)?;
        if raw.encrypted() {
            return Err(Refusal::new(
                "locked",
                "the file is locked with a password; save it without one",
            ));
        }
        if !matches!(
            raw.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(Refusal::damaged("packed in a way no office program uses"));
        }
        let name = raw.name().map_err(Refusal::damaged)?.into_owned();
        let folder = raw.is_dir();
        if raw.is_symlink() || !is_plain(name.trim_end_matches('/')) {
            return Err(Refusal::new(
                "odd-name",
                format!(
                    "a piece of the file has a name that leads elsewhere: {}",
                    quoted(&name)
                ),
            ));
        }
        drop(raw);
        if !names.insert(name.to_lowercase()) {
            return Err(Refusal::new(
                "two-faced",
                "two pieces of the file have the same name, so that two programs could show two things",
            ));
        }
        if folder {
            continue;
        }
        let piece = archive.by_index(at).map_err(Refusal::damaged)?;
        let left = limits.piece.min(limits.all.saturating_sub(all));
        let mut unpacked = Vec::new();
        piece
            .take(left.saturating_add(1))
            .read_to_end(&mut unpacked)
            .map_err(Refusal::damaged)?;
        let size = count(unpacked.len());
        if size > left {
            return Err(Refusal::new(
                "bomb",
                "the file unpacks to far more than a file of its kind needs",
            ));
        }
        all = all.saturating_add(size);
        out.push(Piece {
            name,
            bytes: unpacked,
        });
    }
    Ok(out)
}

/// An archive of these pieces, always the same for the same pieces. A piece
/// named `mimetype` stays unpacked, as e-books and OpenDocument ask.
///
/// # Errors
/// More than an archive holds.
pub fn zip(pieces: &[Piece]) -> Result<Vec<u8>, Refusal> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for piece in pieces {
        let how = if piece.name == "mimetype" {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default()
            .compression_method(how)
            .last_modified_time(DateTime::default());
        out.start_file(piece.name.as_str(), options)
            .map_err(Refusal::damaged)?;
        out.write_all(&piece.bytes).map_err(Refusal::damaged)?;
    }
    Ok(out.finish().map_err(Refusal::damaged)?.into_inner())
}
