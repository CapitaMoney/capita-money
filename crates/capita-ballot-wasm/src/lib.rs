// Capita Money – capita-ballot-wasm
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

//! # capita-ballot-wasm
//!
//! The phone's side of the secret ballot (ADR 0035), as WebAssembly: the
//! same code the chain checks ballots with makes them. No JavaScript
//! cryptography.
//!
//! The interface is [`run`]: an operation and a JSON request, a JSON answer
//! (`{"ok": …}` or `{"error": "…"}`). Randomness comes from the caller
//! (`crypto.getRandomValues`), so the module needs nothing of the host.
//!
//! | op | request | answer |
//! |---|---|---|
//! | `secret` | `random` (64 bytes) | `secret`, `commitment` |
//! | `register` | `commitment` | `call` (bytes of `ballot.register`) |
//! | `nullifier` | `scope`, `secret` | `nullifier` |
//! | `ballot` | `poll`, `context`, `leaves`, `secret`, `chosen`, `keep`, `round`, `previous`, `random` (32 bytes) | `ballot`, `call` (bytes of `ballot.cast`); `keep`: leave the vote as it was (the safe PIN, ADR 0054); `previous`: the choices of the ballot before, as cast |
//! | `cast` | `poll`, `ballot` | `call` |
//! | `tag` | `genesis`, `kind`, `number`, `secret` | `nullifier`: this person's tag as opener on roll `number` (`kind` `open`) or signer of petition `number` (`sign`), ADR 0131 |
//! | `petition` | the same, and `root`, `leaves`, `topic`, `title`, `text` (to open), `random` (32 bytes) | `nullifier`, `call` (bytes of `petition.open` or `petition.sign`) |
//! | `ratings` | `genesis`, `month`, `report` (hex, from the chat's `ratingsDue`), `secret`, `root`, `leaves`, `random` (32 bytes) | `nullifier`, `call` (bytes of `ratings.report`), ADR 0173 |
//! | `verify` | `context`, `ballot`, `previous`, `key` | `true` |
//! | `jury` | `genesis`, `subject` (as the ledger writes it, hex), `opened`, `key`, `answers`, `juror` (32 bytes), `said`, `random` (32 bytes) | `call` (bytes of `deciders.answer_sealed`): the secret answer of somebody drawn, ADR 0196 |
//! | `trustee` | `step`, `genesis`, `store`, `secrets`, `council`, `index`, `poll`, `random` (32 bytes) | `secrets`, `call`, `complaints`, `counts` |
//!
//! `trustee` runs one step of a trustee of a council (`capita-trustee`, the
//! same code as the command line tool): `join`, `deal`, `check`, `answer`,
//! `close`, `share`, `count`, and `jury` (with `subject`): the part of the sum
//! of a jury's answers. `store` is the chain as the app read it –
//! storage values by address, hex – and `genesis` the first block's hash;
//! `secrets` is what the trustee keeps (the answer's `secrets` replaces
//! it). `call` is null when there is nothing to send (`answer` without an
//! open complaint).
//!
//! The proving key is loaded once with [`load_key`]. In memory, the bytes
//! go in and out through three exported functions (`ballot_alloc`, `ballot_free`,
//! `ballot_call`), the only `unsafe` code of the repository.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Mutex;

use capita_ballot::ballot::make::{ballot, nullifier_of, Vote, Voter};
use capita_ballot::census::{commitment, nullifier, path_and_root, poseidon, secret_from};
use capita_ballot::jury;
use capita_ballot::petition;
use capita_ballot::ratings;
use capita_ballot::snark::prove::proving_key;
use capita_ballot::{Ballot, Ciphertext, Field32, Groth16Poseidon, Point, PollContext};
use codec::Encode;
use rand_chacha::rand_core::SeedableRng;
use serde::Deserialize;
use serde_json::{json, Value};

/// Index of the ballot pallet in the runtime (`runtime/src/lib.rs`).
pub const PALLET: u8 = 26;
/// Call index of `register`.
pub const REGISTER: u8 = 0;
/// Call index of `cast`.
pub const CAST: u8 = 7;
/// Index of the petition pallet; its calls `open` and `sign` are 0 and 1.
pub const PETITIONS: u8 = 32;
/// Index of the pallet of the ratings; its call `report` is 0.
pub const RATINGS: u8 = 42;
/// Index of the pallet of those who decide quarrels, and of its call
/// `answer_sealed`.
pub const DECIDERS: u8 = 43;
/// See [`DECIDERS`].
pub const ANSWER_SEALED: u8 = 6;
/// Bytes of a report (`capita_ratings::REPORT_BYTES`).
const REPORT: usize = 72;
/// Depth of the census of the keys this module is built for.
pub const DEPTH: u8 = 20;

static KEY: Mutex<Option<capita_ballot::snark::prove::ProvingKeyOf>> = Mutex::new(None);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(text: &str) -> Result<[u8; N], String> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    if text.len() != N * 2 {
        return Err(format!("expected {N} bytes"));
    }
    let mut out = [0u8; N];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(text.get(2 * i..2 * i + 2).ok_or("not hex")?, 16)
            .map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Loads the proving key (the bytes of `census-20.pk`).
pub fn load_key(bytes: &[u8]) -> Result<(), String> {
    let key = proving_key(bytes).map_err(|e| format!("{e:?}"))?;
    *KEY.lock().map_err(|_| "key lock")? = Some(key);
    Ok(())
}

#[derive(Deserialize)]
struct SecretReq {
    random: String,
}

#[derive(Deserialize)]
struct RegisterReq {
    commitment: Field32,
}

#[derive(Deserialize)]
struct NullifierReq {
    scope: Field32,
    secret: Field32,
}

#[derive(Deserialize)]
struct BallotReq {
    poll: u32,
    context: PollContext,
    leaves: Vec<Field32>,
    secret: Field32,
    chosen: Vec<bool>,
    keep: bool,
    round: u8,
    #[serde(default)]
    previous: Option<Vec<Ciphertext>>,
    random: String,
}

/// To open a petition on a roll, or to sign one.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Open,
    Sign,
}

#[derive(Deserialize)]
struct TagReq {
    genesis: String,
    kind: Kind,
    number: u32,
    secret: Field32,
}

#[derive(Deserialize)]
struct PetitionReq {
    #[serde(flatten)]
    tag: TagReq,
    root: Field32,
    leaves: Vec<Field32>,
    #[serde(default)]
    topic: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    random: String,
}

fn petition_scope(r: &TagReq) -> Result<Field32, String> {
    let genesis = unhex::<32>(&r.genesis)?;
    Ok(match r.kind {
        Kind::Open => petition::opening_scope(&genesis, r.number),
        Kind::Sign => petition::signing_scope(&genesis, r.number),
    })
}

/// The voter's place in a census as read from the chain, checked against its
/// root.
fn place(
    p: &capita_ballot::census::Poseidon,
    secret: &capita_ballot::census::Fr,
    leaves: &[Field32],
    root: &Field32,
) -> Result<capita_ballot::census::Path, String> {
    let leaves = leaves
        .iter()
        .map(Field32::decode)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{e:?}"))?;
    let mine = commitment(p, secret);
    let index = leaves
        .iter()
        .position(|l| *l == mine)
        .ok_or("not in the census of this poll")?;
    let index = u32::try_from(index).map_err(|e| e.to_string())?;
    let (path, found) = path_and_root(p, DEPTH, &leaves, index).map_err(|e| format!("{e:?}"))?;
    if Field32::of(&found) != *root {
        return Err("the census read does not match the poll".into());
    }
    Ok(path)
}

fn petition_call(r: PetitionReq) -> Result<Value, String> {
    let scope = petition_scope(&r.tag)?;
    let secret = r.tag.secret.decode().map_err(|e| format!("{e:?}"))?;
    let path = place(&poseidon(), &secret, &r.leaves, &r.root)?;
    let digest = match r.tag.kind {
        Kind::Open => petition::opening_digest(
            &scope,
            r.topic.as_bytes(),
            r.title.as_bytes(),
            r.text.as_bytes(),
        ),
        Kind::Sign => petition::signing_digest(&scope),
    };
    let guard = KEY.lock().map_err(|_| "key lock")?;
    let voter = Voter {
        secret,
        path,
        depth: DEPTH,
        proving_key: guard.as_ref().ok_or("no proving key loaded")?,
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed(unhex::<32>(&r.random)?);
    let (nullifier, proof) = petition::make::proof(&voter, &r.root, &scope, &digest, &mut rng)
        .map_err(|e| format!("{e:?}"))?;
    let mut call = vec![PETITIONS];
    match r.tag.kind {
        Kind::Open => {
            call.push(0);
            r.tag.number.encode_to(&mut call);
            for words in [&r.topic, &r.title, &r.text] {
                words.as_bytes().encode_to(&mut call);
            }
        }
        Kind::Sign => {
            call.push(1);
            r.tag.number.encode_to(&mut call);
        }
    }
    nullifier.encode_to(&mut call);
    proof.encode_to(&mut call);
    Ok(json!({ "nullifier": nullifier, "call": hex(&call) }))
}

/// To hand in the report of a month of ratings.
#[derive(Deserialize)]
struct RatingsReq {
    genesis: String,
    month: u32,
    report: String,
    secret: Field32,
    root: Field32,
    leaves: Vec<Field32>,
    random: String,
}

fn ratings_call(r: RatingsReq) -> Result<Value, String> {
    let report = unhex::<REPORT>(&r.report)?;
    let scope = ratings::scope(&unhex::<32>(&r.genesis)?, r.month);
    let digest = ratings::digest(&scope, &report);
    let secret = r.secret.decode().map_err(|e| format!("{e:?}"))?;
    let path = place(&poseidon(), &secret, &r.leaves, &r.root)?;
    let guard = KEY.lock().map_err(|_| "key lock")?;
    let voter = Voter {
        secret,
        path,
        depth: DEPTH,
        proving_key: guard.as_ref().ok_or("no proving key loaded")?,
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed(unhex::<32>(&r.random)?);
    let (nullifier, proof) = petition::make::proof(&voter, &r.root, &scope, &digest, &mut rng)
        .map_err(|e| format!("{e:?}"))?;
    let mut call = vec![RATINGS, 0];
    r.month.encode_to(&mut call);
    call.extend_from_slice(&report);
    nullifier.encode_to(&mut call);
    proof.encode_to(&mut call);
    Ok(json!({ "nullifier": nullifier, "call": hex(&call) }))
}

/// To answer as somebody drawn.
#[derive(Deserialize)]
struct JuryReq {
    genesis: String,
    subject: String,
    opened: u32,
    key: Point,
    answers: u8,
    juror: String,
    said: u8,
    random: String,
}

fn jury_call(r: &JuryReq) -> Result<Value, String> {
    let subject = capita_trustee::unhex(&r.subject)?;
    let juror = unhex::<32>(&r.juror)?;
    let context = jury::JuryContext {
        scope: jury::scope(&unhex::<32>(&r.genesis)?, &subject, r.opened),
        key: r.key,
        answers: r.answers,
        juror: &juror,
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed(unhex::<32>(&r.random)?);
    let answer = jury::make::answer(&context, r.said, &mut rng).map_err(|e| format!("{e:?}"))?;
    let mut call = vec![DECIDERS, ANSWER_SEALED];
    call.extend_from_slice(&subject);
    answer.encode_to(&mut call);
    Ok(json!({ "call": hex(&call) }))
}

#[derive(Deserialize)]
struct CastReq {
    poll: u32,
    ballot: Ballot,
}

#[derive(Deserialize)]
struct TrusteeReq {
    step: String,
    genesis: String,
    #[serde(default)]
    store: BTreeMap<String, String>,
    #[serde(default)]
    secrets: Option<capita_trustee::Secrets>,
    #[serde(default)]
    council: u32,
    #[serde(default)]
    index: u16,
    #[serde(default)]
    poll: u32,
    /// What the case of a jury is about, as the ledger writes it.
    #[serde(default)]
    subject: String,
    #[serde(default)]
    random: Option<String>,
}

fn trustee(r: TrusteeReq) -> Result<Value, String> {
    use capita_trustee as t;
    let mut store = BTreeMap::new();
    for (at, value) in &r.store {
        store.insert(t::unhex(at)?, t::unhex(value)?);
    }
    let chain = t::Snapshot {
        store,
        genesis: unhex::<32>(&r.genesis)?,
    };
    let mut rng = rand_chacha::ChaCha20Rng::from_seed(unhex::<32>(
        r.random.as_deref().unwrap_or(&"00".repeat(32)),
    )?);
    if r.random.is_none() && matches!(r.step.as_str(), "join" | "deal" | "count" | "jury") {
        return Err("this step needs 32 random bytes".into());
    }
    let me = || r.secrets.clone().ok_or("no secrets of this trustee");
    let call = |c: &[u8]| hex(c);
    Ok(match r.step.as_str() {
        "join" => {
            let (secrets, c) = t::join(&chain, r.council, r.index, &mut rng)?;
            json!({ "secrets": secrets, "call": call(&c) })
        }
        "deal" => {
            let (secrets, c) = t::deal(&chain, &me()?, &mut rng)?;
            json!({ "secrets": secrets, "call": call(&c) })
        }
        "check" => {
            let (secrets, c, complaints) = t::check(&chain, &me()?)?;
            json!({ "secrets": secrets, "call": call(&c), "complaints": complaints })
        }
        "answer" => {
            let c = t::answer(&chain, &me()?)?;
            json!({ "call": c.map(|c| call(&c)) })
        }
        "close" => json!({ "call": call(&t::close(&chain, r.council)?) }),
        "share" => json!({ "secrets": t::share(&chain, &me()?)? }),
        "count" => {
            let (secrets, c, counts) = t::count(&chain, &me()?, r.poll, &mut rng)?;
            json!({ "secrets": secrets, "call": call(&c), "counts": counts })
        }
        "jury" => {
            let (secrets, c) = t::jury(&chain, &me()?, &t::unhex(&r.subject)?, &mut rng)?;
            json!({ "secrets": secrets, "call": call(&c) })
        }
        other => return Err(format!("unknown trustee step {other}")),
    })
}

#[derive(Deserialize)]
struct VerifyReq {
    context: PollContext,
    ballot: Ballot,
    #[serde(default)]
    previous: Option<Vec<Ciphertext>>,
    key: String,
}

fn cast_call(poll: u32, b: &Ballot) -> Vec<u8> {
    let mut out = vec![PALLET, CAST];
    poll.encode_to(&mut out);
    b.encode_to(&mut out);
    out
}

fn op(name: &str, request: &str) -> Result<Value, String> {
    let p = poseidon();
    let parse = |e: serde_json::Error| e.to_string();
    match name {
        "secret" => {
            let r: SecretReq = serde_json::from_str(request).map_err(parse)?;
            let random: [u8; 64] = unhex(&r.random)?;
            let secret = secret_from(&random);
            Ok(
                json!({ "secret": Field32::of(&secret), "commitment": Field32::of(&commitment(&p, &secret)) }),
            )
        }
        "register" => {
            let r: RegisterReq = serde_json::from_str(request).map_err(parse)?;
            let mut call = vec![PALLET, REGISTER];
            r.commitment.encode_to(&mut call);
            Ok(json!({ "call": hex(&call) }))
        }
        "jury" => jury_call(&serde_json::from_str(request).map_err(parse)?),
        "nullifier" => {
            let r: NullifierReq = serde_json::from_str(request).map_err(parse)?;
            let secret = r.secret.decode().map_err(|e| format!("{e:?}"))?;
            let ctx = PollContext {
                scope: r.scope,
                key: Default::default(),
                root: Default::default(),
                options: 1,
                min: 0,
                max: 1,
            };
            Ok(json!({ "nullifier": nullifier_of(&ctx, &secret).map_err(|e| format!("{e:?}"))? }))
        }
        "ballot" => {
            let r: BallotReq = serde_json::from_str(request).map_err(parse)?;
            let secret = r.secret.decode().map_err(|e| format!("{e:?}"))?;
            let path = place(&p, &secret, &r.leaves, &r.context.root)?;
            let guard = KEY.lock().map_err(|_| "key lock")?;
            let key = guard.as_ref().ok_or("no proving key loaded")?;
            let voter = Voter {
                secret,
                path,
                depth: DEPTH,
                proving_key: key,
            };
            let mut rng = rand_chacha::ChaCha20Rng::from_seed(unhex::<32>(&r.random)?);
            let vote = if r.keep {
                Vote::Unchanged
            } else {
                Vote::Choose(&r.chosen)
            };
            let b = ballot(
                &r.context,
                &voter,
                vote,
                r.round,
                r.previous.as_deref(),
                &mut rng,
            )
            .map_err(|e| format!("{e:?}"))?;
            Ok(json!({ "call": hex(&cast_call(r.poll, &b)), "ballot": b }))
        }
        "cast" => {
            let r: CastReq = serde_json::from_str(request).map_err(parse)?;
            Ok(json!({ "call": hex(&cast_call(r.poll, &r.ballot)) }))
        }
        "tag" => {
            let r: TagReq = serde_json::from_str(request).map_err(parse)?;
            let secret = r.secret.decode().map_err(|e| format!("{e:?}"))?;
            let scope = petition_scope(&r)?.decode().map_err(|e| format!("{e:?}"))?;
            Ok(json!({ "nullifier": Field32::of(&nullifier(&p, &secret, &scope)) }))
        }
        "petition" => petition_call(serde_json::from_str(request).map_err(parse)?),
        "ratings" => ratings_call(serde_json::from_str(request).map_err(parse)?),
        "verify" => {
            let r: VerifyReq = serde_json::from_str(request).map_err(parse)?;
            let text = r.key.strip_prefix("0x").unwrap_or(&r.key);
            let key: Vec<u8> = (0..text.len() / 2)
                .map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2).unwrap_or("zz"), 16))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            r.ballot
                .verify::<Groth16Poseidon>(&r.context, r.previous.as_deref(), &key)
                .map_err(|e| format!("{e:?}"))?;
            Ok(json!(true))
        }
        "trustee" => trustee(serde_json::from_str(request).map_err(parse)?),
        other => Err(format!("unknown operation {other}")),
    }
}

/// Runs operation `name` on a JSON request: `{"ok": …}` or `{"error": …}`.
#[must_use]
pub fn run(name: &str, request: &str) -> String {
    match op(name, request) {
        Ok(v) => json!({ "ok": v }).to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

// ------------------------------------------------------------ the doors of the module

/// Memory for `len` bytes the caller writes into.
#[no_mangle]
pub extern "C" fn ballot_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// Gives back memory from [`ballot_alloc`] or an answer of [`ballot_call`].
///
/// # Safety
/// `ptr` and `len` must come from `ballot_alloc(len)` or from an answer.
#[no_mangle]
pub unsafe extern "C" fn ballot_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// Runs an operation. `op`: 0 = load the proving key (the input is its
/// bytes), otherwise the input is `name\nJSON`. Answers the place of the
/// JSON answer: address in the high 32 bits, length in the low ones.
///
/// # Safety
/// `ptr` must point to `len` bytes written after `ballot_alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn ballot_call(op_code: u32, ptr: *const u8, len: usize) -> u64 {
    let input = std::slice::from_raw_parts(ptr, len);
    let answer = if op_code == 0 {
        match load_key(input) {
            Ok(()) => json!({ "ok": true }).to_string(),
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

    #[test]
    fn secret_register_and_errors() {
        let random = "11".repeat(64);
        let a: Value =
            serde_json::from_str(&run("secret", &format!("{{\"random\":\"{random}\"}}"))).unwrap();
        let commitment = a["ok"]["commitment"].as_str().unwrap();
        assert_eq!(commitment.len(), 64);
        let r: Value = serde_json::from_str(&run(
            "register",
            &format!("{{\"commitment\":\"{commitment}\"}}"),
        ))
        .unwrap();
        assert_eq!(&r["ok"]["call"].as_str().unwrap()[..4], "1a00");
        let e: Value = serde_json::from_str(&run("nope", "{}")).unwrap();
        assert!(e["error"].is_string());
        let e: Value = serde_json::from_str(&run("ballot", "{}")).unwrap();
        assert!(e["error"].is_string());
    }

    #[test]
    fn the_answer_of_somebody_drawn_holds_where_it_was_made_for() {
        // a key of which nobody knows the secret is good enough to seal to
        let key = "8c9240b456a9e6dc65c377a1048d745f94a08cdb7f44cbcd7b46f34048871134";
        let request = |said: u8| {
            json!({
                "genesis": format!("0x{}", "2a".repeat(32)), "subject": "000700000000000000",
                "opened": 300, "key": key, "answers": 3, "juror": "0b".repeat(32),
                "said": said, "random": "05".repeat(32),
            })
            .to_string()
        };
        let a: Value = serde_json::from_str(&run("jury", &request(1))).unwrap();
        let call = capita_trustee::unhex(a["ok"]["call"].as_str().unwrap()).unwrap();
        assert_eq!(call[..11], [43, 6, 0, 7, 0, 0, 0, 0, 0, 0, 0]);
        let answer: jury::SecretAnswer = codec::DecodeAll::decode_all(&mut &call[11..]).unwrap();
        let mut context = jury::JuryContext {
            scope: jury::scope(&[42; 32], &call[2..11], 300),
            key: Point(unhex(key).unwrap()),
            answers: 3,
            juror: &[11; 32],
        };
        assert_eq!(answer.verify(&context), Ok(()));
        context.scope = jury::scope(&[42; 32], &call[2..11], 301);
        assert!(answer.verify(&context).is_err());
        let e: Value = serde_json::from_str(&run("jury", &request(3))).unwrap();
        assert!(e["error"].is_string());
    }
}
