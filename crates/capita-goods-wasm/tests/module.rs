// SPDX-License-Identifier: AGPL-3.0-only
//! The module as the app's worker talks to it: one message in, one out.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, missing_docs)]

use capita_goods_wasm::run;
use serde_json::{json, Value};

fn rules() -> Value {
    json!({
        "kinds": ["sound", "pictures", "things", "practical", "video"], "kbps": 192,
        "speech_kbps": 64, "listen_kbps": 96, "taste": 30, "sizes": [2560, 1080], "preview": 480,
        "overlap": 10, "file_bytes": 105_000_000, "sample_bytes": 5_000_000,
    })
}

fn message(head: &Value, files: &[&[u8]]) -> Vec<u8> {
    let head = head.to_string();
    let mut out = u32::try_from(head.len()).unwrap().to_le_bytes().to_vec();
    out.extend_from_slice(head.as_bytes());
    files.iter().for_each(|f| out.extend_from_slice(f));
    out
}

fn ask(head: &Value, files: &[&[u8]]) -> (Value, Vec<u8>) {
    let out = run(&message(head, files));
    let len = usize::try_from(u32::from_le_bytes(out[..4].try_into().unwrap())).unwrap();
    let head = serde_json::from_slice(&out[4..4 + len]).unwrap();
    (head, out[4 + len..].to_vec())
}

fn ready(name: &str, file: &[u8]) -> (Value, Vec<u8>) {
    ask(
        &json!({ "op": "ready", "name": name, "rules": rules() }),
        &[file],
    )
}

/// One second of a tone.
fn wav() -> Vec<u8> {
    let rate = 44_100u32;
    let bytes = rate * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(rate.to_le_bytes());
    out.extend(bytes.to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for n in 0..rate {
        let high = n % 100 < 50;
        out.extend(if high { 4_000i16 } else { -4_000 }.to_le_bytes());
    }
    out
}

#[test]
fn a_sound_becomes_a_work_and_passes_the_question_buyers_ask() {
    let (head, bytes) = ready("Mein Lied.wav", &wav());
    let files = head["good"]["files"].as_array().unwrap();
    assert_eq!(
        (&files[0]["role"], &files[0]["ending"]),
        (&json!("work"), &json!("mp3"))
    );
    let sizes: Vec<usize> = files
        .iter()
        .map(|f| usize::try_from(f["bytes"].as_u64().unwrap()).unwrap())
        .collect();
    assert_eq!(sizes.iter().sum::<usize>(), bytes.len());
    let work = &bytes[..sizes[0]];
    let (seen, none) = ask(&json!({ "op": "pass", "name": "x.mp3" }), &[work]);
    assert_eq!(seen["seen"]["sha256"], files[0]["sha256"]);
    assert!(none.is_empty());
    // The same again gives the same work: its hash is its name.
    assert_eq!(ready("Mein Lied.wav", &wav()).0, head);
}

#[test]
fn words_go_as_they_are_and_other_names_help_nobody() {
    let (head, bytes) = ready("story.txt", b"Once upon a time.");
    assert_eq!(head["good"]["files"][0]["ending"], "txt");
    assert_eq!(bytes, b"Once upon a time.");
    for (name, file) in [
        ("story.txt", &b"MZ\x90\x00\x03\x00\x00\x00program"[..]),
        ("book.epub", b"PK\x03\x04 no book"),
        ("song.mp3", b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00"),
        ("empty.pdf", b""),
    ] {
        let (head, bytes) = ready(name, file);
        assert!(head["refused"]["code"].is_string(), "{name}: {head}");
        assert!(bytes.is_empty());
    }
}

#[test]
fn a_message_that_is_none_is_answered_and_stops_nothing() {
    for bad in [
        &b""[..],
        b"\x01",
        b"\xff\xff\xff\xff{}",
        b"\x02\x00\x00\x00{}",
        b"\x03\x00\x00\x00{\"a",
    ] {
        let out = run(bad);
        let head: Value = serde_json::from_slice(&out[4..]).unwrap();
        assert!(head["error"].is_string(), "{head}");
    }
    // Subtitles longer than what came.
    for lengths in [json!([5_000]), json!([usize::MAX, 2])] {
        let ask_ =
            json!({ "op": "ready", "name": "a.mp4", "subtitles": lengths, "rules": rules() });
        assert_eq!(ask(&ask_, &[b"short"]).0["refused"]["code"], "damaged");
    }
    // Every message cut short, and with one byte changed.
    let good = message(&json!({ "op": "pass", "name": "a.txt" }), &[b"Words."]);
    for n in 0..good.len() {
        let _ = run(&good[..n]);
        let mut other = good.clone();
        other[n] ^= 0x20;
        let _ = run(&other);
    }
}

#[test]
fn a_work_becomes_its_listening_copy() {
    let (_, work) = ready("song.wav", &wav());
    let (head, _) = ready("song.wav", &wav());
    let long = head["good"]["files"][0]["bytes"].as_u64().unwrap();
    let work = &work[..usize::try_from(long).unwrap()];
    let ask_for = json!({ "op": "listen", "rules": rules() });
    let (head, copy) = ask(&ask_for, &[work]);
    assert_eq!(head["good"]["files"][0]["role"], "listening");
    assert_eq!(head["good"]["files"][0]["bytes"], copy.len());
    assert!(copy.len() < work.len());
    let (head, _) = ask(&ask_for, &[b"no sound"]);
    assert_eq!(head["refused"]["code"], "other-sound");
}

#[test]
fn a_bought_file_tells_what_it_is() {
    let (head, work) = ready("Song.wav", &wav());
    let size = usize::try_from(head["good"]["files"][0]["bytes"].as_u64().unwrap()).unwrap();
    let (head, rest) = ask(&json!({ "op": "inside" }), &[&work[..size]]);
    assert_eq!(head["inside"]["ending"], "mp3");
    assert_eq!(head["inside"]["chapters"], json!([]));
    assert!(rest.is_empty());
    let (head, _) = ask(
        &json!({ "op": "inside" }),
        &[b"<html><script>x()</script></html>"],
    );
    assert!(head["refused"]["code"].is_string(), "{head}");
}
