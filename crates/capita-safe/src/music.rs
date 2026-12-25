// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Sheet music (MusicXML): notes, words, layout. Links, pictures from
//! elsewhere and notes of the program that wrote it go.

use crate::xml::{rewrite, text, walk, without_types, Fate, Part};
use crate::zipped::Piece;
use crate::{quoted, Refusal};
use std::collections::BTreeSet;

/// Elements that lead elsewhere or say something about the writer.
const GONE: &[&str] = &[
    "link",
    "bookmark",
    "image",
    "credit-image",
    "opus",
    "miscellaneous",
    "software",
    "encoding-date",
    "encoder",
    "encoding-description",
];

/// Sheet music written anew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Score {
    /// The music.
    pub bytes: Vec<u8>,
    /// Names of elements that are gone and may be missed.
    pub left_out: BTreeSet<String>,
    /// Names of the voices or instruments.
    pub parts: Vec<String>,
    /// Bars of the first voice.
    pub bars: u64,
    /// Notes and rests in all.
    pub notes: u64,
}

/// Writes sheet music anew.
///
/// # Errors
/// No MusicXML, or none with notes in it.
pub fn clean(bytes: &[u8]) -> Result<Score, Refusal> {
    let whole = without_types(text(bytes)?)?;
    let mut out = Score {
        bytes: Vec::new(),
        left_out: BTreeSet::new(),
        parts: Vec::new(),
        bars: 0,
        notes: 0,
    };
    let mut root = true;
    out.bytes = rewrite(whole.as_bytes(), &mut |tag| {
        if std::mem::take(&mut root)
            && !matches!(tag.name.as_str(), "score-partwise" | "score-timewise")
        {
            return Err(Refusal::damaged("no sheet music in it"));
        }
        if tag.name.contains(':') {
            return Ok(Fate::Drop);
        }
        if GONE.contains(&tag.name.as_str()) {
            if matches!(tag.name.as_str(), "image" | "credit-image" | "link") {
                out.left_out.insert(tag.name.clone());
            }
            return Ok(Fate::Drop);
        }
        tag.attributes.retain(|(n, _)| {
            !n.contains(':') && n != "xmlns" || n == "xml:lang" || n == "xml:space"
        });
        if tag.name == "note" {
            out.notes = out.notes.saturating_add(1);
        }
        Ok(Fate::Keep)
    })?;
    if out.notes == 0 {
        return Err(Refusal::new("no-notes", "there are no notes in it"));
    }
    describe(&mut out)?;
    Ok(out)
}

/// Looks at finished sheet music: it is, sign for sign, what [`clean`]
/// writes.
///
/// # Errors
/// Something in it would have to go.
pub fn check(bytes: &[u8]) -> Result<(), Refusal> {
    let found = clean(bytes)?;
    if found.bytes == bytes {
        return Ok(());
    }
    Err(Refusal::new(
        "music",
        if found.left_out.is_empty() {
            "the sheet music is not written the way finished files are; make it ready first"
        } else {
            "the sheet music holds links or pictures from elsewhere"
        },
    ))
}

fn describe(score: &mut Score) -> Result<(), Refusal> {
    let mut path: Vec<String> = Vec::new();
    let mut first: Option<bool> = None;
    let (parts, bars) = (&mut score.parts, &mut score.bars);
    walk(&score.bytes, &mut |part| {
        match part {
            Part::Open(tag) => {
                let above = path.last().map(String::as_str);
                match tag.name.as_str() {
                    // bar by bar inside a voice, or voices inside a bar
                    "part" if above == Some("score-partwise") => first = Some(first.is_none()),
                    "measure" if above == Some("part") && first == Some(true) => {
                        *bars = bars.saturating_add(1);
                    }
                    "measure" if above == Some("score-timewise") => {
                        *bars = bars.saturating_add(1);
                    }
                    "part-name" if parts.len() < 100 => parts.push(String::new()),
                    _ => {}
                }
                path.push(tag.name.clone());
            }
            Part::Text(t) if path.last().is_some_and(|n| n == "part-name") => {
                if let Some(p) = parts.last_mut() {
                    p.push_str(&quoted(t));
                }
            }
            Part::Text(_) => {}
            Part::Close => {
                path.pop();
            }
        }
        Ok(())
    })?;
    parts.retain(|p| !p.trim().is_empty());
    Ok(())
}

/// The music inside a packed file (MXL): the first one its list names.
///
/// # Errors
/// No list, or one that names nothing.
pub fn unpacked(pieces: &[Piece]) -> Result<&[u8], Refusal> {
    let mut name = None;
    if let Some(list) = pieces.iter().find(|p| p.name == "META-INF/container.xml") {
        walk(&list.bytes, &mut |part| {
            if let Part::Open(tag) = part {
                if tag.local() == "rootfile" && name.is_none() {
                    name = tag.only("full-path")?.map(str::to_owned);
                }
            }
            Ok(())
        })?;
    }
    pieces
        .iter()
        .find(|p| match &name {
            Some(n) => p.name == *n,
            None => p.name.to_lowercase().ends_with(".musicxml"),
        })
        .map(|p| p.bytes.as_slice())
        .ok_or_else(|| Refusal::damaged("no sheet music in it"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const SONG: &str = "<!DOCTYPE score-partwise PUBLIC '-//Recordare//DTD MusicXML 4.0 Partwise//EN' 'http://www.musicxml.org/dtds/partwise.dtd'><score-partwise version='4.0' xmlns:xlink='x'><identification><encoding><software>Program of Anna</software><supports element='print' type='yes'/></encoding></identification><credit><credit-image source='http://x/a.png' type='image/png'/></credit><part-list><score-part id='P1'><part-name>Voice</part-name></score-part></part-list><part id='P1'><measure number='1'><note><rest/><duration>4</duration></note></measure><measure number='2'><note/></measure></part></score-partwise>";

    #[test]
    fn notes_stay_links_go() {
        let s = clean(SONG.as_bytes()).unwrap();
        let text = String::from_utf8(s.bytes.clone()).unwrap();
        assert!(!text.contains("Anna") && !text.contains("http") && text.contains("supports"));
        assert_eq!((s.bars, s.notes, s.parts), (2, 2, vec!["Voice".to_owned()]));
        assert!(s.left_out.contains("credit-image"));
        check(&s.bytes).unwrap();
        assert!(check(SONG.as_bytes()).is_err());
    }

    #[test]
    fn what_is_none_is_refused() {
        let own = SONG.replace("partwise.dtd'>", "partwise.dtd' [<!ENTITY a 'b'>]>");
        assert_eq!(clean(own.as_bytes()).unwrap_err().code, "types");
        assert_eq!(clean(b"<score-partwise/>").unwrap_err().code, "no-notes");
        assert_eq!(clean(b"<html/>").unwrap_err().code, "damaged");
    }
}
