// Capita Money – capita-books
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Pictures are drawn anew: what comes out holds dots and colours, never
//! the place, the time or the camera of a photo, nor anything hidden
//! behind the picture (ADR 0090 asks the same of photos in offers).

use crate::model::Picture;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

/// Longest side in a book: A4 at 200 dots an inch.
pub const LONGEST: u32 = 2_339;
/// Longest side of a picture that is read at all.
const READABLE: u32 = 20_000;
/// Most memory a picture may unpack to.
const MEMORY: u64 = 512 * 1024 * 1024;
/// How exact a JPEG is, of 100.
const QUALITY: u8 = 85;

/// `true` if `bytes` begin like a picture this program reads.
#[must_use]
pub fn is_picture(bytes: &[u8]) -> bool {
    matches!(
        image::guess_format(bytes),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP)
    )
}

/// The picture in `bytes`, upright, no larger than [`LONGEST`], drawn anew.
///
/// # Errors
/// Why it cannot be read.
pub fn clean(bytes: &[u8]) -> Result<Picture, String> {
    if !is_picture(bytes) {
        return Err("not a JPEG, PNG, GIF or WebP picture".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(READABLE);
    limits.max_image_height = Some(READABLE);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let photo = matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::WebP));
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    // the limits above do not count the finished picture
    if decoder.total_bytes() > MEMORY {
        return Err("too many dots".into());
    }
    let upright = decoder.orientation().map_err(|e| e.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if picture.width().max(picture.height()) > LONGEST {
        picture = picture.resize(LONGEST, LONGEST, FilterType::Triangle);
    }
    picture.apply_orientation(upright);
    draw(&picture, photo)
}

/// Writes a picture down: a photo as JPEG; a drawing as PNG, unless a JPEG
/// is much smaller; one with holes always as PNG.
pub(crate) fn draw(picture: &DynamicImage, photo: bool) -> Result<Picture, String> {
    let grey = matches!(
        picture,
        DynamicImage::ImageLuma8(_) | DynamicImage::ImageLuma16(_)
    );
    let holes = picture.color().has_alpha()
        && picture
            .to_rgba8()
            .pixels()
            .any(|p| p.0.last().is_some_and(|a| *a < 255));
    let flat = match (holes, grey) {
        (true, _) => DynamicImage::ImageRgba8(picture.to_rgba8()),
        (_, true) => DynamicImage::ImageLuma8(picture.to_luma8()),
        _ => DynamicImage::ImageRgb8(picture.to_rgb8()),
    };
    let png = || {
        let mut out = Cursor::new(Vec::new());
        flat.write_to(&mut out, ImageFormat::Png)
            .map(|()| out.into_inner())
            .map_err(|e| e.to_string())
    };
    let jpeg = || {
        let mut out = Vec::new();
        flat.write_with_encoder(JpegEncoder::new_with_quality(&mut out, QUALITY))
            .map(|()| out)
            .map_err(|e| e.to_string())
    };
    let (bytes, is_png) = if holes {
        (png()?, true)
    } else if photo {
        (jpeg()?, false)
    } else {
        let (sharp, small) = (png()?, jpeg()?);
        if sharp.len() > small.len().saturating_mul(3) {
            (small, false)
        } else {
            (sharp, true)
        }
    };
    Ok(Picture {
        bytes,
        png: is_png,
        width: flat.width(),
        height: flat.height(),
    })
}
