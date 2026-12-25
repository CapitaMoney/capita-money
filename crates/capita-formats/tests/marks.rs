// SPDX-License-Identifier: AGPL-3.0-only
//! Marks in sound (ADR 0163), here because the maker of MP3 is here. The
//! music is made by the test.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing
)]

use capita_formats::{make, Beside, Role, Rules};
use capita_hostile::{feed, rounds, Dice};
use capita_marks::handover::handover;
use capita_marks::payload::{Mark, Payload};
use capita_marks::{carries, differences, personalise, Kind};
use std::io::Cursor;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::probe::Hint;

const RATE: u32 = 44_100;

fn sale(n: usize) -> Mark {
    Mark::for_sale(&[7; 32], &n.to_string(), 0).unwrap()
}

/// Notes one after another, each a little different.
fn music(seconds: u32) -> Vec<f32> {
    let mut dice = Dice::new(11);
    let mut out = vec![0f32; (RATE * seconds) as usize];
    let mut at = 0;
    while at < out.len() {
        let mut one = |most: usize| dice.below(most) as f32;
        let (tone, loud) = (110.0 * 2f32.powf(one(30) / 12.0), 0.15 + one(100) / 250.0);
        let long = RATE as f32 * (0.15 + one(10) / 25.0);
        for n in 0..long as usize * 2 {
            let x = n as f32 / RATE as f32;
            let swell = (x / 0.01).min(1.0) * (-x * 5.0).exp();
            let wave: f32 = (1..5u8)
                .map(|k| (x * tone * f32::from(k) * std::f32::consts::TAU).sin() / f32::from(k))
                .sum();
            if let Some(o) = out.get_mut(at + n) {
                *o += wave * swell * loud;
            }
        }
        at += long as usize;
    }
    out
}

fn wav(sound: &[f32]) -> Vec<u8> {
    let data: Vec<u8> = sound
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes())
        .collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

/// A sound as the seller's tool makes it.
fn mp3(sound: &[f32]) -> Vec<u8> {
    let text = include_str!("../../../rules/alpha.toml");
    let rules = Rules::read(&capita_rulefile::RuleSet::from_toml(text).unwrap()).unwrap();
    let good = make("a.wav", &wav(sound), &Beside::default(), &[], &rules).unwrap();
    let work = good.files.into_iter().find(|f| f.role == Role::Work);
    work.unwrap().bytes
}

/// What a player gives to the loudspeaker.
fn played(mp3: &[u8]) -> Vec<f32> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(mp3.to_vec())), Default::default());
    let gapless = FormatOptions {
        enable_gapless: true,
        ..FormatOptions::default()
    };
    let mut probed = symphonia::default::get_probe()
        .format(&Hint::new(), source, &gapless, &Default::default())
        .unwrap();
    let params = probed.format.tracks()[0].codec_params.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .unwrap();
    let mut out = Vec::new();
    while let Ok(packet) = probed.format.next_packet() {
        let Ok(heard) = decoder.decode(&packet) else {
            continue;
        };
        let mut buffer = SampleBuffer::<f32>::new(heard.capacity() as u64, *heard.spec());
        buffer.copy_interleaved_ref(heard);
        out.extend_from_slice(buffer.samples());
    }
    out
}

#[test]
fn a_changed_copy_names_its_sale_and_nobody_else() {
    let sales: Vec<Mark> = (0..500).map(sale).collect();
    let original = mp3(&music(90));
    let copy = personalise(&original, &sales[7]).unwrap();
    assert_eq!(Kind::of(&copy), Kind::Sound);
    assert_eq!(copy.len(), original.len());
    assert!(capita_safe::gate::look("a.mp3", &copy).is_ok());
    let sound = played(&copy);
    let quiet: Vec<f32> = sound.iter().map(|s| s * 0.3).collect();
    let mut dice = Dice::new(3);
    let noisy: Vec<f32> = sound
        .iter()
        .map(|s| s + (dice.below(200) as f32 - 100.0) / 10_000.0)
        .collect();
    let second = RATE as usize;
    // 2 % faster
    let fast: Vec<f32> = (0..sound.len() * 100 / 102)
        .map(|n| sound[n * 102 / 100])
        .collect();
    for (name, bytes) in [
        ("as it is", copy.clone()),
        ("as WAV", wav(&sound)),
        ("MP3 again", mp3(&sound)),
        ("quieter", mp3(&quiet)),
        ("noise", mp3(&noisy)),
        ("without the beginning", mp3(&sound[9 * second + 777..])),
        ("faster", mp3(&fast)),
    ] {
        let found = differences(&original, &bytes).unwrap().trace(&sales);
        let named: Vec<Payload> = found.sales.iter().map(|s| s.0).collect();
        assert_eq!(named, [sales[7].payload], "{name}: {found:?}");
    }
    let stranger = personalise(&original, &sale(9_999)).unwrap();
    for bytes in [&original, &stranger] {
        let found = differences(&original, bytes).unwrap().trace(&sales);
        assert!(found.sales.is_empty(), "{found:?}");
    }
    let short = mp3(&music(12));
    assert!(personalise(&short, &sales[7]).is_err());
    assert_eq!(
        handover("small-part", "a.mp3", &short).unwrap().name(),
        "none"
    );
    // somebody who knows the payload from a book, but not the secret
    let forged = Mark::for_sale(&[8; 32], "7", 0).unwrap();
    let copy = personalise(&copy, &forged).unwrap();
    let found = differences(&original, &copy).unwrap().trace(&sales);
    assert_eq!(found.sales.first().map(|s| s.0), Some(sales[7].payload));
}

#[test]
fn a_small_part_completes_and_marks_the_file_for_everybody() {
    let work = mp3(&music(60));
    let way = handover("small-part", "a.mp3", &work).unwrap();
    assert_eq!(way.name(), "small-part");
    let all = way.everybody(&work).unwrap();
    assert_eq!(all.len(), work.len());
    // without the part there is nothing to hear
    let loud = |b: &[u8]| played(b).iter().map(|s| s * s).sum::<f32>();
    assert!(
        loud(&all) < loud(&work) / 1_000.0,
        "{} {}",
        loud(&all),
        loud(&work)
    );
    let (a, b) = (
        way.one(&work, &sale(1)).unwrap(),
        way.one(&work, &sale(2)).unwrap(),
    );
    assert!(a != b && a.len() < work.len() / 50, "{}", a.len());
    let copy = way.open(all.clone(), &a).unwrap();
    assert_eq!(copy, personalise(&work, &sale(1)).unwrap());
    // parts that do not belong together
    let other = way.everybody(&mp3(&music(50))).unwrap();
    assert!(way.open(other, &a).is_err());
    let short = a[..a.len() - 1].to_vec();
    let mut changed = a.clone();
    changed[2_000] = 255;
    for bad in [
        &short[..],
        &[],
        b"CapitaL1",
        &[a.clone(), vec![0]].concat(),
        &changed,
    ] {
        assert!(way.open(all.clone(), bad).is_err());
    }
}

/// Hits after silence, where the sound before a hit depends on the coins: what
/// passed the trial never fails at a sale.
#[test]
fn no_sale_fails_after_the_trial() {
    let mut sound = vec![0f32; RATE as usize * 40];
    let mut dice = Dice::new(5);
    let mut at = 0;
    while at < sound.len() {
        for n in 0..6_000 {
            if let Some(s) = sound.get_mut(at + n) {
                let fades = (-(n as f32) / 900.0).exp();
                *s = (dice.below(2_000) as f32 / 1_000.0 - 1.0) * 0.9 * fades;
            }
        }
        at += 12_000 + dice.below(9_000);
    }
    let work = mp3(&sound);
    let way = handover("small-part", "a.mp3", &work).unwrap();
    assert_eq!(way.name(), "small-part");
    let all = way.everybody(&work).unwrap();
    for n in 0..60 {
        let copy = way.open(all.clone(), &way.one(&work, &sale(n)).unwrap());
        assert!(carries(&work, &copy.unwrap(), &sale(n)).unwrap(), "{n}");
    }
}

#[test]
fn hostile_sound() {
    let work = mp3(&music(30));
    let part = handover("small-part", "a.mp3", &work).unwrap();
    let one = part.one(&work, &sale(1)).unwrap();
    let all = part.everybody(&work).unwrap();
    feed("sound", &[work.clone(), all.clone()], rounds(60), |bytes| {
        let _ = personalise(bytes, &sale(1));
        let _ = differences(&work, bytes);
        let _ = part.open(bytes.to_vec(), &one);
    });
    feed("part", &[one], rounds(300), |bytes| {
        let _ = part.open(all.clone(), bytes);
    });
}
