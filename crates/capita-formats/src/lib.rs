// Capita Money – capita-formats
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

//! # capita-formats
//!
//! Goods of all kinds made ready for the market
//! (`docs/adr/0160-formats-of-goods.md`). Writing has a crate of its own
//! (`capita-books`).
//!
//! | kind | comes as | goes out as |
//! |---|---|---|
//! | [`sound`] | MP3 · WAV, FLAC, AIFF, OGG | MP3 with title and chapters, a taste, the original of WAV and FLAC |
//! | [`picture`] | JPEG, PNG, WebP | JPEG or PNG in several sizes, a small preview |
//! | [`sheet`] | PDF | PDF in true size on A4 and Letter, with a line to measure |
//! | [`music`] | MusicXML, MXL | MusicXML |
//! | [`solid`] | STL, 3MF | STL, 3MF |
//! | [`drawing`] | SVG | SVG |
//! | [`office`] | DOCX, XLSX, ODT, ODS and their templates | the same |
//! | [`table`] | CSV | CSV |
//! | [`film`] | MP4, MOV, M4A | MP4 with subtitles, M4A |
//!
//! Everything is written anew from what was understood of the file. So what
//! nobody asked for does not come along: where a photo was taken, who sat
//! at the computer, a program hidden behind a picture. What cannot be
//! written anew is refused with a reason a seller understands.
//!
//! Pure: bytes in, bytes out, no disk, no network, no clock. The files are
//! strangers' files all the same: `tools/formats` reads each in a process
//! of its own.

#![forbid(unsafe_code)]

pub mod drawing;
pub mod film;
pub mod music;
pub mod office;
pub mod picture;
pub mod sheet;
pub mod solid;
pub mod sound;
pub mod table;

use capita_safe::{quoted, zipped, Refusal};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// The kinds of goods this crate knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Songs, sound effects, audiobooks.
    Sound,
    /// Photos, wallpapers, cards.
    Pictures,
    /// Patterns, sheet music, templates to cut, 3D prints.
    Things,
    /// Letters and tables to fill in, cards to learn from.
    Practical,
    /// Lessons, short films.
    Video,
}

impl Kind {
    /// Its name in the rules file.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Pictures => "pictures",
            Self::Things => "things",
            Self::Practical => "practical",
            Self::Video => "video",
        }
    }

    /// All of them.
    pub const ALL: [Self; 5] = [
        Self::Sound,
        Self::Pictures,
        Self::Things,
        Self::Practical,
        Self::Video,
    ];
}

/// The values of the rules file (`formats.*`, `market.offers.*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// `formats.kinds`: what is taken at all.
    pub kinds: Vec<Kind>,
    /// `formats.sound.kbps`: how exact an MP3 is that is made here, in two
    /// channels; one channel gets half.
    pub kbps: u32,
    /// `formats.sound.speech_kbps`: the same for one voice in an audiobook.
    pub speech_kbps: u32,
    /// `formats.sound.taste`: seconds of a free taste.
    pub taste: u32,
    /// `formats.pictures.sizes`: longest sides of the smaller copies.
    pub sizes: Vec<u32>,
    /// `formats.pictures.preview`: longest side of the preview.
    pub preview: u32,
    /// `formats.things.overlap`: how far the pages of a pattern lie over
    /// each other, in millimetres.
    pub overlap: u32,
    /// `market.offers.file_bytes`: the largest work.
    pub file_bytes: u32,
    /// `market.offers.sample_bytes`: the largest free taste.
    pub sample_bytes: u32,
}

#[cfg(feature = "rulefile")]
impl Rules {
    /// The values of a rules file.
    ///
    /// # Errors
    /// A kind nobody here knows.
    pub fn read(set: &capita_rulefile::RuleSet) -> Result<Self, String> {
        let f = &set.formats;
        let kind = |name: &String| {
            Kind::ALL
                .into_iter()
                .find(|k| k.name() == name)
                .ok_or(format!("formats.kinds: {name}"))
        };
        Ok(Self {
            kinds: f.kinds.value.iter().map(kind).collect::<Result<_, _>>()?,
            kbps: f.sound.kbps.value,
            speech_kbps: f.sound.speech_kbps.value,
            taste: u32::try_from(f.sound.taste.value.0.secs()).map_err(|e| e.to_string())?,
            sizes: f.pictures.sizes.value.clone(),
            preview: f.pictures.preview.value,
            overlap: f.things.overlap.value,
            file_bytes: set.market.offers.file_bytes.value,
            sample_bytes: set.market.offers.sample_bytes.value,
        })
    }
}

/// Something to say to the seller: a name for the app, words for people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    /// A short name that never changes.
    pub code: Cow<'static, str>,
    /// Plain English.
    pub words: String,
}

impl Said {
    /// Words with their name.
    pub fn new(code: &'static str, words: impl Into<String>) -> Self {
        Self {
            code: Cow::Borrowed(code),
            words: words.into(),
        }
    }
}

impl From<Refusal> for Said {
    fn from(r: Refusal) -> Self {
        Self::new(r.code, r.words)
    }
}

impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

/// What a file that was made is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// What is sold.
    Work,
    /// One of several parts of it, from 1 on.
    Part(u16),
    /// The original without loss, as an extra.
    Original,
    /// A smaller copy with this longest side.
    Size(u32),
    /// Printed on A4.
    A4,
    /// Printed on Letter.
    Letter,
    /// In one piece, for a copy shop.
    OnePiece,
    /// A small picture to show before the sale; free.
    Preview,
    /// A short piece to try before the sale; free.
    Taste,
    /// Subtitles in this language, for a player in a browser.
    Subtitles(String),
}

impl Role {
    /// The end of the file's name, before the dot.
    #[must_use]
    pub fn suffix(&self) -> String {
        match self {
            Self::Work => String::new(),
            Self::Part(n) => format!("-part-{n}"),
            Self::Original => "-original".into(),
            Self::Size(n) => format!("-{n}"),
            Self::A4 => "-a4".into(),
            Self::Letter => "-letter".into(),
            Self::OnePiece => "-one-piece".into(),
            Self::Preview => "-preview".into(),
            Self::Taste => "-taste".into(),
            Self::Subtitles(l) => format!(".{l}"),
        }
    }

    /// `true` for what everybody may see without paying.
    #[must_use]
    pub const fn is_free(&self) -> bool {
        matches!(self, Self::Preview | Self::Taste)
    }
}

/// One file that was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    /// What it is for.
    pub role: Role,
    /// The ending of its name.
    pub ending: Cow<'static, str>,
    /// Its name on the web.
    pub mime: Cow<'static, str>,
    /// What is in it.
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl Made {
    fn new(role: Role, ending: &'static str, mime: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            role,
            ending: ending.into(),
            mime: mime.into(),
            bytes,
        }
    }
}

/// A good made ready.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Good {
    /// What kind it is.
    pub kind: Kind,
    /// The files, the work itself first.
    pub files: Vec<Made>,
    /// What a buyer wants to know: minutes, dots, size.
    pub facts: Vec<Said>,
    /// What the seller should know: what was left out or looks odd.
    pub notes: Vec<Said>,
}

impl Good {
    const fn new(kind: Kind) -> Self {
        Self {
            kind,
            files: Vec::new(),
            facts: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn fact(&mut self, code: &'static str, words: impl Into<String>) {
        self.facts.push(Said::new(code, words));
    }

    fn note(&mut self, code: &'static str, words: impl Into<String>) {
        self.notes.push(Said::new(code, words));
    }
}

/// What the seller says beside the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beside {
    /// The title; else the name of the file.
    pub title: Option<String>,
    /// Who made it, as buyers shall read it.
    pub author: Option<String>,
    /// Where the free taste of a sound begins, in seconds.
    pub taste_from: u32,
    /// The size of a PDF matters (patterns, templates): lines to measure
    /// come with it even if its pages fit the paper.
    pub true_size: bool,
    /// Languages of the subtitles that come along.
    pub subtitles: Vec<String>,
}

/// Largest file that is read: the original of a sound may be much larger
/// than what is made of it.
pub const LARGEST: usize = 1024 * 1024 * 1024;
/// The same for everything but sound and film.
const LARGEST_OTHER: usize = 200 * 1024 * 1024;

/// `1 page`, `2 pages`.
fn many(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The name of a file without folders and ending.
fn stem(name: &str) -> &str {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.rsplit_once('.')
        .map_or(file, |(s, _)| if s.is_empty() { file } else { s })
}

/// The ending of a name, in small letters.
fn ending(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// Makes one file of a seller ready. `subtitles`: files for a film, one for
/// each language of [`Beside::subtitles`].
///
/// # Errors
/// Why it is not taken, in words for the seller. No file, however broken,
/// makes this panic; one made to harm may still take long or ask for much
/// memory, so strangers' files belong into a process of their own
/// (`tools/formats`).
pub fn make(
    name: &str,
    bytes: &[u8],
    beside: &Beside,
    subtitles: &[&[u8]],
    rules: &Rules,
) -> Result<Good, Said> {
    guarded(|| one(name, bytes, beside, subtitles, rules))
}

/// Many sounds become one audiobook with chapters: `parts` are titles and
/// files, in order.
///
/// # Errors
/// As [`make`].
pub fn audiobook(parts: &[(String, &[u8])], beside: &Beside, rules: &Rules) -> Result<Good, Said> {
    guarded(|| {
        open(Kind::Sound, rules)?;
        let good = sound::audiobook(parts, beside, rules)?;
        fits(good, rules)
    })
}

fn guarded(work: impl FnOnce() -> Result<Good, Said>) -> Result<Good, Said> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(Refusal::damaged("its reader gave up").into()))
}

fn open(kind: Kind, rules: &Rules) -> Result<(), Said> {
    if rules.kinds.contains(&kind) {
        return Ok(());
    }
    Err(Said::new(
        "closed",
        format!(
            "the market takes no goods of this kind yet ({})",
            kind.name()
        ),
    ))
}

/// A work that is too large is refused; an extra that is too large is left
/// out.
fn fits(mut good: Good, rules: &Rules) -> Result<Good, Said> {
    let most = usize::try_from(rules.file_bytes).unwrap_or(usize::MAX);
    let free = usize::try_from(rules.sample_bytes).unwrap_or(usize::MAX);
    let million = |n: usize| n.div_ceil(1_000_000);
    let mut left_out = Vec::new();
    for f in &good.files {
        let limit = if f.role.is_free() { free } else { most };
        if f.bytes.len() <= limit {
            continue;
        }
        let words = format!(
            "it is {} MB large; the market takes files of up to {} MB",
            million(f.bytes.len()),
            million(limit)
        );
        if matches!(f.role, Role::Work | Role::Part(_) | Role::A4 | Role::Letter) {
            return Err(Said::new("too-large", words));
        }
        left_out.push(Said::new(
            "extra-too-large",
            format!(
                "one file is left out ({}{}): {words}",
                f.ending,
                f.role.suffix()
            ),
        ));
    }
    good.files.retain(|f| {
        let limit = if f.role.is_free() { free } else { most };
        f.bytes.len() <= limit
    });
    good.notes.append(&mut left_out);
    Ok(good)
}

/// What a file is, by its first bytes: the reader for it, or why there is
/// none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reader {
    Sound,
    Picture,
    Sheet,
    Archive,
    Stl,
    Film,
    Words,
}

/// Kinds of files that are not taken, by their first bytes.
fn unwanted(bytes: &[u8]) -> Option<Said> {
    let at =
        |from: usize, mark: &[u8]| bytes.get(from..from.saturating_add(mark.len())) == Some(mark);
    let no = |code: &'static str, words: &str| Some(Said::new(code, words));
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

fn reader(name: &str, bytes: &[u8]) -> Result<Reader, Said> {
    if bytes.iter().take(4_096).all(u8::is_ascii_whitespace) {
        return Err(Said::new("empty", "it is empty"));
    }
    if let Some(no) = unwanted(bytes) {
        return Err(no);
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return Ok(Reader::Film);
    }
    if picture::is_picture(bytes) {
        return Ok(Reader::Picture);
    }
    if bytes.starts_with(b"%PDF-") {
        return Ok(Reader::Sheet);
    }
    if zipped::is_zip(bytes) {
        return Ok(Reader::Archive);
    }
    if sound::is_sound(bytes) {
        return Ok(Reader::Sound);
    }
    if solid::is_stl(bytes) {
        return Ok(Reader::Stl);
    }
    if bytes.iter().take(4_096).any(|b| *b == 0) && !bytes.starts_with(&[0xff, 0xfe]) {
        // old MOV files begin with other boxes
        let old_film = [&b"moov"[..], b"mdat", b"wide", b"free", b"skip"];
        if bytes.get(4..8).is_some_and(|n| old_film.contains(&n)) {
            return Ok(Reader::Film);
        }
        return Err(Said::new(
            "unknown",
            format!(
                "no reader for this kind of file ({})",
                quoted(&ending(name))
            ),
        ));
    }
    Ok(Reader::Words)
}

fn one(
    name: &str,
    bytes: &[u8],
    beside: &Beside,
    subtitles: &[&[u8]],
    rules: &Rules,
) -> Result<Good, Said> {
    let reader = reader(name, bytes)?;
    let largest = match reader {
        Reader::Sound | Reader::Film => LARGEST,
        _ => LARGEST_OTHER,
    };
    if bytes.len() > largest {
        return Err(Said::new(
            "too-large",
            format!("larger than {} MB", largest / 1_048_576),
        ));
    }
    let title = beside
        .title
        .clone()
        .unwrap_or_else(|| stem(name).to_owned());
    let good = match reader {
        Reader::Sound => {
            open(Kind::Sound, rules)?;
            sound::make(bytes, &title, beside, rules)?
        }
        Reader::Picture => {
            open(Kind::Pictures, rules)?;
            picture::make(bytes, rules)?
        }
        Reader::Sheet => {
            open(Kind::Things, rules)?;
            sheet::make(bytes, &title, beside, rules)?
        }
        Reader::Stl => {
            open(Kind::Things, rules)?;
            solid::stl(bytes)?
        }
        Reader::Film => {
            let good = film::make(bytes, beside, subtitles, rules)?;
            open(good.kind, rules)?;
            good
        }
        Reader::Archive => archive(bytes, rules)?,
        Reader::Words => words(name, bytes, rules)?,
    };
    fits(good, rules)
}

fn archive(bytes: &[u8], rules: &Rules) -> Result<Good, Said> {
    let pieces = zipped::unzip(bytes, &zipped::USUAL)?;
    let has = |name: &str| pieces.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    if capita_safe::office::kind(&pieces)?.is_some() {
        open(Kind::Practical, rules)?;
        return office::make(pieces);
    }
    let ends = |ending: &str| {
        pieces
            .iter()
            .any(|p| p.name.to_ascii_lowercase().ends_with(ending))
    };
    if has("3D/3dmodel.model") || ends(".model") {
        open(Kind::Things, rules)?;
        return solid::three_mf(&pieces);
    }
    if has("META-INF/container.xml") && !has("mimetype") || ends(".musicxml") {
        open(Kind::Things, rules)?;
        return music::packed(&pieces);
    }
    let mime = pieces.iter().find(|p| p.name == "mimetype");
    if mime.is_some_and(|m| m.bytes.starts_with(b"application/epub+zip")) {
        return Err(Said::new(
            "book",
            "it is an e-book; books have a tool of their own",
        ));
    }
    if has("[Content_Types].xml") || mime.is_some() {
        return Err(Said::new(
            "other-office",
            "slides and drawings are not taken; save them as PDF",
        ));
    }
    if has("AndroidManifest.xml") || has("META-INF/MANIFEST.MF") {
        return Err(Said::new(
            "program",
            "it is a program; the market takes no programs",
        ));
    }
    Err(Said::new(
        "archive",
        "a packed archive; unpack it and offer the files, several of them as a package",
    ))
}

fn words(name: &str, bytes: &[u8], rules: &Rules) -> Result<Good, Said> {
    let start = bytes.get(..4_096.min(bytes.len())).unwrap_or(bytes);
    let start = String::from_utf8_lossy(start).to_lowercase();
    let known = ending(name);
    if start.contains("<score-partwise") || start.contains("<score-timewise") {
        open(Kind::Things, rules)?;
        return music::make(bytes);
    }
    if start.contains("<svg") && known != "html" && known != "htm" {
        open(Kind::Things, rules)?;
        return drawing::make(bytes);
    }
    match known.as_str() {
        "csv" | "tsv" => {
            open(Kind::Practical, rules)?;
            table::make(bytes)
        }
        "svg" => Err(Refusal::damaged("no drawing in it").into()),
        "gcode" | "gco" | "g" | "nc" | "bgcode" => Err(Said::new(
            "printer-code",
            "orders for one kind of printer (G-code), which can damage another; offer the model as STL or 3MF",
        )),
        "obj" | "step" | "stp" | "ply" | "scad" => Err(Said::new(
            "other-solid",
            "save the model as STL or 3MF",
        )),
        "dxf" | "eps" | "ps" | "ai" => Err(Said::new(
            "other-drawing",
            "save the drawing as SVG or PDF",
        )),
        "txt" | "md" | "markdown" | "html" | "htm" | "xhtml" => Err(Said::new(
            "writing",
            "writing is sold as a book: the tool for books makes EPUB and PDF of it",
        )),
        "srt" | "vtt" => Err(Said::new(
            "subtitles",
            "subtitles go with their film: the same name, a language between dots (lesson.en.srt)",
        )),
        "exe" | "js" | "py" | "sh" | "bat" | "cmd" | "ps1" | "vbs" | "jar" | "php" | "lua" => {
            Err(Said::new(
                "program",
                "it is a program; the market takes no programs",
            ))
        }
        _ => Err(Said::new(
            "unknown",
            format!("no reader for this kind of file ({})", quoted(&known)),
        )),
    }
}
