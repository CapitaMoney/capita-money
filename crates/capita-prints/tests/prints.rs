// SPDX-License-Identifier: AGPL-3.0-only
//! Works that are the same to a person, and works that are not. The sounds
//! in `files/` were made with ffmpeg from two invented tunes.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing
)]

use capita_core::types::Share;
use capita_goods::registry::{Match, Print};
use capita_prints::speech::{agree, print, slices};
use capita_prints::Prints;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use std::io::Cursor;

const TUNE: &[u8] = include_bytes!("files/tune.mp3");
const PIECE: &[u8] = include_bytes!("files/piece.m4a");
const VIDEO: &[u8] = include_bytes!("files/video.mp4");
const OTHER: &[u8] = include_bytes!("files/other.mp3");

fn of(bytes: &[u8]) -> Prints {
    Prints::of(bytes).unwrap()
}
fn compare(a: &Prints, b: &Prints) -> Option<Match> {
    a.matches(b, &capita_rules::alpha::goods().unwrap())
}

/// A picture of a few discs, placed by `seed`.
fn picture(seed: u32, side: u32) -> DynamicImage {
    let mut n = seed;
    let mut next = |most: u32| {
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (n >> 16) % most
    };
    let discs: Vec<_> = (0..12)
        .map(|_| (next(100), next(100), 5 + next(20), next(256) as u8))
        .collect();
    RgbImage::from_fn(side, side, |x, y| {
        let (x, y) = (x * 100 / side, y * 100 / side);
        let shade = discs
            .iter()
            .filter(|(cx, cy, r, _)| x.abs_diff(*cx).pow(2) + y.abs_diff(*cy).pow(2) < r * r)
            .map(|d| d.3)
            .next_back();
        Rgb([shade.unwrap_or(128), shade.unwrap_or(90), 60])
    })
    .into()
}
fn file(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

#[test]
fn a_picture_is_found_in_other_sizes_and_formats() {
    let original = picture(1, 800);
    let first = of(&file(&original, ImageFormat::Png));
    assert!(first.image.is_some());
    for (name, copy) in [
        ("jpeg", file(&original, ImageFormat::Jpeg)),
        ("webp", file(&original, ImageFormat::WebP)),
        ("small", file(&picture(1, 200), ImageFormat::Jpeg)),
        ("brighter", file(&original.brighten(20), ImageFormat::Png)),
        (
            "grey",
            file(&DynamicImage::from(original.to_luma8()), ImageFormat::Png),
        ),
    ] {
        assert!(
            matches!(compare(&first, &of(&copy)), Some(Match::Similar(_))),
            "{name}: {:?}",
            first.image.unwrap().similarity(&of(&copy).image.unwrap())
        );
    }
    assert_eq!(compare(&first, &first), Some(Match::SameFile));
}

#[test]
fn pictures_with_nothing_in_common_stay_apart() {
    let prints: Vec<_> = (1..60)
        .map(|n| of(&file(&picture(n, 200), ImageFormat::Png)))
        .collect();
    let mut closest = Share::ZERO;
    for (i, a) in prints.iter().enumerate() {
        for b in &prints[i + 1..] {
            closest = closest.max(a.image.unwrap().similarity(&b.image.unwrap()));
            assert_eq!(compare(a, b), None);
        }
    }
    assert!(closest.ppm() < 800_000, "{closest:?}");
    // one colour is no picture of anybody's
    let blank = |c: u8| {
        of(&file(
            &RgbImage::from_pixel(300, 200, Rgb([c, c, c])).into(),
            ImageFormat::Png,
        ))
    };
    assert_eq!(blank(255).image, None);
    assert_eq!(compare(&blank(255), &blank(3)), None);
}

#[test]
fn a_tune_is_found_in_another_format_in_a_piece_and_under_a_video() {
    let (tune, piece, video, other) = (of(TUNE), of(PIECE), of(VIDEO), of(OTHER));
    for (name, copy) in [("piece", &piece), ("video", &video)] {
        assert!(
            matches!(compare(&tune, copy), Some(Match::Similar(s)) if s.ppm() > 800_000),
            "{name}: {:?}",
            compare(&tune, copy)
        );
    }
    assert_eq!(compare(&tune, &other), None);
    assert_eq!(compare(&piece, &other), None);
}

/// A sound file of `seconds`, each sample from `f`.
fn wave(seconds: u32, f: impl Fn(u32) -> i16) -> Vec<u8> {
    let rate = 11_025_u32;
    let len = seconds * rate * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((len + 36).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(len.to_le_bytes());
    out.extend((0..seconds * rate).flat_map(|i| f(i).to_le_bytes()));
    out
}

#[test]
fn silence_is_nobodys_work() {
    let (a, b) = (of(&wave(30, |_| 0)), of(&wave(20, |_| 0)));
    assert_eq!((a.sound.as_ref(), compare(&a, &b)), (None, None));
    // two seconds of a tone neither
    assert_eq!(of(&wave(2, |i| (i % 40 * 200) as i16)).sound, None);
}

#[test]
fn what_harms_or_is_broken_does_not_stop_the_reader() {
    // a picture that says it is enormous
    let mut huge = file(&picture(1, 50), ImageFormat::Png);
    huge[16..20].copy_from_slice(&60_000_u32.to_be_bytes());
    assert!(Prints::of(&huge).is_err());
    for whole in [
        TUNE.to_vec(),
        VIDEO.to_vec(),
        PIECE.to_vec(),
        file(&picture(1, 100), ImageFormat::Png),
        file(&picture(1, 100), ImageFormat::Jpeg),
        b"%PDF-1.7 and nothing more".to_vec(),
        b"PK\x03\x04 no book".to_vec(),
    ] {
        for cut in [3, 9, 40, whole.len() / 2, whole.len() - 1] {
            // an answer or an error, never an end of the program
            let _ = Prints::of(&whole[..cut.min(whole.len())]);
        }
        let mut odd = whole.clone();
        for at in (0..odd.len()).step_by(97) {
            odd[at] ^= 0x55;
        }
        let _ = Prints::of(&odd);
    }
    // software: its hash is all
    let program = of(&[0x7f, b'E', b'L', b'F', 0, 0, 1]);
    assert!(program.text.is_none() && program.image.is_none() && program.sound.is_none());
}

#[test]
fn the_digest_names_every_print() {
    let book = of(b"It was a bright cold day and the clocks were striking.");
    assert!(book.text.is_some());
    let mut other = book.clone();
    assert_eq!(book.digest(), other.digest());
    other.text.as_mut().unwrap().0[0] ^= 1;
    assert_ne!(book.digest(), other.digest());
    other.text = None;
    assert_ne!(book.digest(), other.digest());
}

#[test]
fn speech_is_cut_so_that_no_word_is_lost() {
    for seconds in [1, 119, 120, 121, 236, 3_600, 36_000] {
        let all = slices(seconds);
        assert_eq!((all[0].from, all[all.len() - 1].to), (0, seconds));
        for pair in all.windows(2) {
            assert_eq!(pair[0].to - pair[1].from, 5);
        }
        assert!(all.iter().all(|s| s.to - s.from <= 120 && s.to > s.from));
    }
    assert!(slices(0).is_empty());
    let most = Share::from_ppm(700_000).unwrap();
    let said = "one of the things we rarely speak about is how long it takes";
    let heard = "one of the things we rarely speak about is how long it makes";
    assert!(agree(said, heard, most));
    assert!(!agree(said, "I will not listen to this at all today", most));
    assert!(agree("", " … ", most));
    assert!(print([said, heard]).is_some());
}

#[test]
fn comparing_sounds_never_takes_long() {
    use capita_prints::sound::SoundPrint;
    // hours of one tone, of another, of a loop, of something else
    let long = 150_000_u32;
    let sound = |f: fn(u32) -> u32| SoundPrint((0..long).map(f).collect());
    let tones = [
        sound(|_| 7),
        sound(|n| 7 + u32::from(n % 90 == 0)),
        sound(|n| (n % 97).wrapping_mul(0x9e37_79b9)),
        sound(|n| (n + 1_000).wrapping_mul(0x9e37_79b9)),
    ];
    let begun = std::time::Instant::now();
    let close = [
        tones[0].similarity(&tones[1]),
        tones[2].similarity(&tones[2]),
        tones[2].similarity(&tones[3]),
    ];
    assert_eq!(close, [Share::ONE, Share::ONE, Share::ZERO]);
    assert!(begun.elapsed().as_secs() < 30, "{:?}", begun.elapsed());
}

/// Sounds, films and pictures broken in every way (task 2.69).
#[test]
fn broken_files_are_read_or_refused() {
    use capita_hostile::{feed, rounds};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["tune.mp3", "piece.m4a", "video.mp4"] {
        let mut good = std::fs::read(dir.join(name)).unwrap();
        // A second or two of sound: the decoder is slow without optimisation.
        good.truncate(16 * 1024);
        feed(name, &[good], rounds(25), |bytes| {
            let _ = capita_prints::Prints::of(bytes);
        });
    }
}

/// The same print as Chromaprint itself makes, where ffmpeg has it built in.
#[test]
fn acoustid_gets_the_print_it_knows() {
    let steps = [200_u32, 330, 250, 440, 290];
    let song = |i: u32| {
        let step = steps[(i / 7_000) as usize % steps.len()];
        let high = |n: u32| (i * step * n / 11_025).is_multiple_of(2);
        let voice = |n, loud: i16| if high(n) { loud } else { -loud };
        voice(1, 6_000) + voice(2, 3_000) + voice(3, 1_500)
    };
    let whole = wave(130, song);
    let print = capita_prints::AcoustPrint::of(&whole).unwrap().unwrap();
    assert_eq!(print.seconds, 130);
    // algorithm 1, and the number of its parts
    assert!(print.print.starts_with("AQAD"), "{}", &print.print[..8]);
    // two minutes are asked for: what follows changes only the length
    let longer = wave(140, song);
    let longer = capita_prints::AcoustPrint::of(&longer).unwrap().unwrap();
    assert_eq!((longer.seconds, &longer.print), (140, &print.print));
    assert_eq!(
        capita_prints::AcoustPrint::of(&wave(30, |_| 0)).unwrap(),
        None
    );
    assert_eq!(capita_prints::AcoustPrint::of(b"a story").unwrap(), None);
    assert!(capita_prints::AcoustPrint::of(&whole[..30]).is_ok());

    let two_minutes = wave(120, song);
    let path = std::env::temp_dir().join(format!("acoust-{}.wav", std::process::id()));
    std::fs::write(&path, &two_minutes).unwrap();
    let theirs = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&path)
        .args(["-f", "chromaprint", "-fp_format", "base64", "-"])
        .output();
    std::fs::remove_file(&path).unwrap();
    match theirs {
        Ok(out) if out.status.success() => {
            let theirs = String::from_utf8(out.stdout).unwrap();
            assert_eq!(theirs.trim(), print.print);
        }
        _ => println!("no ffmpeg with Chromaprint here: not compared"),
    }
}
