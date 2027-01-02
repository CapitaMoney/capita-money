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
//!    trustee. The polynomial is forgotten at once; the shares it gave are
//!    kept until the key stands – a complaint is answered with them.
//! 3. [`check`]: open the own boxes, check every share against its dealer's
//!    commitments; complain about the dealers whose share is wrong.
//! 4. [`answer`]: a dealer complained about publishes the share it owed;
//!    the chain checks it against the commitments (a wrong or missing
//!    answer leaves the dealer out for good).
//! 5. [`close`]: anyone ends a step whose time is over: who did not act is
//!    left out; the council goes on when enough trustees are left in.
//! 6. [`count`]: after a poll closes, decrypt the encrypted sum with the
//!    share ([`share`]: from the dealers left in, checked against the
//!    chain), with a proof; once enough trustees did, the counts.
//!
//! [`status`] says where a council stands. The chain is read through
//! [`Chain`] (JSON-RPC `state_getStorage` in the tool); the secrets stay in
//! the trustee's folder ([`Secrets`]). Test keys only: stage 2 of the
//! secret ballot runs on test chains.

use std::collections::BTreeMap;

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use capita_ballot::proofs::SchnorrProof;
use capita_ballot::trustee::{self, side, Partial, ShareBox};
use capita_ballot::wire::{Ciphertext, Field32, Point, Scalar32};
use codec::{Decode, Encode};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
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
    /// `check(council, complaints)`
    pub const CHECK: u8 = 5;
    /// `decrypt(poll, tally, partials, counts)`
    pub const DECRYPT: u8 = 9;
    /// `answer(council, shares)`
    pub const ANSWER: u8 = 10;
    /// `close_step(council)`
    pub const CLOSE: u8 = 11;
}

/// Where a council stands (`CouncilState`, by its SCALE index).
pub mod state {
    /// Trustees send their box keys.
    pub const JOINING: u8 = 0;
    /// Trustees deal.
    pub const DEALING: u8 = 1;
    /// Trustees check their shares and complain.
    pub const CHECKING: u8 = 2;
    /// The election key stands.
    pub const READY: u8 = 3;
    /// Too few trustees left in: never used.
    pub const FAILED: u8 = 4;
    /// Dealers answer the complaints against them.
    pub const ANSWERING: u8 = 5;

    /// The state in words.
    #[must_use]
    pub fn name(state: u8) -> &'static str {
        match state {
            JOINING => "joining (box keys)",
            DEALING => "dealing",
            CHECKING => "checking (complaints)",
            READY => "ready (the election key stands)",
            FAILED => "failed (too few trustees left in)",
            ANSWERING => "answering complaints",
            _ => "unknown",
        }
    }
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

/// Storage addresses of the ballot pallet (and the chain's clock).
pub mod at {
    use super::*;

    fn prefix(item: &str) -> Vec<u8> {
        [twox128(b"Ballot"), twox128(item.as_bytes())].concat()
    }

    fn double(item: &str, first: u32, second: u16) -> Vec<u8> {
        [
            prefix(item),
            twox64_concat(&first.encode()),
            twox64_concat(&second.encode()),
        ]
        .concat()
    }

    /// `Councils(council)`
    #[must_use]
    pub fn council(council: u32) -> Vec<u8> {
        [prefix("Councils"), twox64_concat(&council.encode())].concat()
    }

    /// `Deals(council, dealer)`
    #[must_use]
    pub fn deal(council: u32, dealer: u16) -> Vec<u8> {
        double("Deals", council, dealer)
    }

    /// `Complaints(council, dealer)`
    #[must_use]
    pub fn complaints(council: u32, dealer: u16) -> Vec<u8> {
        double("Complaints", council, dealer)
    }

    /// `ShareKeys(council, trustee)`
    #[must_use]
    pub fn share_key(council: u32, trustee: u16) -> Vec<u8> {
        double("ShareKeys", council, trustee)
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

    /// `Deciders::Cases(subject)`
    #[must_use]
    pub fn case(subject: &[u8]) -> Vec<u8> {
        [
            twox128(b"Deciders"),
            twox128(b"Cases"),
            blake2_128_concat(subject),
        ]
        .concat()
    }

    /// `Deciders::Ballots(subject)`: the sealed answers of a jury.
    #[must_use]
    pub fn jury_ballot(subject: &[u8]) -> Vec<u8> {
        [
            twox128(b"Deciders"),
            twox128(b"Ballots"),
            blake2_128_concat(subject),
        ]
        .concat()
    }

    /// `Timestamp::Now`: the chain's clock, in milliseconds.
    #[must_use]
    pub fn now() -> Vec<u8> {
        [twox128(b"Timestamp"), twox128(b"Now")].concat()
    }
}

// ------------------------------------------------------------ stored values

/// Why a trustee was left out of its council (`pallet_capita_ballot::Fault`).
// the derived encoding casts the variant's index (five variants) to a byte
#[allow(clippy::cast_possible_truncation)]
#[derive(Clone, Copy, Debug, Decode, Encode, PartialEq, Eq)]
pub enum Fault {
    /// Sent no box key in its step.
    NoBoxKey,
    /// Sent no deal in its step.
    NoDeal,
    /// Left a complaint against its deal unanswered.
    NoAnswer,
    /// Answered a complaint with a share off its polynomial: cheating.
    WrongAnswer,
    /// Sent a decryption whose proof fails: cheating.
    WrongDecryption {
        /// The poll.
        poll: u32,
    },
}

impl Fault {
    /// The fault in words.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Fault::NoBoxKey => "sent no box key in time".into(),
            Fault::NoDeal => "sent no deal in time".into(),
            Fault::NoAnswer => "left a complaint unanswered".into(),
            Fault::WrongAnswer => "answered a complaint with a wrong share (cheating)".into(),
            Fault::WrongDecryption { poll } => {
                format!("sent a false decryption of poll {poll} (cheating)")
            }
        }
    }
}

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
    /// Who checked (and complained, perhaps).
    pub checked: Vec<bool>,
    /// Who was left out, and why: for good.
    pub out: Vec<Option<Fault>>,
    /// Where it stands: [`state`].
    pub state: u8,
    /// End of the present step, in seconds of the chain's clock.
    pub step_ends: u64,
    /// The election key, once ready.
    pub key: Option<Point>,
}

impl Council {
    /// The fault of trustee `j`, if it was left out.
    #[must_use]
    pub fn fault(&self, j: u16) -> Option<Fault> {
        usize::from(j)
            .checked_sub(1)
            .and_then(|slot| self.out.get(slot).copied().flatten())
    }

    /// Numbers of the trustees left in.
    #[must_use]
    pub fn left_in(&self) -> Vec<u16> {
        (1..=u16::try_from(self.trustees.len()).unwrap_or(u16::MAX))
            .filter(|j| self.fault(*j).is_none())
            .collect()
    }

    /// The dealers whose deals make the election key: those left in when
    /// the key was made. A trustee left out later – for a false decryption,
    /// the only fault after the key stands – still dealt into it.
    #[must_use]
    pub fn qual(&self) -> Vec<u16> {
        (1..=u16::try_from(self.trustees.len()).unwrap_or(u16::MAX))
            .filter(|j| matches!(self.fault(*j), None | Some(Fault::WrongDecryption { .. })))
            .collect()
    }

    fn flag(list: &[bool], j: u16) -> bool {
        usize::from(j)
            .checked_sub(1)
            .and_then(|slot| list.get(slot).copied())
            .unwrap_or(false)
    }

    /// Whether trustee `j` dealt.
    #[must_use]
    pub fn has_dealt(&self, j: u16) -> bool {
        Self::flag(&self.dealt, j)
    }

    /// Whether trustee `j` checked.
    #[must_use]
    pub fn has_checked(&self, j: u16) -> bool {
        Self::flag(&self.checked, j)
    }
}

/// A deal as stored.
#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub struct StoredDeal {
    /// `C_ik`
    pub commitments: Vec<Point>,
    /// Sealed shares, trustee 1 first.
    pub boxes: Vec<ShareBox>,
}

/// A complaint against a dealer, and the dealer's answer once right.
#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub struct Complaint {
    /// The trustee who complained.
    pub by: u16,
    /// The share the dealer revealed.
    pub answer: Option<Scalar32>,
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
    /// Voters in the census at the opening.
    pub eligible: u32,
}

// ------------------------------------------------------------ the trustee's folder

/// What a trustee keeps for one council. Never leaves the folder.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Secrets {
    /// The council.
    pub council: u32,
    /// This trustee's number (1-based).
    pub index: u16,
    /// The secret of the box key.
    pub box_secret: Scalar32,
    /// The deal's call data, as made: sent again rather than dealt anew
    /// (a second deal would not match the kept shares).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal: Option<String>,
    /// The shares this trustee dealt, trustee 1 first: the answers to
    /// complaints. Dropped once the key stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dealt: Vec<Scalar32>,
    /// The shares this trustee opened at the check, by dealer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<Vec<(u16, Scalar32)>>,
    /// The share of the election key, once the key stands (checked against
    /// the chain's public share).
    pub share: Option<Scalar32>,
}

fn read<T: Decode>(chain: &dyn Chain, key: &[u8], what: &str) -> Result<T, Fail> {
    let raw = chain
        .get(key)?
        .ok_or_else(|| format!("{what}: not on the chain"))?;
    T::decode(&mut raw.as_slice()).map_err(|e| format!("{what}: {e}"))
}

fn read_or<T: Decode + Default>(chain: &dyn Chain, key: &[u8], what: &str) -> Result<T, Fail> {
    chain
        .get(key)?
        .map(|raw| T::decode(&mut raw.as_slice()).map_err(|e| format!("{what}: {e}")))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn call(index: u8, args: impl Encode) -> Vec<u8> {
    let mut out = vec![PALLET, index];
    args.encode_to(&mut out);
    out
}

fn fail(e: impl core::fmt::Debug) -> Fail {
    format!("{e:?}")
}

/// The chain's clock, in seconds.
pub fn now(chain: &dyn Chain) -> Result<u64, Fail> {
    let ms: u64 = read(chain, &at::now(), "the chain's clock")?;
    Ok(ms / 1000)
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

/// The council, if `me` is still in it and it is at step `want`.
fn council_at(chain: &dyn Chain, me: &Secrets, want: u8) -> Result<Council, Fail> {
    let c: Council = read(chain, &at::council(me.council), "council")?;
    if let Some(f) = c.fault(me.index) {
        return Err(format!(
            "trustee {} is left out of council {}: {}",
            me.index,
            me.council,
            f.words()
        ));
    }
    if c.state != want {
        return Err(format!(
            "council {} is not at the step of {} but {}",
            me.council,
            state::name(want),
            state::name(c.state)
        ));
    }
    Ok(c)
}

/// Step 1: a box key. Answers the secrets to keep and the call data.
pub fn join(
    chain: &dyn Chain,
    council: u32,
    index: u16,
    rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
) -> Result<(Secrets, Vec<u8>), Fail> {
    let ctx = trustee::council_context(&chain.genesis()?, council);
    let (secret, key, proof): (Scalar, Point, SchnorrProof) = side::box_key(&ctx, index, rng);
    let secrets = Secrets {
        council,
        index,
        box_secret: Scalar32::of(&secret),
        deal: None,
        dealt: Vec::new(),
        opened: None,
        share: None,
    };
    Ok((secrets, call(calls::JOIN, (council, key, proof))))
}

/// Step 2: the deal, for the box keys on the chain (the empty box for a
/// trustee left out). Answers the secrets with the shares dealt, and the
/// call data. Asked again before the deal is on the chain: the same deal.
pub fn deal(
    chain: &dyn Chain,
    me: &Secrets,
    rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
) -> Result<(Secrets, Vec<u8>), Fail> {
    let c = council_at(chain, me, state::DEALING)?;
    if c.has_dealt(me.index) {
        return Err("this trustee's deal is on the chain already".into());
    }
    if let Some(made) = &me.deal {
        return Ok((me.clone(), unhex(made)?));
    }
    let ctx = trustee::council_context(&chain.genesis()?, me.council);
    let (d, shares) =
        side::deal_keeping(&ctx, me.index, c.threshold, &c.box_keys, rng).map_err(fail)?;
    let data = call(calls::DEAL, (me.council, d));
    let out = Secrets {
        deal: Some(hex(&data)),
        dealt: shares.iter().map(Scalar32::of).collect(),
        ..me.clone()
    };
    Ok((out, data))
}

/// Step 3: opens this trustee's boxes from every dealer left in, checks
/// each share. Answers the secrets with the good shares, the call data and
/// the dealers it complains about (empty: all good).
pub fn check(chain: &dyn Chain, me: &Secrets) -> Result<(Secrets, Vec<u8>, Vec<u16>), Fail> {
    let c = council_at(chain, me, state::CHECKING)?;
    if c.has_checked(me.index) {
        return Err("this trustee's check is on the chain already".into());
    }
    let ctx = trustee::council_context(&chain.genesis()?, me.council);
    let secret = me.box_secret.decode().map_err(fail)?;
    let slot = usize::from(me.index).checked_sub(1).ok_or("trustee 0")?;
    let mut deals = Vec::new();
    for dealer in c.left_in() {
        let d: StoredDeal = read(chain, &at::deal(me.council, dealer), "deal")?;
        let sealed = *d.boxes.get(slot).ok_or("no box for this trustee")?;
        deals.push((dealer, d.commitments, sealed));
    }
    let views: Vec<(u16, &[Point], &ShareBox)> = deals
        .iter()
        .map(|(i, cs, b)| (*i, cs.as_slice(), b))
        .collect();
    let (good, mut complaints) = side::check_boxes(&ctx, me.index, &secret, &views);
    // never against oneself: the chain refuses it
    complaints.retain(|i| *i != me.index);
    let out = Secrets {
        opened: Some(good.iter().map(|(i, s)| (*i, Scalar32::of(s))).collect()),
        ..me.clone()
    };
    Ok((
        out,
        call(calls::CHECK, (me.council, complaints.clone())),
        complaints,
    ))
}

/// Step 4: the answers to the open complaints against this trustee's deal
/// – the shares it sealed for the complainers, in public. Each is checked
/// against the deal on the chain first: a wrong one would prove cheating.
/// `None`: no complaint open.
pub fn answer(chain: &dyn Chain, me: &Secrets) -> Result<Option<Vec<u8>>, Fail> {
    council_at(chain, me, state::ANSWERING)?;
    let list: Vec<Complaint> = read_or(chain, &at::complaints(me.council, me.index), "complaints")?;
    let open: Vec<u16> = list
        .iter()
        .filter(|k| k.answer.is_none())
        .map(|k| k.by)
        .collect();
    if open.is_empty() {
        return Ok(None);
    }
    if me.dealt.is_empty() {
        return Err("the shares of this trustee's deal are not in the folder".into());
    }
    let dealt: Vec<Scalar> = me
        .dealt
        .iter()
        .map(Scalar32::decode)
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let shares = side::answers(&dealt, &open).map_err(fail)?;
    let d: StoredDeal = read(chain, &at::deal(me.council, me.index), "deal")?;
    for (by, share) in &shares {
        trustee::verify_answer(&d.commitments, *by, share).map_err(|_| {
            "the shares in the folder are not those of the deal on the chain: \
             sending them would leave this trustee out as a cheater"
                .to_string()
        })?;
    }
    Ok(Some(call(calls::ANSWER, (me.council, shares))))
}

/// Ends the council's present step once its time is over (anyone may).
/// Answers the call data.
pub fn close(chain: &dyn Chain, council: u32) -> Result<Vec<u8>, Fail> {
    let c: Council = read(chain, &at::council(council), "council")?;
    if matches!(c.state, state::READY | state::FAILED) {
        return Err(format!(
            "council {council} has no step to close: {}",
            state::name(c.state)
        ));
    }
    let now = now(chain)?;
    if now < c.step_ends {
        return Err(format!(
            "the step of {} ends at {} – the chain's clock says {now} ({} s to go)",
            state::name(c.state),
            c.step_ends,
            c.step_ends.saturating_sub(now)
        ));
    }
    Ok(call(calls::CLOSE, council))
}

/// This trustee's share of the election key once the key stands: the sum
/// of the shares from the dealers left in – opened at the check, or
/// revealed in answer to its complaint – checked against the public share
/// the chain computed. Answers the secrets with the share; the dealt
/// shares are dropped.
pub fn share(chain: &dyn Chain, me: &Secrets) -> Result<Secrets, Fail> {
    council_at(chain, me, state::READY)?;
    let public: Point = read(
        chain,
        &at::share_key(me.council, me.index),
        "this trustee's public share",
    )?;
    let x = match me.share {
        Some(x) => x.decode().map_err(fail)?,
        None => {
            let c: Council = read(chain, &at::council(me.council), "council")?;
            let opened: Vec<(u16, Scalar)> = me
                .opened
                .as_ref()
                .ok_or("no shares opened: run the check first")?
                .iter()
                .map(|(i, s)| s.decode().map(|s| (*i, s)))
                .collect::<Result<_, _>>()
                .map_err(fail)?;
            let qual = c.qual();
            let mut revealed = Vec::new();
            for dealer in &qual {
                let list: Vec<Complaint> =
                    read_or(chain, &at::complaints(me.council, *dealer), "complaints")?;
                if let Some(s) = list
                    .iter()
                    .find(|k| k.by == me.index)
                    .and_then(|k| k.answer)
                {
                    revealed.push((*dealer, s.decode().map_err(fail)?));
                }
            }
            side::final_share(&opened, &revealed, &qual)
                .map_err(|_| "a share from a dealer left in is missing".to_string())?
        }
    };
    // scalar times point in the group: no overflow
    #[allow(clippy::arithmetic_side_effects)]
    let public_of_x = Point::of(&(x * G));
    if public_of_x != public {
        return Err("the share does not match the chain's public share of this trustee".into());
    }
    Ok(Secrets {
        share: Some(Scalar32::of(&x)),
        deal: None,
        dealt: Vec::new(),
        ..me.clone()
    })
}

/// What [`count`] answers: the secrets (with the share), the call data and
/// the counts, once enough trustees decrypted.
pub type Counted = (Secrets, Vec<u8>, Option<Vec<u64>>);

/// Step 6: this trustee's decryption of a closed poll, and the counts once
/// enough trustees' decryptions are on the chain (counting this one).
/// Answers the secrets (with the share), the call data and the counts.
pub fn count(
    chain: &dyn Chain,
    me: &Secrets,
    poll: u32,
    rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
) -> Result<Counted, Fail> {
    let p: Poll = read(chain, &at::poll(poll), "poll")?;
    if p.council != me.council {
        return Err("this poll belongs to another council".into());
    }
    if p.result.is_some() {
        return Err(format!("poll {poll} is counted already"));
    }
    let me = share(chain, me)?;
    let now = now(chain)?;
    if now < p.closes {
        return Err(format!(
            "poll {poll} closes at {} – the chain's clock says {now}",
            p.closes
        ));
    }
    let c: Council = read(chain, &at::council(me.council), "council")?;
    let tally: Vec<Ciphertext> = read_or(chain, &at::tally(poll), "tally")?;
    let digest = trustee::tally_digest(&tally);
    if tally.is_empty() {
        let data = call(
            calls::DECRYPT,
            (
                poll,
                digest,
                Vec::<Partial>::new(),
                Option::<Vec<u64>>::None,
            ),
        );
        return Ok((me, data, Some(vec![0; p.options.len()])));
    }
    let x = me.share.ok_or("no share")?.decode().map_err(fail)?;
    let mine = side::partials(&p.scope.0, me.index, &x, &tally, rng).map_err(fail)?;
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
        let decrypted = trustee::decrypted(&tally, &by, c.threshold).map_err(fail)?;
        Some(side::find_counts(&decrypted, u64::from(p.voters)).map_err(fail)?)
    } else {
        None
    };
    let data = call(calls::DECRYPT, (poll, digest, mine, counts.clone()));
    Ok((me, data, counts))
}

/// Index of the pallet of those who decide quarrels, and of its call
/// `count(subject, partials)`.
pub const DECIDERS: u8 = 43;
/// See [`DECIDERS`].
pub const COUNT_JURY: u8 = 7;

/// A case as far as the trustees need it (`pallet_capita_deciders::Case`).
#[derive(Clone, Debug, Decode, PartialEq, Eq)]
struct JuryCase {
    opened: u32,
    places: u32,
    file: [u8; 32],
    parties: Vec<[u8; 32]>,
    answers: u8,
    seats: u8,
    round: u8,
    votes: Vec<([u8; 32], Option<u8>)>,
}

/// This trustee's part of the sum of a jury's answers (ADR 0196); `subject`
/// as the ledger writes it. Answers the secrets (with the share) and the
/// call data.
///
/// Only once everybody on the jury has answered: the sum of fewer, or that of
/// one, would show what somebody said, and a part once made works for
/// whoever gets hold of it, also if the ledger refuses the call.
pub fn jury(
    chain: &dyn Chain,
    me: &Secrets,
    subject: &[u8],
    rng: &mut (impl rand_core::RngCore + rand_core::CryptoRng),
) -> Result<(Secrets, Vec<u8>), Fail> {
    let case: JuryCase = read(chain, &at::case(subject), "case")?;
    if case.seats == 0
        || case.votes.len() != usize::from(case.seats)
        || case.votes.iter().any(|(_, said)| said.is_none())
    {
        return Err("not everybody on this jury has answered".into());
    }
    let (council, _key, sum): (u32, Point, Vec<Ciphertext>) =
        read(chain, &at::jury_ballot(subject), "answers of this jury")?;
    if council != me.council {
        return Err("this jury belongs to another council".into());
    }
    let me = share(chain, me)?;
    let x = me.share.ok_or("no share")?.decode().map_err(fail)?;
    let scope = capita_ballot::jury::scope(&chain.genesis()?, subject, case.opened);
    let mine = side::partials(&scope, me.index, &x, &sum, rng).map_err(fail)?;
    let mut out = vec![DECIDERS, COUNT_JURY];
    out.extend_from_slice(subject);
    mine.encode_to(&mut out);
    Ok((me, out))
}

/// Where a council stands, in lines for the trustee.
pub fn status(chain: &dyn Chain, council: u32) -> Result<Vec<String>, Fail> {
    let c: Council = read(chain, &at::council(council), "council")?;
    let mut lines = vec![format!(
        "Council {council}: {} – {} of {} trustees needed",
        state::name(c.state),
        c.threshold,
        c.trustees.len()
    )];
    if !matches!(c.state, state::READY | state::FAILED) {
        let clock = now(chain)
            .map(|n| format!("chain's clock {n}"))
            .unwrap_or_else(|_| "chain's clock unknown".into());
        lines.push(format!("Step ends at {} ({clock})", c.step_ends));
    }
    for (slot, account) in c.trustees.iter().enumerate() {
        let j = u16::try_from(slot.saturating_add(1)).map_err(|e| e.to_string())?;
        let mut line = format!("Trustee {j} {}…:", hex(account.get(..4).unwrap_or(&[])));
        if let Some(f) = c.fault(j) {
            line += &format!(" LEFT OUT – {}", f.words());
        } else {
            let joined = c.box_keys.get(slot).is_some_and(Option::is_some);
            line += if joined { " joined" } else { " not joined" };
            if c.has_dealt(j) {
                line += ", dealt";
            }
            if c.has_checked(j) {
                line += ", checked";
            }
        }
        let list: Vec<Complaint> = read_or(chain, &at::complaints(council, j), "complaints")?;
        for k in list {
            line += &format!(
                "; complaint by {}: {}",
                k.by,
                if k.answer.is_some() {
                    "answered"
                } else {
                    "open"
                }
            );
        }
        lines.push(line);
    }
    Ok(lines)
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

/// The chain as read beforehand: storage values by address (missing ones
/// are not on the chain) and the first block's hash. The app reads what a
/// step needs and hands it to the step here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Storage values by address.
    pub store: BTreeMap<Vec<u8>, Vec<u8>>,
    /// The hash of the first block.
    pub genesis: [u8; 32],
}

impl Chain for Snapshot {
    fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Fail> {
        Ok(self.store.get(key).cloned())
    }

    fn genesis(&self) -> Result<[u8; 32], Fail> {
        Ok(self.genesis)
    }
}

/// The chain over JSON-RPC (a node of the test network).
#[cfg(feature = "rpc")]
pub struct Rpc {
    /// The node's address, `http://…`.
    pub url: String,
}

#[cfg(feature = "rpc")]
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

#[cfg(feature = "rpc")]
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
