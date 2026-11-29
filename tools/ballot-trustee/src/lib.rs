// Capita Money – capita-trustee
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

//! # capita-trustee
//!
//! What a trustee of the secret ballot does (ADR 0035), step by step, each
//! answering the call data the trustee sends from its account:
//!
//! 1. [`join`]: a box key for the council – the other trustees seal this
//!    trustee's shares with it.
//! 2. [`deal`]: a polynomial, its commitments, a share sealed for every
//!    trustee. The polynomial is forgotten at once.
//! 3. [`check`]: open the own boxes, check every share against its dealer's
//!    commitments, keep the sum – this trustee's share of the election key.
//! 4. [`count`]: after a poll closes, decrypt the encrypted sum with the
//!    share, with a proof; once enough trustees did, the counts.
//!
//! The chain is read through [`Chain`] (JSON-RPC `state_getStorage` in the
//! tool); the secrets stay in the trustee's folder ([`Secrets`]). Test keys
//! only: stage 2 of the secret ballot runs on test chains.

use std::collections::BTreeMap;

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use capita_ballot::proofs::SchnorrProof;
use capita_ballot::trustee::{self, side, Deal, Partial, ShareBox};
use capita_ballot::wire::{Ciphertext, Field32, Point, Scalar32};
use codec::{Decode, Encode};
use curve25519_dalek::scalar::Scalar;
use serde::{Deserialize, Serialize};

/// Index of the ballot pallet in the runtime.
pub const PALLET: u8 = 26;
/// Call indices of the pallet.
pub mod calls {
    /// `join(council, box_key, proof)`
    pub const JOIN: u8 = 3;
    /// `deal(council, deal)`
    pub const DEAL: u8 = 4;
    /// `check(council, ok)`
    pub const CHECK: u8 = 5;
    /// `decrypt(poll, partials, counts)`
    pub const DECRYPT: u8 = 9;
}

/// What goes wrong, in words for the trustee.
pub type Fail = String;

/// The chain as the tool sees it.
pub trait Chain {
    /// The raw value at a storage address.
    fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Fail>;
    /// The hash of the first block.
    fn genesis(&self) -> Result<[u8; 32], Fail>;
}

// ------------------------------------------------------------ addresses

fn twox(data: &[u8], seed: u64) -> [u8; 8] {
    use core::hash::Hasher;
    let mut h = twox_hash::XxHash64::with_seed(seed);
    h.write(data);
    h.finish().to_le_bytes()
}

fn twox128(data: &[u8]) -> Vec<u8> {
    [twox(data, 0), twox(data, 1)].concat()
}

fn twox64_concat(data: &[u8]) -> Vec<u8> {
    [twox(data, 0).as_slice(), data].concat()
}

fn blake2_128_concat(data: &[u8]) -> Vec<u8> {
    let mut h = Blake2b::<U16>::new();
    h.update(data);
    let digest: [u8; 16] = h.finalize().into();
    [digest.as_slice(), data].concat()
}

/// Storage addresses of the ballot pallet.
pub mod at {
    use super::*;

    fn prefix(item: &str) -> Vec<u8> {
        [twox128(b"Ballot"), twox128(item.as_bytes())].concat()
    }

    /// `Councils(council)`
    #[must_use]
    pub fn council(council: u32) -> Vec<u8> {
        [prefix("Councils"), twox64_concat(&council.encode())].concat()
    }

    /// `Deals(council, dealer)`
    #[must_use]
    pub fn deal(council: u32, dealer: u16) -> Vec<u8> {
        [
            prefix("Deals"),
            twox64_concat(&council.encode()),
            twox64_concat(&dealer.encode()),
        ]
        .concat()
    }

    /// `Polls(poll)`
    #[must_use]
    pub fn poll(poll: u32) -> Vec<u8> {
        [prefix("Polls"), twox64_concat(&poll.encode())].concat()
    }

    /// `Tally(poll)`
    #[must_use]
    pub fn tally(poll: u32) -> Vec<u8> {
        [prefix("Tally"), twox64_concat(&poll.encode())].concat()
    }

    /// `Partials(poll, trustee)`
    #[must_use]
    pub fn partials(poll: u32, trustee: u16) -> Vec<u8> {
        [
            prefix("Partials"),
            twox64_concat(&poll.encode()),
            twox64_concat(&trustee.encode()),
        ]
        .concat()
    }

    /// `Ballots(poll, nullifier)`
    #[must_use]
    pub fn ballot(poll: u32, nullifier: &Field32) -> Vec<u8> {
        [
            prefix("Ballots"),
            twox64_concat(&poll.encode()),
            blake2_128_concat(&nullifier.0),
        ]
        .concat()
    }
}

// ------------------------------------------------------------ stored values

/// A council as stored (`pallet_capita_ballot::Council`).
#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub struct Council {
    /// Trustee accounts, trustee 1 first.
    pub trustees: Vec<[u8; 32]>,
    /// Trustees needed to count.
    pub threshold: u16,
    /// Box keys of those who joined.
    pub box_keys: Vec<Option<Point>>,
    /// Who dealt.
    pub dealt: Vec<bool>,
    /// Who found the shares good.
    pub checked: Vec<bool>,
    /// 0 joining, 1 dealing, 2 checking, 3 ready, 4 failed.
    pub state: u8,
    /// The election key, once ready.
    pub key: Option<Point>,
}

/// A deal as stored.
#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub struct StoredDeal {
    /// `C_ik`
    pub commitments: Vec<Point>,
    /// Sealed shares, trustee 1 first.
    pub boxes: Vec<ShareBox>,
}

/// A poll as stored (the parts the trustee needs, then the rest).
#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub struct Poll {
    /// Council whose key encrypts it.
    pub council: u32,
    /// The question.
    pub question: Vec<u8>,
    /// The options.
    pub options: Vec<Vec<u8>>,
    /// Fewest choices.
    pub min: u8,
    /// Most choices.
    pub max: u8,
    /// Opening.
    pub opens: u64,
    /// Closing.
    pub closes: u64,
    /// Census root.
    pub root: Field32,
    /// Census size.
    pub census_size: u32,
    /// Census version.
    pub census_version: u32,
    /// Scope.
    pub scope: Field32,
    /// Election key.
    pub key: Point,
    /// Voters.
    pub voters: u32,
    /// The count.
    pub result: Option<Vec<u64>>,
}

// ------------------------------------------------------------ the trustee's folder

/// What a trustee keeps for one council: its place, its box secret, and –
/// after the check – its share of the election key. Never leaves the folder.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Secrets {
    /// The council.
    pub council: u32,
    /// This trustee's number (1-based).
    pub index: u16,
    /// The secret of the box key.
    pub box_secret: Scalar32,
    /// The share of the election key, after the check.
    pub share: Option<Scalar32>,
}

fn read<T: Decode>(chain: &dyn Chain, key: &[u8], what: &str) -> Result<T, Fail> {
    let raw = chain
        .get(key)?
        .ok_or_else(|| format!("{what}: not on the chain"))?;
    T::decode(&mut raw.as_slice()).map_err(|e| format!("{what}: {e}"))
}

fn call(index: u8, args: impl Encode) -> Vec<u8> {
    let mut out = vec![PALLET, index];
    args.encode_to(&mut out);
    out
}

/// This trustee's number in the council: from its account.
pub fn index_of(chain: &dyn Chain, council: u32, account: &[u8; 32]) -> Result<u16, Fail> {
    let c: Council = read(chain, &at::council(council), "council")?;
    let slot = c
        .trustees
        .iter()
        .position(|t| t == account)
        .ok_or("this account is no trustee of the council")?;
    u16::try_from(slot)
        .ok()
        .and_then(|s| s.checked_add(1))
        .ok_or_else(|| "too many trustees".into())
}

/// Step 1: a box key. Answers the secrets to keep and the call data.
pub fn join(
    chain: &dyn Chain,
    council: u32,
    index: u16,
    rng: &mut (impl rand::RngCore + rand::CryptoRng),
) -> Result<(Secrets, Vec<u8>), Fail> {
    let ctx = trustee::council_context(&chain.genesis()?, council);
    let (secret, key, proof): (Scalar, Point, SchnorrProof) = side::box_key(&ctx, index, rng);
    let secrets = Secrets {
        council,
        index,
        box_secret: Scalar32::of(&secret),
        share: None,
    };
    Ok((secrets, call(calls::JOIN, (council, key, proof))))
}

/// Step 2: the deal, for the box keys of all trustees. Answers the call data.
pub fn deal(
    chain: &dyn Chain,
    me: &Secrets,
    rng: &mut (impl rand::RngCore + rand::CryptoRng),
) -> Result<Vec<u8>, Fail> {
    let c: Council = read(chain, &at::council(me.council), "council")?;
    if c.state != 1 {
        return Err(
            "the council is not at the step of dealing (all trustees must have joined)".into(),
        );
    }
    let keys: Vec<Point> = c
        .box_keys
        .iter()
        .map(|k| k.ok_or("a trustee has not joined"))
        .collect::<Result<_, _>>()?;
    let ctx = trustee::council_context(&chain.genesis()?, me.council);
    let d: Deal =
        side::deal(&ctx, me.index, c.threshold, &keys, rng).map_err(|e| format!("{e:?}"))?;
    Ok(call(calls::DEAL, (me.council, d)))
}

/// Step 3: opens this trustee's boxes, checks each share. Answers the
/// secrets with the share (when all were good) and the call data: `ok`, or
/// the complaint that stops the council.
pub fn check(chain: &dyn Chain, me: &Secrets) -> Result<(Secrets, Vec<u8>), Fail> {
    let c: Council = read(chain, &at::council(me.council), "council")?;
    if c.state != 2 {
        return Err(
            "the council is not at the step of checking (all trustees must have dealt)".into(),
        );
    }
    let ctx = trustee::council_context(&chain.genesis()?, me.council);
    let secret = me.box_secret.decode().map_err(|e| format!("{e:?}"))?;
    let n = u16::try_from(c.trustees.len()).map_err(|e| e.to_string())?;
    let mut sum = Scalar::ZERO;
    let mut good = true;
    for dealer in 1..=n {
        let d: StoredDeal = read(chain, &at::deal(me.council, dealer), "deal")?;
        let sealed = d
            .boxes
            .get(usize::from(me.index).checked_sub(1).ok_or("trustee 0")?)
            .ok_or("no box for this trustee")?;
        match side::open(&ctx, dealer, me.index, &secret, sealed, &d.commitments) {
            // scalars add modulo the group order: no overflow
            #[allow(clippy::arithmetic_side_effects)]
            Ok(share) => sum += share,
            Err(_) => good = false,
        }
    }
    // a bad share leaves no share: the council stops, the key never stands
    let out = Secrets {
        share: good.then(|| Scalar32::of(&sum)),
        ..me.clone()
    };
    Ok((out, call(calls::CHECK, (me.council, good))))
}

/// Step 4: this trustee's decryption of a closed poll, and the counts once
/// enough trustees' decryptions are on the chain (counting this one).
pub fn count(
    chain: &dyn Chain,
    me: &Secrets,
    poll: u32,
    rng: &mut (impl rand::RngCore + rand::CryptoRng),
) -> Result<(Vec<u8>, Option<Vec<u64>>), Fail> {
    let p: Poll = read(chain, &at::poll(poll), "poll")?;
    if p.council != me.council {
        return Err("this poll belongs to another council".into());
    }
    let c: Council = read(chain, &at::council(me.council), "council")?;
    let share = me
        .share
        .ok_or("no share: run the check first")?
        .decode()
        .map_err(|e| format!("{e:?}"))?;
    let tally: Vec<Ciphertext> = chain
        .get(&at::tally(poll))?
        .map(|raw| Vec::<Ciphertext>::decode(&mut raw.as_slice()).map_err(|e| e.to_string()))
        .transpose()?
        .unwrap_or_default();
    if tally.is_empty() {
        return Ok((
            call(
                calls::DECRYPT,
                (poll, Vec::<Partial>::new(), Option::<Vec<u64>>::None),
            ),
            Some(vec![0; p.options.len()]),
        ));
    }
    let mine =
        side::partials(&p.scope.0, me.index, &share, &tally, rng).map_err(|e| format!("{e:?}"))?;
    let n = u16::try_from(c.trustees.len()).map_err(|e| e.to_string())?;
    let mut all: BTreeMap<u16, Vec<Partial>> = BTreeMap::new();
    for j in (1..=n).filter(|j| *j != me.index) {
        if let Some(raw) = chain.get(&at::partials(poll, j))? {
            all.insert(
                j,
                Vec::<Partial>::decode(&mut raw.as_slice()).map_err(|e| e.to_string())?,
            );
        }
    }
    all.insert(me.index, mine.clone());
    let counts = if all.len() >= usize::from(c.threshold) {
        let by: Vec<(u16, &[Partial])> = all.iter().map(|(j, ps)| (*j, ps.as_slice())).collect();
        let decrypted =
            trustee::decrypted(&tally, &by, c.threshold).map_err(|e| format!("{e:?}"))?;
        Some(side::find_counts(&decrypted, u64::from(p.voters)).map_err(|e| format!("{e:?}"))?)
    } else {
        None
    };
    Ok((call(calls::DECRYPT, (poll, mine, counts.clone())), counts))
}

/// Lower-case hex with `0x`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::from("0x"), |s, b| s + &format!("{b:02x}"))
}

/// Bytes from hex, `0x` or not.
pub fn unhex(text: &str) -> Result<Vec<u8>, Fail> {
    let text = text.trim().trim_start_matches("0x");
    if !text.len().is_multiple_of(2) {
        return Err(format!("not hex (odd length): {text}"));
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
                .ok_or_else(|| format!("not hex: {text}"))
        })
        .collect()
}

/// The chain over JSON-RPC (a node of the test network).
pub struct Rpc {
    /// The node's address, `http://…`.
    pub url: String,
}

impl Rpc {
    fn ask(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, Fail> {
        let body =
            serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let answer: serde_json::Value = ureq::post(&self.url)
            .send_json(body)
            .map_err(|e| format!("node: {e}"))?
            .into_json()
            .map_err(|e| format!("node: {e}"))?;
        if let Some(e) = answer.get("error") {
            return Err(format!("node: {e}"));
        }
        Ok(answer
            .get("result")
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    }
}

impl Chain for Rpc {
    fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Fail> {
        match self.ask("state_getStorage", serde_json::json!([hex(key)]))? {
            serde_json::Value::String(v) => Ok(Some(unhex(&v)?)),
            _ => Ok(None),
        }
    }

    fn genesis(&self) -> Result<[u8; 32], Fail> {
        let v = self.ask("chain_getBlockHash", serde_json::json!([0]))?;
        let bytes = unhex(v.as_str().ok_or("node: no first block")?)?;
        bytes.try_into().map_err(|_| "node: odd block hash".into())
    }
}
