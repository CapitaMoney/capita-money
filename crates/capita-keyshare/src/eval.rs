// Capita Money – capita-keyshare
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

//! Using the shared key (ADR 0038).
//!
//! The client – an identity service – blinds its input as RFC 9497 says
//! (`B = r · H(input)`), so no holder learns what is asked. It sends one
//! signed [`Ask`] to the holders of the record. Each holder answers
//! `Z_j = x_j · B` with a proof that it used its share ([`SameLog`]
//! against its public share in the record). The client checks every proof,
//! leaves out the holders whose answers fail (and names them), combines
//! `t` good answers with Lagrange weights into `k · B`, and finishes as the
//! RFC says. The result equals what one service holding `k` computes
//! (`capita_person_key::LocalKey`), so a person key does not change when
//! the key's holding changes.
//!
//! The holders admit only clients on their list, each a number of inputs
//! per day ([`Gate`]): a client that tests names against the key is
//! slowed down and seen.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use capita_person_key::{KeyError, KeyService};
use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::traits::Identity;
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::{CryptoRngCore, OsRng, RngCore};
use serde::{Deserialize, Serialize};
use voprf::{EvaluationElement, OprfClient, Ristretto255};
use zeroize::Zeroizing;

use crate::dkg::{KeyRecord, KeyShare};
use crate::group::{bytes, hash32, lagrange_at_zero, point};
use crate::holder::Holder;
use crate::proof::SameLog;
use crate::wire;

/// Most inputs in one ask.
pub const MAX_INPUTS: usize = 16;

/// A client's request to the holders: the blinded inputs, signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    /// The client's Ed25519 public key.
    #[serde(with = "wire::hex32")]
    pub client: [u8; 32],
    /// The key asked for ([`KeyRecord::key_id`]).
    #[serde(rename = "keyId", with = "wire::hex16")]
    pub key_id: [u8; 16],
    /// When it was made, seconds since 1970.
    pub time: u64,
    /// Random, so that the same ask is not counted twice.
    #[serde(with = "wire::hex32")]
    pub nonce: [u8; 32],
    /// The blinded inputs.
    #[serde(with = "wire::hex32_list")]
    pub blinded: Vec<[u8; 32]>,
    /// The client's signature.
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

impl Ask {
    fn digest(&self) -> [u8; 32] {
        let blinded: Vec<u8> = self.blinded.iter().flatten().copied().collect();
        hash32(
            "ask",
            &[
                &self.client,
                &self.key_id,
                &self.time.to_be_bytes(),
                &self.nonce,
                &blinded,
            ],
        )
    }

    /// A signed ask.
    #[must_use]
    pub fn new(
        client: &SigningKey,
        key_id: [u8; 16],
        time: u64,
        blinded: Vec<[u8; 32]>,
        rng: &mut impl CryptoRngCore,
    ) -> Self {
        let mut nonce = [0u8; 32];
        rng.fill_bytes(&mut nonce);
        let mut ask = Self {
            client: client.verifying_key().to_bytes(),
            key_id,
            time,
            nonce,
            blinded,
            signature: [0u8; 64],
        };
        ask.signature = client.sign(&ask.digest()).to_bytes();
        ask
    }
}

/// One holder's answer for one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluated {
    /// `x_j · B`.
    #[serde(with = "wire::hex32")]
    pub element: [u8; 32],
    /// Proof that `x_j` is the holder's share.
    #[serde(with = "wire::hex64")]
    pub proof: [u8; 64],
}

/// A holder's answer to an ask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The holder.
    pub holder: u16,
    /// One per blinded input, in order.
    pub evaluated: Vec<Evaluated>,
}

/// Why a holder refuses an ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The client is not on the holder's list.
    UnknownClient,
    /// The signature does not fit.
    Signature,
    /// Made too long ago, or in the future.
    Stale,
    /// Seen before.
    Replayed,
    /// The client asked for more inputs today than the rules allow.
    OverQuota,
    /// Asked for another key.
    WrongKey,
    /// No input, too many, or one that is no point.
    Malformed,
}

impl Refused {
    /// Short code for the answer.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::UnknownClient => "unknown-client",
            Self::Signature => "signature",
            Self::Stale => "stale",
            Self::Replayed => "replayed",
            Self::OverQuota => "over-quota",
            Self::WrongKey => "wrong-key",
            Self::Malformed => "malformed",
        }
    }
}

/// The holder's door: which clients, how many inputs a day, no replays.
#[derive(Clone, Debug)]
pub struct Gate {
    clients: BTreeMap<[u8; 32], String>,
    per_day: u32,
    window: u64,
    seen: BTreeMap<[u8; 32], u64>,
    counts: BTreeMap<([u8; 32], u64), u32>,
}

impl Gate {
    /// Clients by public key with a name for the log; `per_day` inputs per
    /// client and day (`keyshare.per_client_per_day`); asks older or newer
    /// than `window` seconds are refused.
    #[must_use]
    pub const fn new(clients: BTreeMap<[u8; 32], String>, per_day: u32, window: u64) -> Self {
        Self {
            clients,
            per_day,
            window,
            seen: BTreeMap::new(),
            counts: BTreeMap::new(),
        }
    }

    /// The name of a client, if on the list.
    #[must_use]
    pub fn client(&self, key: &[u8; 32]) -> Option<&str> {
        self.clients.get(key).map(String::as_str)
    }

    /// Admits `ask` at `now` and counts it.
    ///
    /// # Errors
    /// Why not ([`Refused`]).
    pub fn admit(&mut self, ask: &Ask, key_id: &[u8; 16], now: u64) -> Result<(), Refused> {
        if !self.clients.contains_key(&ask.client) {
            return Err(Refused::UnknownClient);
        }
        let key = VerifyingKey::from_bytes(&ask.client).map_err(|_| Refused::UnknownClient)?;
        let signature = ed25519_dalek::Signature::from_bytes(&ask.signature);
        if key.verify(&ask.digest(), &signature).is_err() {
            return Err(Refused::Signature);
        }
        if &ask.key_id != key_id {
            return Err(Refused::WrongKey);
        }
        if ask.time.abs_diff(now) > self.window {
            return Err(Refused::Stale);
        }
        if ask.blinded.is_empty() || ask.blinded.len() > MAX_INPUTS {
            return Err(Refused::Malformed);
        }
        let window = self.window;
        self.seen
            .retain(|_, t| t.abs_diff(now) <= window.saturating_mul(2));
        if self.seen.contains_key(&ask.nonce) {
            return Err(Refused::Replayed);
        }
        let day = now / 86_400;
        self.counts.retain(|(_, d), _| *d == day);
        let count = self.counts.entry((ask.client, day)).or_insert(0);
        let inputs = u32::try_from(ask.blinded.len()).unwrap_or(u32::MAX);
        let after = count.saturating_add(inputs);
        if after > self.per_day {
            return Err(Refused::OverQuota);
        }
        *count = after;
        self.seen.insert(ask.nonce, ask.time);
        Ok(())
    }
}

/// The holder's answer: its share applied to each blinded input, with
/// proofs. Call only after [`Gate::admit`].
///
/// # Errors
/// [`Refused::WrongKey`] if the share is not this record's;
/// [`Refused::Malformed`] for an input that is no point.
pub fn answer(
    share: &KeyShare,
    record: &KeyRecord,
    ask: &Ask,
    rng: &mut impl CryptoRngCore,
) -> Result<Answer, Refused> {
    if !share.fits(record) || ask.key_id != record.key_id() {
        return Err(Refused::WrongKey);
    }
    let key_id = record.key_id();
    let index = share.index.to_be_bytes();
    let mut evaluated = Vec::with_capacity(ask.blinded.len());
    for b in &ask.blinded {
        let point_b = point(b).ok_or(Refused::Malformed)?;
        let element = point_b * share.secret();
        let proof = SameLog::prove(
            &[&key_id, b"evaluate", &index],
            share.secret(),
            &point_b,
            rng,
        );
        evaluated.push(Evaluated {
            element: bytes(&element),
            proof: proof.to_bytes(),
        });
    }
    Ok(Answer {
        holder: share.index,
        evaluated,
    })
}

/// Why a holder's answer was left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadAnswer {
    /// The holder.
    pub holder: u16,
    /// What was wrong.
    pub why: &'static str,
}

/// The combined answers: `k · B` per input, and the answers left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combined {
    /// `k · B` for each blinded input, in order.
    pub elements: Vec<RistrettoPoint>,
    /// Answers left out, with the reason.
    pub bad: Vec<BadAnswer>,
}

/// Not enough good answers (or an input that is no point).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotEnough {
    /// [`KeyError::Service`], or [`KeyError::Input`] for an input that is no point.
    pub error: KeyError,
    /// Answers left out, with the reason.
    pub bad: Vec<BadAnswer>,
}

/// The client's side: checks every answer against the record and combines
/// `t` good ones into `k · B` for each blinded input. Answers that fail are
/// left out and named; holders not confirmed in the record are not heard.
///
/// # Errors
/// [`NotEnough`] with fewer than `t` good answers.
pub fn combine(
    record: &KeyRecord,
    blinded: &[[u8; 32]],
    answers: &[Answer],
) -> Result<Combined, NotEnough> {
    let key_id = record.key_id();
    let active = record.active();
    let mut bad = Vec::new();
    let points: Vec<RistrettoPoint> = match blinded.iter().map(point).collect::<Option<Vec<_>>>() {
        Some(p) => p,
        None => {
            return Err(NotEnough {
                error: KeyError::Input,
                bad,
            })
        }
    };
    let mut good: BTreeMap<u16, Vec<RistrettoPoint>> = BTreeMap::new();
    for a in answers {
        let Some(entry) = active.iter().find(|h| h.holder.index == a.holder) else {
            bad.push(BadAnswer {
                holder: a.holder,
                why: "not a confirmed holder",
            });
            continue;
        };
        if good.contains_key(&a.holder) {
            bad.push(BadAnswer {
                holder: a.holder,
                why: "answered twice",
            });
            continue;
        }
        let Some(public) = point(&entry.public) else {
            continue;
        };
        if a.evaluated.len() != points.len() {
            bad.push(BadAnswer {
                holder: a.holder,
                why: "wrong number of answers",
            });
            continue;
        }
        let index = a.holder.to_be_bytes();
        let mut elements = Vec::with_capacity(points.len());
        let mut ok = true;
        for (e, b) in a.evaluated.iter().zip(&points) {
            let checked = point(&e.element)
                .zip(SameLog::from_bytes(&e.proof))
                .filter(|(z, proof)| proof.verify(&[&key_id, b"evaluate", &index], &public, b, z));
            match checked {
                Some((z, _)) => elements.push(z),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            good.insert(a.holder, elements);
        } else {
            bad.push(BadAnswer {
                holder: a.holder,
                why: "proof does not fit its public share",
            });
        }
    }
    let t = usize::from(record.threshold);
    if good.len() < t {
        return Err(NotEnough {
            error: KeyError::Service,
            bad,
        });
    }
    let set: Vec<u16> = good.keys().copied().take(t).collect();
    let mut out = alloc::vec![RistrettoPoint::identity(); points.len()];
    for &j in &set {
        let Some(weight) = lagrange_at_zero(&set, j) else {
            return Err(NotEnough {
                error: KeyError::Service,
                bad,
            });
        };
        if let Some(elements) = good.get(&j) {
            for (acc, z) in out.iter_mut().zip(elements) {
                *acc += z * weight;
            }
        }
    }
    Ok(Combined { elements: out, bad })
}

/// How a client reaches the holders: HTTP in the services, in memory in
/// tests.
pub trait Holders {
    /// Sends `ask` to every holder named; one result per holder, in order.
    fn ask_all(&self, holders: &[&Holder], ask: &Ask) -> Vec<Result<Answer, String>>;
}

/// The keyed function of the person key, computed with the shared key:
/// the identity service's [`KeyService`] when the secret is shared
/// (ADR 0013 c, ADR 0038).
pub struct ThresholdKey<H: Holders> {
    record: KeyRecord,
    client: Zeroizing<[u8; 32]>,
    holders: H,
    log: fn(&BadAnswer),
}

impl<H: Holders> ThresholdKey<H> {
    /// A client of the key of `record` (checked), signing its asks with the
    /// Ed25519 seed `client`; `log` hears about holders whose answers fail.
    ///
    /// # Errors
    /// What is wrong with the record.
    pub fn new(
        record: KeyRecord,
        client: &[u8; 32],
        holders: H,
        log: fn(&BadAnswer),
    ) -> Result<Self, crate::dkg::DkgError> {
        record.check()?;
        Ok(Self {
            record,
            client: Zeroizing::new(*client),
            holders,
            log,
        })
    }

    /// The record of the key.
    #[must_use]
    pub const fn record(&self) -> &KeyRecord {
        &self.record
    }

    /// The client's public key, for the holders' lists.
    #[must_use]
    pub fn client_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.client)
            .verifying_key()
            .to_bytes()
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl<H: Holders> KeyService for ThresholdKey<H> {
    fn evaluate(&self, input: &[u8]) -> Result<[u8; 64], KeyError> {
        let mut rng = OsRng;
        let blind =
            OprfClient::<Ristretto255>::blind(input, &mut rng).map_err(|_| KeyError::Input)?;
        let serialized = blind.message.serialize();
        let blinded: [u8; 32] =
            <[u8; 32]>::try_from(&*serialized).map_err(|_| KeyError::Service)?;
        let ask = Ask::new(
            &SigningKey::from_bytes(&self.client),
            self.record.key_id(),
            now(),
            alloc::vec![blinded],
            &mut rng,
        );
        let active = self.record.active();
        let holders: Vec<&Holder> = active.iter().map(|h| &h.holder).collect();
        let answers: Vec<Answer> = self
            .holders
            .ask_all(&holders, &ask)
            .into_iter()
            .filter_map(Result::ok)
            .collect();
        let combined = match combine(&self.record, &[blinded], &answers) {
            Ok(done) => done,
            Err(not_enough) => {
                for b in &not_enough.bad {
                    (self.log)(b);
                }
                return Err(not_enough.error);
            }
        };
        for b in &combined.bad {
            (self.log)(b);
        }
        let z = combined.elements.first().ok_or(KeyError::Service)?;
        let element = EvaluationElement::<Ristretto255>::deserialize(&bytes(z))
            .map_err(|_| KeyError::Service)?;
        let output = blind
            .state
            .finalize(input, &element)
            .map_err(|_| KeyError::Service)?;
        <[u8; 64]>::try_from(&*output).map_err(|_| KeyError::Service)
    }
}

/// The scalar RFC 9497 derives from a seed and an info text
/// (`DeriveKeyPair`, mode 0).
///
/// # Errors
/// [`KeyError::Secret`] if the derivation fails.
pub fn derive_scalar(
    seed: &[u8],
    info: &[u8],
) -> Result<curve25519_dalek::scalar::Scalar, KeyError> {
    let server = voprf::OprfServer::<Ristretto255>::new_from_seed(seed, info)
        .map_err(|_| KeyError::Secret)?;
    let serialized = server.serialize();
    let mut raw: [u8; 32] = <[u8; 32]>::try_from(&*serialized).map_err(|_| KeyError::Secret)?;
    let out = crate::group::scalar(&raw).ok_or(KeyError::Secret);
    zeroize::Zeroize::zeroize(&mut raw);
    out
}

/// The secret of a key that one service held (`LocalKey`, ADR 0013 a), as
/// the scalar the shares are of: the start of handing it to share holders
/// with the same person keys ([`KeyRecord::whole`]).
///
/// # Errors
/// [`KeyError::Secret`] for a secret shorter than 32 bytes.
pub fn scalar_of_local_secret(secret: &[u8]) -> Result<curve25519_dalek::scalar::Scalar, KeyError> {
    if secret.len() < 32 {
        return Err(KeyError::Secret);
    }
    derive_scalar(secret, capita_person_key::LocalKey::INFO)
}

/// Random 32 bytes from the system (for seeds and ids).
#[must_use]
pub fn random32() -> [u8; 32] {
    let mut out = [0u8; 32];
    OsRng.fill_bytes(&mut out);
    out
}
