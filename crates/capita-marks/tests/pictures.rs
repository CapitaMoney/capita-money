// SPDX-License-Identifier: AGPL-3.0-only
//! Marks in pictures: whose copy it is after what people do to pictures.
//! The picture is made here.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing
)]

use capita_hostile::{feed, rounds};
use capita_marks::handover::{handover, Handover as _, SmallPart};
use capita_marks::payload::{Mark, Payload};
use capita_marks::{differences, personalise, read, Kind};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use std::io::Cursor;

#[path = "../../capita-safe/tests/samples/mod.rs"]
mod samples;

fn sale(n: usize) -> Mark {
    Mark::for_sale(&[7; 32], &n.to_string(), 0).unwrap()
}

/// Hills under a sky, with stones: smooth and rough places.
fn picture(wide: u32, high: u32) -> DynamicImage {
    let mut dice = capita_hostile::Dice::new(5);
    let stones: Vec<(f32, f32, f32, f32)> = (0..60)
        .map(|_| {
            let mut one = || dice.below(1_000) as f32 / 1_000.0;
            (one(), 0.5 + one() / 2.0, 0.01 + one() / 25.0, one() * 90.0)
        })
        .collect();
    RgbImage::from_fn(wide, high, |x, y| {
        let (u, v) = (x as f32 / wide as f32, y as f32 / high as f32);
        let hill = 0.45 + 0.1 * (u * 9.0).sin() + 0.04 * (u * 31.0).cos();
        let mut light = if v < hill {
            150.0 + 80.0 * v
        } else {
            90.0 + 25.0 * ((u * 190.0).sin() * (v * 230.0).cos())
        };
        for (sx, sy, r, l) in &stones {
            if (u - sx).hypot(v - sy) < *r {
                light = 40.0 + l + 20.0 * ((u + v) * 400.0).sin();
            }
        }
        Rgb([light, light * 0.95 + 5.0, light * 0.8 + 30.0].map(|c| c.clamp(0.0, 255.0) as u8))
    })
    .into()
}

fn jpeg(picture: &DynamicImage, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality);
    picture.to_rgb8().write_with_encoder(encoder).unwrap();
    out
}

fn png(picture: &DynamicImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_changed_copy_names_its_sale_and_nobody_else() {
    let sales: Vec<Mark> = (0..500).map(sale).collect();
    let original = png(&picture(1_200, 800));
    let copy = personalise(&original, &sales[7]).unwrap();
    assert_eq!(Kind::of(&copy), Kind::Picture);
    assert!(capita_safe::gate::look("a.png", &copy).is_ok());
    // no mark can be read without the original
    assert!(read(&copy).unwrap().found.is_empty());
    let copy = image::load_from_memory(&copy).unwrap();
    // nobody sees it
    let far = copy
        .to_rgb8()
        .iter()
        .zip(picture(1_200, 800).to_rgb8().iter())
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    assert!(far.unwrap() <= 2, "{far:?}");
    let small = |wide| copy.resize(wide, wide, FilterType::Triangle);
    for (name, bytes) in [
        ("as it is", png(&copy)),
        ("JPEG 40", jpeg(&copy, 40)),
        ("half as large", jpeg(&small(600), 75)),
        ("300 dots", jpeg(&small(300), 80)),
        ("a corner", jpeg(&copy.crop_imm(500, 250, 600, 500), 75)),
        (
            "lighter",
            jpeg(&copy.brighten(20).adjust_contrast(-10.0), 75),
        ),
        ("grey", jpeg(&copy.grayscale(), 75)),
        ("turned", jpeg(&copy.rotate90(), 75)),
        ("mirrored", jpeg(&copy.fliph(), 75)),
    ] {
        let found = differences(&original, &bytes).unwrap().trace(&sales);
        let named: Vec<Payload> = found.sales.iter().map(|s| s.0).collect();
        assert_eq!(named, [sales[7].payload], "{name}: {found:?}");
    }
    // the original itself, another picture, a stranger's copy: nobody
    let stranger = personalise(&original, &sale(9_999)).unwrap();
    let other = jpeg(&picture(1_200, 800).fliph().rotate90().blur(30.0), 80);
    for bytes in [&original, &other, &stranger] {
        let found = differences(&original, bytes).unwrap().trace(&sales);
        assert!(found.sales.is_empty(), "{found:?}");
    }
    // two buyers who mix their copies are both named
    let second = image::load_from_memory(&personalise(&original, &sales[8]).unwrap()).unwrap();
    let mut mixed = copy.to_rgb8();
    for (a, b) in mixed.iter_mut().zip(second.to_rgb8().iter()) {
        *a = u8::midpoint(*a, *b);
    }
    let found = differences(&original, &jpeg(&mixed.into(), 85))
        .unwrap()
        .trace(&sales);
    let mut named: Vec<Payload> = found.sales.iter().map(|s| s.0).collect();
    named.sort();
    let mut meant = vec![sales[7].payload, sales[8].payload];
    meant.sort();
    assert_eq!(named, meant);
}

/// The sum behind each piece of a PNG.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |s, _| {
            s >> 1 ^ if s & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    })
}

#[test]
fn what_carries_no_mark_says_so() {
    let little = png(&picture(100, 100));
    let why = personalise(&little, &sale(1)).unwrap_err().to_string();
    assert!(why.contains("smaller"), "{why}");
    // it is known before the first sale
    for work in [&little, &png(&RgbImage::new(900, 900).into())] {
        assert_eq!(
            handover("small-part", "a.png", work).unwrap().name(),
            "none"
        );
    }
    // colours that would come out as others
    let fine = png(&picture(400, 300).to_rgb16().into());
    let why = personalise(&fine, &sale(1)).unwrap_err().to_string();
    assert!(why.contains("colours"), "{why}");
    let usual = png(&picture(400, 300));
    let with = |pieces: &[(&[u8; 4], &[u8])]| {
        let mut out = usual[..33].to_vec();
        for (name, inside) in pieces {
            let named = [&name[..], inside].concat();
            out.extend((inside.len() as u32).to_be_bytes());
            out.extend(&named);
            out.extend(crc(&named).to_be_bytes());
        }
        out.extend(&usual[33..]);
        personalise(&out, &sale(1))
    };
    let bright = |v: u32| v.to_be_bytes();
    assert!(with(&[(b"gAMA", &bright(45_000))]).is_ok());
    assert!(with(&[(b"gAMA", &bright(100_000))]).is_err());
    assert!(with(&[(b"gAMA", &bright(100_000)), (b"sRGB", &[0])]).is_ok());
    assert!(with(&[(b"cHRM", &[1; 32])]).is_err());
    assert!(with(&[(b"cICP", &[12, 13, 0, 1])]).is_err());
    // clear dots stay clear, colours keep their meaning
    let mut glass = picture(400, 300).to_rgba8();
    glass.pixels_mut().take(9_000).for_each(|p| p.0[3] = 0);
    let copy = personalise(&png(&glass.into()), &sale(1)).unwrap();
    let copy = image::load_from_memory(&copy).unwrap().to_rgba8();
    assert_eq!(copy.pixels().filter(|p| p.0[3] == 0).count(), 9_000);
}

/// What everybody may keep of a film: no piece of sound says how to read it.
#[test]
fn the_sound_of_a_film_is_taken_away() {
    let film = samples::film(&samples::Shape::default());
    let all = SmallPart.everybody(&film).unwrap();
    assert_eq!(all.len(), film.len());
    let mut taken = [0; 20];
    taken[0] = 0xe0;
    for n in 0..10u8 {
        let whole = [0x20 | n; 30];
        assert!(film.windows(30).any(|w| w == whole));
        assert!(!all.windows(30).any(|w| w == whole));
        let left = [&taken[..], &whole[..10]].concat();
        assert!(all.windows(30).any(|w| w == left));
    }
    assert!(SmallPart.everybody(&png(&picture(400, 300))).is_err());
}

#[test]
fn a_picture_goes_as_a_whole_copy() {
    let work = png(&picture(400, 300));
    let way = handover("small-part", "a.png", &work).unwrap();
    assert_eq!(way.name(), "whole-copy");
    assert!(way.everybody(&work).unwrap().is_empty());
    let one = way.one(&work, &sale(3)).unwrap();
    assert_eq!(
        way.open(Vec::new(), &one).unwrap(),
        personalise(&work, &sale(3)).unwrap()
    );
    assert!(way.open(vec![1], &one).is_err());
    let way = handover("none", "a.png", &work).unwrap();
    assert_eq!(way.open(way.everybody(&work).unwrap(), &[]).unwrap(), work);
    assert!(handover("by-post", "a.png", &work).is_err());
    // what no buyer could open is not offered
    assert!(handover("small-part", "a.mp3", &work).is_err());
}

#[test]
fn hostile_pictures() {
    let work = png(&picture(240, 200));
    let copy = jpeg(&picture(240, 200), 80);
    feed("picture", &[work.clone(), copy], rounds(60), |bytes| {
        let _ = personalise(bytes, &sale(1));
        let _ = differences(&work, bytes);
    });
}
