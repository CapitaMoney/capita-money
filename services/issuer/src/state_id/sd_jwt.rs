// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Personal data as an SD-JWT VC (RFC 9901 and the credential profile on
//! top): a signed JSON text in which each statement stands only as a hash,
//! the statements shown beside it, and a signature by the wallet's key.

use std::collections::{BTreeMap, BTreeSet};

use openssl::pkey::PKey;
use serde_json::{Map, Value};

use super::keys::{b64, from_jwk, unb64, Anchors, Jws, Use};
use super::{Asked, Claims, Unfit};

/// Statements about the credential itself. They must stand in the signed
/// text in the open: hidden ones could be left out by the wallet.
const OPEN: [&str; 8] = [
    "iss",
    "nbf",
    "exp",
    "cnf",
    "vct",
    "vct#integrity",
    "aka_vcts",
    "status",
];
/// Most statements shown beside one credential.
const MOST_SHOWN: usize = 64;
/// How far a wallet's clock may be off, in seconds, and how old its
/// signature may be.
const CLOCK: u64 = 60;
const FRESH: u64 = 600;

struct Shown {
    parts: Vec<Value>,
    used: bool,
}

/// Puts the statements shown in the places of their hashes.
struct Filler {
    shown: BTreeMap<String, Shown>,
    seen: BTreeSet<String>,
}

impl Filler {
    /// The statement behind a hash, once. `None`: not shown.
    fn take(&mut self, digest: &str) -> Result<Option<Vec<Value>>, Unfit> {
        if !self.seen.insert(digest.to_owned()) {
            return Err(Unfit::Broken("a hash stands twice"));
        }
        Ok(self.shown.get_mut(digest).map(|s| {
            s.used = true;
            s.parts.clone()
        }))
    }

    fn fill(&mut self, value: Value, depth: u8) -> Result<Value, Unfit> {
        let deeper = depth
            .checked_sub(1)
            .ok_or(Unfit::Broken("nested too deep"))?;
        match value {
            Value::Object(map) => self.object(map, deeper).map(Value::Object),
            Value::Array(list) => {
                let mut out = Vec::new();
                for item in list {
                    let hidden = item
                        .as_object()
                        .filter(|o| o.len() == 1)
                        .and_then(|o| o.get("..."))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let Some(digest) = hidden else {
                        out.push(self.fill(item, deeper)?);
                        continue;
                    };
                    if let Some(parts) = self.take(&digest)? {
                        let [_, value] = <[Value; 2]>::try_from(parts)
                            .map_err(|_| Unfit::Broken("a statement"))?;
                        out.push(self.fill(value, deeper)?);
                    }
                }
                Ok(Value::Array(out))
            }
            plain => Ok(plain),
        }
    }

    fn object(
        &mut self,
        mut map: Map<String, Value>,
        depth: u8,
    ) -> Result<Map<String, Value>, Unfit> {
        let digests = match map.remove("_sd") {
            None => Vec::new(),
            Some(Value::Array(list)) => list,
            Some(_) => return Err(Unfit::Broken("the list of hashes")),
        };
        if map.contains_key("...") {
            return Err(Unfit::Broken("a name nobody may use"));
        }
        let mut out = Map::new();
        for (name, value) in map {
            out.insert(name, self.fill(value, depth)?);
        }
        for digest in digests {
            let digest = digest.as_str().ok_or(Unfit::Broken("a hash"))?;
            let Some(parts) = self.take(digest)? else {
                continue;
            };
            let [_, name, value] =
                <[Value; 3]>::try_from(parts).map_err(|_| Unfit::Broken("a statement"))?;
            let name = name.as_str().ok_or(Unfit::Broken("a name"))?.to_owned();
            if name == "_sd" || name == "..." || out.contains_key(&name) {
                return Err(Unfit::Broken("a name stands twice"));
            }
            out.insert(name, self.fill(value, depth)?);
        }
        Ok(out)
    }
}

fn number(value: &Value, name: &str) -> Result<Option<u64>, Unfit> {
    match value.get(name) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or(Unfit::Broken("a time")),
    }
}

/// Checks a presentation: the state's signature, the kind, the time, the
/// statements, and that the wallet's key signed it for exactly this
/// question.
///
/// # Errors
/// Why it does not count.
pub fn check(text: &str, asked: &Asked<'_>, anchors: &Anchors) -> Result<Claims, Unfit> {
    let now = asked.now;
    let (before, binding) = text
        .rsplit_once('~')
        .ok_or(Unfit::Broken("not a presentation"))?;
    let mut parts = before.split('~');
    let issued = parts.next().unwrap_or_default();
    let jws = Jws::read(issued).ok_or(Unfit::Broken("the signed text"))?;
    let payload = jws
        .trusted("dc+sd-jwt", anchors, Use::Person, now)
        .ok_or(Unfit::Issuer)?;

    let mut shown = BTreeMap::new();
    for part in parts {
        let digest = b64(&openssl::sha::sha256(part.as_bytes()));
        let value: Value = unb64(part)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or(Unfit::Broken("a statement"))?;
        let Value::Array(parts) = value else {
            return Err(Unfit::Broken("a statement"));
        };
        let one = Shown { parts, used: false };
        if shown.insert(digest, one).is_some() || shown.len() > MOST_SHOWN {
            return Err(Unfit::Broken("too many statements"));
        }
    }
    if payload
        .get("_sd_alg")
        .is_some_and(|a| a.as_str() != Some("sha-256"))
    {
        return Err(Unfit::Broken("another kind of hash"));
    }
    let Value::Object(mut signed) = payload else {
        return Err(Unfit::Broken("the signed text"));
    };
    signed.remove("_sd_alg");
    let own: BTreeSet<String> = signed.keys().cloned().collect();
    let mut filler = Filler {
        shown,
        seen: BTreeSet::new(),
    };
    let all = filler.object(signed, 8)?;
    if filler.shown.values().any(|s| !s.used) {
        return Err(Unfit::Broken("a statement nobody signed"));
    }
    if OPEN
        .iter()
        .any(|name| all.contains_key(*name) && !own.contains(*name))
    {
        return Err(Unfit::Broken("a hidden statement about the credential"));
    }
    let all = Value::Object(all);

    let kinds = all
        .get("aka_vcts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .chain(all.get("vct"));
    if !kinds.into_iter().any(|k| k.as_str() == Some(super::VCT)) {
        return Err(Unfit::Kind);
    }
    let (from, until) = (number(&all, "nbf")?, number(&all, "exp")?);
    if from.is_some_and(|from| from > now.saturating_add(CLOCK))
        || until.is_some_and(|until| until <= now)
    {
        return Err(Unfit::Expired);
    }
    let made = from.or(number(&all, "iat")?);
    let lives = until.zip(made).and_then(|(u, f)| u.checked_sub(f));

    // The wallet's word: its key is named by the state.
    let holder = all
        .get("cnf")
        .and_then(|c| c.get("jwk"))
        .and_then(from_jwk)
        .and_then(|k| PKey::from_ec_key(k).ok())
        .ok_or(Unfit::Broken("the wallet's key"))?;
    let word = Jws::read(binding).ok_or(Unfit::Binding)?;
    let said = |name: &str| word.payload.get(name).and_then(Value::as_str);
    let signed_at = number(&word.payload, "iat")?.ok_or(Unfit::Binding)?;
    let over = b64(&openssl::sha::sha256(format!("{before}~").as_bytes()));
    if !word.by(&holder, "kb+jwt")
        || said("aud") != Some(asked.client)
        || said("nonce") != Some(asked.nonce)
        || said("sd_hash") != Some(&over)
        || signed_at > now.saturating_add(CLOCK)
        || signed_at.saturating_add(FRESH) < now
    {
        return Err(Unfit::Binding);
    }

    let text = |name: &str| {
        all.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(Unfit::Missing)
    };
    Ok(Claims {
        family: text("family_name")?,
        given: text("given_name")?,
        born: text("birthdate")?,
        status: all.get("status").cloned(),
        lives,
    })
}
