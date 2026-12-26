// SPDX-License-Identifier: AGPL-3.0-only
//! What a player shows beside a finished file (ADR 0183): its title, the
//! chapters of an audiobook, the subtitles of a film. Browsers read none of
//! it: they skip the notes of an MP3, and most skip subtitles inside a film.

use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};

use capita_safe::film::Film;
use capita_safe::gate::{nameless, What};
use capita_safe::mp3;
use capita_safe::subtitles::vtt;
use capita_safe::table::rows;
use capita_safe::{be32, Refusal};
use image::ImageReader;
use serde::Serialize;

use crate::Said;

/// Most chapters shown.
const CHAPTERS: usize = 250;
/// Most letters of a title.
const LETTERS: usize = 250;

/// Dots of a picture at most: as many as our own side reads ([`crate::picture`]).
const DOTS: u64 = 128 * 1024 * 1024;
/// A chapter and when it begins, in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Chapter {
    /// Its title; may be empty.
    pub title: String,
    /// Where it begins.
    pub at: u32,
}

/// The subtitles of a film in one language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Words {
    /// The language, as the film names it.
    pub lang: String,
    /// WebVTT.
    pub vtt: String,
}

/// A file that has passed the safety check, and what a player shows of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Inside {
    /// The ending a file of its kind has.
    pub ending: String,
    /// Hosts its links lead to.
    pub hosts: Vec<String>,
    /// The title in it.
    pub title: Option<String>,
    /// Who made it, as it says.
    pub author: Option<String>,
    /// Chapters, in their order.
    pub chapters: Vec<Chapter>,
    /// Subtitles.
    pub subtitles: Vec<Words>,
}

/// The safety check of a file nobody named ([`nameless`]), then what is in
/// it for a player.
///
/// # Errors
/// Why it does not pass.
pub fn inside(bytes: &[u8]) -> Result<Inside, Said> {
    catch_unwind(AssertUnwindSafe(|| look(bytes)))
        .unwrap_or_else(|_| Err(Refusal::damaged("its reader gave up").into()))
}

fn look(bytes: &[u8]) -> Result<Inside, Said> {
    let seen = nameless(bytes)?;
    let mut out = Inside {
        ending: (*seen.what.endings().first().unwrap_or(&"")).into(),
        hosts: seen.hosts.into_iter().collect(),
        ..Inside::default()
    };
    match seen.what {
        // A small file can say a picture of any size; drawing it could take
        // all memory of a phone.
        What::Jpeg | What::Png | What::Gif | What::Webp => {
            let shape = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
            let shape = shape.ok().and_then(|r| r.into_dimensions().ok());
            let (wide, high) = shape.ok_or_else(|| Refusal::damaged("no size"))?;
            if u64::from(wide).saturating_mul(u64::from(high)) > DOTS {
                return Err(Said::new("too-large", "more dots than a phone can draw"));
            }
        }
        What::Mp3 => notes(bytes, &mut out),
        What::Mp4 => {
            let film = Film::read(bytes)?;
            out.subtitles = film
                .subtitles
                .iter()
                .map(|(lang, cues)| Words {
                    lang: lang.clone(),
                    vtt: String::from_utf8_lossy(&vtt(cues)).into_owned(),
                })
                .collect();
        }
        // A table is letters as well: rows of the same length tell it.
        What::Text if is_table(bytes) => out.ending = "csv".into(),
        _ => {}
    }
    Ok(out)
}

fn is_table(bytes: &[u8]) -> bool {
    let rows = rows(bytes).unwrap_or_default();
    let wide = rows.first().map_or(0, Vec::len);
    // In sentences a blank follows the comma, and a line may end with one.
    let head = rows.first().into_iter().flatten().all(|c| !c.is_empty());
    let cells = rows.iter().flatten().all(|c| !c.starts_with(' '));
    wide > 1 && rows.len() > 1 && head && cells && rows.iter().all(|r| r.len() == wide)
}

/// The frames of a tag of version 2.3: name and content.
fn frames(tag: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = tag;
    core::iter::from_fn(move || {
        let (head, more) = rest.split_at_checked(10)?;
        let size = usize::try_from(be32(head, 4)?).ok()?;
        let (inside, next) = more.split_at_checked(size)?;
        rest = next;
        head.get(..4).map(|name| (name, inside))
    })
}

/// The letters of a frame: Latin, or two bytes each with their order before
/// them.
fn letters(inside: &[u8]) -> Option<String> {
    let (how, text) = inside.split_first()?;
    let all: String = match how {
        0 => text.iter().map(|b| char::from(*b)).collect(),
        1 => {
            let (order, text) = text.split_at_checked(2)?;
            let two = |c: &[u8]| {
                let c = [*c.first()?, *c.get(1)?];
                Some(match order {
                    [0xff, 0xfe] => u16::from_le_bytes(c),
                    _ => u16::from_be_bytes(c),
                })
            };
            let units = text.chunks_exact(2).filter_map(two);
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        }
        _ => return None,
    };
    let shown = all.split('\0').next().unwrap_or_default();
    let shown = shown.chars().filter(|c| !c.is_control()).take(LETTERS);
    let shown: String = shown.collect();
    Some(shown.trim().to_owned()).filter(|s| !s.is_empty())
}

fn title(tag: &[u8]) -> Option<String> {
    frames(tag)
        .find(|(name, _)| *name == b"TIT2")
        .and_then(|(_, inside)| letters(inside))
}

/// The title and the chapters in front of an MP3.
fn notes(bytes: &[u8], out: &mut Inside) {
    let tag = bytes.get(10..mp3::tag(bytes)).unwrap_or_default();
    out.title = title(tag);
    let author = frames(tag).find(|(name, _)| *name == b"TPE1");
    out.author = author.and_then(|(_, inside)| letters(inside));
    let chapter = |inside: &[u8]| {
        // its name, a zero, four times, then frames of its own
        let end = inside.iter().position(|b| *b == 0)?.checked_add(1)?;
        let times = inside.get(end..)?;
        Some(Chapter {
            at: be32(times, 0)?,
            title: title(times.get(16..)?).unwrap_or_default(),
        })
    };
    out.chapters = frames(tag)
        .filter(|(name, _)| *name == b"CHAP")
        .filter_map(|(_, inside)| chapter(inside))
        .take(CHAPTERS)
        .collect();
    out.chapters.sort_by_key(|c| c.at);
}
