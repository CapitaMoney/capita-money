// SPDX-License-Identifier: AGPL-3.0-only
//! The whole question about a file: is it what its name says, and can it do
//! harm? For the seller's device before a work is offered, for the
//! copyright check, for hosts (free tastes), and for the buyer's device
//! before anything is opened (`docs/adr/0161-safety-of-files.md`).
//!
//! A file passes only if a reader here understands it from its first byte
//! to its last. A file nobody here knows does not pass: a new kind needs a
//! reader first.

use crate::forbidden::{hash, Forbidden, Hash};
use crate::zipped::{self, Piece};
use crate::{
    be16, be32, epub, film, index, le32, mp3, music, office, pdf, quoted, subtitles, svg, table,
    Refusal,
};
use std::collections::BTreeSet;

/// What a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Sound.
    Mp3,
    /// Sound in the boxes of an MP4.
    M4a,
    /// Sound without loss.
    Flac,
    /// Sound, unpacked.
    Wav,
    /// A film.
    Mp4,
    /// A photo.
    Jpeg,
    /// A picture.
    Png,
    /// A picture.
    Gif,
    /// A picture.
    Webp,
    /// Pages to print or read.
    Pdf,
    /// An e-book.
    Epub,
    /// A letter or a table.
    Office(office::Kind),
    /// Sheet music.
    MusicXml,
    /// Sheet music, packed.
    Mxl,
    /// A drawing.
    Svg,
    /// A model for a printer.
    Stl,
    /// The same.
    ThreeMf,
    /// A table of plain text.
    Csv,
    /// Subtitles.
    Subtitles,
    /// Plain text.
    Text,
}

impl What {
    /// Endings a file of this kind may have.
    #[must_use]
    pub const fn endings(self) -> &'static [&'static str] {
        match self {
            Self::Mp3 => &["mp3"],
            Self::M4a => &["m4a", "m4b"],
            Self::Flac => &["flac"],
            Self::Wav => &["wav"],
            Self::Mp4 => &["mp4", "m4v", "mov"],
            Self::Jpeg => &["jpg", "jpeg"],
            Self::Png => &["png"],
            Self::Gif => &["gif"],
            Self::Webp => &["webp"],
            Self::Pdf => &["pdf"],
            Self::Epub => &["epub"],
            Self::Office(office::Kind::Docx) => &["docx"],
            Self::Office(office::Kind::Dotx) => &["dotx"],
            Self::Office(office::Kind::Xlsx) => &["xlsx"],
            Self::Office(office::Kind::Xltx) => &["xltx"],
            Self::Office(office::Kind::Odt) => &["odt"],
            Self::Office(office::Kind::Ott) => &["ott"],
            Self::Office(office::Kind::Ods) => &["ods"],
            Self::Office(office::Kind::Ots) => &["ots"],
            Self::MusicXml => &["musicxml", "xml"],
            Self::Mxl => &["mxl"],
            Self::Svg => &["svg"],
            Self::Stl => &["stl"],
            Self::ThreeMf => &["3mf"],
            Self::Csv => &["csv"],
            Self::Subtitles => &["vtt", "srt"],
            Self::Text => &["txt", "md"],
        }
    }
}

/// What was found in a good file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// What it is.
    pub what: What,
    /// Hosts its links lead to, for the buyer to see before a click.
    pub hosts: BTreeSet<String>,
    /// The file, and the pictures, sounds and films packed in it.
    pub hashes: Vec<Hash>,
}

/// The small letters behind the last dot of a name.
#[must_use]
pub fn ending(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// Looks at a file, and asks whether it is on the list of forbidden ones.
///
/// # Errors
/// Why it does not pass.
pub fn pass(name: &str, bytes: &[u8], list: &dyn Forbidden) -> Result<Seen, Refusal> {
    let forbidden = || Refusal::new("forbidden", "this file must not be passed on");
    // first: whatever else is wrong with it does not matter then
    if list.holds(&hash(bytes)) {
        return Err(forbidden());
    }
    let seen = look(name, bytes)?;
    if seen.hashes.iter().any(|h| list.holds(h)) {
        return Err(forbidden());
    }
    Ok(seen)
}

/// Looks at a file: what it is, and that it is nothing else.
///
/// # Errors
/// Why it does not pass.
pub fn look(name: &str, bytes: &[u8]) -> Result<Seen, Refusal> {
    let mut seen = Seen {
        what: What::Text,
        hosts: BTreeSet::new(),
        hashes: vec![hash(bytes)],
    };
    let named = ending(name);
    seen.what = what(&named, bytes, &mut seen)?;
    if !seen.what.endings().contains(&named.as_str()) {
        return Err(Refusal::new(
            "other-kind",
            format!(
                "the name says {}, but it is a file of another kind ({})",
                quoted(&named),
                seen.what.endings().first().unwrap_or(&"unknown")
            ),
        ));
    }
    Ok(seen)
}

/// Looks at a file whose name nobody tells. Letters could be several kinds:
/// the most telling one that fits counts.
///
/// # Errors
/// Why it does not pass.
pub fn nameless(bytes: &[u8]) -> Result<Seen, Refusal> {
    let start = bytes.get(..bytes.len().min(4_096)).unwrap_or_default();
    let has = |mark: &[u8]| start.windows(mark.len()).any(|w| w == mark);
    // what would be a drawing or music for its reader is judged as one
    let page = start.trim_ascii_start().starts_with(b"<");
    let named = if has(b"<svg") || has(b":svg") {
        "svg"
    } else if has(b"<score-") {
        "musicxml"
    } else if bytes.starts_with(b"solid") {
        "stl"
    } else if has(b"-->") && !has(b"<") {
        "vtt"
    } else if page {
        // a page of the web, or a drawing behind a long remark
        return Err(unknown("html"));
    } else {
        "txt"
    };
    let mut seen = Seen {
        what: What::Text,
        hosts: BTreeSet::new(),
        hashes: vec![hash(bytes)],
    };
    seen.what = match what(named, bytes, &mut seen) {
        // a story may begin with „solid"
        Err(_) if matches!(named, "stl" | "vtt") => words("txt", bytes, &mut seen)?,
        other => other?,
    };
    Ok(seen)
}

fn two_faced(what: &str) -> Refusal {
    Refusal::new(
        "two-faced",
        format!("the file is two files at once: {what}"),
    )
}

fn stowaway() -> Refusal {
    Refusal::new(
        "stowaway",
        "something else is hidden behind the end of the file; save it anew",
    )
}

/// An archive is found from its end, a PDF within the first thousand bytes:
/// so one file can be a picture for one program and something else for
/// another.
fn one_face(bytes: &[u8]) -> Result<(), Refusal> {
    let start = bytes.get(..bytes.len().min(1_024)).unwrap_or_default();
    no_pdf(start)?;
    let from = bytes.len().saturating_sub(65_557);
    // the same in its larger form
    let larger = bytes.len().saturating_sub(42).saturating_sub(65_557);
    let larger = bytes.get(larger..).unwrap_or_default();
    if larger.windows(4).any(|w| w == b"PK\x06\x07") {
        return Err(two_faced("an archive lies behind it"));
    }
    let tail = bytes.get(from..).unwrap_or_default();
    let list = tail
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"PK\x05\x06");
    for (at, _) in list {
        let end = from.saturating_add(at);
        // the list of an archive stands right before its end
        let long = le32(bytes, end.saturating_add(12)).map_or(0, |n| index(n.into()));
        let begins = end.checked_sub(long).and_then(|b| bytes.get(b..));
        if long == 0 || begins.is_some_and(|b| b.starts_with(b"PK\x01\x02")) {
            return Err(two_faced("an archive lies behind it"));
        }
    }
    Ok(())
}

/// A PDF may begin somewhere in the first thousand bytes.
fn no_pdf(start: &[u8]) -> Result<(), Refusal> {
    let start = start.get(..start.len().min(1_024)).unwrap_or_default();
    if start.windows(5).skip(1).any(|w| w == b"%PDF-") {
        return Err(two_faced("a PDF begins inside it"));
    }
    Ok(())
}

fn what(named: &str, bytes: &[u8], seen: &mut Seen) -> Result<What, Refusal> {
    if bytes.iter().take(4_096).all(u8::is_ascii_whitespace) {
        return Err(Refusal::new("empty", "it is empty"));
    }
    if let Some(no) = unwanted(bytes) {
        return Err(no);
    }
    if zipped::is_zip(bytes) {
        return archive(bytes, seen);
    }
    one_face(bytes)?;
    if bytes.get(4..8) == Some(b"ftyp") {
        let film = film::Film::read(bytes)?;
        // sign for sign what is written here: nothing beside the film
        if film.write()? != bytes {
            return Err(Refusal::new(
                "film",
                "more lies in it than a film, or it is not written the way finished ones are; make it ready first",
            ));
        }
        return Ok(if film.has_pictures() {
            What::Mp4
        } else {
            What::M4a
        });
    }
    if bytes.starts_with(b"%PDF-") {
        let pdf = pdf::check(bytes)?;
        seen.hosts = pdf.hosts;
        seen.hashes.extend(pdf.hashes);
        return Ok(What::Pdf);
    }
    if bytes.starts_with(b"\xff\xd8") || bytes.starts_with(b"\x89PNG") || bytes.starts_with(b"GIF8")
    {
        return picture(bytes);
    }
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(8..12) {
            Some(b"WEBP") => picture(bytes),
            Some(b"WAVE") => riff(bytes, b"data").map(|()| What::Wav),
            _ => Err(unknown(named)),
        };
    }
    if bytes.starts_with(b"fLaC") {
        return flac(bytes).map(|()| What::Flac);
    }
    let printed = le32(bytes, 80).map_or(0, |n| index(n.into()));
    let solid = printed.checked_mul(50).and_then(|n| n.checked_add(84));
    if printed > 0 && solid == Some(bytes.len()) {
        return Ok(What::Stl);
    }
    if bytes.starts_with(b"ID3") || mp3::Head::read(bytes).is_some() {
        return sound(bytes).map(|()| What::Mp3);
    }
    words(named, bytes, seen)
}

fn unknown(named: &str) -> Refusal {
    Refusal::new(
        "unknown",
        format!("no reader for this kind of file ({})", quoted(named)),
    )
}

/// Files made of letters. Here the name says how a program will read them,
/// and the reader for it has to agree.
fn words(named: &str, bytes: &[u8], seen: &mut Seen) -> Result<What, Refusal> {
    match named {
        "svg" => svg::check(bytes, &mut |p| {
            seen.hashes.push(hash(p));
            picture(p).map(|_| ())
        })
        .map(|()| What::Svg),
        "musicxml" | "xml" => music::check(bytes).map(|()| What::MusicXml),
        "csv" => table::rows(bytes).map(|_| What::Csv),
        "vtt" | "srt" => subtitles::read(bytes).map(|_| What::Subtitles),
        "stl" => stl(bytes).map(|()| What::Stl),
        "txt" | "md" => {
            let text = table::letters(bytes)?;
            let sign = text
                .chars()
                .find(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}'));
            if sign.is_some() {
                return Err(Refusal::damaged("signs in it are no letters"));
            }
            Ok(What::Text)
        }
        _ => Err(unknown(named)),
    }
}

/// A model written as words: only the words a model has.
fn stl(bytes: &[u8]) -> Result<(), Refusal> {
    let text = std::str::from_utf8(bytes).map_err(Refusal::damaged)?;
    let known = [
        "solid", "facet", "outer", "vertex", "endloop", "endfacet", "endsolid",
    ];
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let good = lines.clone().next().is_some_and(|l| l.starts_with("solid"))
        && lines.all(|l| {
            let first = l.split_whitespace().next().unwrap_or_default();
            known.iter().any(|k| first.eq_ignore_ascii_case(k))
        });
    if good {
        Ok(())
    } else {
        Err(Refusal::damaged("it is no model"))
    }
}

fn sound(bytes: &[u8]) -> Result<(), Refusal> {
    if !mp3::is_plain_tag(bytes) {
        return Err(two_faced(
            "pictures or files lie in its title; make it ready first",
        ));
    }
    let found = mp3::frames(bytes);
    if found.frames.is_empty() {
        return Err(Refusal::damaged("no sound in it"));
    }
    // old programs leave a few odd bytes
    if found.strange > 4_096 {
        return Err(stowaway());
    }
    Ok(())
}

/// Boxes of a RIFF file fill it, and one of them is what it is for.
fn riff(bytes: &[u8], wanted: &[u8; 4]) -> Result<(), Refusal> {
    let said = le32(bytes, 4).map_or(0, |n| index(n.into()));
    let end = said.saturating_add(8);
    // some programs fill up to an even length, some do not
    if bytes.len() > end.saturating_add(1) {
        return Err(stowaway());
    }
    let mut at = 12usize;
    let mut found = false;
    while let Some(name) = bytes.get(at..at.saturating_add(4)) {
        let size = le32(bytes, at.saturating_add(4)).map_or(0, |n| index(n.into()));
        found |= name == wanted;
        at = at
            .saturating_add(8)
            .saturating_add(size)
            .saturating_add(size & 1);
    }
    if !found || at > bytes.len().saturating_add(1) {
        return Err(Refusal::damaged("it ends in the middle"));
    }
    Ok(())
}

fn flac(bytes: &[u8]) -> Result<(), Refusal> {
    let mut at = 4usize;
    loop {
        let head = be32(bytes, at).ok_or_else(|| Refusal::damaged("it ends in the middle"))?;
        // 2: what some program keeps for itself, 6: a picture
        if matches!((head >> 24) & 0x7f, 2 | 6..) {
            return Err(two_faced(
                "pictures or files lie in its title; make it ready first",
            ));
        }
        at = at
            .saturating_add(4)
            .saturating_add(index((head & 0xff_ffff).into()));
        if head & 0x8000_0000 != 0 {
            break;
        }
    }
    // the first piece of sound
    match be16(bytes, at) {
        Some(sync) if sync & 0xfffe == 0xfff8 => Ok(()),
        _ => Err(Refusal::damaged("no sound in it")),
    }
}

/// Looks at a picture from its first byte to its last. The dots are left
/// to the program that shows it.
///
/// # Errors
/// Damaged, or more than a picture.
pub fn picture(bytes: &[u8]) -> Result<What, Refusal> {
    one_face(bytes)?;
    if bytes.starts_with(b"\xff\xd8") {
        return jpeg(bytes).map(|()| What::Jpeg);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(bytes).map(|()| What::Png);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return gif(bytes).map(|()| What::Gif);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let wanted: &[u8; 4] = match bytes.get(12..16) {
            Some(b"VP8L") => b"VP8L",
            Some(b"VP8X") => b"VP8X",
            _ => b"VP8 ",
        };
        return riff(bytes, wanted).map(|()| What::Webp);
    }
    Err(Refusal::damaged("it is no picture"))
}

fn cut_off() -> Refusal {
    Refusal::damaged("the picture ends in the middle")
}

fn jpeg(bytes: &[u8]) -> Result<(), Refusal> {
    let mut at = 2usize;
    let mut drawn = false;
    loop {
        // any number of 0xff before a mark
        while bytes.get(at) == Some(&0xff) && bytes.get(at.saturating_add(1)) == Some(&0xff) {
            at = at.saturating_add(1);
        }
        let mark = bytes.get(at..at.saturating_add(2)).ok_or_else(cut_off)?;
        let &[0xff, mark] = mark else {
            return Err(Refusal::damaged("odd bytes in the picture"));
        };
        at = at.saturating_add(2);
        match mark {
            0xd9 if drawn => break,
            0xd0..=0xd7 | 0x01 => continue,
            0xc0..=0xcf | 0xda..=0xdf | 0xe0..=0xef | 0xfe => {}
            _ => return Err(Refusal::damaged("odd bytes in the picture")),
        }
        let long = be16(bytes, at).filter(|n| *n >= 2).ok_or_else(cut_off)?;
        at = at.saturating_add(long.into());
        if mark == 0xda {
            drawn = true;
            // the dots: up to the next mark that is no filling
            let rest = bytes.get(at..).unwrap_or_default();
            let end = rest
                .windows(2)
                .position(|w| matches!(w, [0xff, m] if !matches!(m, 0 | 0xff | 0xd0..=0xd7)));
            at = at.saturating_add(end.ok_or_else(cut_off)?);
        }
    }
    // a few empty bytes are the habit of some cameras
    let rest = bytes.get(at..).unwrap_or_default();
    if rest.iter().any(|b| *b != 0) || rest.len() > 4_096 {
        return Err(stowaway());
    }
    Ok(())
}

fn png(bytes: &[u8]) -> Result<(), Refusal> {
    let mut at = 8usize;
    loop {
        let size = be32(bytes, at)
            .map(|n| index(n.into()))
            .ok_or_else(cut_off)?;
        let name = bytes
            .get(at.saturating_add(4)..at.saturating_add(8))
            .ok_or_else(cut_off)?;
        if !name.iter().all(u8::is_ascii_alphabetic) {
            return Err(Refusal::damaged("odd bytes in the picture"));
        }
        at = at.saturating_add(12).saturating_add(size);
        if at > bytes.len() {
            return Err(cut_off());
        }
        if name == b"IEND" {
            return if at == bytes.len() {
                Ok(())
            } else {
                Err(stowaway())
            };
        }
    }
}

fn gif(bytes: &[u8]) -> Result<(), Refusal> {
    let table = |flags: u8| {
        if flags & 0x80 == 0 {
            0
        } else {
            6usize << (flags & 7)
        }
    };
    let get = |at: usize| bytes.get(at).copied().ok_or_else(cut_off);
    let mut at = 13usize.saturating_add(table(get(10)?));
    loop {
        match get(at)? {
            0x3b => {
                at = at.saturating_add(1);
                break;
            }
            0x21 => at = at.saturating_add(2),
            0x2c => {
                at = at
                    .saturating_add(11)
                    .saturating_add(table(get(at.saturating_add(9))?));
            }
            _ => return Err(Refusal::damaged("odd bytes in the picture")),
        }
        loop {
            let size = usize::from(get(at)?);
            at = at.saturating_add(1).saturating_add(size);
            if size == 0 {
                break;
            }
        }
    }
    if at < bytes.len() {
        return Err(stowaway());
    }
    Ok(())
}

fn archive(bytes: &[u8], seen: &mut Seen) -> Result<What, Refusal> {
    no_pdf(bytes)?;
    zipped::seamless(bytes)?;
    let pieces = zipped::unzip(bytes, &zipped::USUAL)?;
    // whatever a piece is called
    seen.hashes.extend(pieces.iter().map(|p| hash(&p.bytes)));
    let has = |name: &str| pieces.iter().any(|p| p.name == name);
    if epub::is_epub(&pieces) {
        let book = epub::check(&pieces)?;
        seen.hosts = book.hosts;
        seen.hashes.extend(book.hashes);
        return Ok(What::Epub);
    }
    if let Some(kind) = office::kind(&pieces)? {
        let paper = office::check(&pieces)?;
        seen.hosts = paper.hosts;
        seen.hashes.extend(paper.hashes);
        return Ok(What::Office(kind));
    }
    if pieces.iter().any(|p| p.name.ends_with(".model")) {
        return model(&pieces).map(|()| What::ThreeMf);
    }
    if has("META-INF/container.xml") {
        if pieces.len() > 200 {
            return Err(Refusal::too_much("pieces in sheet music"));
        }
        music::check(music::unpacked(&pieces)?)?;
        for p in &pieces {
            match ending(&p.name).as_str() {
                "xml" | "musicxml" if p.name.starts_with("META-INF/") => {
                    crate::xml::walk(&p.bytes, &mut |_| Ok(()))?;
                }
                "xml" | "musicxml" => music::check(&p.bytes)?,
                "png" | "jpg" | "jpeg" => {
                    picture(&p.bytes)?;
                }
                _ if p.name == "mimetype" => {}
                _ => return Err(strange(&p.name)),
            }
        }
        return Ok(What::Mxl);
    }
    Err(Refusal::new(
        "archive",
        "a packed archive; unpack it and offer the files, several of them as a package",
    ))
}

fn strange(name: &str) -> Refusal {
    Refusal::new(
        "unknown-part",
        format!(
            "the file holds something that has no place in it: {}",
            quoted(name)
        ),
    )
}

/// A model for a printer (3MF): shapes, colours, pictures of them. Not the
/// steps for one certain printer.
fn model(pieces: &[Piece]) -> Result<(), Refusal> {
    for p in pieces {
        match ending(&p.name).as_str() {
            "model" | "rels" | "xml" => {
                crate::xml::walk(&p.bytes, &mut |part| {
                    let crate::xml::Part::Open(tag) = part else {
                        return Ok(());
                    };
                    let leaves = tag.only("TargetMode")?.is_some_and(|m| m != "Internal");
                    let mut to = tag.plain().filter(|(k, _)| matches!(*k, "Target" | "path"));
                    match to.find(|(_, to)| leaves || !crate::is_inside(to)) {
                        Some((_, to)) => Err(Refusal::new(
                            "outside",
                            format!("the model loads something from outside: {}", quoted(to)),
                        )),
                        None => Ok(()),
                    }
                })?;
            }
            "png" | "jpg" | "jpeg" => {
                picture(&p.bytes)?;
            }
            "gcode" | "md5" => {
                return Err(Refusal::new(
                    "printer-code",
                    "steps for one certain printer (G-code) are in it; they can harm another one",
                ))
            }
            _ => return Err(strange(&p.name)),
        }
    }
    Ok(())
}

/// Kinds of files that are not taken, by their first bytes.
#[must_use]
pub fn unwanted(bytes: &[u8]) -> Option<Refusal> {
    let at =
        |from: usize, mark: &[u8]| bytes.get(from..from.saturating_add(mark.len())) == Some(mark);
    let no = |code: &'static str, words: &'static str| Some(Refusal::new(code, words));
    if at(0, b"MZ")
        || at(0, b"\x7fELF")
        || at(0, b"#!")
        || at(0, b"\xca\xfe\xba\xbe")
        || at(0, b"\xcf\xfa\xed\xfe")
        || at(0, b"\xce\xfa\xed\xfe")
        || at(0, b"dex\n")
        || at(0, b"\0asm")
    {
        return no("program", "it is a program; the market takes no programs");
    }
    if at(0, &[0xd0, 0xcf, 0x11, 0xe0]) {
        return no(
            "old-office",
            "an old or locked Office file; save it as DOCX, XLSX, ODT or ODS",
        );
    }
    if at(0, b"{\\rtf") {
        return no("rtf", "RTF; save it as DOCX or ODT");
    }
    if at(0, b"BM") && bytes.len() > 100 || at(0, b"II*\0") || at(0, b"MM\0*") || at(0, b"8BPS") {
        return no(
            "other-picture",
            "a picture for further work (TIFF, BMP, PSD, raw); save it as JPG or PNG",
        );
    }
    // photos of newer phones lie in the same boxes as films
    let phone = [
        &b"heic"[..],
        b"heix",
        b"hevc",
        b"heim",
        b"mif1",
        b"msf1",
        b"avif",
        b"avis",
    ];
    if at(4, b"ftyp") && phone.iter().any(|brand| at(8, brand)) {
        return no(
            "other-picture",
            "a photo as HEIC or AVIF, which many computers and old phones cannot show; save or share it as JPG",
        );
    }
    if at(0, &[0x1a, 0x45, 0xdf, 0xa3])
        || (at(0, b"RIFF") && at(8, b"AVI "))
        || at(0, b"FLV")
        || at(0, &[0x30, 0x26, 0xb2, 0x75])
    {
        return no(
            "other-film",
            "a film as MKV, WebM, AVI or WMV; save it as MP4 (H.264 with AAC sound)",
        );
    }
    if at(0, b"Rar!") || at(0, b"7z\xbc\xaf") || at(0, &[0x1f, 0x8b]) || at(0, b"BZh") {
        return no(
            "archive",
            "a packed archive; unpack it and offer the files, several of them as a package",
        );
    }
    if at(0, b"SQLite format 3") {
        return no("database", "a database; save flash cards as CSV");
    }
    None
}
