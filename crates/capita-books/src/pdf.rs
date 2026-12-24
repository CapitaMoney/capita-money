// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Text out of a PDF.
//!
//! A PDF knows no words and no paragraphs, only where each letter stands.
//! They are put together again from their places: letters on one height are
//! a line, lines close to each other a paragraph, greater letters a
//! heading. What repeats in the margins of the pages stands there once.
//! A page whose letters cannot be read (a scan, letters without meaning,
//! writing from right to left, whose order is lost) stays a picture. The
//! pages are drawn, never run: a script in a PDF is not even read.

// Places on a page are measured, not counted: nothing here is money.
#![allow(clippy::float_arithmetic)]

use crate::draft::{line, Draft};
use crate::model::{Block, Finding, Lost, Picture, Run};
use crate::picture;
use hayro::hayro_interpret::font::Glyph;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::kurbo::{Affine, BezPath, Point, Rect};
use hayro::{render, RenderCache, RenderSettings};
use image::{DynamicImage, GrayImage, RgbImage};
use std::collections::{BTreeMap, BTreeSet};

/// Most pages of one file.
const PAGES: usize = 3_000;
/// Pages kept as pictures are drawn at 200 dots an inch.
const DOTS: f64 = 200.0 / 72.0;
/// Fewer readable letters than this beside a picture, and the page is a
/// scan with a number on it.
const FEW: usize = 25;
/// Part of the page's height that is margin, above and below.
const MARGIN: f64 = 0.08;
/// Pieces of lines on a page from which on they are a drawing.
const DRAWING: usize = 300;

struct Letter {
    text: String,
    x: f64,
    y: f64,
    end: f64,
    size: f64,
}

/// Looks at a page and notes what stands where.
#[derive(Default)]
struct Look {
    letters: Vec<Letter>,
    /// letters nobody can tell
    unread: usize,
    /// letters that run up or down
    sideways: usize,
    pictures: Vec<Rect>,
    strokes: usize,
}

impl<'a> Device<'a> for Look {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, path: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {
        self.strokes = self.strokes.saturating_add(path.elements().len());
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    #[allow(clippy::arithmetic_side_effects)] // places, in floating point
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        page: Affine,
        place: Affine,
        _: &Paint<'a>,
        mode: &GlyphDrawMode,
    ) {
        // the words under a scan are a guess of the scanner
        if matches!(mode, GlyphDrawMode::Invisible) {
            return;
        }
        let text = match glyph.as_unicode() {
            // the dots of Word's lists, in its fonts Symbol and Wingdings
            Some(BfString::Char('\u{f0b7}' | '\u{f0a7}')) => "•".into(),
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => String::new(),
        };
        let told = !text.is_empty()
            && text
                .chars()
                .all(|c| !c.is_control() && !matches!(u32::from(c), 0xe000..=0xf8ff | 0xfffd));
        let Glyph::Outline(outline) = glyph else {
            self.unread = self.unread.saturating_add(1);
            return;
        };
        if !told {
            self.unread = self.unread.saturating_add(1);
            return;
        }
        let at = page * place;
        let start = at * Point::ZERO;
        let up = at * Point::new(0.0, 1000.0);
        let wide = f64::from(outline.advance_width().unwrap_or(500.0));
        let end = at * Point::new(wide, 0.0);
        let size = start.distance(up);
        if !size.is_finite() || size <= 0.0 {
            return;
        }
        let level = (end.y - start.y).abs() <= (end.x - start.x).abs() * 0.2;
        if !level && wide > 0.0 {
            if !text.trim().is_empty() {
                self.sideways = self.sideways.saturating_add(1);
            }
            return;
        }
        self.letters.push(Letter {
            text: ligature(text),
            x: start.x,
            y: start.y,
            end: end.x,
            size,
        });
    }
    fn draw_image(&mut self, picture: Image<'a, '_>, at: Affine) {
        let (w, h) = match &picture {
            Image::Raster(r) => (r.width(), r.height()),
            Image::Stencil(s) => (s.width(), s.height()),
        };
        let own = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        self.pictures.push(at.transform_rect_bbox(own));
    }
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn ligature(text: String) -> String {
    let whole = |c| match c {
        '\u{fb00}' => Some("ff"),
        '\u{fb01}' => Some("fi"),
        '\u{fb02}' => Some("fl"),
        '\u{fb03}' => Some("ffi"),
        '\u{fb04}' => Some("ffl"),
        '\u{fb05}' | '\u{fb06}' => Some("st"),
        _ => None,
    };
    match text.chars().next().and_then(whole) {
        Some(letters) => letters.to_owned(),
        None => text,
    }
}

fn from_right(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff)
}

#[derive(Clone, Debug)]
struct Line {
    text: String,
    x: f64,
    end: f64,
    y: f64,
    size: f64,
}

/// Letters in the order of the file, as lines.
fn lines(letters: &[Letter]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut before: Option<&Letter> = None;
    for l in letters {
        // heavy letters are sometimes one letter printed twice
        let twice = before.is_some_and(|b| {
            b.text == l.text && (b.x - l.x).abs() < l.size * 0.1 && (b.y - l.y).abs() < l.size * 0.1
        });
        before = Some(l);
        if twice {
            continue;
        }
        let same = out
            .last_mut()
            .filter(|o| (o.y - l.y).abs() < o.size.max(l.size) * 0.45)
            .filter(|o| l.x > o.end - l.size * 0.6);
        match same {
            Some(o) => {
                if l.x - o.end > l.size * 0.15 && !o.text.ends_with(' ') {
                    o.text.push(' ');
                }
                o.text.push_str(&l.text);
                o.end = o.end.max(l.end);
                if l.size > o.size {
                    (o.size, o.y) = (l.size, l.y);
                }
            }
            None => out.push(Line {
                text: l.text.clone(),
                x: l.x,
                end: l.end,
                y: l.y,
                size: l.size,
            }),
        }
    }
    out.retain(|o| !o.text.trim().is_empty());
    out
}

/// A page that was looked at.
enum Seen {
    Empty,
    Text {
        lines: Vec<Line>,
        /// Places of pictures between them.
        shown: Vec<Rect>,
        /// What has no place in a book.
        lost: Vec<Lost>,
        /// Height of the page.
        high: f64,
    },
    Scan,
}

fn size_of(page: &Page<'_>) -> (f64, f64) {
    let (w, h) = page.render_dimensions();
    (f64::from(w), f64::from(h))
}

fn look<'a>(page: &'a Page<'a>, cache: &InterpreterCache<'a>) -> Seen {
    let (w, h) = size_of(page);
    let area = w * h;
    let mut look = Look::default();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, w, h),
        cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    interpret_page(page, &mut context, &mut look);
    let whole = Rect::new(0.0, 0.0, w, h);
    let pictures: Vec<Rect> = look
        .pictures
        .iter()
        .map(|r| r.intersect(whole))
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        .collect();
    let covered: f64 = pictures.iter().map(Rect::area).sum();
    let told = look
        .letters
        .iter()
        .filter(|l| !l.text.trim().is_empty())
        .count();
    let backwards = look
        .letters
        .iter()
        .filter(|l| l.text.chars().any(from_right))
        .count();
    if told == 0
        && look.unread == 0
        && look.sideways == 0
        && pictures.is_empty()
        && look.strokes < 8
    {
        return Seen::Empty;
    }
    if told == 0
        || look.unread.saturating_mul(10) > told
        || backwards.saturating_mul(3) > told
        || look.sideways.saturating_mul(3) > told
        || (told < FEW && covered > area * 0.3)
    {
        return Seen::Scan;
    }
    let mut drawing = look.strokes > DRAWING;
    let mut shown: Vec<Rect> = Vec::new();
    for r in pictures {
        if r.area() > area * 0.7 {
            // text on a picture that fills the page
            drawing = true;
            continue;
        }
        // one picture is often cut into strips: put them together
        let mut r = r;
        while let Some(at) = shown.iter().position(|s| s.inflate(1.0, 1.0).overlaps(r)) {
            r = r.union(shown.swap_remove(at));
        }
        shown.push(r);
    }
    let mut lost = Vec::new();
    // dots and thin lines are ornaments, not pictures
    shown.retain(|r| r.width() > 8.0 && r.height() > 8.0);
    let all = shown.len();
    shown.retain(|r| r.area() > area * 0.01);
    shown.truncate(40);
    for (what, there) in [
        (Lost::Drawing, drawing),
        (Lost::Letters, look.unread > 0),
        (Lost::Sideways, look.sideways > 0),
        (Lost::SmallPictures, shown.len() < all),
    ] {
        if there {
            lost.push(what);
        }
    }
    Seen::Text {
        lines: lines(&look.letters),
        shown,
        lost,
        high: h,
    }
}

/// A page as a picture, or the parts of it in `parts`.
fn draw<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    parts: Option<&[Rect]>,
) -> Result<Vec<Picture>, String> {
    let (w, h) = size_of(page);
    let longest = f64::from(picture::LONGEST);
    let scale = DOTS.min(longest / w.max(h).max(1.0));
    #[allow(clippy::cast_possible_truncation)] // a factor of at most 2.8
    let factor = scale as f32;
    let settings = RenderSettings {
        x_scale: factor,
        y_scale: factor,
        bg_color: WHITE,
        ..RenderSettings::default()
    };
    if w * scale < 1.0 || h * scale < 1.0 {
        return Err("a page without size".into());
    }
    let dots = render(page, cache, &InterpreterSettings::default(), &settings);
    let (wide, high) = (u32::from(dots.width()), u32::from(dots.height()));
    let grey = dots
        .data()
        .iter()
        .all(|p| p.r.abs_diff(p.g) < 4 && p.g.abs_diff(p.b) < 4);
    let whole = if grey {
        let dots = dots.data().iter().map(|p| p.g).collect();
        GrayImage::from_raw(wide, high, dots).map(DynamicImage::ImageLuma8)
    } else {
        let dots = dots.data().iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        RgbImage::from_raw(wide, high, dots).map(DynamicImage::ImageRgb8)
    }
    .ok_or("the page cannot be drawn")?;
    let Some(parts) = parts else {
        return picture::draw(&whole, true).map(|p| vec![p]);
    };
    // whole dots inside the page
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let dot = |v: f64, most: u32| (v * scale).clamp(0.0, f64::from(most)) as u32;
    parts
        .iter()
        .map(|r| {
            let (x, y) = (dot(r.x0, wide), dot(r.y0, high));
            let (w, h) = (
                dot(r.x1, wide).saturating_sub(x).max(1),
                dot(r.y1, high).saturating_sub(y).max(1),
            );
            picture::draw(&whole.crop_imm(x, y, w, h), true)
        })
        .collect()
}

/// The size most letters have.
fn usual(pages: &[(u32, Seen)]) -> f64 {
    let mut sizes: BTreeMap<u64, usize> = BTreeMap::new();
    for l in all_lines(pages) {
        let n = sizes.entry(half_points(l.size)).or_default();
        *n = n.saturating_add(l.text.len());
    }
    let most = sizes
        .iter()
        .max_by_key(|(_, n)| **n)
        .map_or(20, |(s, _)| *s);
    #[allow(clippy::cast_precision_loss)] // a size of letters
    let most = most as f64;
    most / 2.0
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
fn half_points(size: f64) -> u64 {
    (size * 2.0).round().clamp(1.0, 10_000.0) as u64
}

fn all_lines(pages: &[(u32, Seen)]) -> impl Iterator<Item = &Line> {
    pages.iter().flat_map(|(_, s)| match s {
        Seen::Text { lines, .. } => lines.as_slice(),
        _ => &[],
    })
}

/// What a line at the head or foot says, in all the ways in which it can
/// repeat: word for word, or with one number that goes along with the pages
/// (`Page # of 90`, and how far it is ahead of them).
fn repeats(text: &str, page: u32) -> Vec<(String, Option<i64>)> {
    let text = line(text);
    let mut out = vec![(text.clone(), None)];
    let mut from = 0usize;
    while let Some(rest) = text.get(from..) {
        let Some(begin) = rest.find(|c: char| c.is_ascii_digit()) else {
            break;
        };
        let begin = from.saturating_add(begin);
        let rest = text.get(begin..).unwrap_or("");
        let long = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        from = begin.saturating_add(long);
        let (Some(number), Some(before), Some(after)) = (
            text.get(begin..from).and_then(|n| n.parse::<i64>().ok()),
            text.get(..begin),
            text.get(from..),
        ) else {
            continue;
        };
        let ahead = number.saturating_sub(i64::from(page));
        out.push((format!("{before}#{after}"), Some(ahead)));
    }
    out
}

/// Takes out what repeats at the head and the foot of the pages: numbers
/// that go along with the pages, and in the margin the same words, which
/// stay where they stand first. In doubt a line stays: a dose at the end of
/// each page is no foot, "Exercise 3" in greater letters (than `body`) no
/// head. Names some of what went.
fn drop_heads(pages: &mut [(u32, Seen)], body: f64) -> Vec<String> {
    /// Places of the highest and the lowest line; `true` in the margin.
    fn ends(lines: &[Line], high: f64) -> Vec<(usize, bool)> {
        let by = |a: &(usize, &Line), b: &(usize, &Line)| a.1.y.total_cmp(&b.1.y);
        let top = lines.iter().enumerate().min_by(by);
        let foot = lines.iter().enumerate().max_by(by);
        let mut out: Vec<(usize, bool)> = top
            .into_iter()
            .chain(foot)
            .map(|(i, l)| (i, l.y < high * MARGIN || l.y > high * (1.0 - MARGIN)))
            .collect();
        out.dedup();
        out
    }
    let mut named: Vec<String> = Vec::new();
    // twice: a page has often two such lines, a title and a number
    for _ in 0..2 {
        let mut seen: BTreeMap<(String, Option<i64>), usize> = BTreeMap::new();
        for (page, look) in pages.iter() {
            let Seen::Text { lines, high, .. } = look else {
                continue;
            };
            for l in ends(lines, *high).iter().filter_map(|e| lines.get(e.0)) {
                for way in repeats(&l.text, *page) {
                    let n = seen.entry(way).or_default();
                    *n = n.saturating_add(1);
                }
            }
        }
        let mut stands: BTreeSet<String> = BTreeSet::new();
        for (page, look) in pages.iter_mut() {
            let Seen::Text { lines, high, .. } = look else {
                continue;
            };
            let mut gone: Vec<usize> = Vec::new();
            for (i, margin) in ends(lines, *high) {
                let Some(l) = lines.get(i) else { continue };
                let often = |way: &(String, Option<i64>)| seen.get(way).is_some_and(|n| *n >= 3);
                let ways = repeats(&l.text, *page);
                let words = l.text.chars().any(char::is_alphabetic);
                let number = ways.iter().find(|w| w.1.is_some() && often(w));
                let same = ways.iter().any(|w| w.1.is_none() && often(w));
                // a bare number under the text is a page's, above it perhaps
                // the name of a poem
                let under = lines.iter().all(|o| o.y <= l.y);
                if l.size > body * 1.15 {
                } else if let Some((text, _)) = number.filter(|_| margin || (!words && under)) {
                    gone.push(i);
                    if words && !named.contains(text) && named.len() < 10 {
                        named.push(text.clone());
                    }
                } else if same && margin && words {
                    let text = line(&l.text);
                    if stands.contains(&text) {
                        gone.push(i);
                        if !named.contains(&text) && named.len() < 10 {
                            named.push(text);
                        }
                    } else {
                        stands.insert(text);
                    }
                }
            }
            gone.sort_unstable();
            for i in gone.into_iter().rev() {
                lines.remove(i);
            }
        }
    }
    named
}

/// How far two lines of a paragraph stand apart, usually.
fn step(pages: &[(u32, Seen)], body: f64) -> f64 {
    let mut steps: Vec<f64> = Vec::new();
    for (_, page) in pages {
        let Seen::Text { lines, .. } = page else {
            continue;
        };
        for pair in lines.windows(2) {
            if let [a, b] = pair {
                let far = b.y - a.y;
                if far > body * 0.8 && far < body * 3.0 {
                    steps.push(far);
                }
            }
        }
    }
    steps.sort_unstable_by(f64::total_cmp);
    // the lower third: gaps between paragraphs must not count
    let at = steps.len().checked_div(3).unwrap_or(0);
    steps.get(at).copied().unwrap_or(body * 1.3)
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end()
        .ends_with(['.', '!', '?', ':', ';', '…', '"', '”', '“', '»', '«', ')'])
}

fn begins_item(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    let number = first.trim_end_matches(['.', ')']);
    matches!(first, "•" | "–" | "-" | "—" | "▪" | "●" | "○" | "*" | "·")
        || (number.len() < first.len()
            && !number.is_empty()
            && number.len() < 4
            && number.chars().all(|c| c.is_ascii_digit()))
}

/// Puts a line behind the paragraph `text`; a divided word becomes whole.
fn join(text: &mut String, next: &str) {
    let small = next.chars().next().is_some_and(char::is_lowercase);
    let cut = text.trim_end().len();
    text.truncate(cut);
    let divided =
        small && text.ends_with('-') && text.chars().rev().nth(1).is_some_and(char::is_alphabetic);
    if divided || text.ends_with('\u{ad}') {
        text.pop();
    } else {
        text.push(' ');
    }
    text.push_str(next.trim());
}

/// Paragraphs are collected here while the pages go by.
struct Writing<'d> {
    draft: &'d mut Draft,
    text: String,
    last: Option<Line>,
    body: f64,
    step: f64,
    /// sizes of headings, the greatest first
    greater: Vec<u64>,
}

impl Writing<'_> {
    fn end(&mut self) {
        let text = line(&std::mem::take(&mut self.text));
        let Some(last) = self.last.take().filter(|_| !text.is_empty()) else {
            return;
        };
        let rank = self
            .greater
            .iter()
            .position(|s| *s == half_points(last.size))
            .filter(|_| text.chars().count() < 200);
        let runs = vec![Run::plain(text)];
        self.draft.add(match rank {
            Some(rank) => Block::Heading {
                level: u8::try_from(rank).unwrap_or(5).saturating_add(1),
                runs,
            },
            None => Block::Paragraph { runs },
        });
    }

    fn line(&mut self, l: &Line, right: f64) {
        let goes_on = self.last.as_ref().is_some_and(|last| {
            let far = l.y - last.y;
            let same_size = (l.size - last.size).abs() < last.size * 0.12;
            let step = self.step.max(self.step * last.size / self.body);
            let full = last.end > right - (right - last.x).abs() * 0.2;
            let near = if far > 0.0 {
                far < step * 1.35 && l.x < last.x + l.size * 0.8
            } else {
                // the next column or page: a sentence that goes on
                !ends_sentence(&last.text) && full
            };
            same_size && near && !begins_item(&l.text) && (full || !ends_sentence(&last.text))
        });
        if goes_on {
            join(&mut self.text, &l.text);
        } else {
            self.end();
            self.text = l.text.clone();
        }
        self.last = Some(l.clone());
    }
}

/// Reads a PDF into `draft`. `pages`: the seller wants all pages as they
/// look.
pub(crate) fn read(bytes: &[u8], pages: bool, name: &str, draft: &mut Draft) -> Result<(), String> {
    let pdf = Pdf::new(bytes.to_vec()).map_err(|e| match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => {
            "it is locked with a password".to_owned()
        }
        hayro::hayro_syntax::LoadPdfError::Invalid => "a damaged PDF".to_owned(),
    })?;
    let all = pdf.pages();
    if all.len() > PAGES {
        return Err(format!("more than {PAGES} pages; split it"));
    }
    if all.is_empty() {
        return Err("a PDF without pages".into());
    }
    let count = u32::try_from(all.len()).unwrap_or(u32::MAX);
    let cache = InterpreterCache::new();
    let mut seen: Vec<(u32, Seen)> = (1u32..)
        .zip(all.iter())
        .map(|(n, page)| {
            let seen = if pages {
                Seen::Scan
            } else {
                look(page, &cache)
            };
            (n, seen)
        })
        .collect();
    let size = usual(&seen);
    let heads = drop_heads(&mut seen, size);
    let body = usual(&seen);
    let step = step(&seen, body);
    let mut greater: Vec<u64> = all_lines(&seen)
        .filter(|l| l.size > body * 1.15)
        .map(|l| half_points(l.size))
        .collect();
    greater.sort_unstable();
    greater.dedup();
    greater.reverse();

    let drawing = RenderCache::new();
    let (mut scans, mut texts) = (Vec::new(), 0u32);
    let mut lost: Vec<(Lost, Vec<u32>)> = Vec::new();
    let mut writing = Writing {
        draft,
        text: String::new(),
        last: None,
        body,
        step,
        greater,
    };
    for ((n, seen), page) in seen.iter().zip(all.iter()) {
        match seen {
            Seen::Empty => {}
            Seen::Scan => {
                writing.end();
                match draw(page, &drawing, None) {
                    Ok(pictures) => {
                        scans.push(*n);
                        for p in pictures {
                            writing.draft.page(p, &format!("{name}, {n}"));
                        }
                    }
                    Err(why) => writing.draft.no_picture(&format!("page {n}"), &why),
                }
            }
            Seen::Text {
                lines,
                shown: places,
                lost: gone,
                ..
            } => {
                texts = texts.saturating_add(1);
                for what in gone {
                    match lost.iter_mut().find(|(w, _)| w == what) {
                        Some((_, pages)) => pages.push(*n),
                        None => lost.push((*what, vec![*n])),
                    }
                }
                let mut places: Vec<Rect> = places.clone();
                places.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));
                let pictures = if places.is_empty() {
                    Vec::new()
                } else {
                    draw(page, &drawing, Some(&places)).unwrap_or_else(|why| {
                        writing.draft.no_picture(&format!("page {n}"), &why);
                        Vec::new()
                    })
                };
                let mut waiting = places.iter().zip(pictures).peekable();
                let right = lines.iter().map(|l| l.end).fold(0.0, f64::max);
                for l in lines {
                    while let Some((_, p)) = waiting.next_if(|(r, _)| r.center().y < l.y) {
                        writing.end();
                        writing.draft.drawn(p, "");
                    }
                    writing.line(l, right);
                }
                for (_, p) in waiting {
                    writing.end();
                    writing.draft.drawn(p, "");
                }
            }
        }
    }
    writing.end();
    if !scans.is_empty() && !pages {
        draft.find(Finding::PagesAsPictures {
            pages: scans,
            of: count,
        });
    }
    if texts > 0 {
        draft.find(Finding::TextFromPages { pages: texts });
    }
    if !heads.is_empty() {
        draft.find(Finding::HeadsLeftOut { lines: heads });
    }
    for (what, pages) in lost {
        draft.find(match what {
            Lost::Drawing => Finding::DrawingsMissing { pages },
            _ => Finding::NotTaken { what, pages },
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn page(n: u32, lines: &[(&str, f64)]) -> (u32, Seen) {
        let lines = lines
            .iter()
            .map(|(text, y)| Line {
                text: (*text).to_owned(),
                x: 60.0,
                end: 300.0,
                y: *y,
                size: 11.0,
            })
            .collect();
        let (shown, lost, high) = (Vec::new(), Vec::new(), 842.0);
        (
            n,
            Seen::Text {
                lines,
                shown,
                lost,
                high,
            },
        )
    }

    /// Heads and page numbers go; what the text says at the top or the end
    /// of each page stays, above all a dose.
    #[test]
    fn only_heads_and_numbers_of_pages_go() {
        let mut pages: Vec<(u32, Seen)> = (1u32..=6)
            .map(|n| {
                let foot = format!("Page {} of 40", n.saturating_add(10));
                let dose = format!("DOSE - 1-{}c.", if n < 3 { 3 } else { 5 });
                let lesson = format!("Lesson {n}");
                page(
                    n,
                    &[
                        ("© A SCHOOL", 40.0),
                        (&lesson, 90.0),
                        ("words", 300.0),
                        (&dose, 700.0),
                        (&foot, 810.0),
                    ],
                )
            })
            .collect();
        let named = drop_heads(&mut pages, 11.0);
        assert_eq!(named, ["Page # of 40", "© A SCHOOL"]);
        let left: Vec<&str> = all_lines(&pages).map(|l| l.text.as_str()).collect();
        let count = |w: &str| left.iter().filter(|l| l.starts_with(w)).count();
        assert_eq!(
            ["©", "Lesson", "words", "DOSE", "Page"].map(count),
            [1, 6, 6, 6, 0]
        );
        // a bare number goes wherever it stands, one that means something not
        let mut pages: Vec<(u32, Seen)> = [(1, "- 1 -"), (2, "- 2 -"), (3, "- 3 -"), (4, "1994")]
            .map(|(n, t)| page(n, &[("words", 300.0), (t, 600.0)]))
            .into();
        drop_heads(&mut pages, 11.0);
        assert_eq!(all_lines(&pages).count(), 5);
        // exercises in great letters, and poems with a number for a name
        for (y, size) in [(42.0, 9.0), (120.0, 11.0)] {
            let mut pages: Vec<(u32, Seen)> = (1u32..=4)
                .map(|n| {
                    let name = if size < 11.0 {
                        format!("Exercise {n}")
                    } else {
                        n.to_string()
                    };
                    page(n, &[(&name, y), ("words", 300.0)])
                })
                .collect();
            assert!(drop_heads(&mut pages, size).is_empty());
            assert_eq!(all_lines(&pages).count(), 8);
        }
    }
}
