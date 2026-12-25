// Capita Money – tool of a key holder
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The holders' part of the chain, spoken over the JSON-RPC of a node.
//!
//! Best is a node of one's own: a foreign one can hide a plan or show a
//! wrong one. What is signed is always built here, from what is shown.

use std::hash::Hasher as _;
use std::time::Duration;

use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest as _};
use capita_signers::{hex, unhex};
use codec::{Compact, Decode, Encode};
use serde_json::{json, Value};
use twox_hash::XxHash64;

/// The holders' pallet in the runtime (`runtime/src/lib.rs`).
pub const PALLET: u8 = 40;
/// Call `accept`.
pub const ACCEPT: u8 = 1;
/// Call `propose`.
pub const PROPOSE: u8 = 2;
/// Call `agree`.
pub const AGREE: u8 = 3;
/// Call `take_back`.
pub const TAKE_BACK: u8 = 4;
/// Call `run`.
pub const RUN: u8 = 5;
/// `system.authorize_upgrade`.
pub const AUTHORIZE_UPGRADE: [u8; 2] = [0, 9];
/// `system.apply_authorized_upgrade`.
pub const APPLY_UPGRADE: [u8; 2] = [0, 11];
/// `versions.announce`.
pub const NAME_VERSION: [u8; 2] = [41, 0];

/// An account: here always the public half of an Ed25519 key.
pub type Account = [u8; 32];

/// The holders and how many must agree.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Circle {
    /// Their accounts.
    pub people: Vec<Account>,
    /// How many must agree.
    pub needed: u32,
}

/// A plan as the chain stores it.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Plan {
    /// Who proposed it.
    pub by: Account,
    /// The call.
    pub call: Vec<u8>,
    /// Who agrees.
    pub agreed: Vec<Account>,
    /// When enough agreed (seconds since 1970).
    pub enough_since: Option<u64>,
    /// When it lapses.
    pub until: u64,
    /// Version of the chain's program it was written for.
    pub version: u32,
}

/// Blocks a transaction may wait to get into the chain. After that a copy
/// somebody kept back is worthless.
pub const PERIOD: u64 = 64;

/// What a transaction is bound to: this chain, this version of it.
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    /// Hash of the first block.
    pub genesis: [u8; 32],
    /// Number and hash of a block a moment ago.
    pub recent: (u64, [u8; 32]),
    /// Version of the chain's program.
    pub spec_version: u32,
    /// Version of its transactions.
    pub transaction_version: u32,
}

fn blake(bytes: &[u8]) -> [u8; 32] {
    Blake2b::<U32>::digest(bytes).into()
}

fn xx64(seed: u64, bytes: &[u8]) -> [u8; 8] {
    let mut hasher = XxHash64::with_seed(seed);
    hasher.write(bytes);
    hasher.finish().to_le_bytes()
}

/// Where a value of the pallet stands; of a map: where it begins.
#[must_use]
pub fn place(name: &str) -> Vec<u8> {
    stands("Holders", name)
}

fn stands(pallet: &str, name: &str) -> Vec<u8> {
    [pallet, name]
        .iter()
        .flat_map(|n| [xx64(0, n.as_bytes()), xx64(1, n.as_bytes())].concat())
        .collect()
}

/// Where plan number `id` stands.
#[must_use]
pub fn plan_place(id: u32) -> Vec<u8> {
    let id = id.to_le_bytes();
    [place("Plans"), xx64(0, &id).to_vec(), id.to_vec()].concat()
}

/// The hash the chain knows a new program by.
#[must_use]
pub fn program_hash(program: &[u8]) -> [u8; 32] {
    blake(program)
}

/// The call that lets a new program in, by its hash.
#[must_use]
pub fn authorize_upgrade(hash: &[u8; 32]) -> Vec<u8> {
    [&AUTHORIZE_UPGRADE[..], hash].concat()
}

/// A call without values, or with those in `rest`.
#[must_use]
pub fn holders_call(index: u8, rest: &[u8]) -> Vec<u8> {
    [&[PALLET, index][..], rest].concat()
}

/// Accepting `circle`: names the people and the number that were read.
#[must_use]
pub fn accept(circle: &Circle) -> Vec<u8> {
    holders_call(ACCEPT, &blake(&circle.encode()))
}

/// Agreeing to plan `id`: names the call that was read by its hash.
#[must_use]
pub fn agree(id: u32, call: &[u8]) -> Vec<u8> {
    holders_call(AGREE, &[&id.to_le_bytes()[..], &blake(call)].concat())
}

/// What a call does, as far as this program knows it.
#[must_use]
pub fn in_words(call: &[u8]) -> String {
    let rest = call.get(2..).unwrap_or_default();
    match (call.first(), call.get(1)) {
        (Some(0), Some(9)) if rest.len() == 32 => format!(
            "a NEW PROGRAM for the chain, hash {}\n    build the version yourself and compare: capita-holder hash capita-runtime-….wasm",
            hex(rest)
        ),
        (Some(&PALLET), Some(0)) => match <(Vec<Account>, u32)>::decode(&mut &*rest) {
            Ok((people, needed)) => format!(
                "a NEW CIRCLE of holders, {needed} of {} needed:\n{}",
                people.len(),
                people.iter().map(|p| format!("    {}", hex(p))).collect::<Vec<_>>().join("\n")
            ),
            Err(_) => unknown(call),
        },
        (Some(&PALLET), Some(6)) if rest.is_empty() => {
            "the one master key (sudo) goes for good; from then on only the holders decide".into()
        }
        (Some(4), _) => format!("{}\n    IT ACTS AS THE MASTER KEY OR AS ANOTHER ACCOUNT", unknown(call)),
        _ => unknown(call),
    }
}

fn unknown(call: &[u8]) -> String {
    format!(
        "part {} of the chain, call {}: 0x{}\n    this program cannot read it: agree only if you know from elsewhere what it does",
        call.first().copied().unwrap_or_default(),
        call.get(1).copied().unwrap_or_default(),
        hex(call)
    )
}

/// A signed transaction, ready for a node.
#[must_use]
pub fn transaction(seed: &[u8; 32], nonce: u32, call: &[u8], bound: &Bound) -> Vec<u8> {
    // "Mortal": two bytes, the length of the period and the place in it.
    let (number, hash) = bound.recent;
    let period = u16::try_from(PERIOD.trailing_zeros().saturating_sub(1)).unwrap_or_default();
    let place = u16::try_from(number.checked_rem(PERIOD).unwrap_or_default()).unwrap_or_default();
    let era = period | (place << 4);
    let extra = [era.to_le_bytes().to_vec(), Compact(nonce).encode()].concat();
    let payload = [
        call,
        &extra,
        &bound.spec_version.to_le_bytes(),
        &bound.transaction_version.to_le_bytes(),
        &bound.genesis,
        &hash,
    ]
    .concat();
    let signed = if payload.len() > 256 {
        blake(&payload).to_vec()
    } else {
        payload
    };
    let (key, signature) = capita_signers::sign_bytes(seed, &signed);
    [
        vec![0x84, 0],
        key.to_vec(),
        vec![0],
        signature.to_vec(),
        extra,
        call.to_vec(),
    ]
    .concat()
    .encode()
}

/// The transaction that brings a program the holders let in. It needs no
/// signature: the hash decides, anybody can bring it.
#[must_use]
pub fn bring_program(program: &[u8]) -> Vec<u8> {
    [
        vec![0x04],
        APPLY_UPGRADE.to_vec(),
        program.to_vec().encode(),
    ]
    .concat()
    .encode()
}

/// The transaction that names the newest version of the programs (ADR 0172).
/// It needs no account: the signatures decide.
#[must_use]
pub fn name_version(number: u64, list: &[u8; 32], signatures: &[([u8; 32], [u8; 64])]) -> Vec<u8> {
    [
        vec![0x04],
        NAME_VERSION.to_vec(),
        number.encode(),
        list.encode(),
        signatures.to_vec().encode(),
    ]
    .concat()
    .encode()
}

/// What stands on the chain about the holders.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The circle in office.
    pub circle: Option<Circle>,
    /// An appointed one and who has accepted.
    pub appointed: Option<(Circle, Vec<Account>)>,
    /// Open plans by number.
    pub plans: Vec<(u32, Plan)>,
    /// Hash of a new program that is let in and not brought yet.
    pub let_in: Option<[u8; 32]>,
}

/// A node.
pub struct Node {
    url: String,
    agent: ureq::Agent,
}

impl Node {
    /// The node at `url`, for example `http://127.0.0.1:9944`.
    #[must_use]
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(60))
                .build(),
        }
    }

    fn ask(&self, method: &str, params: &Value) -> Result<Value, String> {
        let body = json!({ "id": 1, "jsonrpc": "2.0", "method": method, "params": params });
        let answer: Value = self
            .agent
            .post(&self.url)
            .send_json(body)
            .map_err(|e| format!("no answer from the node at {}: {e}", self.url))?
            .into_json()
            .map_err(|e| e.to_string())?;
        match answer.get("error") {
            Some(error) if !error.is_null() => Err(format!("the chain refuses: {error}")),
            _ => Ok(answer.get("result").cloned().unwrap_or(Value::Null)),
        }
    }

    fn stored<T: Decode>(&self, key: &[u8]) -> Result<Option<T>, String> {
        let answer = self.ask("state_getStorage", &json!([format!("0x{}", hex(key))]))?;
        let Some(text) = answer.as_str() else {
            return Ok(None);
        };
        T::decode(&mut bytes(text)?.as_slice())
            .map(Some)
            .map_err(|_| "this chain speaks another version than this program".to_owned())
    }

    /// The holders, the appointed ones and the open plans.
    ///
    /// # Errors
    /// No answer, or one of another version.
    pub fn state(&self) -> Result<State, String> {
        let begin = format!("0x{}", hex(&place("Plans")));
        let keys = self.ask("state_getKeysPaged", &json!([begin, 1000]))?;
        let mut plans = Vec::new();
        for key in keys.as_array().into_iter().flatten() {
            let key = bytes(key.as_str().unwrap_or_default())?;
            let id = key.last_chunk::<4>().copied().map(u32::from_le_bytes);
            if let (Some(id), Some(plan)) = (id, self.stored(&key)?) {
                plans.push((id, plan));
            }
        }
        plans.sort_by_key(|(id, _)| *id);
        Ok(State {
            circle: self.stored(&place("Holders"))?,
            appointed: self.stored(&place("Appointed"))?,
            plans,
            let_in: self
                .stored::<([u8; 32], bool)>(&stands("System", "AuthorizedUpgrade"))?
                .map(|(hash, _)| hash),
        })
    }

    /// One plan.
    ///
    /// # Errors
    /// No answer, or no such plan.
    pub fn plan(&self, id: u32) -> Result<Plan, String> {
        self.stored(&plan_place(id))?
            .ok_or_else(|| format!("there is no plan {id}"))
    }

    fn bound(&self) -> Result<Bound, String> {
        let version = self.ask("state_getRuntimeVersion", &json!([]))?;
        let number = |name: &str| {
            version
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("the node does not tell its {name}"))
        };
        let hash = |answer: &Value| {
            answer
                .as_str()
                .and_then(|t| unhex::<32>(t.trim_start_matches("0x")))
                .ok_or("the node does not tell its blocks")
        };
        let genesis = hash(&self.ask("chain_getBlockHash", &json!([0]))?)?;
        // The newest one that is final: no other branch can drop it.
        let last = hash(&self.ask("chain_getFinalizedHead", &json!([]))?)?;
        let header = self.ask("chain_getHeader", &json!([format!("0x{}", hex(&last))]))?;
        let height = header
            .get("number")
            .and_then(Value::as_str)
            .and_then(|n| u64::from_str_radix(n.trim_start_matches("0x"), 16).ok())
            .ok_or("the node does not tell the number of its last block")?;
        Ok(Bound {
            genesis,
            recent: (height, last),
            spec_version: number("specVersion")?,
            transaction_version: number("transactionVersion")?,
        })
    }

    fn nonce(&self, seed: &[u8; 32]) -> Result<u32, String> {
        let who = capita_signers::public(seed);
        let answer = self.ask(
            "state_call",
            &json!(["AccountNonceApi_account_nonce", format!("0x{who}")]),
        )?;
        u32::decode(&mut bytes(answer.as_str().unwrap_or_default())?.as_slice())
            .map_err(|_| "the node does not tell the account's number".to_owned())
    }

    /// Signs `call`, hands it to the node and waits until it is in the
    /// chain. What it did there shows only [`Node::state`].
    ///
    /// # Errors
    /// No answer, the chain does not take it, or it does not arrive.
    pub fn send(&self, seed: &[u8; 32], call: &[u8]) -> Result<(), String> {
        let bound = self.bound()?;
        let nonce = self.nonce(seed)?;
        self.submit(&transaction(seed, nonce, call, &bound))?;
        println!("your transaction number {nonce}: handed to the node, waiting for the chain ...");
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(3));
            if self.nonce(seed)? > nonce {
                return Ok(());
            }
        }
        Err(format!(
            "not in the chain after 90 seconds. It can still get in for {PERIOD} blocks; after that it is void. Look first (capita-holder status), better at another node, before you sign again."
        ))
    }

    /// Hands a finished transaction to the node.
    ///
    /// # Errors
    /// No answer, or the chain does not take it.
    pub fn submit(&self, transaction: &[u8]) -> Result<(), String> {
        let text = format!("0x{}", hex(transaction));
        self.ask("author_submitExtrinsic", &json!([text])).map(drop)
    }
}

/// Bytes of hexadecimal text of any length, with or without `0x`.
///
/// # Errors
/// Something else.
pub fn bytes(text: &str) -> Result<Vec<u8>, String> {
    let digits = text.trim().trim_start_matches("0x").as_bytes();
    let (pairs, rest) = digits.as_chunks::<2>();
    let value = |d: u8| {
        char::from(d)
            .to_digit(16)
            .and_then(|v| u8::try_from(v).ok())
    };
    pairs
        .iter()
        .map(|[a, b]| value(*a)?.checked_mul(16)?.checked_add(value(*b)?))
        .collect::<Option<Vec<u8>>>()
        .filter(|_| rest.is_empty())
        .ok_or_else(|| "this is not hexadecimal".to_owned())
}
