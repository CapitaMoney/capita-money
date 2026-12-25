// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Sheet music as MusicXML, which every program for notes reads. What may
//! be in it says `capita_safe::music`.

use crate::{many, Good, Kind, Made, Role, Said};
use capita_safe::index;
use capita_safe::music::{clean, unpacked};
use capita_safe::zipped::Piece;

/// Makes sheet music ready.
pub(crate) fn make(bytes: &[u8]) -> Result<Good, Said> {
    let score = clean(bytes)?;
    let mut good = Good::new(Kind::Things);
    good.fact("bars", many(index(score.bars), "bar"));
    if !score.parts.is_empty() {
        good.fact("voices", score.parts.join(", "));
    }
    if !score.left_out.is_empty() {
        good.note(
            "left-out",
            "pictures and links in the sheet music lead elsewhere; they are gone",
        );
    }
    good.note(
        "print",
        "only programs for notes open it; offer a PDF beside it for those who print",
    );
    good.files.push(Made::new(
        Role::Work,
        "musicxml",
        "application/vnd.recordare.musicxml+xml",
        score.bytes,
    ));
    Ok(good)
}

/// The same for the packed form (MXL).
pub(crate) fn packed(pieces: &[Piece]) -> Result<Good, Said> {
    make(unpacked(pieces)?)
}
