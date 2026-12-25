// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Templates to cut and drawings as SVG. What may be in one says
//! `capita_safe::svg`.
#![allow(clippy::float_arithmetic)] // lengths are decimal numbers

use crate::{many, picture, Good, Kind, Made, Role, Said};
use capita_safe::index;
use capita_safe::svg::clean;

/// A length with a unit of the real world, in millimetres.
fn millimetres(length: &str) -> Option<f64> {
    let length = length.trim();
    let split = length.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = length.split_at_checked(split)?;
    let each = match unit {
        "mm" => 1.0,
        "cm" => 10.0,
        "in" => 25.4,
        "pt" => 25.4 / 72.0,
        "pc" => 25.4 / 6.0,
        _ => return None,
    };
    let number: f64 = number.trim().parse().ok()?;
    (number.is_finite() && number > 0.0).then_some(number * each)
}

/// Makes a drawing ready.
pub(crate) fn make(bytes: &[u8]) -> Result<Good, Said> {
    let drawing = clean(bytes, &mut |p| {
        let read = picture::read(p)?;
        if read.photo {
            picture::jpeg(&read.picture, 92)
        } else {
            picture::png(&read.picture)
        }
    })?;
    if drawing.shapes == 0 && !drawing.letters {
        return Err(Said::new("empty", "there is nothing to see in it"));
    }
    let mut good = Good::new(Kind::Things);
    let (w, h) = &drawing.size;
    let real = |l: &Option<String>| l.as_deref().and_then(millimetres);
    if let (Some(w), Some(h)) = (real(w), real(h)) {
        good.fact("size", format!("{w:.1} \u{d7} {h:.1} mm"));
    } else {
        good.note(
            "no-size",
            "the drawing does not say how large it is in millimetres; machines that cut will guess. Set the size of the page in mm and save it again",
        );
    }
    good.fact("shapes", many(index(drawing.shapes), "shape"));
    if drawing.letters {
        good.note(
            "letters",
            "letters in it look different where the font is missing; turn them into paths",
        );
    }
    if !drawing.left_out.is_empty() {
        let names: Vec<String> = drawing.left_out.into_iter().take(10).collect();
        good.note(
            "left-out",
            format!("only shapes stay in a drawing; gone: {}", names.join(", ")),
        );
    }
    good.files
        .push(Made::new(Role::Work, "svg", "image/svg+xml", drawing.bytes));
    Ok(good)
}
