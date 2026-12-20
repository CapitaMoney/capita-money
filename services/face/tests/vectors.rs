// Capita Money – capita-face
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The shared test vector of request digest v2 (ADR 0038): what the app's
//! WebAssembly and the identity service must both compute. Rewrite it with
//! `CAPITA_WRITE_VECTORS=1` – only on purpose: a change breaks every phone
//! with the old app.

#![allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]

use capita_face::embed::Print;
use capita_face::live::Step;
use capita_face::outcome::{print_to_bytes, request_digest, Outcome, Request};
use capita_mrtd::digests::GroupDigests;

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/vectors/document-v2.json"
);

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// The vector as JSON, with every input in hexadecimal.
fn vector() -> String {
    let sod = b"\x77\x03sod".to_vec();
    let dg1 = b"\x61\x03dg1".to_vec();
    let dg2 = b"\x75\x0bphoto bytes".to_vec();
    let dg15 = b"\x6f\x04dg15".to_vec();
    let active = [0xa5u8; 64];
    let digests = GroupDigests::of(&dg2);
    let steps = Step::parse("left,blink,up").unwrap();
    let detector = unhex(capita_face::DETECTOR_SHA256);
    let recogniser = unhex(capita_face::RECOGNISER_SHA256);
    let outcome = Outcome {
        frames: 23,
        fault: 0,
        likeness: Some(0.712_345),
        depth: Some(0.183_2),
        blink_seen: true,
    };
    let nonce: [u8; 32] = core::array::from_fn(|i| u8::try_from(i).unwrap());
    let session = "0123456789abcdef0123456789abcdef";
    let request = Request {
        nonce: &nonce,
        session,
        sod: &sod,
        dg1: &dg1,
        dg14: None,
        dg15: Some(&dg15),
        active: Some(&active),
        chip_authenticated: false,
        dg2: &digests,
        steps: &steps,
        detector: detector.as_slice().try_into().unwrap(),
        recogniser: recogniser.as_slice().try_into().unwrap(),
        outcome: &outcome,
        print: None,
    };
    let digest = request_digest(&request);
    // face dedup (ADR 0030): the phone adds the print of the chip photo
    let print = Print(core::array::from_fn(|i| match i {
        0 => 0.6,
        1 => 0.8,
        _ => 0.0,
    }));
    let with_print = request_digest(&Request {
        print: Some(&print),
        ..request
    });
    format!(
        "{{\n  \"about\": \"request digest v2 (ADR 0038): capita_face::outcome::request_digest, in the app (capita-face-wasm) and the identity service\",\n  \"nonce\": \"{}\",\n  \"session\": \"{session}\",\n  \"sod\": \"{}\",\n  \"dg1\": \"{}\",\n  \"dg2\": \"{}\",\n  \"dg2Digests\": \"{}\",\n  \"dg14\": null,\n  \"dg15\": \"{}\",\n  \"active\": \"{}\",\n  \"chipAuthenticated\": false,\n  \"steps\": \"{}\",\n  \"detector\": \"{}\",\n  \"recogniser\": \"{}\",\n  \"outcome\": \"{}\",\n  \"digest\": \"{}\",\n  \"print\": \"{}\",\n  \"digestWithPrint\": \"{}\"\n}}\n",
        hex(&nonce),
        hex(&sod),
        hex(&dg1),
        hex(&dg2),
        hex(&digests.to_bytes()),
        hex(&dg15),
        hex(&active),
        Step::words(&steps),
        hex(&detector),
        hex(&recogniser),
        hex(&outcome.to_bytes()),
        hex(&digest),
        hex(&print_to_bytes(&print)),
        hex(&with_print),
    )
}

#[test]
fn request_digest_v2_matches_the_shared_vector() {
    let now = vector();
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(FILE, &now).unwrap();
    }
    let kept = std::fs::read_to_string(FILE).expect("tests/vectors/document-v2.json");
    assert_eq!(
        now, kept,
        "request digest v2 changed: every phone's app must change with it"
    );
}
