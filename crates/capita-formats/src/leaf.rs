// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The pages of a PDF for the reader of the app (ADR 0188).
//!
//! A page leaves this module as dots and as plain words, nothing else. So
//! whatever a stranger put into the file, the app only ever holds a picture
//! and letters.
#![allow(clippy::float_arithmetic)] // places on paper are decimal numbers

use capita_safe::Refusal;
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
use serde::Serialize;

/// Most pages.
const PAGES: usize = 3_000;
/// Most dots of one page: a phone holds four bytes for each.
const DOTS: f64 = 12.0 * 1024.0 * 1024.0;
/// Most dots of one side.
const LONGEST: f64 = 8_192.0;
/// Most letters read from one page.
const LETTERS: usize = 200_000;
/// Most letters one sign stands for: „ffi" are three.
const SIGN: usize = 16;

/// The size of a page on paper, in points (1/72 inch).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Size {
    /// From side to side.
    pub wide: f32,
    /// From top to bottom.
    pub high: f32,
}

/// A page as the app shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaf {
    /// Dots from side to side.
    pub wide: u32,
    /// Dots from top to bottom.
    pub high: u32,
    /// Red, green, blue and 255 for each dot, row by row.
    pub dots: Vec<u8>,
    /// Its words, a line each. None: they cannot be told.
    pub words: Option<String>,
}

/// An open PDF.
pub struct Leaves {
    pdf: Pdf,
}

fn size(page: &Page<'_>) -> Size {
    let (wide, high) = page.render_dimensions();
    Size { wide, high }
}

impl Leaves {
    /// Opens a PDF. The caller has asked the safety check
    /// ([`crate::reader`]).
    pub(crate) fn open(bytes: &[u8]) -> Result<Self, Refusal> {
        let pdf = Pdf::new(bytes.to_vec()).map_err(|_| Refusal::damaged("a damaged PDF"))?;
        match pdf.pages().len() {
            0 => Err(Refusal::damaged("a PDF without pages")),
            n if n > PAGES => Err(Refusal::too_much("pages")),
            _ => Ok(Self { pdf }),
        }
    }

    /// The size of every page.
    #[must_use]
    pub fn sizes(&self) -> Vec<Size> {
        self.pdf.pages().iter().map(size).collect()
    }

    /// The page `nr` (from 0), `wide` dots from side to side, or fewer if
    /// that is more than a phone can hold.
    ///
    /// # Errors
    /// There is no such page, or it has no size.
    pub fn draw(&self, nr: usize, wide: u32) -> Result<Leaf, Refusal> {
        let all = self.pdf.pages();
        let page = all.get(nr);
        let page = page.ok_or_else(|| Refusal::damaged("there is no such page"))?;
        let Size { wide: w, high: h } = size(page);
        let (w, h) = (f64::from(w), f64::from(h));
        let fine = |v: f64| v.is_finite() && v >= 1.0;
        if !fine(w) || !fine(h) {
            return Err(Refusal::damaged("a page without a size"));
        }
        let scale = (f64::from(wide.max(1)) / w)
            .min((DOTS / (w * h)).sqrt())
            .min(LONGEST / w.max(h));
        #[allow(clippy::cast_possible_truncation)] // no eye sees the rest
        let scale = scale as f32;
        let settings = RenderSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
            ..Default::default()
        };
        let drawn = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &settings,
        );
        Ok(Leaf {
            wide: drawn.width().into(),
            high: drawn.height().into(),
            words: words(page),
            dots: drawn.data_as_u8_slice().to_vec(),
        })
    }
}

/// A line while its letters come.
struct Line {
    text: String,
    y: f64,
    end: f64,
    size: f64,
}

/// Reads the letters of a page and draws nothing.
#[derive(Default)]
struct Look {
    lines: Vec<Line>,
    /// Letters that were told, and those nobody can tell or whose order is
    /// lost (from right to left, up and down).
    told: usize,
    lost: usize,
    /// Letters kept: one sign of a font can stand for many.
    kept: usize,
}

impl Look {
    #[allow(clippy::arithmetic_side_effects)] // places, in floating point
    fn letter(&mut self, text: &str, at: Affine, wide: f64) {
        let start = at * Point::ZERO;
        let end = at * Point::new(wide, 0.0);
        let size = start.distance(at * Point::new(0.0, 1000.0));
        let level = (end.y - start.y).abs() <= (end.x - start.x).abs() * 0.2 || wide <= 0.0;
        if !size.is_finite() || size <= 0.0 || !level {
            self.lost = self.lost.saturating_add(1);
            return;
        }
        self.told = self.told.saturating_add(1);
        let last = self.lines.last_mut().filter(|l| {
            (l.y - start.y).abs() < l.size.max(size) * 0.45 && start.x > l.end - size * 0.6
        });
        if let Some(l) = last {
            if start.x - l.end > size * 0.15 && !l.text.ends_with(' ') {
                l.text.push(' ');
            }
            l.text.push_str(text);
            l.end = l.end.max(end.x);
        } else {
            self.lines.push(Line {
                text: text.to_owned(),
                y: start.y,
                end: end.x,
                size,
            });
        }
    }
}

const fn from_right(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

impl<'a> Device<'a> for Look {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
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
        // What is not seen on the page is not told as if it were.
        if matches!(mode, GlyphDrawMode::Invisible) || self.kept >= LETTERS {
            return;
        }
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s.chars().take(SIGN).collect(),
            None => String::new(),
        };
        let known = |c: char| !c.is_control() && !matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{fffd}');
        match glyph {
            Glyph::Outline(o)
                if !text.is_empty() && text.chars().all(|c| known(c) && !from_right(c)) =>
            {
                self.kept = self.kept.saturating_add(text.len());
                let wide = f64::from(o.advance_width().unwrap_or(500.0));
                self.letter(&text, page * place, wide);
            }
            _ => self.lost = self.lost.saturating_add(1),
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The words of a page: a line each, in the order of the file. None if more
/// than one letter in ten is lost, or there is none.
fn words(page: &Page<'_>) -> Option<String> {
    let Size { wide, high } = size(page);
    let cache = InterpreterCache::new();
    let mut look = Look::default();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, wide.into(), high.into()),
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    interpret_page(page, &mut context, &mut look);
    let lines = look.lines.iter().map(|l| l.text.trim());
    let lines: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    let good = !lines.is_empty() && look.lost.saturating_mul(10) <= look.told;
    good.then(|| lines.join("\n"))
}
