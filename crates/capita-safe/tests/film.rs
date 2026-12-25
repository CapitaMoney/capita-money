// SPDX-License-Identifier: AGPL-3.0-only
//! Films: what is seen stays, what was filmed along goes.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

mod samples;

use capita_hostile::{feed, rounds};
use capita_safe::boxes::boxed;
use capita_safe::film::{Film, Holds};
use capita_safe::subtitles::Cue;
use samples::{film, picture, Shape};

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

#[test]
fn a_film_without_what_was_filmed_along() {
    let from = film(&Shape::default());
    assert!(holds(&from, b"secret"));
    let read = Film::read(&from).unwrap();
    assert_eq!(read.tracks.len(), 2);
    assert_eq!(read.long(), 1_000);
    assert_eq!(read.size(), Some((640, 360)));
    assert!(read.left_out.contains("meta"));
    let first = read.tracks.first().unwrap();
    assert_eq!(first.holds, Holds::Pictures(640, 360));
    assert_eq!(&first.language, b"eng");
    let out = read.write().unwrap();
    assert!(!holds(&out, b"secret"), "names and places are gone");
    for n in 0..10 {
        assert!(holds(&out, &picture(n)), "picture {n} is there");
    }
    // what is finished stays as it is
    let again = Film::read(&out).unwrap();
    assert!(again.left_out.is_empty());
    assert_eq!(again.write().unwrap(), out);
}

/// What the seller cut away with the phone is still in its file.
#[test]
fn what_was_cut_away_is_not_sold() {
    // shown from picture 6 to 7; picture 5 is the last whole one before
    let edit = Some((360, 120));
    let from = film(&Shape {
        edit,
        ..Shape::default()
    });
    let read = Film::read(&from).unwrap();
    assert_eq!(read.long(), 200);
    let out = read.write().unwrap();
    let there: Vec<u8> = (0..10).filter(|n| holds(&out, &picture(*n))).collect();
    assert_eq!(there, [5, 6, 7]);
    assert_eq!(Film::read(&out).unwrap().write().unwrap(), out);
}

#[test]
fn subtitles_go_in_and_come_out() {
    let from = film(&Shape::default());
    let mut read = Film::read(&from).unwrap();
    let cue = |from, to, text: &str| Cue {
        from,
        to,
        text: text.into(),
    };
    let cues = vec![cue(100, 300, "Grüße"), cue(300, 500, "two\nlines")];
    read.subtitles.push(("pt-BR".into(), cues.clone()));
    // two at once, and one longer than the film
    let both = vec![cue(0, 400, "a"), cue(200, 5_000, "b")];
    read.subtitles.push(("de".into(), both));
    let out = read.write().unwrap();
    let again = Film::read(&out).unwrap();
    let mut words = again.subtitles.iter();
    assert_eq!(words.next(), Some(&("pt-BR".to_owned(), cues)));
    let (name, words) = words.next().unwrap();
    assert_eq!(name, "de");
    let texts: Vec<&str> = words.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["a", "a\nb", "b"]);
    assert_eq!(words.last().unwrap().to, 1_000);
}

#[test]
fn a_taste_begins_with_a_whole_picture() {
    let from = film(&Shape::default());
    let taste = Film::read(&from).unwrap().piece(0, 1);
    assert_eq!(taste.long(), 1_000);
    let nothing = Film::read(&from).unwrap().piece(5, 1);
    assert!(nothing.tracks.is_empty() || nothing.long() == 0);
}

#[test]
fn what_others_cannot_play_is_refused() {
    let no = |shape: Shape| Film::read(&film(&shape)).unwrap_err();
    let usual = Shape::default;
    for name in [*b"hvc1", *b"av01", *b"apch", *b"encv"] {
        let no = no(Shape {
            pictures: name,
            ..usual()
        });
        assert_eq!(no.code, "codec");
    }
    let outside = no(Shape { here: 0, ..usual() });
    assert_eq!(outside.code, "elsewhere");
    let pieces = no(Shape {
        beside: boxed(b"moof", &[b"x"]),
        ..usual()
    });
    assert_eq!(pieces.code, "in-pieces");
    let none = no(Shape {
        video: false,
        sound: false,
        ..usual()
    });
    assert_eq!(none.code, "empty");
    assert_eq!(Film::read(b"").unwrap_err().code, "damaged");
}

/// A small file that names the same bytes again and again.
#[test]
fn a_film_does_not_grow() {
    let from = film(&Shape::default());
    let mut bad = from.clone();
    // the tables of lengths: all pictures as long as the whole file
    let at = from.windows(4).position(|w| w == b"stsz").unwrap() + 16;
    for n in 0..10 {
        let long = u32::try_from(from.len() / 2).unwrap().to_be_bytes();
        bad.splice(at + n * 4..at + n * 4 + 4, long);
    }
    assert!(matches!(
        Film::read(&bad).unwrap_err().code,
        "bomb" | "damaged"
    ));
    // many tracks that share one sound: each alone would be fine
    let mut many = film(&Shape {
        again: 25,
        ..Shape::default()
    });
    assert!(Film::read(&many).is_ok());
    let thirty = [0, 0, 0, 30].repeat(10);
    let tables: Vec<usize> = (0..many.len())
        .filter(|at| many.get(*at..at + 40) == Some(&thirty[..]))
        .collect();
    assert_eq!(tables.len(), 26);
    for at in tables {
        many.splice(at..at + 40, [0, 0, 0, 200].repeat(10));
    }
    assert_eq!(Film::read(&many).unwrap_err().code, "bomb");
}

#[test]
fn no_film_breaks_the_reader() {
    let good = [
        film(&Shape::default()),
        film(&Shape {
            edit: Some((360, 120)),
            ..Shape::default()
        }),
        film(&Shape {
            video: false,
            ..Shape::default()
        }),
    ];
    feed("film", &good, rounds(4_000), |bytes| {
        if let Ok(film) = Film::read(bytes) {
            let out = film.write().unwrap();
            // what is written can be read
            Film::read(&out).unwrap();
        }
    });
}
