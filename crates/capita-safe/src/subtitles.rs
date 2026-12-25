// Capita Money – capita-safe
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Subtitles: SRT and WebVTT in, WebVTT out. Only times and plain letters
//! are kept, so nothing in them can reach out of a player: old SRT files
//! carry HTML, WebVTT may carry styles.

use crate::{quoted, Refusal};

/// Most cues of one film.
const CUES: usize = 50_000;
/// Most letters shown at once.
const LETTERS: usize = 1_000;

/// Words shown for a while.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    /// From this thousandth of a second on.
    pub from: u64,
    /// Until this one.
    pub to: u64,
    /// One or more lines.
    pub text: String,
}

/// `01:02:03,456`, `02:03.456` in thousandths of a second.
fn time(text: &str) -> Option<u64> {
    let (clock, thousandths) = text.trim().split_once([',', '.'])?;
    if thousandths.len() != 3 {
        return None;
    }
    let mut seconds = 0u64;
    let parts = clock.split(':').count();
    for part in clock.split(':') {
        let part: u64 = part.trim().parse().ok().filter(|n| *n < 1_000)?;
        seconds = seconds.checked_mul(60)?.checked_add(part)?;
    }
    if !(2..=3).contains(&parts) {
        return None;
    }
    seconds
        .checked_mul(1_000)?
        .checked_add(thousandths.parse().ok()?)
}

/// Letters without tags (`<i>`, `<font …>`, `{\an8}`) and signs that steer.
fn plain(line: &str, out: &mut String) {
    let mut rest = line;
    // behind the last end no tag begins: else a line of beginnings alone
    // would be searched to its end for each of them
    let last = |sign: char| {
        line.rfind(sign)
            .map_or(0, |at| line.len().saturating_sub(at))
    };
    let (tags, orders) = (last('>'), last('}'));
    while let Some(c) = rest.chars().next() {
        let tag = rest
            .strip_prefix('<')
            .filter(|r| r.len() >= tags && tags > 0)
            .and_then(|r| {
                let begins = r.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
                // a time inside a line, for karaoke
                let begins = begins || r.starts_with(|c: char| c.is_ascii_digit());
                begins.then(|| r.split_once('>')).flatten()
            });
        let order = rest
            .strip_prefix("{\\")
            .filter(|r| r.len() >= orders && orders > 0)
            .and_then(|r| r.split_once('}'));
        if let Some((_, after)) = tag.or(order) {
            rest = after;
            continue;
        }
        if !c.is_control() {
            out.push(c);
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
}

/// Signs WebVTT writes with a name.
fn unnamed(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
}

/// Reads subtitles, sorted by time.
///
/// # Errors
/// Letters that are not UTF-8, no cue, or too many.
pub fn read(bytes: &[u8]) -> Result<Vec<Cue>, Refusal> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| {
        Refusal::new(
            "letters",
            "the letters of the subtitles are in an old form; save them in UTF-8",
        )
    })?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let web = text.starts_with("WEBVTT");
    let mut cues: Vec<Cue> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else {
            continue;
        };
        // behind the second time WebVTT says where on the screen
        let to = to.split_whitespace().next().unwrap_or_default();
        let (Some(from), Some(to)) = (time(from), time(to)) else {
            return Err(Refusal::new(
                "subtitles",
                format!(
                    "a time in the subtitles that cannot be read: {}",
                    quoted(line)
                ),
            ));
        };
        let mut words = String::new();
        while let Some(line) = lines.next_if(|l| !l.trim().is_empty()) {
            if !words.is_empty() {
                words.push('\n');
            }
            plain(line.trim(), &mut words);
        }
        if web {
            words = unnamed(&words);
        }
        let words = words.trim();
        if words.is_empty() || to <= from {
            continue;
        }
        if words.chars().count() > LETTERS || cues.len() >= CUES {
            return Err(Refusal::too_much("subtitles"));
        }
        cues.push(Cue {
            from,
            to,
            text: words.to_owned(),
        });
    }
    if cues.is_empty() {
        return Err(Refusal::new("subtitles", "no subtitles in the file"));
    }
    cues.sort_by_key(|c| c.from);
    Ok(cues)
}

fn clock(ms: u64) -> String {
    let s = ms / 1_000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3_600,
        s / 60 % 60,
        s % 60,
        ms % 1_000
    )
}

/// Writes WebVTT, as browsers and players read it.
#[must_use]
pub fn vtt(cues: &[Cue]) -> Vec<u8> {
    let mut out = String::from("WEBVTT\n");
    for c in cues {
        out.push_str(&format!("\n{} --> {}\n", clock(c.from), clock(c.to)));
        let words = c
            .text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        out.push_str(&words);
        out.push('\n');
    }
    out.into_bytes()
}

/// A language as `en` or `pt-BR`.
///
/// # Errors
/// Anything else.
pub fn language(name: &str) -> Result<&str, Refusal> {
    let mut parts = name.split('-');
    let good = parts
        .next()
        .is_some_and(|l| (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()))
        && parts
            .all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
    if good && name.len() <= 20 {
        return Ok(name);
    }
    Err(Refusal::new(
        "language",
        format!(
            "a language is written as en, de or pt-BR, not {}",
            quoted(name)
        ),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn srt_and_vtt_become_plain_vtt() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n{\\an8}<i>Hello</i> <script>x</script> 3 < 4 & more\r\nyou\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nBye\r\n";
        let cues = read(srt.as_bytes()).unwrap();
        assert_eq!(cues.first().unwrap().text, "Hello x 3 < 4 & more\nyou");
        let out = String::from_utf8(vtt(&cues)).unwrap();
        assert!(out.starts_with(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.500\nHello x 3 &lt; 4 &amp; more\nyou\n\n"
        ));
        // what is written reads the same
        assert_eq!(read(out.as_bytes()).unwrap(), cues);
        let styled = "WEBVTT\n\nSTYLE\n::cue { background: url(http://x/y) }\n\n01:02.000 --> 01:03.000 line:0\n<c.red>A</c> &amp;lt;\n";
        let cues = read(styled.as_bytes()).unwrap();
        assert_eq!(cues.first().unwrap().text, "A &lt;");
        assert_eq!(cues.first().unwrap().from, 62_000);
    }

    #[test]
    fn what_is_none_is_refused() {
        assert_eq!(read(b"").unwrap_err().code, "subtitles");
        assert_eq!(read(b"a --> b\nx").unwrap_err().code, "subtitles");
        assert_eq!(read(b"\xe4").unwrap_err().code, "letters");
        assert!(language("en").is_ok() && language("pt-BR").is_ok());
        assert!(language("../x").is_err() && language("EN").is_err() && language("").is_err());
    }
}
