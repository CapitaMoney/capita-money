// Capita Money – capita-face-wasm
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! # capita-face-wasm
//!
//! The phone's side of the face check (ADR 0038), as WebAssembly: the same
//! Rust code as the identity service's fallback check measures here, and
//! the request digest is the one the service recomputes. The photo of the
//! chip and the pictures of the camera stay on the phone; only the numbers
//! ([`capita_face::outcome::Outcome`]) and the hashes of DG2 leave it,
//! signed by the phone's attested key.
//!
//! The interface is [`run`]: an operation and a JSON request, a JSON answer
//! (`{"ok": …}` or `{"error": "…"}`); bytes in base64.
//!
//! | op | request | answer |
//! |---|---|---|
//! | `measure` | `steps` (words), `rules` (the `faceCheck` of `/v1/info`), `dg2` (empty: somebody without a document, ADR 0195), `frames` (JPEG, also as data addresses), `print` (true: face dedup) | `outcome`, `frames`, `fault`, `likeness`, `depth`, `blinkSeen`, `print` (asked for and the chip photo shows one face) |
//! | `steps` | `random` (16 bytes), `rules` | `steps`: a challenge made on the phone, for a vote (ADR 0053) |
//! | `unlock` | `steps`, `rules`, `print` (kept on this phone from its last document check), `frames` | `passed`, `why` (a word, when not) – nothing of it leaves the phone |
//! | `digest` | `nonce`, `session`, `sod`, `dg1`, `dg14`, `dg15`, `active`, `chipAuthenticated`, `dg2`, `steps`, `outcome`, `print` (only for face dedup) | `digest`, `dg2Digests` |
//!
//! The two models are loaded once each ([`load_model`]) and must be the
//! pinned ones (SHA-256, [`capita_face::DETECTOR_SHA256`],
//! [`capita_face::RECOGNISER_SHA256`]). In memory, the bytes go in and out
//! through `face_alloc`, `face_free`, `face_call`.

#![allow(unsafe_code)]

use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use capita_face::live::{Fault, Step};
use capita_face::outcome::{print_from_bytes, print_to_bytes, request_digest, Outcome, Request};
use capita_face::{FaceCheck, Refusal, Settings};
use capita_mrtd::digests::GroupDigests;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

struct Models {
    detector: Option<Vec<u8>>,
    recogniser: Option<Vec<u8>>,
    check: Option<FaceCheck>,
}

static MODELS: Mutex<Models> = Mutex::new(Models {
    detector: None,
    recogniser: None,
    check: None,
});

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn pin(text: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = text
            .get(2 * i..2 * i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(0);
    }
    out
}

fn bytes(text: &str) -> Result<Vec<u8>, String> {
    let data = text
        .find("base64,")
        .map_or(text, |at| text.get(at + 7..).unwrap_or(""));
    STANDARD
        .decode(data.trim())
        .map_err(|_| "not base64".to_owned())
}

fn opt(text: &Option<String>) -> Result<Option<Vec<u8>>, String> {
    text.as_deref().map(bytes).transpose()
}

/// Loads one of the two models; the check is ready once both are in.
/// Answers which one it was.
pub fn load_model(model: &[u8]) -> Result<&'static str, String> {
    let hash = hex(&Sha256::digest(model));
    let mut m = MODELS.lock().map_err(|_| "models lock")?;
    let which = if hash == capita_face::DETECTOR_SHA256 {
        m.detector = Some(model.to_vec());
        "detector"
    } else if hash == capita_face::RECOGNISER_SHA256 {
        m.recogniser = Some(model.to_vec());
        "recogniser"
    } else {
        return Err("not one of the pinned models".into());
    };
    if let (Some(d), Some(r)) = (&m.detector, &m.recogniser) {
        let check = FaceCheck::from_bytes(d, r, Settings::default()).map_err(|e| e.to_string())?;
        m.check = Some(check);
        m.detector = None;
        m.recogniser = None;
    }
    Ok(which)
}

/// The rule values of the check, as `/v1/info` gives them (`faceCheck`);
/// other fields are ignored.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rules {
    same_person: f32,
    moves: usize,
    blink: bool,
    blink_share: f32,
    depth_min: Option<f32>,
    frames: (usize, usize),
}

impl Rules {
    fn settings(&self) -> Settings {
        Settings {
            same_person: self.same_person,
            moves: self.moves,
            blink: self.blink,
            blink_share: self.blink_share,
            depth_min: self.depth_min,
            frames: self.frames,
            ..Settings::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepsReq {
    random: String,
    rules: Rules,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnlockReq {
    steps: String,
    rules: Rules,
    print: String,
    frames: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeasureReq {
    steps: String,
    rules: Rules,
    dg2: String,
    frames: Vec<String>,
    /// Answer the face print of the chip photo too: only when the identity
    /// service does face dedup (ADR 0030); never the photo.
    #[serde(default)]
    print: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DigestReq {
    nonce: String,
    session: String,
    sod: String,
    dg1: String,
    #[serde(default)]
    dg14: Option<String>,
    #[serde(default)]
    dg15: Option<String>,
    #[serde(default)]
    active: Option<String>,
    chip_authenticated: bool,
    dg2: String,
    steps: String,
    outcome: String,
    /// The face print of the chip photo, for face dedup.
    #[serde(default)]
    print: Option<String>,
}

fn pictures(frames: &[String]) -> Result<Vec<capita_face::RgbImage>, String> {
    frames
        .iter()
        .map(|f| {
            bytes(f).and_then(|b| capita_face::picture_from_bytes(&b).map_err(|e| e.to_string()))
        })
        .collect()
}

fn steps(r: StepsReq) -> Result<Value, String> {
    let random = bytes(&r.random)?;
    if random.len() < 16 {
        return Err("random: 16 bytes".into());
    }
    let steps = capita_face::steps_from(&random, r.rules.moves.min(8), r.rules.blink);
    Ok(json!({ "steps": steps.iter().map(|s| s.word()).collect::<Vec<_>>() }))
}

/// What was wrong, as a word the app has a sentence for.
const fn why(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::NotLive(Fault::NoBlink) => "blink",
        Refusal::NotLive(Fault::NoFace(_) | Fault::TooSmall(_)) => "unseen",
        Refusal::NotLive(Fault::SeveralFaces(_)) => "several",
        Refusal::Flat { .. } => "flat",
        Refusal::NotSamePerson { .. } => "other",
        _ => "steps",
    }
}

fn unlock(r: UnlockReq) -> Result<Value, String> {
    let steps = Step::parse(&r.steps).ok_or("steps: unknown word")?;
    let print = print_from_bytes(&bytes(&r.print)?).ok_or("print: 512 bytes, length 1")?;
    let frames = pictures(&r.frames)?;
    let mut m = MODELS.lock().map_err(|_| "models lock")?;
    let check = m.check.as_mut().ok_or("the models are not loaded")?;
    check.settings = r.rules.settings();
    let outcome = check
        .measure_against(&steps, &print, &frames)
        .map_err(|e| e.to_string())?;
    Ok(
        match capita_face::judge(&outcome, &check.settings, &steps) {
            Ok(_) => json!({ "passed": true }),
            Err(refusal) => json!({ "passed": false, "why": why(&refusal) }),
        },
    )
}

fn measure(r: MeasureReq) -> Result<Value, String> {
    let steps = Step::parse(&r.steps).ok_or("steps: unknown word")?;
    // Without a photo: somebody without a document (ADR 0195).
    let document = match bytes(&r.dg2)? {
        dg2 if dg2.is_empty() => None,
        dg2 => Some(capita_face::document_photo(&dg2).map_err(|e| e.to_string())?),
    };
    let frames = pictures(&r.frames)?;
    let mut m = MODELS.lock().map_err(|_| "models lock")?;
    let check = m.check.as_mut().ok_or("the models are not loaded")?;
    check.settings = r.rules.settings();
    let measured = match document {
        Some(document) => check.measure(&steps, &document, &frames),
        None => check.measure_alone(&steps, &frames),
    }
    .map_err(|e| e.to_string())?;
    let o = measured.outcome;
    let mut answer = json!({
        "outcome": STANDARD.encode(o.to_bytes()),
        "frames": o.frames,
        "fault": o.fault,
        "likeness": o.likeness,
        "depth": o.depth,
        "blinkSeen": o.blink_seen,
    });
    if let (true, Some(print)) = (r.print, measured.document.as_ref()) {
        answer["print"] = json!(STANDARD.encode(print_to_bytes(print)));
    }
    Ok(answer)
}

fn digest(r: DigestReq) -> Result<Value, String> {
    let nonce: [u8; 32] = bytes(&r.nonce)?.try_into().map_err(|_| "nonce: 32 bytes")?;
    let steps = Step::parse(&r.steps).ok_or("steps: unknown word")?;
    let outcome = Outcome::from_bytes(&bytes(&r.outcome)?).ok_or("outcome: 13 bytes")?;
    let print = match &r.print {
        Some(text) => Some(print_from_bytes(&bytes(text)?).ok_or("print: 512 bytes, length 1")?),
        None => None,
    };
    let dg2 = GroupDigests::of(&bytes(&r.dg2)?);
    let (sod, dg1) = (bytes(&r.sod)?, bytes(&r.dg1)?);
    let (dg14, dg15, active) = (opt(&r.dg14)?, opt(&r.dg15)?, opt(&r.active)?);
    let (detector, recogniser) = (
        pin(capita_face::DETECTOR_SHA256),
        pin(capita_face::RECOGNISER_SHA256),
    );
    let d = request_digest(&Request {
        nonce: &nonce,
        session: &r.session,
        sod: &sod,
        dg1: &dg1,
        dg14: dg14.as_deref(),
        dg15: dg15.as_deref(),
        active: active.as_deref(),
        chip_authenticated: r.chip_authenticated,
        dg2: &dg2,
        steps: &steps,
        detector: &detector,
        recogniser: &recogniser,
        outcome: &outcome,
        print: print.as_ref(),
    });
    Ok(json!({
        "digest": STANDARD.encode(d),
        "dg2Digests": STANDARD.encode(dg2.to_bytes()),
    }))
}

/// Runs operation `name` on a JSON request; answers JSON.
#[must_use]
pub fn run(name: &str, request: &str) -> String {
    let answer = match name {
        "measure" => serde_json::from_str(request)
            .map_err(|e| e.to_string())
            .and_then(measure),
        "steps" => serde_json::from_str(request)
            .map_err(|e| e.to_string())
            .and_then(steps),
        "unlock" => serde_json::from_str(request)
            .map_err(|e| e.to_string())
            .and_then(unlock),
        "digest" => serde_json::from_str(request)
            .map_err(|e| e.to_string())
            .and_then(digest),
        _ => Err(format!("unknown operation {name}")),
    };
    match answer {
        Ok(ok) => json!({ "ok": ok }).to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

// ------------------------------------------------------------ the doors of the module

/// Memory for `len` bytes the caller writes into.
#[no_mangle]
pub extern "C" fn face_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// Gives back memory from [`face_alloc`] or an answer of [`face_call`].
///
/// # Safety
/// `ptr` and `len` must come from `face_alloc(len)` or from an answer.
#[no_mangle]
pub unsafe extern "C" fn face_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// Runs an operation. `op`: 0 = load a model (the input is its bytes),
/// otherwise the input is `name\nJSON`. Answers the place of the JSON
/// answer: address in the high 32 bits, length in the low ones.
///
/// # Safety
/// `ptr` must point to `len` bytes written after `face_alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn face_call(op_code: u32, ptr: *const u8, len: usize) -> u64 {
    let input = std::slice::from_raw_parts(ptr, len);
    let answer = if op_code == 0 {
        match load_model(input) {
            Ok(which) => json!({ "ok": which }).to_string(),
            Err(e) => json!({ "error": e }).to_string(),
        }
    } else {
        let text = String::from_utf8_lossy(input);
        let (name, request) = text.split_once('\n').unwrap_or((&text, "{}"));
        run(name, request)
    };
    let mut bytes = answer.into_bytes();
    bytes.shrink_to_fit();
    let (p, n) = (bytes.as_mut_ptr(), bytes.len());
    std::mem::forget(bytes);
    ((p as u64) << 32) | (n as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    /// The digest of the module is the one of the shared vector
    /// (services/face/tests/vectors/document-v2.json), which the identity
    /// service's tests check too.
    #[test]
    fn the_digest_is_the_shared_vector() {
        let v: Value = serde_json::from_str(include_str!(
            "../../../services/face/tests/vectors/document-v2.json"
        ))
        .unwrap();
        let b64 = |key: &str| v[key].as_str().map(|h| STANDARD.encode(unhex(h)));
        let request = json!({
            "nonce": b64("nonce"),
            "session": v["session"],
            "sod": b64("sod"),
            "dg1": b64("dg1"),
            "dg14": b64("dg14"),
            "dg15": b64("dg15"),
            "active": b64("active"),
            "chipAuthenticated": v["chipAuthenticated"],
            "dg2": b64("dg2"),
            "steps": v["steps"],
            "outcome": b64("outcome"),
        });
        let a: Value = serde_json::from_str(&run("digest", &request.to_string())).unwrap();
        assert_eq!(a["ok"]["digest"].as_str(), b64("digest").as_deref(), "{a}");
        assert_eq!(a["ok"]["dg2Digests"].as_str(), b64("dg2Digests").as_deref());
        // a data address works as well as plain base64
        let mut r = request.clone();
        r["dg2"] = json!(format!(
            "data:application/octet-stream;base64,{}",
            b64("dg2").unwrap()
        ));
        let a2: Value = serde_json::from_str(&run("digest", &r.to_string())).unwrap();
        assert_eq!(a2["ok"]["digest"], a["ok"]["digest"]);
        // with the face print of the chip photo (face dedup)
        let mut p = request.clone();
        p["print"] = json!(b64("print"));
        let a3: Value = serde_json::from_str(&run("digest", &p.to_string())).unwrap();
        assert_eq!(
            a3["ok"]["digest"].as_str(),
            b64("digestWithPrint").as_deref(),
            "{a3}"
        );
        p["print"] = json!(STANDARD.encode([0u8; 512]));
        let a4: Value = serde_json::from_str(&run("digest", &p.to_string())).unwrap();
        assert!(a4["error"].is_string(), "{a4}");
    }

    #[test]
    fn a_challenge_for_a_vote_is_made_here_and_follows_the_rules() {
        let rules = json!({ "samePerson": 0.363, "moves": 2, "blink": true, "blinkShare": 0.6, "depthMin": 0.04, "frames": [4, 60] });
        let ask = |random: &[u8]| -> Value {
            let r = json!({ "random": STANDARD.encode(random), "rules": rules });
            serde_json::from_str(&run("steps", &r.to_string())).unwrap()
        };
        let a = ask(&[1; 16]);
        let words = a["ok"]["steps"].as_array().unwrap();
        assert_eq!(words.len(), 3, "{a}");
        assert!(words.contains(&json!("blink")));
        assert_ne!(ask(&[2; 16]), a);
        assert!(ask(&[1; 4])["error"].is_string());
        // No unlocking without the models, nor with a print that is none.
        for print in [&[0u8; 512][..], &[1u8; 8][..]] {
            let r = json!({ "steps": "left", "rules": rules, "print": STANDARD.encode(print), "frames": [] });
            let a: Value = serde_json::from_str(&run("unlock", &r.to_string())).unwrap();
            assert!(a["error"].is_string(), "{a}");
        }
    }

    #[test]
    fn every_refusal_has_a_word() {
        assert_eq!(why(&Refusal::NotLive(Fault::NoBlink)), "blink");
        assert_eq!(why(&Refusal::NotLive(Fault::NoFace(3))), "unseen");
        assert_eq!(why(&Refusal::NotSamePerson { likeness: 0.1 }), "other");
        assert_eq!(why(&Refusal::Flat { depth: None }), "flat");
        assert_eq!(why(&Refusal::NotLive(Fault::WrongMoves)), "steps");
    }

    #[test]
    fn wrong_requests_and_models_are_refused() {
        assert!(load_model(b"not a model").is_err());
        for (op, req) in [
            ("nope", "{}"),
            ("digest", "{}"),
            ("measure", "{\"steps\":\"left\",\"rules\":{\"samePerson\":0.3,\"moves\":1,\"blink\":false,\"blinkShare\":0.6,\"depthMin\":null,\"frames\":[4,60]},\"dg2\":\"\",\"frames\":[]}"),
            ("measure", "{\"steps\":\"sideways\",\"rules\":{},\"dg2\":\"\",\"frames\":[]}"),
        ] {
            let a: Value = serde_json::from_str(&run(op, req)).unwrap();
            assert!(a["error"].is_string(), "{op}: {a}");
        }
    }
}
