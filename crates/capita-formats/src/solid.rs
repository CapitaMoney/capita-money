// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! 3D prints: STL and 3MF. Programs for one printer (G-code) are not taken:
//! they can damage another printer.
//!
//! The model is read as triangles and written anew. What a program for
//! slicing kept beside it (settings, orders, pictures, the name of the
//! user) goes.
#![allow(clippy::float_arithmetic)] // corners of a model are decimal numbers

use crate::{many, Good, Kind, Made, Role, Said};
use capita_safe::xml::{walk, Part, Tag, Writer};
use capita_safe::zipped::{zip, Piece};
use capita_safe::{count, le32, quoted, Refusal};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Most triangles of a model.
const TRIANGLES: usize = 5_000_000;
/// Farthest corner from the middle, in millimetres: no printer is 10 m wide.
const FAR: f32 = 10_000.0;

type Corner = [f32; 3];

/// `true` if the bytes are a model in STL, as numbers or as words.
#[must_use]
pub fn is_stl(bytes: &[u8]) -> bool {
    binary_len(bytes).is_some() || is_words(bytes)
}

/// The number of triangles, if the length fits it exactly.
fn binary_len(bytes: &[u8]) -> Option<usize> {
    let n = usize::try_from(le32(bytes, 80)?).ok()?;
    let len = n.checked_mul(50)?.checked_add(84)?;
    // some programs add a few empty bytes
    let rest = bytes.get(len..)?;
    (n > 0 && rest.len() < 512 && rest.iter().all(|b| *b == 0)).then_some(n)
}

fn is_words(bytes: &[u8]) -> bool {
    let start = bytes.get(..bytes.len().min(2_048)).unwrap_or_default();
    start.starts_with(b"solid") && start.windows(5).any(|w| w == b"facet")
}

fn sound(corner: Corner) -> Result<Corner, Refusal> {
    if corner.iter().all(|n| n.is_finite() && n.abs() <= FAR) {
        return Ok(corner);
    }
    Err(Refusal::damaged("a corner of the model lies nowhere"))
}

fn number(text: &str) -> Result<f32, Refusal> {
    text.trim()
        .parse()
        .map_err(|_| Refusal::damaged(format!("no number: {}", quoted(text))))
}

fn read_stl(bytes: &[u8]) -> Result<Vec<[Corner; 3]>, Refusal> {
    let mut out = Vec::new();
    if let Some(n) = binary_len(bytes) {
        if n > TRIANGLES {
            return Err(Refusal::too_much("triangles in a model"));
        }
        let body = bytes.get(84..).unwrap_or_default();
        for piece in body.chunks_exact(50).take(n) {
            let mut corners = [[0f32; 3]; 3];
            // twelve bytes of direction first; it follows from the corners
            let mut numbers = piece
                .get(12..48)
                .unwrap_or_default()
                .chunks_exact(4)
                .filter_map(|b| b.try_into().ok().map(f32::from_le_bytes));
            for corner in &mut corners {
                for at in corner.iter_mut() {
                    *at = numbers.next().unwrap_or(f32::NAN);
                }
                sound(*corner)?;
            }
            out.push(corners);
        }
        return Ok(out);
    }
    let text = std::str::from_utf8(bytes).map_err(Refusal::damaged)?;
    let mut corners: Vec<Corner> = Vec::with_capacity(3);
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("vertex") => {
                let mut corner = [0f32; 3];
                for at in &mut corner {
                    *at = number(words.next().unwrap_or_default())?;
                }
                corners.push(sound(corner)?);
            }
            Some("endloop") => {
                let three: [Corner; 3] = corners
                    .as_slice()
                    .try_into()
                    .map_err(|_| Refusal::damaged("a side of the model is no triangle"))?;
                corners.clear();
                out.push(three);
                if out.len() > TRIANGLES {
                    return Err(Refusal::too_much("triangles in a model"));
                }
            }
            _ => {}
        }
    }
    if out.is_empty() || !corners.is_empty() {
        return Err(Refusal::damaged("no triangles in it"));
    }
    Ok(out)
}

fn minus(a: Corner, b: Corner) -> Corner {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax - bx, ay - by, az - bz]
}

/// The direction a triangle looks.
fn direction([a, b, c]: [Corner; 3]) -> Corner {
    let ([ux, uy, uz], [vx, vy, vz]) = (minus(b, a), minus(c, a));
    let n = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    let len = n.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len > 0.0 && len.is_finite() {
        n.map(|x| x / len)
    } else {
        [0.0; 3]
    }
}

fn write_stl(triangles: &[[Corner; 3]]) -> Vec<u8> {
    let mut out = vec![b' '; 80];
    let n = u32::try_from(triangles.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&n.to_le_bytes());
    for t in triangles {
        for corner in std::iter::once(&direction(*t)).chain(t) {
            for at in corner {
                // -0.0 and 0.0 are the same corner
                out.extend_from_slice(&(at + 0.0).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

/// How far a model reaches.
#[derive(Clone, Copy)]
struct Reach {
    low: Corner,
    high: Corner,
}

impl Reach {
    const NONE: Self = Self {
        low: [f32::INFINITY; 3],
        high: [f32::NEG_INFINITY; 3],
    };

    fn add(&mut self, corner: Corner) {
        for ((low, high), at) in self.low.iter_mut().zip(&mut self.high).zip(corner) {
            *low = low.min(at);
            *high = high.max(at);
        }
    }

    fn size(self) -> Corner {
        minus(self.high, self.low)
    }
}

/// Size, triangles, holes: the same words for both formats.
fn describe(good: &mut Good, triangles: usize, reach: Reach, open: usize, guessed: bool) {
    let [x, y, z] = reach.size();
    good.fact("size", format!("{x:.1} \u{d7} {y:.1} \u{d7} {z:.1} mm"));
    good.fact("triangles", format!("{triangles} triangles"));
    let largest = x.max(y).max(z);
    if guessed && largest < 1.0 {
        good.note(
            "tiny",
            "less than a millimetre in size: it was probably drawn in metres or inches; STL counts in millimetres",
        );
    }
    if largest > 1_000.0 {
        good.note("huge", "larger than a metre: few printers can make it");
    }
    if open > 0 {
        good.note(
            "holes",
            format!("the surface has holes ({open} open edges); some printers will refuse it or fill it wrongly"),
        );
    }
}

/// Edges that do not lie between exactly two triangles.
fn open_edges(triangles: impl Iterator<Item = [u32; 3]>) -> usize {
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    for [a, b, c] in triangles {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let (key, one) = if from < to {
                ((from, to), 1)
            } else {
                ((to, from), -1)
            };
            let sum = edges.entry(key).or_insert(0);
            *sum = sum.saturating_add(one);
        }
    }
    edges.values().filter(|n| **n != 0).count()
}

/// Makes a model in STL ready.
pub(crate) fn stl(bytes: &[u8]) -> Result<Good, Said> {
    let triangles = read_stl(bytes)?;
    let mut reach = Reach::NONE;
    let mut numbers: HashMap<[u32; 3], u32> = HashMap::new();
    let mut named = Vec::with_capacity(triangles.len());
    for t in &triangles {
        named.push(t.map(|corner| {
            reach.add(corner);
            let next = u32::try_from(numbers.len()).unwrap_or(u32::MAX);
            *numbers
                .entry(corner.map(|n| (n + 0.0).to_bits()))
                .or_insert(next)
        }));
    }
    let mut good = Good::new(Kind::Things);
    describe(
        &mut good,
        triangles.len(),
        reach,
        open_edges(named.into_iter()),
        true,
    );
    good.files.push(Made::new(
        Role::Work,
        "stl",
        "model/stl",
        write_stl(&triangles),
    ));
    Ok(good)
}

/// What a 3MF is made of.
#[derive(Default)]
struct Object {
    corners: Vec<Corner>,
    /// Three corners and the colour of each triangle.
    triangles: Vec<([u32; 3], Option<Colour>)>,
    /// Objects it is put together from, and where they lie.
    parts: Vec<(Name, Option<[f32; 12]>)>,
    colour: Option<Colour>,
    /// What it is for, as 3MF calls it.
    what: &'static str,
}

/// Which piece of the archive, which number in it.
type Name = (usize, u32);
/// A colour: list and place in it.
type Colour = (Name, u32);

#[derive(Default)]
struct Model {
    objects: BTreeMap<Name, Object>,
    /// Lists of colours: name and `#RRGGBB[AA]`.
    colours: BTreeMap<Name, Vec<(String, String)>>,
    /// What lies on the plate.
    items: Vec<(Name, Option<[f32; 12]>)>,
    unit: String,
    title: Option<String>,
    /// Parts that are not to be printed.
    beside: u64,
    /// Something was painted on it.
    painted: bool,
    /// A program for printing left its settings.
    settings: bool,
}

fn whole(tag: &Tag, name: &str) -> Result<u32, Refusal> {
    tag.get(name)
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| Refusal::damaged(format!("{} without {name}", quoted(tag.local()))))
}

fn whole_or(tag: &Tag, name: &str) -> Result<Option<u32>, Refusal> {
    if tag.get(name).is_none() {
        return Ok(None);
    }
    whole(tag, name).map(Some)
}

fn place(tag: &Tag) -> Result<Option<[f32; 12]>, Refusal> {
    let Some(text) = tag.get("transform") else {
        return Ok(None);
    };
    let numbers: Vec<f32> = text
        .split_whitespace()
        .map(number)
        .collect::<Result<_, _>>()?;
    let numbers: [f32; 12] = numbers
        .try_into()
        .map_err(|_| Refusal::damaged("a place that is none"))?;
    if numbers.iter().all(|n| n.is_finite() && n.abs() <= FAR) {
        Ok(Some(numbers))
    } else {
        Err(Refusal::damaged("a part of the model lies nowhere"))
    }
}

/// Reads one piece of a model into the whole.
fn read_model(
    at: usize,
    bytes: &[u8],
    main: bool,
    find: &dyn Fn(&str) -> Option<usize>,
    model: &mut Model,
) -> Result<(), Refusal> {
    // the object or list of colours that is open
    let mut object: Option<(u32, Object)> = None;
    let mut colours: Option<(u32, Vec<(String, String)>)> = None;
    let mut path: Vec<String> = Vec::new();
    let mut title: Option<String> = None;
    let name_of = |tag: &Tag, number: u32| -> Result<Name, Refusal> {
        let piece = match tag.get("path") {
            None => at,
            Some(p) => find(p).ok_or_else(|| Refusal::damaged("a part of the model is missing"))?,
        };
        Ok((piece, number))
    };
    walk(bytes, &mut |part| {
        let tag = match part {
            Part::Open(tag) => tag,
            Part::Text(t) => {
                if let Some(title) = title.as_mut().filter(|t| t.len() < 200) {
                    title.push_str(t);
                }
                return Ok(());
            }
            Part::Close => {
                match path.pop().as_deref() {
                    Some("object") => {
                        if let Some((id, o)) = object.take() {
                            let twice = model.objects.insert((at, id), o).is_some();
                            if twice {
                                return Err(Refusal::damaged("two parts with one number"));
                            }
                        }
                    }
                    Some("basematerials" | "colorgroup") => {
                        if let Some((id, c)) = colours.take() {
                            model.colours.insert((at, id), c);
                        }
                    }
                    Some("metadata") => {
                        if let Some(t) = title.take() {
                            model.title.get_or_insert(t);
                        }
                    }
                    _ => {}
                }
                return Ok(());
            }
        };
        let name = tag.local().to_owned();
        let above = path.last().map(String::as_str).unwrap_or_default();
        match name.as_str() {
            "model" => {
                extensions(tag)?;
                let unit = tag.get("unit").unwrap_or("millimeter");
                if main {
                    model.unit = unit.to_owned();
                } else if unit != model.unit {
                    return Err(Refusal::damaged("parts that count in other units"));
                }
            }
            "metadata" if main && above == "model" && tag.get("name") == Some("Title") => {
                title = Some(String::new());
            }
            "object" if object.is_none() => {
                let mut o = Object {
                    what: what_for(tag)?,
                    ..Object::default()
                };
                if let Some(list) = whole_or(tag, "pid")? {
                    o.colour = Some(((at, list), whole_or(tag, "pindex")?.unwrap_or(0)));
                }
                object = Some((whole(tag, "id")?, o));
            }
            "vertex" => {
                let mut corner = [0f32; 3];
                for (at, axis) in corner.iter_mut().zip(["x", "y", "z"]) {
                    *at = number(tag.get(axis).unwrap_or_default())?;
                }
                if let Some((_, o)) = &mut object {
                    if o.corners.len() >= TRIANGLES {
                        return Err(Refusal::too_much("corners in a model"));
                    }
                    // inches and metres are larger numbers of millimetres;
                    // the limit is meant roughly
                    o.corners.push(sound(corner)?);
                }
            }
            "triangle" => {
                // painted by hand in the program that prints
                model.painted |= tag.plain().any(|(n, _)| {
                    n.starts_with("paint") || n.contains("segmentation") || n.starts_with("custom_")
                });
                if let Some((_, o)) = &mut object {
                    let corners = [whole(tag, "v1")?, whole(tag, "v2")?, whole(tag, "v3")?];
                    let list = whole_or(tag, "pid")?.map(|l| (at, l));
                    let list = list.or_else(|| o.colour.map(|(l, _)| l));
                    let colour = list.zip(whole_or(tag, "p1")?);
                    if o.triangles.len() >= TRIANGLES {
                        return Err(Refusal::too_much("triangles in a model"));
                    }
                    o.triangles.push((corners, colour));
                }
            }
            "component" => {
                let part = (name_of(tag, whole(tag, "objectid")?)?, place(tag)?);
                if let Some((_, o)) = &mut object {
                    if o.parts.len() >= 10_000 {
                        return Err(Refusal::too_much("parts of a model"));
                    }
                    o.parts.push(part);
                }
            }
            "item" if main && above == "build" => {
                if model.items.len() >= 10_000 {
                    return Err(Refusal::too_much("parts of a model"));
                }
                if matches!(tag.get("printable"), Some("0" | "false")) {
                    model.beside = model.beside.saturating_add(1);
                } else {
                    let item = (name_of(tag, whole(tag, "objectid")?)?, place(tag)?);
                    model.items.push(item);
                }
            }
            "basematerials" | "colorgroup" => colours = Some((whole(tag, "id")?, Vec::new())),
            "base" | "color" => {
                let shown = tag
                    .get("displaycolor")
                    .or_else(|| tag.get("color"))
                    .unwrap_or_default();
                let good = shown.strip_prefix('#').is_some_and(|c| {
                    matches!(c.len(), 6 | 8) && c.bytes().all(|b| b.is_ascii_hexdigit())
                });
                if !good {
                    return Err(Refusal::damaged("a colour that is none"));
                }
                if let Some((_, list)) = &mut colours {
                    if list.len() >= 100_000 {
                        return Err(Refusal::too_much("colours of a model"));
                    }
                    let called: String = tag
                        .get("name")
                        .unwrap_or("colour")
                        .chars()
                        .take(100)
                        .collect();
                    list.push((called, shown.to_owned()));
                }
            }
            _ => {}
        }
        path.push(name);
        Ok(())
    })
}

/// What an object is for: the thing itself, or something that holds it up.
fn what_for(tag: &Tag) -> Result<&'static str, Refusal> {
    let said = tag.get("type").unwrap_or("model");
    ["model", "solidsupport", "support", "surface", "other"]
        .into_iter()
        .find(|k| *k == said)
        .ok_or_else(|| Refusal::damaged("a part that is nothing known"))
}

/// Refuses a model that says it cannot be read without something that is not
/// known here: it would become another thing.
fn extensions(tag: &Tag) -> Result<(), Refusal> {
    let known = [
        "http://schemas.microsoft.com/3dmanufacturing/production/2015/06",
        "http://schemas.microsoft.com/3dmanufacturing/material/2015/02",
    ];
    let needed = tag.get("requiredextensions").unwrap_or_default();
    for prefix in needed.split_whitespace() {
        let name = format!("xmlns:{prefix}");
        let means = tag.attributes.iter().find(|(n, _)| *n == name);
        if !means.is_some_and(|(_, v)| known.contains(&v.as_str())) {
            return Err(Refusal::new(
                "extension",
                format!(
                    "the model needs something that is not known here: {}; export it as a plain 3MF or STL",
                    quoted(means.map_or(prefix, |(_, v)| v.as_str()))
                ),
            ));
        }
    }
    Ok(())
}

/// Refuses parts that cut a hole or only change how something is printed:
/// programs for printing say so beside the model, and without their word the
/// hole becomes solid.
fn whole_parts(settings: &Piece) -> Result<(), Refusal> {
    walk(&settings.bytes, &mut |part| {
        let Part::Open(tag) = part else { return Ok(()) };
        let kind = match (tag.local(), tag.get("key")) {
            ("part", _) => tag.get("subtype"),
            ("metadata", Some("volume_type" | "subtype")) => tag.get("value"),
            ("metadata", Some("modifier")) if tag.get("value") == Some("1") => Some("modifier"),
            _ => None,
        };
        match kind {
            None | Some("normal_part" | "ModelPart") => Ok(()),
            Some(_) => Err(Refusal::new(
                "cut-outs",
                "the model has parts that cut a hole or only change how others are printed; they would become solid. Cut them out in your program (\u{201e}Mesh boolean\u{201c}), or export it as STL",
            )),
        }
    })
}

/// Objects in an order in which each comes after what it is made of.
fn in_order(model: &Model) -> Result<Vec<Name>, Refusal> {
    fn visit(
        name: Name,
        model: &Model,
        done: &mut BTreeSet<Name>,
        open: &mut Vec<Name>,
        out: &mut Vec<Name>,
    ) -> Result<(), Refusal> {
        if done.contains(&name) {
            return Ok(());
        }
        if open.contains(&name) || open.len() > 32 {
            return Err(Refusal::damaged("a part that is made of itself"));
        }
        let object = model
            .objects
            .get(&name)
            .ok_or_else(|| Refusal::damaged("a part of the model is missing"))?;
        open.push(name);
        for (part, _) in &object.parts {
            visit(*part, model, done, open, out)?;
        }
        open.pop();
        done.insert(name);
        out.push(name);
        Ok(())
    }
    let (mut done, mut out) = (BTreeSet::new(), Vec::new());
    for (item, _) in &model.items {
        visit(*item, model, &mut done, &mut Vec::new(), &mut out)?;
    }
    Ok(out)
}

fn moved(corner: Corner, place: Option<[f32; 12]>) -> Corner {
    let Some([a, b, c, d, e, f, g, h, i, x0, y0, z0]) = place else {
        return corner;
    };
    let [x, y, z] = corner;
    [
        x * a + y * d + z * g + x0,
        x * b + y * e + z * h + y0,
        x * c + y * f + z * i + z0,
    ]
}

/// Eight corners of a box, for the size of a part that lies turned.
fn corners(r: Reach) -> impl Iterator<Item = Corner> {
    let ([x0, y0, z0], [x1, y1, z1]) = (r.low, r.high);
    [x0, x1].into_iter().flat_map(move |x| {
        [y0, y1]
            .into_iter()
            .flat_map(move |y| [z0, z1].into_iter().map(move |z| [x, y, z]))
    })
}

fn placed(place: Option<[f32; 12]>) -> Option<String> {
    place.map(|p| {
        let words: Vec<String> = p.iter().map(ToString::to_string).collect();
        words.join(" ")
    })
}

const CORE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#;
const RELATIONS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;

/// Makes a model in 3MF ready.
pub(crate) fn three_mf(pieces: &[Piece]) -> Result<Good, Said> {
    let same = |a: &str, b: &str| {
        a.trim_start_matches('/')
            .eq_ignore_ascii_case(b.trim_start_matches('/'))
    };
    let find = |name: &str| pieces.iter().position(|p| same(&p.name, name));
    // the list at the root says which model is the main one
    let mut main = None;
    if let Some(list) = pieces.iter().find(|p| same(&p.name, "_rels/.rels")) {
        walk(&list.bytes, &mut |part| {
            if let Part::Open(tag) = part {
                let model = tag.get("Type").is_some_and(|t| t.ends_with("/3dmodel"));
                if model {
                    main = tag.get("Target").and_then(find);
                }
            }
            Ok(())
        })?;
    }
    let main = main
        .or_else(|| find("3D/3dmodel.model"))
        .ok_or_else(|| Refusal::damaged("no model in it"))?;
    let mut model = Model::default();
    let is_model = |p: &Piece| p.name.to_ascii_lowercase().ends_with(".model");
    let others = pieces
        .iter()
        .enumerate()
        .filter(|(n, p)| *n != main && is_model(p));
    for (at, piece) in pieces
        .iter()
        .enumerate()
        .filter(|(n, _)| *n == main)
        .chain(others)
    {
        read_model(at, &piece.bytes, at == main, &find, &mut model)?;
    }
    for p in pieces {
        let small = p.name.to_ascii_lowercase();
        if small.ends_with("model_settings.config") || small.ends_with("slic3r_pe_model.config") {
            whole_parts(p)?;
        }
        model.settings |= small.ends_with(".config");
    }
    if model.items.is_empty() {
        return Err(Refusal::damaged("nothing lies on the plate").into());
    }
    let order = in_order(&model)?;
    write_3mf(&model, &order)
}

fn write_3mf(model: &Model, order: &[Name]) -> Result<Good, Said> {
    let millimetres = match model.unit.as_str() {
        "micron" => 0.001,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1_000.0,
        _ => return Err(Refusal::damaged("a unit nobody knows").into()),
    };
    let mut numbers: BTreeMap<Name, String> = BTreeMap::new();
    let mut lists: BTreeMap<Name, String> = BTreeMap::new();
    let mut next = 0u32;
    let mut number = || {
        next = next.saturating_add(1);
        next.to_string()
    };
    let mut w = Writer::new();
    w.open("model", [("unit", model.unit.as_str()), ("xmlns", CORE)]);
    if let Some(title) = model.title.as_deref().filter(|t| !t.trim().is_empty()) {
        w.leaf("metadata", [("name", "Title")], title.trim());
    }
    w.open("resources", []);
    let used: BTreeSet<Name> = order
        .iter()
        .filter_map(|n| model.objects.get(n))
        .flat_map(|o| {
            let each = o.triangles.iter().filter_map(|(_, c)| c.map(|(l, _)| l));
            each.chain(o.colour.map(|(l, _)| l))
        })
        .collect();
    for list in used {
        // pictures on the surface and mixtures are not kept, their part is grey
        let Some(colours) = model.colours.get(&list).filter(|c| !c.is_empty()) else {
            continue;
        };
        let id = number();
        w.open("basematerials", [("id", id.as_str())]);
        for (name, shown) in colours {
            w.leaf(
                "base",
                [("name", name.as_str()), ("displaycolor", shown.as_str())],
                "",
            );
        }
        w.close();
        lists.insert(list, id);
    }
    let known = |c: Option<Colour>| {
        c.and_then(|(list, at)| {
            let there = model.colours.get(&list)?.len() > usize::try_from(at).ok()?;
            there.then(|| Some((lists.get(&list)?.as_str(), at.to_string())))?
        })
    };
    let (mut triangles, mut open) = (0u64, 0usize);
    let mut sizes: BTreeMap<Name, (Reach, u64)> = BTreeMap::new();
    let mut lost_colours = false;
    for name in order {
        let Some(o) = model.objects.get(name) else {
            continue;
        };
        let id = number();
        let colour = known(o.colour);
        lost_colours |= o.colour.is_some() && colour.is_none();
        let mut attributes = vec![("id", id.as_str()), ("type", o.what)];
        if let Some((list, at)) = &colour {
            attributes.extend([("pid", *list), ("pindex", at.as_str())]);
        }
        w.open("object", attributes);
        let mut reach = Reach::NONE;
        let mut inside = count(o.triangles.len());
        if o.parts.is_empty() {
            if o.triangles.is_empty() {
                return Err(Refusal::damaged("a part without a surface").into());
            }
            w.open("mesh", []);
            w.open("vertices", []);
            for corner in &o.corners {
                reach.add(*corner);
                let [x, y, z] = corner.map(|n| n.to_string());
                w.leaf("vertex", [("x", x.as_str()), ("y", &y), ("z", &z)], "");
            }
            w.close();
            w.open("triangles", []);
            for (corners, colour) in &o.triangles {
                let there = corners
                    .iter()
                    .all(|c| usize::try_from(*c).is_ok_and(|c| c < o.corners.len()));
                if !there {
                    return Err(Refusal::damaged("a triangle without corners").into());
                }
                let [a, b, c] = corners.map(|n| n.to_string());
                let mut attributes = vec![("v1", a.as_str()), ("v2", &b), ("v3", &c)];
                let shown = known(*colour);
                lost_colours |= colour.is_some() && shown.is_none();
                if let Some((list, at)) = &shown {
                    attributes.extend([("pid", *list), ("p1", at.as_str())]);
                }
                w.leaf("triangle", attributes, "");
            }
            w.close();
            w.close();
            open = open.saturating_add(open_edges(o.triangles.iter().map(|(c, _)| *c)));
        } else {
            w.open("components", []);
            for (part, place) in &o.parts {
                let called = numbers.get(part).map(String::as_str).unwrap_or_default();
                let place_text = placed(*place);
                let mut attributes = vec![("objectid", called)];
                attributes.extend(place_text.as_deref().map(|p| ("transform", p)));
                w.leaf("component", attributes, "");
                if let Some((r, n)) = sizes.get(part) {
                    corners(*r).for_each(|c| reach.add(moved(c, *place)));
                    inside = inside.saturating_add(*n);
                }
            }
            w.close();
        }
        w.close();
        sizes.insert(*name, (reach, inside));
        numbers.insert(*name, id);
    }
    w.close();
    w.open("build", []);
    let mut all = Reach::NONE;
    for (item, place) in &model.items {
        let called = numbers.get(item).map(String::as_str).unwrap_or_default();
        let place_text = placed(*place);
        let mut attributes = vec![("objectid", called)];
        attributes.extend(place_text.as_deref().map(|p| ("transform", p)));
        w.leaf("item", attributes, "");
        if let Some((r, n)) = sizes.get(item) {
            corners(*r).for_each(|c| all.add(moved(c, *place)));
            triangles = triangles.saturating_add(*n);
        }
    }
    let piece = |name: &str, bytes: Vec<u8>| Piece {
        name: name.into(),
        bytes,
    };
    let bytes = zip(&[
        piece("[Content_Types].xml", TYPES.into()),
        piece("_rels/.rels", RELATIONS.into()),
        piece("3D/3dmodel.model", w.done()),
    ])?;
    let in_mm = Reach {
        low: all.low.map(|n| n * millimetres),
        high: all.high.map(|n| n * millimetres),
    };
    let mut good = Good::new(Kind::Things);
    describe(&mut good, capita_safe::index(triangles), in_mm, open, false);
    good.fact(
        "parts",
        format!("{} on the plate", many(model.items.len(), "part")),
    );
    if lost_colours {
        good.note(
            "colours",
            "pictures and mixtures of colours on the surface are not kept",
        );
    }
    if model.painted {
        good.note(
            "paint",
            "what was painted on it in a program for printing (colours, supports, seams) is gone",
        );
    }
    if model.settings {
        good.note(
            "settings",
            "the settings of the program for printing are gone; say in the description how to print it",
        );
    }
    if model.beside > 0 {
        good.note(
            "beside",
            format!(
                "{} marked as not to be printed left out",
                many(capita_safe::index(model.beside), "part")
            ),
        );
    }
    good.files
        .push(Made::new(Role::Work, "3mf", "model/3mf", bytes));
    Ok(good)
}
