// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Personal data as an mdoc (ISO/IEC 18013-5): binary, each statement with
//! its hash in a list the state signed, and a signature by the phone's key
//! over the question that was asked.
//!
//! Vermutung (Claude, ungeprüft): the standard itself is not free to read;
//! this follows `OpenID4VP` and what is published about it. To be tried with
//! real wallets of a test environment before it is switched on.

use std::collections::BTreeSet;

use ciborium::Value;
use openssl::pkey::PKey;

use super::keys::{es256, point, Anchors, Use};
use super::{Asked, Claims, Unfit};

/// Days, times and embedded texts are marked by these numbers.
const TAG_TIME: u64 = 0;
const TAG_EMBEDDED: u64 = 24;
const TAG_DAY: u64 = 1004;
/// How far clocks may differ, in seconds.
const CLOCK: u64 = 60;

/// Bytes of a value.
///
/// # Errors
/// Nothing that can be written in memory fails.
pub fn encoded(value: &Value) -> Result<Vec<u8>, Unfit> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).map_err(|_| Unfit::Broken("binary data"))?;
    Ok(out)
}

fn decoded(bytes: &[u8]) -> Result<Value, Unfit> {
    let mut rest = bytes;
    let value = ciborium::de::from_reader_with_recursion_limit(&mut rest, 32)
        .map_err(|_| Unfit::Broken("binary data"))?;
    if rest.is_empty() && !twice(&value) {
        Ok(value)
    } else {
        Err(Unfit::Broken("binary data"))
    }
}

/// Whether a name stands twice in a map, however deep: two readers could
/// each take another one.
fn twice(value: &Value) -> bool {
    match value {
        Value::Map(entries) => {
            let mut names = BTreeSet::new();
            entries
                .iter()
                .any(|(k, v)| encoded(k).map_or(true, |k| !names.insert(k)) || twice(v))
        }
        Value::Array(all) => all.iter().any(twice),
        Value::Tag(_, inner) => twice(inner),
        _ => false,
    }
}

/// The entry of a map under a name or number, if it stands there once.
fn entry<'a>(map: &'a Value, key: &Value) -> Option<&'a Value> {
    let mut found = map.as_map()?.iter().filter(|(k, _)| k == key);
    let (_, value) = found.next()?;
    found.next().is_none().then_some(value)
}

fn named<'a>(map: &'a Value, name: &str) -> Result<&'a Value, Unfit> {
    entry(map, &Value::from(name)).ok_or(Unfit::Broken("a part is missing"))
}

/// The bytes inside an embedded text.
fn embedded(value: &Value) -> Result<&[u8], Unfit> {
    match value {
        Value::Tag(TAG_EMBEDDED, inner) => inner.as_bytes().map(Vec::as_slice),
        _ => None,
    }
    .ok_or(Unfit::Broken("an embedded part"))
}

/// Seconds since 1970 of `2026-12-23T04:00:00Z`.
fn seconds(value: &Value) -> Result<u64, Unfit> {
    let text = match value {
        Value::Tag(TAG_TIME, inner) => inner.as_text(),
        _ => None,
    };
    text.and_then(super::seconds).ok_or(Unfit::Broken("a time"))
}

/// A COSE signature (`COSE_Sign1`) in its four parts.
struct Signed<'a> {
    protected: &'a [u8],
    open: &'a Value,
    payload: Option<&'a [u8]>,
    signature: &'a [u8],
}

impl<'a> Signed<'a> {
    fn read(value: &'a Value) -> Result<Self, Unfit> {
        let value = match value {
            Value::Tag(18, inner) => inner,
            plain => plain,
        };
        let parts = value.as_array().ok_or(Unfit::Broken("a signature"))?;
        let [protected, open, payload, signature] = parts.as_slice() else {
            return Err(Unfit::Broken("a signature"));
        };
        Ok(Self {
            protected: protected.as_bytes().ok_or(Unfit::Broken("a signature"))?,
            open,
            payload: payload.as_bytes().map(Vec::as_slice),
            signature: signature.as_bytes().ok_or(Unfit::Broken("a signature"))?,
        })
    }

    /// What the signature covers; also checks that it says ES256 and asks
    /// for nothing unknown.
    fn covered(&self, payload: &[u8]) -> Result<Vec<u8>, Unfit> {
        let head = decoded(self.protected)?;
        // −7: ES256; −9: the same, with the curve said.
        let known = entry(&head, &Value::from(1))
            .and_then(Value::as_integer)
            .is_some_and(|a| a == (-7).into() || a == (-9).into());
        if !known || entry(&head, &Value::from(2)).is_some() {
            return Err(Unfit::Broken("another kind of signature"));
        }
        encoded(&Value::Array(vec![
            Value::from("Signature1"),
            Value::Bytes(self.protected.to_vec()),
            Value::Bytes(Vec::new()),
            Value::Bytes(payload.to_vec()),
        ]))
    }

    fn chain(&self) -> Option<Vec<Vec<u8>>> {
        match entry(self.open, &Value::from(33))? {
            Value::Bytes(one) => Some(vec![one.clone()]),
            Value::Array(more) => more.iter().map(|c| c.as_bytes().cloned()).collect(),
            _ => None,
        }
    }
}

/// What the phone's signature is bound to when the question came by
/// `OpenID4VP` with an encrypted answer (its Appendix B.2.6.1).
///
/// # Errors
/// None in practice.
pub fn transcript(
    client: &str,
    nonce: &str,
    thumbprint: &[u8; 32],
    answer_to: &str,
) -> Result<Value, Unfit> {
    let info = encoded(&Value::Array(vec![
        Value::from(client),
        Value::from(nonce),
        Value::Bytes(thumbprint.to_vec()),
        Value::from(answer_to),
    ]))?;
    Ok(Value::Array(vec![
        Value::Null,
        Value::Null,
        Value::Array(vec![
            Value::from("OpenID4VPHandover"),
            Value::Bytes(openssl::sha::sha256(&info).to_vec()),
        ]),
    ]))
}

/// What the phone signs.
///
/// # Errors
/// None in practice.
pub fn device_bytes(transcript: Value, kind: &str, names: &Value) -> Result<Vec<u8>, Unfit> {
    let inner = encoded(&Value::Array(vec![
        Value::from("DeviceAuthentication"),
        transcript,
        Value::from(kind),
        names.clone(),
    ]))?;
    encoded(&Value::Tag(TAG_EMBEDDED, Box::new(Value::Bytes(inner))))
}

/// Checks a presentation: the state's signature, the kind, the time, each
/// statement's hash, and that the phone's key signed it for exactly this
/// question.
///
/// # Errors
/// Why it does not count.
pub fn check(bytes: &[u8], asked: &Asked<'_>, anchors: &Anchors) -> Result<Claims, Unfit> {
    let response = decoded(bytes)?;
    if named(&response, "status")?.as_integer() != Some(0.into()) {
        return Err(Unfit::Broken("the wallet reports an error"));
    }
    let [document] = named(&response, "documents")?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(Unfit::Broken("not one document"));
    };
    if named(document, "docType")?.as_text() != Some(super::DOCTYPE) {
        return Err(Unfit::Kind);
    }

    // The state's list of hashes.
    let issuer = named(document, "issuerSigned")?;
    let signed = Signed::read(named(issuer, "issuerAuth")?)?;
    let list = signed.payload.ok_or(Unfit::Broken("the signed list"))?;
    let signer = signed
        .chain()
        .and_then(|chain| anchors.signer(&chain, Use::Person, asked.now))
        .and_then(|c| c.public_key().ok())
        .ok_or(Unfit::Issuer)?;
    if !es256(&signer, &signed.covered(list)?, signed.signature) {
        return Err(Unfit::Issuer);
    }
    let list = decoded(list)?;
    let list = decoded(embedded(&list)?)?;
    if named(&list, "docType")?.as_text() != Some(super::DOCTYPE) {
        return Err(Unfit::Kind);
    }
    if named(&list, "digestAlgorithm")?.as_text() != Some("SHA-256") {
        return Err(Unfit::Broken("another kind of hash"));
    }
    let valid = named(&list, "validityInfo")?;
    let from = seconds(named(valid, "validFrom")?)?;
    let until = seconds(named(valid, "validUntil")?)?;
    if from > asked.now.saturating_add(CLOCK) || until <= asked.now {
        return Err(Unfit::Expired);
    }

    let claims = statements(issuer, &list)?;

    // The phone's word.
    let device = named(document, "deviceSigned")?;
    let names = named(device, "nameSpaces")?;
    embedded(names)?;
    let word = Signed::read(
        entry(
            named(device, "deviceAuth")?,
            &Value::from("deviceSignature"),
        )
        .ok_or(Unfit::Binding)?,
    )?;
    if word.payload.is_some() {
        return Err(Unfit::Binding);
    }
    let key = device_key(named(named(&list, "deviceKeyInfo")?, "deviceKey")?)
        .and_then(|k| PKey::from_ec_key(k).ok())
        .ok_or(Unfit::Broken("the phone's key"))?;
    let transcript = transcript(asked.client, asked.nonce, asked.thumbprint, asked.answer_to)?;
    let said = device_bytes(transcript, super::DOCTYPE, names)?;
    if !es256(&key, &word.covered(&said)?, word.signature) {
        return Err(Unfit::Binding);
    }
    let status = entry(&list, &Value::from("status"))
        .map(|s| s.deserialized::<serde_json::Value>())
        .transpose()
        .map_err(|_| Unfit::Broken("the word on revocation"))?;
    Ok(Claims {
        status,
        lives: until.checked_sub(from),
        ..claims
    })
}

fn device_key(key: &Value) -> Option<openssl::ec::EcKey<openssl::pkey::Public>> {
    // kty 2: a point on a curve; crv 1: P-256
    let is = |name: i64, value: i64| {
        entry(key, &Value::from(name)).and_then(Value::as_integer) == Some(value.into())
    };
    let part = |name: i64| entry(key, &Value::from(name)).and_then(Value::as_bytes);
    if !is(1, 2) || !is(-1, 1) {
        return None;
    }
    point(part(-2)?, part(-3)?)
}

/// The three statements asked for, each with the hash the state signed.
fn statements(issuer: &Value, list: &Value) -> Result<Claims, Unfit> {
    let hashes = named(named(list, "valueDigests")?, super::DOCTYPE)?;
    let shown = named(named(issuer, "nameSpaces")?, super::DOCTYPE)?
        .as_array()
        .ok_or(Unfit::Broken("the statements"))?;
    let (mut family, mut given, mut born) = (None, None, None);
    let mut seen = BTreeSet::new();
    for item in shown {
        let inner = decoded(embedded(item)?)?;
        let number = named(&inner, "digestID")?;
        let hash = entry(hashes, number)
            .and_then(Value::as_bytes)
            .ok_or(Unfit::Broken("a statement nobody signed"))?;
        if openssl::sha::sha256(&encoded(item)?).as_slice() != hash.as_slice() {
            return Err(Unfit::Broken("a statement nobody signed"));
        }
        let name = named(&inner, "elementIdentifier")?
            .as_text()
            .ok_or(Unfit::Broken("a name"))?;
        if !seen.insert(name.to_owned()) {
            return Err(Unfit::Broken("a statement stands twice"));
        }
        let value = named(&inner, "elementValue")?;
        let text = || value.as_text().map(str::to_owned);
        match name {
            "family_name" => family = text(),
            "given_name" => given = text(),
            "birth_date" => {
                born = match value {
                    Value::Tag(TAG_DAY, day) => day.as_text().map(str::to_owned),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    Ok(Claims {
        family: family.ok_or(Unfit::Missing)?,
        given: given.ok_or(Unfit::Missing)?,
        born: born.ok_or(Unfit::Missing)?,
        status: None,
        lives: None,
    })
}
