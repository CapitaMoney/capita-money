// SPDX-License-Identifier: AGPL-3.0-only
//! What the service reads from the ledger and what it brings to it. The
//! runtime has a test with the same bytes
//! (`the_checking_service_speaks_the_language_of_the_chain`).

use std::hash::Hasher;
use std::time::Duration;

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use capita_core::types::{AccountId, Timestamp};
use capita_door::encoding::bare_extrinsic;
use capita_goods::case::{Case, Check};
use capita_goods::fingerprint::ContentHash;
use codec::{Decode, Encode};
use serde_json::{json, Value};
use twox_hash::XxHash64;

use crate::{hex, unhex};

/// Index of the registry in the runtime of the test chain
/// (`runtime/src/lib.rs`).
pub const WORKS_PALLET_INDEX: u8 = 31;
/// Index of the call `found`.
pub const FOUND_CALL_INDEX: u8 = 1;

/// A work as the ledger has it.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Entry {
    /// Whose it is.
    pub seller: AccountId,
    /// The day that counts.
    pub registered: Timestamp,
    /// The hash of its prints.
    pub prints: [u8; 32],
    /// Taken off as somebody else's.
    pub stolen: bool,
}

/// The ledger.
pub trait Ledger {
    /// The case with this number, if it is open.
    ///
    /// # Errors
    /// If the ledger cannot be asked.
    fn case(&self, number: u64) -> Result<Option<Case>, String>;
    /// A work of the registry.
    ///
    /// # Errors
    /// If the ledger cannot be asked.
    fn work(&self, item: &ContentHash) -> Result<Option<Entry>, String>;
    /// The place of a work in the 1-cent corner of `seller`, their first
    /// key. While a work waits for its check, only somebody without an ID
    /// has one (ADR 0153).
    ///
    /// # Errors
    /// If the ledger cannot be asked.
    fn place(&self, seller: &AccountId, item: &ContentHash) -> Result<Option<u16>, String>;
    /// Brings a finding to it.
    ///
    /// # Errors
    /// If no node took it; the seller's app can bring it, too.
    fn bring(&self, transaction: &str) -> Result<(), String>;
}

fn xx64(seed: u64, bytes: &[u8]) -> [u8; 8] {
    let mut hasher = XxHash64::with_seed(seed);
    hasher.write(bytes);
    hasher.finish().to_le_bytes()
}

/// Where a map of the registry begins: the hashes of both names.
fn map(name: &str) -> Vec<u8> {
    ["Works", name]
        .iter()
        .flat_map(|n| [xx64(0, n.as_bytes()), xx64(1, n.as_bytes())].concat())
        .collect()
}

/// Where a case stands in the storage of the chain.
#[must_use]
pub fn case_key(number: u64) -> Vec<u8> {
    let number = number.to_le_bytes();
    [map("Cases"), xx64(0, &number).to_vec(), number.to_vec()].concat()
}

/// A key of a map with its hash before it.
fn hashed(key: &[u8; 32]) -> Vec<u8> {
    let hash: [u8; 16] = Blake2b::<U16>::digest(key).into();
    [&hash[..], key].concat()
}

/// Where a work stands.
#[must_use]
pub fn work_key(item: &ContentHash) -> Vec<u8> {
    [map("Works"), hashed(&item.0)].concat()
}

/// Where its place in the 1-cent corner stands.
#[must_use]
pub fn place_key(seller: &AccountId, item: &ContentHash) -> Vec<u8> {
    [map("Places"), hashed(&seller.0), hashed(&item.0)].concat()
}

/// The transaction that brings a finding: hexadecimal text with `0x`. It
/// has no signer; the finding carries the signature of the service.
#[must_use]
pub fn transaction_hex(check: &Check, signature: &[u8; 64]) -> String {
    let mut call = vec![WORKS_PALLET_INDEX, FOUND_CALL_INDEX];
    check.encode_to(&mut call);
    call.extend_from_slice(signature);
    bare_extrinsic(&call).map_or_else(String::new, |bytes| format!("0x{}", hex(&bytes)))
}

/// A node, reached by JSON-RPC over HTTP.
pub struct Node {
    url: String,
    agent: ureq::Agent,
}

impl Node {
    /// A client for the node at `url`, for example `http://127.0.0.1:9944`.
    #[must_use]
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(20))
                .build(),
        }
    }

    fn ask(&self, method: &str, params: &Value) -> Result<Value, String> {
        let body = json!({ "id": 1, "jsonrpc": "2.0", "method": method, "params": params });
        let answer: Value = self
            .agent
            .post(&self.url)
            .send_json(body)
            .map_err(|e| e.to_string())?
            .into_json()
            .map_err(|e| e.to_string())?;
        match answer.get("error") {
            Some(error) if !error.is_null() => Err(error.to_string()),
            _ => Ok(answer.get("result").cloned().unwrap_or(Value::Null)),
        }
    }

    fn stored<T: Decode>(&self, key: &[u8]) -> Result<Option<T>, String> {
        let answer = self.ask("state_getStorage", &json!([format!("0x{}", hex(key))]))?;
        let Some(text) = answer.as_str() else {
            return Ok(None);
        };
        let bytes = unhex(text).ok_or("the node answered no hexadecimal")?;
        T::decode(&mut bytes.as_slice())
            .map(Some)
            .map_err(|e| format!("the ledger speaks another version: {e}"))
    }
}

impl Ledger for Node {
    fn case(&self, number: u64) -> Result<Option<Case>, String> {
        self.stored(&case_key(number))
    }

    fn work(&self, item: &ContentHash) -> Result<Option<Entry>, String> {
        self.stored(&work_key(item))
    }

    fn place(&self, seller: &AccountId, item: &ContentHash) -> Result<Option<u16>, String> {
        self.stored(&place_key(seller, item))
    }

    fn bring(&self, transaction: &str) -> Result<(), String> {
        match self.ask("author_submitExtrinsic", &json!([transaction])) {
            Ok(_) => Ok(()),
            // brought before, or by the app
            Err(e) if e.contains("Already Imported") || e.contains("outdated") => Ok(()),
            Err(e) => Err(e),
        }
    }
}
