// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a credential was taken back: the Token Status List. A state
//! publishes one long signed list of bits; the credential says which place
//! in it is its own. Asking for the whole list tells nobody whom it is
//! about.

use std::io::Read as _;
use std::time::Duration;

use serde_json::Value;

use super::keys::{unb64, Anchors, Jws, Use};
use super::{Claims, Unfit};

/// Largest list read, as sent and unpacked.
const MOST_SENT: u64 = 8 * 1024 * 1024;
const MOST_BYTES: u64 = 32 * 1024 * 1024;
/// Longest whole life, in seconds, of a credential that says nothing about
/// revocation.
const SHORT: u64 = 24 * 3_600;

/// Fetches a list: address → text.
pub type Fetch = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// Fetches over https only, without following elsewhere.
#[must_use]
pub fn over_https() -> Fetch {
    Box::new(|address| {
        if !address.starts_with("https://") {
            return Err("not an https address".into());
        }
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .redirects(0)
            .timeout(Duration::from_secs(20))
            .build();
        let answer = agent
            .get(address)
            .set("accept", "application/statuslist+jwt")
            .call()
            .map_err(|e| e.to_string())?;
        if answer.status() != 200 {
            return Err(format!("answer {}", answer.status()));
        }
        let mut text = String::new();
        answer
            .into_reader()
            .take(MOST_SENT)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok(text)
    })
}

/// Checks that a credential was not taken back. One without a word on
/// revocation stands only if its whole life is a day at most; one whose word
/// cannot be followed does not count.
///
/// # Errors
/// [`Unfit::Revoked`]; [`Unfit::Later`] if the list cannot be read now.
pub fn stands(claims: &Claims, fetch: &Fetch, anchors: &Anchors, now: u64) -> Result<(), Unfit> {
    let Some(status) = &claims.status else {
        return if claims.lives.is_some_and(|lives| lives <= SHORT) {
            Ok(())
        } else {
            Err(Unfit::Broken("no word on revocation, and a long life"))
        };
    };
    let place = status
        .get("status_list")
        .ok_or(Unfit::Broken("an unknown way of revoking"))?;
    let index = place
        .get("idx")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .ok_or(Unfit::Broken("the word on revocation"))?;
    let address = place
        .get("uri")
        .and_then(Value::as_str)
        .ok_or(Unfit::Broken("the word on revocation"))?;
    let later = |why: &str| Unfit::Later(format!("the list of revoked credentials: {why}"));
    let text = fetch(address).map_err(|e| later(&e))?;
    let list = Jws::read(text.trim())
        .and_then(|j| j.trusted("statuslist+jwt", anchors, Use::List, now))
        .ok_or_else(|| later("not signed by an issuer known here"))?;
    let time = |name: &str| list.get(name).and_then(Value::as_u64);
    if list.get("sub").and_then(Value::as_str) != Some(address)
        || time("iat").is_none_or(|at| at > now.saturating_add(60))
        || (list.get("exp").is_some() && time("exp").is_none_or(|until| until <= now))
    {
        return Err(later("an old one, or another one"));
    }
    let inner = list.get("status_list").ok_or_else(|| later("empty"))?;
    let bits = inner
        .get("bits")
        .and_then(Value::as_u64)
        .and_then(|b| usize::try_from(b).ok())
        .filter(|b| matches!(b, 1 | 2 | 4 | 8))
        .ok_or_else(|| later("of another kind"))?;
    let packed = inner
        .get("lst")
        .and_then(Value::as_str)
        .and_then(unb64)
        .ok_or_else(|| later("of another kind"))?;
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(packed.as_slice())
        .take(MOST_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| later("cannot be unpacked"))?;
    match value(&bytes, bits, index) {
        Some(0) => Ok(()),
        Some(_) => Err(Unfit::Revoked),
        None => Err(Unfit::Broken("the word on revocation")),
    }
}

/// Entry `index` of a list with `bits` bits each, the lowest first.
#[must_use]
pub fn value(bytes: &[u8], bits: usize, index: usize) -> Option<u8> {
    let in_byte = 8usize.checked_div(bits)?;
    let byte = bytes.get(index.checked_div(in_byte)?)?;
    let shift = index.checked_rem(in_byte)?.checked_mul(bits)?;
    let mask = u8::MAX.checked_shr(8u32.checked_sub(u32::try_from(bits).ok()?)?)?;
    Some(byte.checked_shr(u32::try_from(shift).ok()?)? & mask)
}
