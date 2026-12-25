// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Photos, wallpapers, cards. Every picture is drawn anew: what goes out
//! holds dots and colours, never the place, the time, the camera or the
//! computer, nor anything hidden behind the picture (ADR 0090 asks the same
//! of photos in offers).

use crate::{Good, Kind, Made, Role, Rules, Said};
use capita_safe::Refusal;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
use std::io::Cursor;

/// Longest side of a picture that is read at all.
const READABLE: u32 = 20_000;
/// Most memory a picture may unpack to.
const MEMORY: u64 = 512 * 1024 * 1024;
/// How exact the work is as JPEG, of 100.
const FINE: u8 = 92;
/// The same for smaller copies and the preview.
const USUAL: u8 = 85;

/// `true` if `bytes` begin like a picture this program reads.
#[must_use]
pub fn is_picture(bytes: &[u8]) -> bool {
    matches!(
        image::guess_format(bytes),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP)
    )
}

/// A picture read: upright, in the colours every screen shows (sRGB).
pub(crate) struct Read {
    pub picture: DynamicImage,
    /// It came as a photo, not as a drawing.
    pub photo: bool,
    /// Notes on place, time or camera were in it.
    pub had_notes: bool,
}

/// `true` if there is more than one picture in it.
fn moves(bytes: &[u8], format: ImageFormat) -> bool {
    let from = || Cursor::new(bytes);
    match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(from())
            .is_ok_and(|d| d.into_frames().take(2).filter(Result::is_ok).count() > 1),
        ImageFormat::Png => {
            image::codecs::png::PngDecoder::new(from()).is_ok_and(|d| d.is_apng().unwrap_or(false))
        }
        ImageFormat::WebP => {
            image::codecs::webp::WebPDecoder::new(from()).is_ok_and(|d| d.has_animation())
        }
        _ => false,
    }
}

/// Reads a picture.
pub(crate) fn read(bytes: &[u8]) -> Result<Read, Refusal> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(Refusal::damaged)?;
    let format = reader
        .format()
        .filter(|_| is_picture(bytes))
        .ok_or_else(|| Refusal::new("other-picture", "save the picture as JPG or PNG"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(READABLE);
    limits.max_image_height = Some(READABLE);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(Refusal::damaged)?;
    // the limits above do not count the finished picture
    if decoder.total_bytes() > MEMORY {
        return Err(Refusal::too_much("dots in a picture"));
    }
    if moves(bytes, format) {
        return Err(Refusal::new(
            "moving-picture",
            "it moves; save it as a film (MP4), or one picture of it as PNG",
        ));
    }
    let upright = decoder.orientation().map_err(Refusal::damaged)?;
    let colours = decoder.icc_profile().ok().flatten();
    let had_notes = [
        decoder.exif_metadata().ok().flatten(),
        decoder.xmp_metadata().ok().flatten(),
        decoder.iptc_metadata().ok().flatten(),
    ]
    .iter()
    .any(Option::is_some);
    let picture = DynamicImage::from_decoder(decoder).map_err(Refusal::damaged)?;
    let mut picture = plain(picture);
    if let Some(colours) = colours {
        picture = to_srgb(picture, &colours);
    }
    picture.apply_orientation(upright);
    Ok(Read {
        picture,
        photo: matches!(format, ImageFormat::Jpeg | ImageFormat::WebP),
        had_notes,
    })
}

/// One byte for each colour; holes only if there are any; grey if it is.
fn plain(picture: DynamicImage) -> DynamicImage {
    let holes = picture.color().has_alpha() && {
        let rgba = picture.to_rgba8();
        rgba.pixels().any(|p| p.0.last().is_some_and(|a| *a < 255))
    };
    let grey = matches!(
        picture,
        DynamicImage::ImageLuma8(_) | DynamicImage::ImageLuma16(_)
    );
    match (holes, grey) {
        (true, _) => DynamicImage::ImageRgba8(picture.into_rgba8()),
        (_, true) => DynamicImage::ImageLuma8(picture.into_luma8()),
        _ => DynamicImage::ImageRgb8(picture.into_rgb8()),
    }
}

/// Phones and cameras write other colours than most screens show and say so
/// in a profile. The profile goes, so the colours are calculated.
fn to_srgb(picture: DynamicImage, profile: &[u8]) -> DynamicImage {
    let Ok(from) = ColorProfile::new_from_slice(profile) else {
        return picture;
    };
    let layout = match picture {
        DynamicImage::ImageRgb8(_) => Layout::Rgb,
        DynamicImage::ImageRgba8(_) => Layout::Rgba,
        _ => return picture,
    };
    if from.color_space != DataColorSpace::Rgb {
        return picture;
    }
    let srgb = ColorProfile::new_srgb();
    let Ok(change) = from.create_transform_8bit(layout, &srgb, layout, TransformOptions::default())
    else {
        return picture;
    };
    let mut out = vec![0u8; picture.as_bytes().len()];
    if change.transform(picture.as_bytes(), &mut out).is_err() {
        return picture;
    }
    let (w, h) = (picture.width(), picture.height());
    let new = match layout {
        Layout::Rgba => image::RgbaImage::from_raw(w, h, out).map(DynamicImage::ImageRgba8),
        _ => image::RgbImage::from_raw(w, h, out).map(DynamicImage::ImageRgb8),
    };
    new.unwrap_or(picture)
}

pub(crate) fn png(picture: &DynamicImage) -> Result<Vec<u8>, Refusal> {
    let mut out = Cursor::new(Vec::new());
    picture
        .write_to(&mut out, ImageFormat::Png)
        .map_err(Refusal::damaged)?;
    Ok(out.into_inner())
}

pub(crate) fn jpeg(picture: &DynamicImage, quality: u8) -> Result<Vec<u8>, Refusal> {
    let flat = if picture.color().has_alpha() {
        on_white(picture)
    } else {
        picture.clone()
    };
    let mut out = Vec::new();
    flat.write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))
        .map_err(Refusal::damaged)?;
    Ok(out)
}

/// Holes show white, as in a shop.
fn on_white(picture: &DynamicImage) -> DynamicImage {
    let mut paper = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        picture.width(),
        picture.height(),
        image::Rgba([255; 4]),
    ));
    image::imageops::overlay(&mut paper, picture, 0, 0);
    DynamicImage::ImageRgb8(paper.into_rgb8())
}

/// A picture inside another file, drawn anew in the form it had.
pub(crate) fn inner(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let format = image::guess_format(bytes).map_err(Refusal::damaged)?;
    let read = read(bytes)?;
    match format {
        ImageFormat::Jpeg => jpeg(&read.picture, FINE),
        ImageFormat::Gif => {
            let mut out = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(read.picture.to_rgba8())
                .write_to(&mut out, ImageFormat::Gif)
                .map_err(Refusal::damaged)?;
            Ok(out.into_inner())
        }
        _ => png(&read.picture),
    }
}

/// The small picture shown before a sale.
pub(crate) fn preview(picture: &DynamicImage, longest: u32) -> Result<Made, Refusal> {
    let small = shrunk(picture, longest);
    let bytes = jpeg(small.as_ref().unwrap_or(picture), USUAL)?;
    Ok(Made::new(Role::Preview, "jpg", "image/jpeg", bytes))
}

/// Smaller, or `None` if it is small already.
fn shrunk(picture: &DynamicImage, longest: u32) -> Option<DynamicImage> {
    (picture.width().max(picture.height()) > longest)
        .then(|| picture.resize(longest, longest, FilterType::Lanczos3))
}

/// Makes a picture ready.
pub(crate) fn make(bytes: &[u8], rules: &Rules) -> Result<Good, Said> {
    let read = read(bytes)?;
    let picture = &read.picture;
    let mut good = Good::new(Kind::Pictures);
    let holes = picture.color().has_alpha();
    let draw = |p: &DynamicImage, role: Role, quality: u8| -> Result<Made, Refusal> {
        Ok(if read.photo && !holes {
            Made::new(role, "jpg", "image/jpeg", jpeg(p, quality)?)
        } else {
            Made::new(role, "png", "image/png", png(p)?)
        })
    };
    let (w, h) = (picture.width(), picture.height());
    good.fact("dots", format!("{w} \u{d7} {h} dots"));
    // 300 dots an inch look sharp in the hand: 118 a centimetre
    good.fact(
        "print",
        format!("printed sharp up to {} \u{d7} {} cm", w / 118, h / 118),
    );
    if w.max(h) < 1_000 {
        good.note(
            "small-picture",
            "a small picture: good for a screen, not for a print",
        );
    }
    if read.had_notes {
        good.note(
            "notes-removed",
            "notes on place, time or camera were in the picture; they are gone",
        );
    }
    good.files.push(draw(picture, Role::Work, FINE)?);
    for size in &rules.sizes {
        if let Some(small) = shrunk(picture, *size) {
            good.files.push(draw(&small, Role::Size(*size), USUAL)?);
        }
    }
    // a picture as small as its preview would be given away
    if w.max(h) > rules.preview.saturating_mul(3) / 2 {
        good.files.push(preview(picture, rules.preview)?);
    } else {
        let small = shrunk(picture, w.max(h) / 2);
        good.files
            .push(preview(small.as_ref().unwrap_or(picture), rules.preview)?);
    }
    Ok(good)
}
