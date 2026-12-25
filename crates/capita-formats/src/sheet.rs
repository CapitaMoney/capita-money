// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Patterns, sheet music, planners, prints as PDF.
//!
//! Whoever sews or cuts needs the true size, and prints on A4 or, in
//! America, on Letter. So a page that is larger than the paper is cut into
//! sheets that lie over each other, with a plan of the sheets and two lines
//! to measure. Nothing is ever made smaller to fit.
//!
//! A new PDF is written: of the old one only what its pages draw is copied.
//! Programs, forms, attached files and what leads out of the file stay
//! behind.
#![allow(clippy::float_arithmetic)] // places on paper are decimal numbers

use crate::{many, Beside, Good, Kind, Made, Role, Rules, Said};
use capita_safe::drawn::{jpeg, jpeg_2000, without_remarks};
use capita_safe::{count, Refusal};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, RenderCache, RenderSettings};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Most pages of a file.
const PAGES: usize = 2_000;
/// Most sheets one paper size may need.
const SHEETS: usize = 400;
/// Most one stream may unpack to, and all of them.
const STREAM: usize = 256 * 1024 * 1024;
const ALL: u64 = 1024 * 1024 * 1024;
/// Most objects.
const OBJECTS: usize = 500_000;
/// Points (1/72 inch) in a millimetre.
const MM: f64 = 72.0 / 25.4;
/// Printers leave this much of a sheet's edge white.
const EDGE: f64 = 5.0 * MM;
/// White edge of a sheet of a pattern, with its number in it.
const MARGIN: f64 = 10.0 * MM;

/// Keys that start programs, lead out of the file, hold other files, or say
/// something about the writer. None of them draws.
const SILENT_KEYS: &[&[u8]] = &[
    b"A",
    b"AA",
    b"AF",
    b"Alternates",
    b"EF",
    b"FS",
    b"JS",
    b"JavaScript",
    b"LastModified",
    b"Launch",
    b"Metadata",
    b"OPI",
    b"OpenAction",
    b"Parent",
    b"PieceInfo",
    b"Ref",
    b"RichMedia",
    b"StructParent",
    b"StructParents",
    b"URI",
    b"Usage",
];

/// Lists whose keys are names somebody chose: a letter may be called `A`.
const LISTS_OF_NAMES: &[&[u8]] = &[
    b"CharProcs",
    b"ColorSpace",
    b"Colorants",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];

fn broken(why: impl std::fmt::Display) -> Refusal {
    Refusal::damaged(why)
}

/// A number as PDF knows it: no exponent.
fn n(v: f64) -> String {
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

#[allow(clippy::cast_possible_truncation)] // PDF counts no finer
fn real(v: f64) -> Object {
    Object::Real(v as f32)
}

/// Copies what is drawn from one PDF into a new one.
struct Copier<'a> {
    from: &'a Document,
    to: Document,
    new_ids: HashMap<ObjectId, ObjectId>,
    /// Old and new number; `true` for a list of names.
    waiting: Vec<(ObjectId, ObjectId, bool)>,
    unpacked: u64,
}

impl<'a> Copier<'a> {
    fn follow(&self, object: &'a Object) -> Result<&'a Object, Refusal> {
        self.from
            .dereference(object)
            .map(|(_, o)| o)
            .map_err(broken)
    }

    fn copy(&mut self, object: &Object, deep: usize, names: bool) -> Result<Object, Refusal> {
        if deep > 100 {
            return Err(Refusal::too_much("lists inside each other"));
        }
        let deeper = deep.saturating_add(1);
        Ok(match object {
            Object::Reference(id) => {
                if let Some(new) = self.new_ids.get(id) {
                    return Ok(Object::Reference(*new));
                }
                if self.new_ids.len() >= OBJECTS {
                    return Err(Refusal::too_much("pieces of a PDF"));
                }
                let new = self.to.new_object_id();
                self.new_ids.insert(*id, new);
                self.waiting.push((*id, new, names));
                Object::Reference(new)
            }
            Object::Array(all) => Object::Array(
                all.iter()
                    .map(|o| self.copy(o, deeper, false))
                    .collect::<Result<_, _>>()?,
            ),
            Object::Dictionary(d) => self.dictionary(d, deeper, names)?,
            // only a numbered object is a stream
            Object::Stream(_) => Object::Null,
            other => other.clone(),
        })
    }

    fn dictionary(&mut self, d: &Dictionary, deep: usize, names: bool) -> Result<Object, Refusal> {
        let kind = d.get(b"Type").and_then(Object::as_name).unwrap_or(b"");
        if [
            &b"Page"[..],
            b"Pages",
            b"Catalog",
            b"Filespec",
            b"Action",
            b"Annot",
            b"EmbeddedFile",
        ]
        .contains(&kind)
        {
            return Ok(Object::Null);
        }
        let mut new = Dictionary::new();
        for (key, value) in d.iter() {
            if names || !SILENT_KEYS.contains(&key.as_slice()) {
                let list = !names && LISTS_OF_NAMES.contains(&key.as_slice());
                new.set(key.clone(), self.copy(value, deep, list)?);
            }
        }
        Ok(Object::Dictionary(new))
    }

    /// A stream with these words about it, packed anew: what lies behind its
    /// end or was noted in it does not come along.
    fn anew(&mut self, old: &Stream, mut dict: Dictionary) -> Result<Stream, Refusal> {
        let content = match self.unpack(old)? {
            Unpacked::Photo(bytes, kind) => {
                let clean = match kind.as_slice() {
                    b"DCTDecode" | b"DCT" => jpeg(&bytes)?,
                    b"JPXDecode" => jpeg_2000(&bytes)?,
                    _ => bytes,
                };
                // the last way of packing is the photo's own
                dict.set("Filter", Object::Name(kind));
                let last = match dict.get(b"DecodeParms").or_else(|_| dict.get(b"DP")) {
                    Ok(Object::Array(all)) => all.last().cloned(),
                    Ok(one) => Some(one.clone()),
                    Err(_) => None,
                };
                dict.remove(b"DP");
                dict.remove(b"DecodeParms");
                if let Some(last @ (Object::Dictionary(_) | Object::Reference(_))) = last {
                    dict.set("DecodeParms", last);
                }
                return Ok(Stream::new(dict, clean).with_compression(false));
            }
            Unpacked::Plain(bytes) => bytes,
        };
        // dots packed as differences stay as they are: unpacked they would
        // need more room
        if dict.has(b"DecodeParms") || dict.has(b"DP") {
            return Ok(Stream::new(dict, old.content.clone()));
        }
        let orders = dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
            || dict.has(b"PatternType");
        dict.remove(b"Filter");
        dict.remove(b"F");
        let content = if orders {
            without_remarks(&content)
        } else {
            content
        };
        let mut new = Stream::new(dict, content);
        new.compress().map_err(broken)?;
        Ok(new)
    }

    /// What a packed stream unpacks to.
    fn unpack(&mut self, stream: &Stream) -> Result<Unpacked, Refusal> {
        let own = [
            &b"FlateDecode"[..],
            b"Fl",
            b"LZWDecode",
            b"LZW",
            b"ASCII85Decode",
            b"A85",
            b"ASCIIHexDecode",
            b"AHx",
            b"RunLengthDecode",
            b"RL",
        ];
        let pictures = [
            &b"DCTDecode"[..],
            b"DCT",
            b"JPXDecode",
            b"JBIG2Decode",
            b"CCITTFaxDecode",
            b"CCF",
        ];
        let filters = match stream.dict.get(b"Filter") {
            Ok(_) => stream.filters().map_err(broken)?,
            Err(_) => Vec::new(),
        };
        if filters.len() > 4 {
            return Err(Refusal::too_much("ways of packing"));
        }
        let ends_as_picture = filters.last().is_some_and(|f| pictures.contains(f));
        let packed = filters.len().saturating_sub(usize::from(ends_as_picture));
        if filters.iter().take(packed).any(|f| !own.contains(f)) {
            return Err(broken("packed in a way nobody knows"));
        }
        if let Some(kind) = filters.last().filter(|_| ends_as_picture) {
            let mut content = stream.content.clone();
            if packed > 0 {
                // a picture in a wrapping: unwrap to see how much it is
                let mut wrapping = stream.clone();
                let only: Vec<Object> = filters
                    .iter()
                    .take(packed)
                    .map(|f| Object::Name(f.to_vec()))
                    .collect();
                wrapping.dict.set("Filter", only);
                wrapping.dict.remove(b"DecodeParms");
                content = self.count(&wrapping)?;
            }
            return Ok(Unpacked::Photo(content, kind.to_vec()));
        }
        self.count(stream).map(Unpacked::Plain)
    }

    fn count(&mut self, stream: &Stream) -> Result<Vec<u8>, Refusal> {
        let out = stream
            .decompressed_content_with_limit(STREAM)
            .map_err(|e| match e {
                lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded {
                    ..
                }) => Refusal::new(
                    "bomb",
                    "the file unpacks to far more than a file of its kind needs",
                ),
                other => broken(other),
            })?;
        self.unpacked = self.unpacked.saturating_add(count(out.len()));
        if self.unpacked > ALL {
            return Err(Refusal::new(
                "bomb",
                "the file unpacks to far more than a file of its kind needs",
            ));
        }
        Ok(out)
    }

    /// Copies all that was asked for.
    fn finish(&mut self) -> Result<(), Refusal> {
        while let Some((old, new, names)) = self.waiting.pop() {
            // a piece that is missing draws nothing
            let Ok(object) = self.from.get_object(old) else {
                self.to.set_object(new, Object::Null);
                continue;
            };
            let object = match object {
                Object::Stream(s) => {
                    let postscript =
                        s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"PS");
                    if postscript || s.dict.has(b"F") {
                        self.to.set_object(new, Object::Null);
                        continue;
                    }
                    let Object::Dictionary(d) = self.dictionary(&s.dict, 0, false)? else {
                        self.to.set_object(new, Object::Null);
                        continue;
                    };
                    Object::Stream(self.anew(s, d)?)
                }
                other => self.copy(other, 0, names)?,
            };
            self.to.set_object(new, object);
        }
        Ok(())
    }

    /// A value of a page, or of the group of pages it is in.
    fn of_page(&self, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
        let mut dict = self.from.get_dictionary(page).ok()?;
        for _ in 0..64 {
            if let Ok(found) = dict.get(key) {
                return self.follow(found).ok();
            }
            dict = self
                .follow(dict.get(b"Parent").ok()?)
                .ok()?
                .as_dict()
                .ok()?;
        }
        None
    }

    fn numbers(&self, page: ObjectId, key: &[u8]) -> Option<[f64; 4]> {
        let all = self.of_page(page, key)?.as_array().ok()?;
        let all: Vec<f64> = all
            .iter()
            .filter_map(|o| self.follow(o).ok()?.as_float().ok().map(f64::from))
            .filter(|v| v.is_finite())
            .collect();
        let [a, b, c, d]: [f64; 4] = all.try_into().ok()?;
        Some([a.min(c), b.min(d), a.max(c), b.max(d)])
    }

    /// One page as a picture that can be laid on any sheet.
    fn page(&mut self, page: ObjectId) -> Result<Drawn, Refusal> {
        let letter = [0.0, 0.0, 612.0, 792.0];
        let media = self.numbers(page, b"MediaBox").unwrap_or(letter);
        let crop = self.numbers(page, b"CropBox").unwrap_or(media);
        let [x0, y0] = [crop[0].max(media[0]), crop[1].max(media[1])];
        let [x1, y1] = [crop[2].min(media[2]), crop[3].min(media[3])];
        let unit = self
            .of_page(page, b"UserUnit")
            .and_then(|o| o.as_float().ok())
            .map_or(1.0, f64::from);
        let (wide, high) = ((x1 - x0) * unit, (y1 - y0) * unit);
        // no printer makes 10 m
        let fine = |v: f64| (1.0..=10_000.0 * MM).contains(&v);
        if !fine(wide) || !fine(high) || !(0.01..=1_000.0).contains(&unit) {
            return Err(broken("a page without a size"));
        }
        let turned = self
            .of_page(page, b"Rotate")
            .and_then(|o| o.as_i64().ok())
            .map_or(0, |r| r.rem_euclid(360) / 90);
        let u = unit;
        let (matrix, size) = match turned {
            1 => ([0.0, -u, u, 0.0, -y0 * u, x1 * u], (high, wide)),
            2 => ([-u, 0.0, 0.0, -u, x1 * u, y1 * u], (wide, high)),
            3 => ([0.0, u, -u, 0.0, y1 * u, -x0 * u], (high, wide)),
            _ => ([u, 0.0, 0.0, u, -x0 * u, -y0 * u], (wide, high)),
        };
        let mut drawing = Vec::new();
        let contents = self
            .from
            .get_dictionary(page)
            .ok()
            .and_then(|d| d.get(b"Contents").ok());
        let pieces: Vec<&Object> = match contents.map(|c| self.follow(c)).transpose()? {
            Some(Object::Array(all)) => all.iter().collect(),
            Some(one) => vec![one],
            None => Vec::new(),
        };
        if pieces.len() > 10_000 {
            return Err(Refusal::too_much("pieces of a page"));
        }
        for piece in pieces {
            if let Object::Stream(s) = self.follow(piece)? {
                let Unpacked::Plain(more) = self.unpack(s)? else {
                    return Err(broken("a page that is no drawing"));
                };
                drawing.extend_from_slice(&more);
                drawing.push(b'\n');
            }
        }
        let resources = match self.of_page(page, b"Resources") {
            Some(Object::Dictionary(d)) => self.dictionary(d, 0, false)?,
            _ => Object::Dictionary(Dictionary::new()),
        };
        let mut form = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => [x0, y0, x1, y1].map(real).to_vec(),
            "Matrix" => matrix.map(real).to_vec(),
            "Resources" => resources,
        };
        if let Some(group @ Object::Dictionary(_)) = self.of_page(page, b"Group") {
            form.set("Group", self.copy(group, 0, false)?);
        }
        let mut form = Stream::new(form, without_remarks(&drawing));
        form.compress().map_err(broken)?;
        Ok(Drawn {
            form: self.to.add_object(form),
            wide: size.0,
            high: size.1,
            matrix,
        })
    }
}

/// What is in a stream.
enum Unpacked {
    Plain(Vec<u8>),
    /// A picture packed in a way of its own, and the name of that way.
    Photo(Vec<u8>, Vec<u8>),
}

/// A page as a picture.
#[derive(Clone, Copy, Debug)]
struct Drawn {
    form: ObjectId,
    /// In points, upright.
    wide: f64,
    high: f64,
    matrix: [f64; 6],
}

/// One sheet: its size, what is laid on it.
struct Sheet {
    wide: f64,
    high: f64,
    draw: String,
    shows: Vec<ObjectId>,
    links: Vec<Object>,
}

/// A new PDF of these sheets. `base` holds what they show.
fn bind(
    base: &Document,
    layers: Option<&Object>,
    sheets: Vec<Sheet>,
    title: &str,
) -> Result<Vec<u8>, Refusal> {
    let mut doc = base.clone();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    let tree = doc.new_object_id();
    let ids: Vec<ObjectId> = sheets.iter().map(|_| doc.new_object_id()).collect();
    for (sheet, id) in sheets.into_iter().zip(&ids) {
        let mut shown = Dictionary::new();
        for (at, form) in sheet.shows.iter().enumerate() {
            shown.set(format!("P{at}"), Object::Reference(*form));
        }
        let mut draw = Stream::new(Dictionary::new(), sheet.draw.into_bytes());
        draw.compress().map_err(broken)?;
        let draw = doc.add_object(draw);
        let mut page = dictionary! {
            "Type" => "Page",
            "Parent" => tree,
            "MediaBox" => [0.0, 0.0, sheet.wide, sheet.high].map(real).to_vec(),
            "Contents" => draw,
            "Resources" => dictionary! {
                "XObject" => shown,
                "Font" => dictionary! { "F" => font },
            },
        };
        let links: Vec<Object> = sheet
            .links
            .into_iter()
            .filter_map(|l| {
                let Object::Array(mut l) = l else { return None };
                let (rect, dest) = (l.pop()?, l.pop()?);
                let target = usize::try_from(dest.as_i64().ok()?).ok()?;
                let target = Object::Reference(*ids.get(target)?);
                Some(Object::Dictionary(dictionary! {
                    "Type" => "Annot", "Subtype" => "Link", "Rect" => rect,
                    "Border" => vec![0.into(), 0.into(), 0.into()],
                    "Dest" => vec![target, "Fit".into()],
                }))
            })
            .collect();
        if !links.is_empty() {
            page.set("Annots", links);
        }
        doc.set_object(*id, page);
    }
    let kids: Vec<Object> = ids.iter().map(|i| Object::Reference(*i)).collect();
    doc.set_object(
        tree,
        dictionary! {
            "Type" => "Pages",
            "Count" => i64::try_from(kids.len()).unwrap_or(i64::MAX),
            "Kids" => kids,
        },
    );
    let mut catalog = dictionary! {
        "Type" => "Catalog",
        "Pages" => tree,
        // programs that ask this print at 100 %
        "ViewerPreferences" => dictionary! { "PrintScaling" => "None" },
    };
    if let Some(layers) = layers {
        catalog.set("OCProperties", layers.clone());
    }
    let catalog = doc.add_object(catalog);
    doc.trailer.set("Root", catalog);
    let mut letters = vec![0xfe, 0xff];
    letters.extend(title.encode_utf16().flat_map(u16::to_be_bytes));
    let info = doc.add_object(dictionary! {
        "Title" => Object::string_literal(letters),
    });
    doc.trailer.set("Info", info);
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(broken)?;
    capita_safe::pdf::written(&out)
}

/// Where on a page there is something to see: left, bottom, right, top in
/// points; nothing on an empty page.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // dots of a page: below 65 536
fn ink<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, drawn: &Drawn) -> Option<[f64; 4]> {
    let scale = (6_000.0 / drawn.wide.max(drawn.high)).min(0.5);
    let settings = RenderSettings {
        x_scale: scale as f32,
        y_scale: scale as f32,
        bg_color: WHITE,
        ..RenderSettings::default()
    };
    let dots = render(page, cache, &InterpreterSettings::default(), &settings);
    let wide = usize::from(dots.width()).max(1);
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    for (y, row) in dots.data().chunks(wide).enumerate() {
        let mut dark = row.iter().map(|p| p.r.min(p.g).min(p.b) < 253);
        if let Some(first) = dark.clone().position(|d| d) {
            let last = dark.rposition(|d| d).unwrap_or(first);
            (x0, x1) = (x0.min(first), x1.max(last));
            (y0, y1) = (y0.min(y), y);
        }
    }
    // a dot more on each side: a fine line may lie between two
    let low = |v: usize| v.saturating_sub(1) as f64 / scale;
    let high = |v: usize| v.saturating_add(2) as f64 / scale;
    (x0 != usize::MAX).then(|| {
        [
            low(x0),
            (drawn.high - high(y1)).max(0.0),
            high(x1).min(drawn.wide),
            drawn.high - low(y0),
        ]
    })
}

/// A paper size, upright, in points.
#[derive(Clone, Copy)]
struct Paper {
    a4: bool,
    name: &'static str,
    wide: f64,
    high: f64,
}

const A4: Paper = Paper {
    a4: true,
    name: "A4",
    wide: 210.0 * MM,
    high: 297.0 * MM,
};
const LETTER: Paper = Paper {
    a4: false,
    name: "Letter",
    wide: 612.0,
    high: 792.0,
};

/// `true` if something this size fits the paper, upright or lying.
fn on(paper: Paper, wide: f64, high: f64, edge: f64) -> bool {
    let (w, h) = (paper.wide - edge, paper.high - edge);
    (wide <= w && high <= h) || (wide <= h && high <= w)
}

fn say(draw: &mut String, x: f64, y: f64, size: f64, words: &str) {
    let _ = writeln!(
        draw,
        "BT /F {} Tf {} {} Td ({words}) Tj ET",
        n(size),
        n(x),
        n(y)
    );
}

/// Two lines to measure and how to print; `y` is the upper edge.
fn lines_to_measure(draw: &mut String, x: f64, y: f64) {
    say(
        draw,
        x,
        y - 10.0,
        10.0,
        "Print at 100 % \\(true size\\), not fitted to the page.",
    );
    say(draw, x, y - 24.0, 10.0, "Then measure these lines:");
    let _ = writeln!(draw, "0 G 0.7 w");
    for (below, long, words) in [(48.0, 50.0 * MM, "5 cm"), (72.0, 144.0, "2 inches")] {
        let y = y - below;
        for (a, b, c, d) in [
            (x, y, x + long, y),
            (x, y - 5.0, x, y + 5.0),
            (x + long, y - 5.0, x + long, y + 5.0),
        ] {
            let _ = writeln!(draw, "{} {} m {} {} l S", n(a), n(b), n(c), n(d));
        }
        say(draw, x + 152.0, y - 3.5, 10.0, words);
    }
}

/// Height of what [`lines_to_measure`] writes.
const LINES_HIGH: f64 = 90.0;

/// A page of `ink` in the middle of the paper at 100 %.
fn centred(paper: Paper, drawn: &Drawn, ink: [f64; 4]) -> Sheet {
    let (w, h) = (ink[2] - ink[0], ink[3] - ink[1]);
    let lies = !(w <= paper.wide - 2.0 * EDGE && h <= paper.high - 2.0 * EDGE)
        || (drawn.wide > drawn.high && on(paper, h, w, 2.0 * EDGE) && w > h);
    let (wide, high) = if lies {
        (paper.high, paper.wide)
    } else {
        (paper.wide, paper.high)
    };
    let (x, y) = ((wide - w) / 2.0 - ink[0], (high - h) / 2.0 - ink[1]);
    Sheet {
        wide,
        high,
        draw: format!("q 1 0 0 1 {} {} cm /P0 Do Q\n", n(x), n(y)),
        shows: vec![drawn.form],
        links: Vec::new(),
    }
}

/// A page larger than the paper: a plan, then the sheets.
fn tiled(paper: Paper, drawn: &Drawn, overlap: f64, number: usize) -> Result<Vec<Sheet>, Refusal> {
    // the whole page, not only where this program saw something: another
    // may show a line that this one does not
    let (w, h) = (drawn.wide, drawn.high);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few hundred
    let needs =
        |long: f64, sheet: f64| (((long - overlap) / (sheet - overlap)).ceil().max(1.0)) as usize;
    let of = |wide: f64, high: f64| {
        let (pw, ph) = (wide - 2.0 * MARGIN, high - 2.0 * MARGIN);
        (needs(w, pw), needs(h, ph), wide, high, pw, ph)
    };
    let (up, lying) = (of(paper.wide, paper.high), of(paper.high, paper.wide));
    let (cols, rows, wide, high, pw, ph) =
        if lying.0.saturating_mul(lying.1) < up.0.saturating_mul(up.1) {
            lying
        } else {
            up
        };
    if cols.saturating_mul(rows) > SHEETS {
        return Err(Refusal::too_much(format!(
            "a page that needs {} sheets of paper",
            cols.saturating_mul(rows)
        )));
    }
    let mut sheets = Vec::new();
    // the plan
    let mut plan = String::new();
    lines_to_measure(&mut plan, MARGIN, high - MARGIN);
    let room = (wide - 2.0 * MARGIN, high - 2.0 * MARGIN - LINES_HIGH - 10.0);
    let small = (room.0 / w).min(room.1 / h).min(1.0);
    let _ = writeln!(
        plan,
        "q {s} 0 0 {s} {m} {m} cm /P0 Do Q",
        s = n(small),
        m = n(MARGIN)
    );
    let _ = writeln!(plan, "0.8 0 0 RG 0.8 0 0 rg 0.5 w");
    #[allow(clippy::cast_precision_loss)] // below 400
    let nth = |at: usize| at as f64;
    for row in 0..rows {
        for col in 0..cols {
            let x = nth(col) * (pw - overlap);
            let y = h - nth(row) * (ph - overlap) - ph;
            let name = format!(
                "{number} / {}-{}",
                row.saturating_add(1),
                col.saturating_add(1)
            );
            let (px, py) = (MARGIN + x * small, MARGIN + y * small);
            // the plan ends where the page ends
            let (from, to) = (py.max(MARGIN), (px + pw * small).min(MARGIN + w * small));
            let _ = writeln!(
                plan,
                "{} {} {} {} re S",
                n(px),
                n(from),
                n(to - px),
                n(py + ph * small - from)
            );
            say(&mut plan, px + 4.0, py + ph * small - 12.0, 9.0, &name);
            let mut draw = format!(
                "q {m} {m} {} {} re W n 1 0 0 1 {} {} cm /P0 Do Q\n0.5 G 0.5 g 0.3 w {m} {m} {} {} re S\n",
                n(pw),
                n(ph),
                n(MARGIN - x),
                n(MARGIN - y),
                n(pw),
                n(ph),
                m = n(MARGIN)
            );
            // here the next sheet begins
            let _ = writeln!(draw, "[3 3] 0 d");
            if col.saturating_add(1) < cols {
                let x = MARGIN + pw - overlap;
                let _ = writeln!(
                    draw,
                    "{x} {} m {x} {} l S",
                    n(MARGIN),
                    n(MARGIN + ph),
                    x = n(x)
                );
            }
            if row.saturating_add(1) < rows {
                let y = MARGIN + overlap;
                let _ = writeln!(
                    draw,
                    "{} {y} m {} {y} l S",
                    n(MARGIN),
                    n(MARGIN + pw),
                    y = n(y)
                );
            }
            say(&mut draw, MARGIN, MARGIN - 14.0, 9.0, &name);
            sheets.push(Sheet {
                wide,
                high,
                draw,
                shows: vec![drawn.form],
                links: Vec::new(),
            });
        }
    }
    sheets.insert(
        0,
        Sheet {
            wide,
            high,
            draw: plan,
            shows: vec![drawn.form],
            links: Vec::new(),
        },
    );
    Ok(sheets)
}

/// Links from page to page, as planners have them. Everything else that can
/// be clicked goes and is counted.
struct Clicks {
    /// For each page: number of the page it leads to, the place to click.
    inside: Vec<Vec<Object>>,
    outside: usize,
    fields: usize,
    others: usize,
}

fn clicks(copier: &Copier<'_>, pages: &[ObjectId], drawn: &[Drawn]) -> Clicks {
    let doc = copier.from;
    let mut out = Clicks {
        inside: Vec::new(),
        outside: 0,
        fields: 0,
        others: 0,
    };
    let at: HashMap<ObjectId, usize> = pages.iter().enumerate().map(|(n, p)| (*p, n)).collect();
    let named = names(copier);
    for (page, drawn) in pages.iter().zip(drawn) {
        let mut links = Vec::new();
        let list = doc
            .get_dictionary(*page)
            .ok()
            .and_then(|d| copier.follow(d.get(b"Annots").ok()?).ok()?.as_array().ok());
        for note in list.into_iter().flatten().take(20_000) {
            let Some(note) = copier.follow(note).ok().and_then(|o| o.as_dict().ok()) else {
                continue;
            };
            match note.get(b"Subtype").and_then(Object::as_name) {
                Ok(b"Link") => {}
                Ok(b"Widget") => {
                    out.fields = out.fields.saturating_add(1);
                    continue;
                }
                Ok(b"Popup") => continue,
                _ => {
                    out.others = out.others.saturating_add(1);
                    continue;
                }
            }
            let dest = note.get(b"Dest").ok().or_else(|| {
                let act = copier.follow(note.get(b"A").ok()?).ok()?.as_dict().ok()?;
                let goes = act.get(b"S").and_then(Object::as_name).ok()? == b"GoTo";
                goes.then(|| act.get(b"D").ok())?
            });
            let target = dest
                .and_then(|d| copier.follow(d).ok())
                .and_then(|d| match d {
                    Object::Array(_) => Some(d),
                    Object::Name(name) | Object::String(name, _) => named.get(name).copied(),
                    _ => None,
                })
                .and_then(|d| d.as_array().ok()?.first()?.as_reference().ok())
                .and_then(|id| at.get(&id));
            let (Some(target), Some(place)) = (target, place(copier, note, drawn)) else {
                out.outside = out.outside.saturating_add(1);
                continue;
            };
            let target = i64::try_from(*target).unwrap_or(i64::MAX);
            links.push(Object::Array(vec![target.into(), place]));
        }
        out.inside.push(links);
    }
    out
}

/// Where to click, on the upright page.
fn place(copier: &Copier<'_>, note: &Dictionary, drawn: &Drawn) -> Option<Object> {
    let rect = copier.follow_in(note, b"Rect")?.as_array().ok()?;
    let v: Vec<f64> = rect
        .iter()
        .filter_map(|o| o.as_float().ok().map(f64::from))
        .filter(|v| v.is_finite())
        .collect();
    let [x0, y0, x1, y1]: [f64; 4] = v.try_into().ok()?;
    let [a, b, c, d, e, f] = drawn.matrix;
    let to = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
    let ((x0, y0), (x1, y1)) = (to(x0, y0), to(x1, y1));
    let corners = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
    Some(Object::Array(corners.map(real).to_vec()))
}

impl<'a> Copier<'a> {
    fn follow_in(&self, d: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
        self.follow(d.get(key).ok()?).ok()
    }
}

/// Places with a name.
fn names<'a>(copier: &Copier<'a>) -> HashMap<Vec<u8>, &'a Object> {
    let mut out = HashMap::new();
    let Ok(catalog) = copier.from.catalog() else {
        return out;
    };
    let mut add = |name: &[u8], value: &'a Object| {
        let Ok(value) = copier.follow(value) else {
            return;
        };
        let value = match value {
            Object::Dictionary(d) => copier.follow_in(d, b"D"),
            other => Some(other),
        };
        if let Some(value) = value.filter(|_| out.len() < 100_000) {
            out.insert(name.to_vec(), value);
        }
    };
    if let Some(Object::Dictionary(old)) = copier.follow_in(catalog, b"Dests") {
        for (name, value) in old {
            add(name, value);
        }
    }
    let tree = copier
        .follow_in(catalog, b"Names")
        .and_then(|n| copier.follow_in(n.as_dict().ok()?, b"Dests"));
    let mut waiting: Vec<&Object> = tree.into_iter().collect();
    let mut seen = 0usize;
    while let Some(node) = waiting.pop() {
        seen = seen.saturating_add(1);
        let Some(node) = node.as_dict().ok().filter(|_| seen < 10_000) else {
            continue;
        };
        if let Some(Object::Array(pairs)) = copier.follow_in(node, b"Names") {
            for pair in pairs.chunks_exact(2) {
                if let [Object::String(name, _), value] = pair {
                    add(name, value);
                }
            }
        }
        if let Some(Object::Array(kids)) = copier.follow_in(node, b"Kids") {
            waiting.extend(kids.iter().filter_map(|k| copier.follow(k).ok()));
        }
    }
    out
}

/// Makes a PDF ready.
#[allow(clippy::too_many_lines)] // one step after the other
pub(crate) fn make(
    bytes: &[u8],
    title: &str,
    beside: &Beside,
    rules: &Rules,
) -> Result<Good, Said> {
    // what was sold here carries the mark of its buyer
    match capita_marks::read(bytes) {
        Ok(found) if found.payload.is_some() => {
            return Err(Said::new(
                "sold-copy",
                "this copy was sold to somebody; whoever made it uses the file it was made from",
            ))
        }
        Ok(_) => {}
        Err(e) => return Err(broken(e).into()),
    }
    let old = Document::load_mem(bytes).map_err(broken)?;
    if old.is_encrypted() || old.was_encrypted() {
        return Err(Said::new(
            "locked",
            "the PDF is locked, or forbids printing or copying; save it without protection",
        ));
    }
    let pages: Vec<ObjectId> = old.page_iter().take(PAGES.saturating_add(1)).collect();
    if pages.is_empty() {
        return Err(broken("no pages in it").into());
    }
    if pages.len() > PAGES {
        return Err(Refusal::too_much(format!("more than {PAGES} pages")).into());
    }
    let mut copier = Copier {
        from: &old,
        to: Document::with_version("1.7"),
        new_ids: HashMap::new(),
        waiting: Vec::new(),
        unpacked: 0,
    };
    let mut drawn = Vec::with_capacity(pages.len());
    for page in &pages {
        drawn.push(copier.page(*page)?);
    }
    // layers: one for each size of a pattern, to print only the own one
    let layers = old
        .catalog()
        .ok()
        .and_then(|c| c.get(b"OCProperties").ok())
        .map(|l| copier.copy(l, 0, false))
        .transpose()?;
    copier.finish()?;
    capita_safe::drawn::check(&copier.to)?;
    let clicks = clicks(&copier, &pages, &drawn);
    let base = copier.to;
    let layers = layers.as_ref();

    let own: Vec<Sheet> = drawn
        .iter()
        .zip(clicks.inside)
        .map(|(d, links)| Sheet {
            wide: d.wide,
            high: d.high,
            draw: "/P0 Do\n".into(),
            shows: vec![d.form],
            links,
        })
        .collect();
    let clean = bind(&base, layers, own, title)?;
    // what is looked at from here on is what is sold
    let inks: Vec<Option<[f64; 4]>> = {
        let pdf = Pdf::new(clean.clone()).map_err(|_| broken("it cannot be drawn"))?;
        let cache = RenderCache::new();
        let pages = pdf.pages();
        if pages.len() != drawn.len() {
            return Err(broken("it cannot be drawn").into());
        }
        pages
            .iter()
            .zip(&drawn)
            .map(|(p, d)| ink(p, &cache, d))
            .collect()
    };
    if inks.iter().all(Option::is_none) {
        return Err(Said::new("empty", "there is nothing to see on its pages"));
    }

    let mut good = Good::new(Kind::Things);
    good.fact("pages", many(drawn.len(), "page"));
    let sizes: HashSet<(String, String)> = drawn
        .iter()
        .map(|d| (format!("{:.0}", d.wide / MM), format!("{:.0}", d.high / MM)))
        .collect();
    if let (1, Some((w, h))) = (sizes.len(), sizes.iter().next()) {
        good.fact("size", format!("{w} \u{d7} {h} mm"));
    }
    // a page that is larger than both papers is cut into sheets
    let slack = -2.0 * MM;
    let large = drawn
        .iter()
        .any(|d| !on(A4, d.wide, d.high, slack) && !on(LETTER, d.wide, d.high, slack));
    let measured = large || beside.true_size;
    for paper in [A4, LETTER] {
        let covered = drawn.iter().all(|d| on(paper, d.wide, d.high, slack));
        if covered && !measured {
            continue;
        }
        // where nothing is seen the page counts all the same: it is the back
        // of another, or so pale that only a printer shows it
        let middle = |d: &Drawn| {
            let (x, y) = (d.wide / 2.0, d.high / 2.0);
            [x, y, x, y]
        };
        let all: Vec<(&Drawn, [f64; 4])> = drawn
            .iter()
            .zip(&inks)
            .map(|(d, i)| (d, i.unwrap_or_else(|| middle(d))))
            .collect();
        let fits = |area: &[f64; 4]| on(paper, area[2] - area[0], area[3] - area[1], 2.0 * EDGE);
        if !measured && !all.iter().all(|(_, a)| fits(a)) {
            good.note(
                "other-paper",
                format!(
                    "no {} version: something on the pages reaches too close to their edge. With 15 mm white on each side it fits both papers",
                    paper.name
                ),
            );
            continue;
        }
        let mut sheets = Vec::new();
        if measured && inks.iter().flatten().any(fits) {
            let mut draw = String::new();
            lines_to_measure(&mut draw, MARGIN, paper.high - MARGIN);
            sheets.push(Sheet {
                wide: paper.wide,
                high: paper.high,
                draw,
                shows: Vec::new(),
                links: Vec::new(),
            });
        }
        for (at, (d, area)) in all.iter().enumerate() {
            if fits(area) {
                sheets.push(centred(paper, d, *area));
            } else {
                let overlap = f64::from(rules.overlap) * MM;
                let number = at.saturating_add(1);
                sheets.extend(tiled(paper, d, overlap, number)?);
            }
            if sheets.len() > SHEETS.saturating_add(PAGES) {
                return Err(Refusal::too_much("sheets of paper").into());
            }
        }
        good.fact(
            if paper.a4 { "a4" } else { "letter" },
            format!("{} of {}", many(sheets.len(), "sheet"), paper.name),
        );
        good.files.push(Made::new(
            if paper.a4 { Role::A4 } else { Role::Letter },
            "pdf",
            "application/pdf",
            bind(&base, layers, sheets, title)?,
        ));
    }
    let role = if large { Role::OnePiece } else { Role::Work };
    let made = Made::new(role, "pdf", "application/pdf", clean);
    if large {
        good.files.push(made);
    } else {
        good.files.insert(0, made);
    }
    if clicks.outside > 0 {
        good.note(
            "links",
            format!(
                "{} out of the file gone; links from page to page stay",
                many(clicks.outside, "link")
            ),
        );
    }
    if clicks.fields > 0 {
        good.note(
            "fields",
            format!("{} fields to fill in are gone; for a form offer a letter or a table (ODT, DOCX, ODS, XLSX)", clicks.fields),
        );
    }
    if clicks.others > 0 {
        good.note(
            "remarks",
            format!(
                "{} remarks and other things laid over the pages are gone",
                clicks.others
            ),
        );
    }
    Ok(good)
}
