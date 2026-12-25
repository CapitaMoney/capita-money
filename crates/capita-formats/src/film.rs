// Capita Money – capita-formats
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Lessons and short films, and sound in the same form (M4A).
//!
//! Films are not turned into another form: that needs hours of work, and
//! the patents on H.264 are not all over (ADR 0160). Every phone and every
//! program for cutting writes MP4 with H.264; it is read and written anew
//! by `capita_safe::film`, with the subtitles in it.

use crate::{sound, Beside, Good, Kind, Made, Role, Rules, Said};
use capita_safe::film::{Film, Holds};
use capita_safe::subtitles::{language, read, vtt};

/// Makes a film ready, or a sound in the same form.
pub(crate) fn make(
    bytes: &[u8],
    beside: &Beside,
    subtitles: &[&[u8]],
    rules: &Rules,
) -> Result<Good, Said> {
    let mut film = Film::read(bytes)?;
    let long = film.long() / 1_000;
    if beside.subtitles.len() != subtitles.len() {
        return Err(Said::new(
            "subtitles",
            "every file of subtitles needs its language",
        ));
    }
    for (name, bytes) in beside.subtitles.iter().zip(subtitles) {
        let name = language(name)?.to_owned();
        let cues = read(bytes)?;
        if cues.iter().all(|c| c.from >= film.long()) {
            return Err(Said::new(
                "subtitles",
                format!("the subtitles ({name}) begin when the film is over"),
            ));
        }
        // what the seller gives beside the film counts more than what is in it
        film.subtitles.retain(|(n, _)| *n != name);
        film.subtitles.push((name, cues));
    }
    let pictures = film.has_pictures();
    if !pictures {
        film.subtitles.clear();
    }
    let mut good = Good::new(if pictures { Kind::Video } else { Kind::Sound });
    good.fact("length", sound::clock(long));
    if let Some((w, h)) = film.size() {
        good.fact("dots", format!("{w} \u{d7} {h} dots"));
        if w.min(h) > 1_200 {
            good.note(
                "very-fine",
                "finer than 1080p: the file is large, and few buyers will see the difference",
            );
        }
    }
    let voices = film
        .tracks
        .iter()
        .filter(|t| matches!(t.holds, Holds::Sound(..)))
        .count();
    if voices == 0 {
        good.note("silent", "the film has no sound");
    }
    // two of one language, one of them for the deaf: two files
    let mut words: Vec<String> = Vec::new();
    for (at, (name, _)) in film.subtitles.iter().enumerate() {
        let before = film.subtitles.iter().take(at);
        let same = before.filter(|(n, _)| n.eq_ignore_ascii_case(name));
        words.push(match same.count() {
            0 => name.clone(),
            n => format!("{name}-{}", n.saturating_add(1)),
        });
    }
    if !words.is_empty() {
        good.fact("subtitles", words.join(", "));
    }
    if !film.left_out.is_empty() {
        good.note(
            "left-out",
            "pictures, sound and subtitles are kept; other tracks (places, times, covers, sound for special headphones) are gone",
        );
    }
    let (ending, mime) = if pictures {
        ("mp4", "video/mp4")
    } else {
        ("m4a", "audio/mp4")
    };
    good.files
        .push(Made::new(Role::Work, ending, mime, film.write()?));
    for (name, (_, cues)) in words.into_iter().zip(&film.subtitles) {
        good.files.push(Made::new(
            Role::Subtitles(name),
            "vtt",
            "text/vtt",
            vtt(cues),
        ));
    }
    // a taste of a film shorter than three tastes would give too much away
    if long >= u64::from(rules.taste).saturating_mul(3) {
        let from = beside.taste_from.min(
            u32::try_from(long)
                .unwrap_or(u32::MAX)
                .saturating_sub(rules.taste),
        );
        // a fine film is large: rather a shorter taste than none
        for part in 1..=4 {
            let taste = film
                .piece(from, rules.taste.checked_div(part).unwrap_or(0).max(5))
                .write()?;
            if taste.len() <= capita_safe::index(rules.sample_bytes.into()) {
                good.files.push(Made::new(Role::Taste, ending, mime, taste));
                break;
            }
        }
    }
    Ok(good)
}
