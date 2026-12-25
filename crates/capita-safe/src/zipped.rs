// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Archives (ZIP): everything unpacked at once, inside limits, or nothing.
//!
//! An archive says of itself how large its pieces are and may lie; here the
//! bytes are counted while they come.

use crate::{count, le16, le32, quoted, Refusal};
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

/// `true` if unpacking ends with the last byte: behind the end something
/// could lie that nobody unpacks.
fn is_whole(packed: &[u8]) -> bool {
    let mut unpack = flate2::Decompress::new(false);
    let mut out = vec![0; 64 * 1024];
    loop {
        let (read, made) = (unpack.total_in(), unpack.total_out());
        let left = packed.get(crate::index(read)..).unwrap_or_default();
        match unpack.decompress(left, &mut out, flate2::FlushDecompress::None) {
            Ok(flate2::Status::StreamEnd) => return unpack.total_in() == count(packed.len()),
            Ok(_) if (unpack.total_in(), unpack.total_out()) != (read, made) => {}
            _ => return false,
        }
    }
}

/// Looks at the seams of an archive: it begins with its first piece, each
/// piece follows the one before, the list stands at the end and says of
/// each piece what the piece says of itself. Between them could lie a
/// second file that only another program sees.
///
/// # Errors
/// A gap, something before or behind, notes, two names for one piece.
pub fn seamless(bytes: &[u8]) -> Result<(), Refusal> {
    let two = || {
        Refusal::new(
            "two-faced",
            "the file is two files at once: something lies between the pieces of the archive",
        )
    };
    let broken = || Refusal::damaged("the list of the archive");
    let long = |at: usize| {
        le32(bytes, at)
            .map(|n| crate::index(n.into()))
            .ok_or_else(broken)
    };
    let short = |at: usize| le16(bytes, at).map(usize::from).ok_or_else(broken);
    let plus = |sum: &[usize]| sum.iter().fold(0usize, |a, b| a.saturating_add(*b));

    // the last list that ends where the file ends
    let end = bytes
        .get(bytes.len().saturating_sub(65_557)..)
        .unwrap_or_default()
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .map(|at| plus(&[at, bytes.len().saturating_sub(65_557)]))
        .ok_or_else(broken)?;
    let (pieces_said, size, mut at) = (
        short(plus(&[end, 10]))?,
        long(plus(&[end, 12]))?,
        long(plus(&[end, 16]))?,
    );
    if short(plus(&[end, 20]))? != 0 || plus(&[end, 22]) != bytes.len() || plus(&[at, size]) != end
    {
        return Err(two());
    }
    let list = at;
    let mut pieces = Vec::with_capacity(pieces_said);
    for _ in 0..pieces_said {
        if bytes.get(at..plus(&[at, 4])) != Some(b"PK\x01\x02") {
            return Err(broken());
        }
        let (name, extra, note) = (
            short(plus(&[at, 28]))?,
            short(plus(&[at, 30]))?,
            short(plus(&[at, 32]))?,
        );
        let from = plus(&[at, 46]);
        pieces.push((
            long(plus(&[at, 42]))?,
            long(plus(&[at, 20]))?,
            bytes.get(from..plus(&[from, name])).ok_or_else(broken)?,
            // how it is packed, its day, its sum, its sizes
            bytes
                .get(plus(&[at, 8])..plus(&[at, 28]))
                .ok_or_else(broken)?,
        ));
        // words beside a piece: another program finds a second name, a
        // second file or a second list in them
        if extra != 0 || note != 0 {
            return Err(two());
        }
        at = plus(&[from, name]);
    }
    if at != end {
        return Err(two());
    }
    pieces.sort_unstable_by_key(|p| p.0);
    let mut next = 0;
    for (from, packed, name, facts) in pieces {
        if from != next || bytes.get(from..plus(&[from, 4])) != Some(b"PK\x03\x04") {
            return Err(two());
        }
        let (own, extra) = (short(plus(&[from, 26]))?, short(plus(&[from, 28]))?);
        let begins = plus(&[from, 30]);
        if bytes.get(begins..plus(&[begins, own])) != Some(name) {
            return Err(two());
        }
        // a program that reads from the front believes the piece, one that
        // reads from the end the list; and nothing comes behind a piece
        let own_facts = bytes.get(plus(&[from, 6])..plus(&[from, 26]));
        if own_facts != Some(facts) || short(plus(&[from, 6]))? & 8 != 0 {
            return Err(two());
        }
        let inside = plus(&[begins, own]);
        next = plus(&[inside, packed]);
        let how = short(plus(&[from, 8]))?;
        let piece = bytes.get(inside..next).ok_or_else(broken)?;
        if extra != 0 || (how == 8 && !is_whole(piece)) {
            return Err(two());
        }
    }
    if next != list {
        return Err(two());
    }
    Ok(())
}
