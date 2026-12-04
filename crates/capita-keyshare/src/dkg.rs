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

//! Making the key together, and handing it on (ADR 0038).
//!
//! A [`Session`] names the share holders, how many of them it takes (`t`
//! of `n`), and whether the key is new or handed on from an earlier
//! [`KeyRecord`]. Three rounds, posted to a board that everybody reads
//! (any relay: every message is signed, so the board can drop messages but
//! forge none):
//!
//! 1. **Deal.** Each dealer draws a polynomial of degree `t − 1`, posts the
//!    commitments `a_k · G` of its coefficients and, sealed to each holder,
//!    the holder's value of the polynomial, each seal with a proof that the
//!    dealer knows its one-time key (else a complaint could reveal another
//!    dealer's seal). A new key: every holder deals a
//!    random secret and proves it knows it ([`Knowledge`]). A handed-on key:
//!    the old holders deal their old shares; their first commitment must be
//!    their public share of the old record.
//! 2. **Complain.** Each holder opens its sealed values and checks them
//!    against the commitments. A value that does not fit: the holder posts
//!    a complaint that reveals the key of that one seal, with a proof that
//!    it is the key its own secret makes ([`SameLog`]).
//! 3. **Blame** – no messages, everybody computes it ([`resolve`]): with
//!    the revealed key anybody opens the disputed seal. If the value does
//!    not fit, the dealer cheated; if it fits, the complainer lied. Either
//!    way exactly the cheater is named and left out. Malformed deals, a
//!    missing proof, two different signed messages from one sender: the
//!    sender is left out.
//!
//! The deals of the dealers left in make the key: each holder's share is
//! the sum (new key) or the Lagrange-weighted sum (handed on) of its
//! values. Nobody ever holds the key itself. It goes on as long as at least
//! `t` dealers and `t` holders are left; a holder whose own value was bad
//! complains and still gets a correct share, because the cheating dealer is
//! left out for everybody.
//!
//! Each holder then signs the resulting [`KeyRecord`] (confirmation); the
//! record counts with at least `t` confirmations, and only confirmed holders
//! are asked later.
//!
//! Known limit, as with every joint-Feldman key (Gennaro et al., 1999): a
//! cheating dealer who sees the others' deals first can decide whether its
//! own deal counts, and so steer the key a little. It learns nothing about
//! the key; for a pseudorandom function that is harmless.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use curve25519_dalek::ristretto::RistrettoPoint;
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use rand_core::CryptoRngCore;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::group::{
    base, bytes, commitments_at, hash32, lagrange_at, lagrange_at_zero, point, polynomial_at,
    scalar,
};
use crate::holder::{Holder, HolderSecret};
use crate::proof::{Knowledge, SameLog};
use crate::wire;

/// Most share holders of one key.
pub const MAX_HOLDERS: usize = 64;

/// Why a key cannot be made or used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DkgError {
    /// The session or record is not well formed (what).
    Malformed(&'static str),
    /// Fewer than needed dealers are left after the blame step.
    TooFewDealers {
        /// Dealers left.
        left: usize,
        /// Dealers needed.
        needed: usize,
    },
    /// Fewer than `t` holders are left after the blame step.
    TooFewHolders {
        /// Holders left.
        left: usize,
        /// Holders needed.
        needed: usize,
    },
    /// This holder is not part of the session, or was left out.
    NotAHolder,
    /// A share does not fit the record (a bug, or a record of another key).
    WrongShare,
    /// Too few holders confirmed the record.
    Unconfirmed {
        /// Confirmations.
        confirmed: usize,
        /// Needed.
        needed: usize,
    },
}

impl core::fmt::Display for DkgError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Malformed(what) => write!(f, "not well formed: {what}"),
            Self::TooFewDealers { left, needed } => {
                write!(f, "only {left} dealers left, {needed} needed")
            }
            Self::TooFewHolders { left, needed } => {
                write!(f, "only {left} share holders left, {needed} needed")
            }
            Self::NotAHolder => f.write_str("not a share holder of this key"),
            Self::WrongShare => f.write_str("the share does not fit the record"),
            Self::Unconfirmed { confirmed, needed } => {
                write!(f, "{confirmed} confirmations, {needed} needed")
            }
        }
    }
}

impl std::error::Error for DkgError {}

/// One making or handing-on of a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    /// Random, chosen by whoever starts the session.
    #[serde(with = "wire::hex32")]
    pub id: [u8; 32],
    /// Holders needed to use the key (`t`).
    pub threshold: u16,
    /// The holders of the new shares, by rising index.
    pub holders: Vec<Holder>,
    /// The key handed on; `None` for a new key.
    #[serde(default)]
    pub from: Option<KeyRecord>,
}

/// A dealer as the session knows it.
#[derive(Clone, Debug)]
struct Dealer {
    holder: Holder,
    /// Handed on: its public share in the old record.
    old: Option<RistrettoPoint>,
}

impl Session {
    /// Checks the form: `1 ≤ t ≤ n ≤ 64`, indices above zero and rising,
    /// keys valid and distinct; a record handed on must itself be valid.
    ///
    /// # Errors
    /// [`DkgError::Malformed`].
    pub fn check(&self) -> Result<(), DkgError> {
        check_holders(&self.holders, self.threshold)?;
        if let Some(from) = &self.from {
            from.check()?;
        }
        Ok(())
    }

    /// What every signature of the session is bound to.
    #[must_use]
    pub fn context(&self) -> [u8; 32] {
        let t = self.threshold.to_be_bytes();
        let list = holder_bytes(&self.holders, false);
        let from = self
            .from
            .as_ref()
            .map(KeyRecord::digest)
            .unwrap_or([0u8; 32]);
        // The dealers of a handing-on are the confirmed old holders: their
        // indices are part of what is signed.
        let dealers: Vec<u8> = self
            .from
            .as_ref()
            .map(|r| {
                r.active()
                    .iter()
                    .flat_map(|h| h.holder.index.to_be_bytes())
                    .collect()
            })
            .unwrap_or_default();
        let kind: &[u8] = if self.from.is_some() {
            b"handed-on"
        } else {
            b"new"
        };
        hash32("session", &[&self.id, &t, &list, kind, &from, &dealers])
    }

    fn dealers(&self) -> Vec<Dealer> {
        match &self.from {
            None => self
                .holders
                .iter()
                .map(|h| Dealer {
                    holder: h.clone(),
                    old: None,
                })
                .collect(),
            Some(from) => from
                .active()
                .into_iter()
                .filter_map(|h| {
                    Some(Dealer {
                        holder: h.holder.clone(),
                        old: Some(point(&h.public)?),
                    })
                })
                .collect(),
        }
    }

    /// Dealers needed after the blame step: `t` for a new key (so that at
    /// least one honest dealer is in), the old `t` when handing on.
    #[must_use]
    pub fn dealers_needed(&self) -> usize {
        usize::from(
            self.from
                .as_ref()
                .map_or(self.threshold, |from| from.threshold),
        )
    }
}

/// [`KeyRecord::quorum`] for `n` holders and threshold `t`.
#[must_use]
pub fn quorum(n: usize, t: usize) -> usize {
    n.saturating_add(t)
        .saturating_sub(1)
        .checked_div(2)
        .unwrap_or(0)
        .saturating_add(1)
        .max(t)
}

fn check_holders(holders: &[Holder], t: u16) -> Result<(), DkgError> {
    let n = holders.len();
    if t == 0 || usize::from(t) > n || n > MAX_HOLDERS {
        return Err(DkgError::Malformed("need 1 ≤ t ≤ n ≤ 64"));
    }
    let mut last = 0u16;
    let mut keys = BTreeSet::new();
    for h in holders {
        if h.index <= last {
            return Err(DkgError::Malformed("holder indices must rise from 1"));
        }
        last = h.index;
        if !keys.insert(h.sign) || ed25519_dalek::VerifyingKey::from_bytes(&h.sign).is_err() {
            return Err(DkgError::Malformed("holder signing keys"));
        }
        if point(&h.seal).is_none() {
            return Err(DkgError::Malformed("holder sealing keys"));
        }
        if !h.card_ok() {
            return Err(DkgError::Malformed(
                "holder card not signed by the holder's own key",
            ));
        }
    }
    Ok(())
}

fn holder_bytes(holders: &[Holder], with_url: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for h in holders {
        out.extend_from_slice(&h.index.to_be_bytes());
        out.extend_from_slice(&h.sign);
        out.extend_from_slice(&h.seal);
        if with_url {
            out.extend_from_slice(&hash32("url", &[h.url.as_bytes()]));
        }
    }
    out
}

/// A value of the dealer's polynomial, sealed to one holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sealed {
    /// The holder.
    pub to: u16,
    /// `r · G` for the dealer's one-time `r`.
    #[serde(with = "wire::hex32")]
    pub ephemeral: [u8; 32],
    /// The value, masked with a pad from `r · seal`.
    #[serde(with = "wire::hex32")]
    pub value: [u8; 32],
    /// Proof that the dealer knows `r`, bound to the session, the dealer
    /// and the holder. Without it a cheating dealer could post another
    /// dealer's ephemeral key (or a multiple of it) to a holder: the honest
    /// complaint would then reveal the secret of the other dealer's seal.
    #[serde(with = "wire::hex64")]
    pub knowledge: [u8; 64],
}

fn seal_context<'a>(context: &'a [u8; 32], dealer: &'a [u8; 2], to: &'a [u8; 2]) -> [&'a [u8]; 4] {
    [context, b"seal", dealer, to]
}

/// Round 1: one dealer's commitments and sealed values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deal {
    /// The dealer's index (new key: holder index; handed on: old index).
    pub dealer: u16,
    /// `a_k · G` for the `t` coefficients, lowest first.
    #[serde(with = "wire::hex32_list")]
    pub commitments: Vec<[u8; 32]>,
    /// New key: proof that the dealer knows `a_0`.
    #[serde(with = "wire::hex64_opt", default)]
    pub knowledge: Option<[u8; 64]>,
    /// One sealed value per holder, in the session's order.
    pub sealed: Vec<Sealed>,
    /// The dealer's signature.
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

impl Deal {
    /// What the dealer signs: the deal bound to the session's context.
    #[must_use]
    pub fn digest(&self, context: &[u8; 32]) -> [u8; 32] {
        let commitments: Vec<u8> = self.commitments.iter().flatten().copied().collect();
        let mut sealed = Vec::new();
        for s in &self.sealed {
            sealed.extend_from_slice(&s.to.to_be_bytes());
            sealed.extend_from_slice(&s.ephemeral);
            sealed.extend_from_slice(&s.value);
            sealed.extend_from_slice(&s.knowledge);
        }
        let knowledge: &[u8] = self.knowledge.as_ref().map_or(&[], |k| k.as_slice());
        hash32(
            "deal",
            &[
                context,
                &self.dealer.to_be_bytes(),
                &commitments,
                knowledge,
                &sealed,
            ],
        )
    }

    /// Makes this dealer's deal. `old`: when handing on, the dealer's
    /// share of the old key; `None` for a new key.
    ///
    /// # Errors
    /// If the session is malformed or `dealer` is not one of its dealers.
    pub fn make(
        session: &Session,
        me: &HolderSecret,
        dealer: u16,
        old: Option<&Scalar>,
        rng: &mut impl CryptoRngCore,
    ) -> Result<Self, DkgError> {
        session.check()?;
        let context = session.context();
        let info = session
            .dealers()
            .into_iter()
            .find(|d| d.holder.index == dealer && d.holder.is_me(me))
            .ok_or(DkgError::NotAHolder)?;
        let mut first = match (&info.old, old) {
            (None, None) => nonzero(rng),
            (Some(public), Some(share)) if base(share) == *public => *share,
            _ => return Err(DkgError::WrongShare),
        };
        let mut coefficients = Vec::with_capacity(usize::from(session.threshold));
        coefficients.push(first);
        for _ in 1..session.threshold {
            coefficients.push(nonzero(rng));
        }
        let commitments: Vec<[u8; 32]> = coefficients.iter().map(|a| bytes(&base(a))).collect();
        let knowledge = if info.old.is_none() {
            Some(
                Knowledge::prove(&[&context, b"deal", &dealer.to_be_bytes()], &first, rng)
                    .to_bytes(),
            )
        } else {
            None
        };
        let mut sealed = Vec::with_capacity(session.holders.len());
        for h in &session.holders {
            let to_point = point(&h.seal).ok_or(DkgError::Malformed("holder sealing keys"))?;
            let mut value = polynomial_at(&coefficients, h.index);
            let mut r = nonzero(rng);
            let ephemeral = base(&r);
            let mut shared = to_point * r;
            let pad = pad(&context, dealer, h.index, &ephemeral, &shared);
            shared.zeroize();
            let (d, to) = (dealer.to_be_bytes(), h.index.to_be_bytes());
            let knowledge = Knowledge::prove(&seal_context(&context, &d, &to), &r, rng).to_bytes();
            let mut masked = value.to_bytes();
            for (m, p) in masked.iter_mut().zip(pad.iter()) {
                *m ^= p;
            }
            sealed.push(Sealed {
                to: h.index,
                ephemeral: bytes(&ephemeral),
                value: masked,
                knowledge,
            });
            value.zeroize();
            r.zeroize();
        }
        coefficients.zeroize();
        first.zeroize();
        let mut deal = Self {
            dealer,
            commitments,
            knowledge,
            sealed,
            signature: [0u8; 64],
        };
        deal.signature = me.sign(&deal.digest(&context));
        Ok(deal)
    }
}

impl Deal {
    /// The deal of an old holder handing its share of `session.from` on
    /// (its dealer number is the share's index).
    ///
    /// # Errors
    /// As [`Deal::make`]: also if the share is not this holder's share of
    /// the key handed on.
    pub fn hand_on(
        session: &Session,
        me: &HolderSecret,
        share: &KeyShare,
        rng: &mut impl CryptoRngCore,
    ) -> Result<Self, DkgError> {
        let from = session.from.as_ref().ok_or(DkgError::WrongShare)?;
        if !share.fits(from) {
            return Err(DkgError::WrongShare);
        }
        Self::make(session, me, share.index, Some(&share.secret), rng)
    }
}

fn nonzero(rng: &mut impl CryptoRngCore) -> Scalar {
    loop {
        let mut wide = [0u8; 64];
        rng.fill_bytes(&mut wide);
        let s = Scalar::from_bytes_mod_order_wide(&wide);
        wide.zeroize();
        if s != Scalar::ZERO {
            return s;
        }
    }
}

fn pad(
    context: &[u8; 32],
    dealer: u16,
    to: u16,
    ephemeral: &RistrettoPoint,
    shared: &RistrettoPoint,
) -> [u8; 32] {
    hash32(
        "pad",
        &[
            context,
            &dealer.to_be_bytes(),
            &to.to_be_bytes(),
            &bytes(ephemeral),
            &bytes(shared),
        ],
    )
}

fn unseal(
    context: &[u8; 32],
    dealer: u16,
    to: u16,
    ephemeral: &RistrettoPoint,
    shared: &RistrettoPoint,
    value: &[u8; 32],
) -> Option<Scalar> {
    let pad = pad(context, dealer, to, ephemeral, shared);
    let mut plain = *value;
    for (m, p) in plain.iter_mut().zip(pad.iter()) {
        *m ^= p;
    }
    let out = scalar(&plain);
    plain.zeroize();
    out
}

/// Round 2: a holder's complaint about the value a dealer sealed to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Complaint {
    /// The complaining holder.
    pub from: u16,
    /// The dealer.
    pub against: u16,
    /// The key of the seal: `seal secret · ephemeral`.
    #[serde(with = "wire::hex32")]
    pub key: [u8; 32],
    /// Proof that it is the key the holder's own secret makes.
    #[serde(with = "wire::hex64")]
    pub proof: [u8; 64],
    /// The holder's signature.
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

impl Complaint {
    /// What the complaining holder signs.
    #[must_use]
    pub fn digest(&self, context: &[u8; 32]) -> [u8; 32] {
        hash32(
            "complaint",
            &[
                context,
                &self.from.to_be_bytes(),
                &self.against.to_be_bytes(),
                &self.key,
                &self.proof,
            ],
        )
    }
}

fn complaint_context<'a>(
    context: &'a [u8; 32],
    from: &'a [u8; 2],
    against: &'a [u8; 2],
) -> [&'a [u8]; 4] {
    [context, b"complaint", from, against]
}

/// A deal that passed the public checks.
#[derive(Clone, Debug)]
struct Checked {
    commitments: Vec<RistrettoPoint>,
    /// Per holder index: ephemeral point and masked value.
    sealed: BTreeMap<u16, (RistrettoPoint, [u8; 32])>,
}

/// Who is blamed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Party {
    /// A dealer, by its index in the dealing.
    Dealer(u16),
    /// A holder, by its index in the session.
    Holder(u16),
}

/// What a blamed party did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// Two different signed messages for one place.
    TwoMessages,
    /// A deal not in the form the session asks (which part).
    Malformed(String),
    /// New key: no valid proof of knowledge of the dealt secret.
    NoKnowledge,
    /// Handed on: the first commitment is not the dealer's old public share.
    WrongConstant,
    /// The value sealed to this holder does not fit the commitments.
    BadValue {
        /// The holder it was sealed to.
        to: u16,
    },
    /// Complained about a value that fits.
    FalseComplaint {
        /// The dealer complained about.
        against: u16,
    },
    /// A complaint whose key or proof is wrong.
    BadComplaint {
        /// The dealer complained about.
        against: u16,
    },
}

/// One blame: a party and what it did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blame {
    /// Who.
    pub party: Party,
    /// What.
    pub why: Why,
}

/// The outcome of the blame step: who is left, who is blamed, and the
/// record of the key (not yet confirmed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// The session's context.
    pub context: [u8; 32],
    /// Dealers whose deals make the key.
    pub dealers: Vec<u16>,
    /// Everybody blamed, in the order found.
    pub blamed: Vec<Blame>,
    /// The key and the holders left, with their public shares.
    pub record: KeyRecord,
}

fn check_deal(
    session: &Session,
    dealer: &Dealer,
    deal: &Deal,
    context: &[u8; 32],
) -> Result<Checked, Why> {
    let t = usize::from(session.threshold);
    if deal.commitments.len() != t {
        return Err(Why::Malformed("number of commitments".into()));
    }
    let commitments = deal
        .commitments
        .iter()
        .map(point)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Why::Malformed("commitment not a point".into()))?;
    let first = commitments
        .first()
        .ok_or_else(|| Why::Malformed("no commitment".into()))?;
    match (&dealer.old, &deal.knowledge) {
        (None, Some(k)) => {
            let ok = Knowledge::from_bytes(k)
                .is_some_and(|k| k.verify(&[context, b"deal", &deal.dealer.to_be_bytes()], first));
            if !ok {
                return Err(Why::NoKnowledge);
            }
        }
        (None, None) => return Err(Why::NoKnowledge),
        (Some(_), Some(_)) => {
            return Err(Why::Malformed("proof of knowledge when handing on".into()))
        }
        (Some(old), None) => {
            if old != first {
                return Err(Why::WrongConstant);
            }
        }
    }
    if deal.sealed.len() != session.holders.len() {
        return Err(Why::Malformed("number of sealed values".into()));
    }
    let mut sealed = BTreeMap::new();
    for (s, h) in deal.sealed.iter().zip(&session.holders) {
        if s.to != h.index {
            return Err(Why::Malformed("sealed values out of order".into()));
        }
        let e =
            point(&s.ephemeral).ok_or_else(|| Why::Malformed("ephemeral not a point".into()))?;
        let (d, to) = (deal.dealer.to_be_bytes(), s.to.to_be_bytes());
        let known = Knowledge::from_bytes(&s.knowledge)
            .is_some_and(|k| k.verify(&seal_context(context, &d, &to), &e));
        if !known {
            return Err(Why::Malformed(
                "ephemeral key without proof of knowledge".into(),
            ));
        }
        sealed.insert(s.to, (e, s.value));
    }
    Ok(Checked {
        commitments,
        sealed,
    })
}

/// What a holder finds in a deal sealed to it: its value, or the complaint
/// it must post.
#[derive(Debug)]
pub enum Opened {
    /// The value fits the commitments.
    Value(Value),
    /// It does not; post this.
    Complain(Complaint),
}

/// A value of a dealer's polynomial; wiped when dropped.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct Value(Scalar);

impl core::fmt::Debug for Value {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Value(…)")
    }
}

/// Round 2 for holder `me_index`: opens what `deal` sealed to it. A deal
/// that fails the public checks needs no complaint (everybody leaves it
/// out); it answers `None`.
///
/// # Errors
/// If the session is malformed or `me_index` is not a holder with this key.
pub fn open(
    session: &Session,
    deal: &Deal,
    me: &HolderSecret,
    me_index: u16,
    rng: &mut impl CryptoRngCore,
) -> Result<Option<Opened>, DkgError> {
    session.check()?;
    let context = session.context();
    let holder = session
        .holders
        .iter()
        .find(|h| h.index == me_index && h.is_me(me))
        .ok_or(DkgError::NotAHolder)?;
    let Some(dealer) = session
        .dealers()
        .into_iter()
        .find(|d| d.holder.index == deal.dealer)
    else {
        return Ok(None);
    };
    if !dealer
        .holder
        .signed(&deal.digest(&context), &deal.signature)
    {
        return Ok(None);
    }
    let Ok(checked) = check_deal(session, &dealer, deal, &context) else {
        return Ok(None);
    };
    let Some((ephemeral, masked)) = checked.sealed.get(&me_index) else {
        return Ok(None);
    };
    let shared = ephemeral * me.seal_secret();
    let fits = unseal(&context, deal.dealer, me_index, ephemeral, &shared, masked)
        .filter(|v| base(v) == commitments_at(&checked.commitments, me_index));
    if let Some(v) = fits {
        return Ok(Some(Opened::Value(Value(v))));
    }
    let seal_point = point(&holder.seal).ok_or(DkgError::Malformed("holder sealing keys"))?;
    let (from, against) = (me_index.to_be_bytes(), deal.dealer.to_be_bytes());
    let proof = SameLog::prove(
        &complaint_context(&context, &from, &against),
        me.seal_secret(),
        ephemeral,
        rng,
    );
    if !proof.verify(
        &complaint_context(&context, &from, &against),
        &seal_point,
        ephemeral,
        &shared,
    ) {
        return Err(DkgError::NotAHolder);
    }
    let mut complaint = Complaint {
        from: me_index,
        against: deal.dealer,
        key: bytes(&shared),
        proof: proof.to_bytes(),
        signature: [0u8; 64],
    };
    complaint.signature = me.sign(&complaint.digest(&context));
    Ok(Some(Opened::Complain(complaint)))
}

/// Round 3, the blame step: computed alike by everybody from the posted
/// deals and complaints (messages with a wrong signature are not counted:
/// nobody can be blamed for them).
///
/// # Errors
/// A malformed session, or fewer dealers or holders left than needed.
pub fn resolve(
    session: &Session,
    deals: &[Deal],
    complaints: &[Complaint],
) -> Result<Resolution, DkgError> {
    session.check()?;
    let context = session.context();
    let dealers = session.dealers();
    let mut blamed: Vec<Blame> = Vec::new();
    // Parties are left out by signing key: a dealer who cheated is not
    // kept as a holder either, and the other way round.
    let mut out_keys: BTreeSet<[u8; 32]> = BTreeSet::new();
    let mut blame = |blamed: &mut Vec<Blame>, key: [u8; 32], party: Party, why: Why| {
        if !blamed.iter().any(|b| b.party == party) {
            blamed.push(Blame { party, why });
        }
        out_keys.insert(key);
    };

    // Authentic deals, one per dealer.
    let mut chosen: BTreeMap<u16, &Deal> = BTreeMap::new();
    let mut twice: BTreeSet<u16> = BTreeSet::new();
    for deal in deals {
        let Some(dealer) = dealers.iter().find(|d| d.holder.index == deal.dealer) else {
            continue;
        };
        if !dealer
            .holder
            .signed(&deal.digest(&context), &deal.signature)
        {
            continue;
        }
        match chosen.get(&deal.dealer) {
            None => {
                chosen.insert(deal.dealer, deal);
            }
            Some(earlier) if *earlier == deal => {}
            Some(_) => {
                twice.insert(deal.dealer);
            }
        }
    }
    let mut checked: BTreeMap<u16, Checked> = BTreeMap::new();
    for dealer in &dealers {
        let index = dealer.holder.index;
        if twice.contains(&index) {
            blame(
                &mut blamed,
                dealer.holder.sign,
                Party::Dealer(index),
                Why::TwoMessages,
            );
            continue;
        }
        let Some(deal) = chosen.get(&index) else {
            continue;
        };
        match check_deal(session, dealer, deal, &context) {
            Ok(c) => {
                checked.insert(index, c);
            }
            Err(why) => blame(&mut blamed, dealer.holder.sign, Party::Dealer(index), why),
        }
    }

    // Authentic complaints, one per holder and dealer.
    let mut heard: BTreeMap<(u16, u16), &Complaint> = BTreeMap::new();
    let mut twice_c: BTreeSet<u16> = BTreeSet::new();
    for c in complaints {
        let Some(holder) = session.holders.iter().find(|h| h.index == c.from) else {
            continue;
        };
        if !holder.signed(&c.digest(&context), &c.signature) {
            continue;
        }
        match heard.get(&(c.from, c.against)) {
            None => {
                heard.insert((c.from, c.against), c);
            }
            Some(earlier) if *earlier == c => {}
            Some(_) => {
                twice_c.insert(c.from);
            }
        }
    }
    for h in &session.holders {
        if twice_c.contains(&h.index) {
            blame(
                &mut blamed,
                h.sign,
                Party::Holder(h.index),
                Why::TwoMessages,
            );
        }
    }
    for (&(from, against), c) in &heard {
        if twice_c.contains(&from) {
            continue;
        }
        let (Some(holder), Some(dealer), Some(deal)) = (
            session.holders.iter().find(|h| h.index == from),
            dealers.iter().find(|d| d.holder.index == against),
            checked.get(&against),
        ) else {
            // About a deal that is out anyway: nothing to decide.
            continue;
        };
        let Some((ephemeral, masked)) = deal.sealed.get(&from) else {
            continue;
        };
        let (fb, ab) = (from.to_be_bytes(), against.to_be_bytes());
        let proven = match (
            point(&c.key),
            point(&holder.seal),
            SameLog::from_bytes(&c.proof),
        ) {
            (Some(shared), Some(seal), Some(proof))
                if proof.verify(
                    &complaint_context(&context, &fb, &ab),
                    &seal,
                    ephemeral,
                    &shared,
                ) =>
            {
                Some(shared)
            }
            _ => None,
        };
        let Some(shared) = proven else {
            blame(
                &mut blamed,
                holder.sign,
                Party::Holder(from),
                Why::BadComplaint { against },
            );
            continue;
        };
        let fits = unseal(&context, against, from, ephemeral, &shared, masked)
            .is_some_and(|v| base(&v) == commitments_at(&deal.commitments, from));
        if fits {
            blame(
                &mut blamed,
                holder.sign,
                Party::Holder(from),
                Why::FalseComplaint { against },
            );
        } else {
            blame(
                &mut blamed,
                dealer.holder.sign,
                Party::Dealer(against),
                Why::BadValue { to: from },
            );
        }
    }

    // Who is left.
    let qualified: Vec<u16> = dealers
        .iter()
        .filter(|d| checked.contains_key(&d.holder.index) && !out_keys.contains(&d.holder.sign))
        .map(|d| d.holder.index)
        .collect();
    let needed = session.dealers_needed();
    if qualified.len() < needed {
        return Err(DkgError::TooFewDealers {
            left: qualified.len(),
            needed,
        });
    }
    let holders: Vec<&Holder> = session
        .holders
        .iter()
        .filter(|h| !out_keys.contains(&h.sign))
        .collect();
    let t = usize::from(session.threshold);
    if holders.len() < t {
        return Err(DkgError::TooFewHolders {
            left: holders.len(),
            needed: t,
        });
    }

    // The key and the public shares.
    let weights: Vec<(u16, Scalar)> = qualified
        .iter()
        .map(|&i| {
            let w = if session.from.is_some() {
                lagrange_at_zero(&qualified, i).unwrap_or(Scalar::ZERO)
            } else {
                Scalar::ONE
            };
            (i, w)
        })
        .collect();
    let mut key = RistrettoPoint::identity();
    for (i, w) in &weights {
        if let Some(first) = checked.get(i).and_then(|c| c.commitments.first()) {
            key += first * w;
        }
    }
    if let Some(from) = &session.from {
        if Some(key) != point(&from.key) {
            return Err(DkgError::Malformed(
                "handed-on key differs from the old key",
            ));
        }
    }
    let mut entries = Vec::with_capacity(holders.len());
    for h in holders {
        let mut public = RistrettoPoint::identity();
        for (i, w) in &weights {
            if let Some(c) = checked.get(i) {
                public += commitments_at(&c.commitments, h.index) * w;
            }
        }
        entries.push(HolderKey {
            holder: h.clone(),
            public: bytes(&public),
            confirmation: None,
        });
    }
    Ok(Resolution {
        context,
        dealers: qualified,
        blamed,
        record: KeyRecord {
            context,
            threshold: session.threshold,
            key: bytes(&key),
            holders: entries,
        },
    })
}

/// A holder's share of the key; wiped when dropped. Stored by its holder
/// only (`to_hex`, `from_hex`).
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct KeyShare {
    /// The holder's index.
    #[zeroize(skip)]
    pub index: u16,
    secret: Scalar,
}

impl KeyShare {
    /// The share as hexadecimal text (for the holder's secret file).
    #[must_use]
    pub fn to_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(wire::hex(self.secret.as_bytes()))
    }

    /// From the holder's secret file; `None` unless 32 bytes of a canonical
    /// scalar.
    #[must_use]
    pub fn from_hex(index: u16, text: &str) -> Option<Self> {
        let mut raw = wire::unhex_n::<32>(text.trim())?;
        let secret = scalar(&raw);
        raw.zeroize();
        Some(Self {
            index,
            secret: secret?,
        })
    }

    pub(crate) const fn secret(&self) -> &Scalar {
        &self.secret
    }

    /// Whether this share is the one `record` lists for its holder.
    #[must_use]
    pub fn fits(&self, record: &KeyRecord) -> bool {
        record
            .holders
            .iter()
            .find(|h| h.holder.index == self.index)
            .and_then(|h| point(&h.public))
            == Some(base(&self.secret))
    }
}

impl core::fmt::Debug for KeyShare {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "KeyShare({}, …)", self.index)
    }
}

/// The share of holder `me_index`, from the deals of the dealers left in;
/// checked against the record.
///
/// # Errors
/// [`DkgError::NotAHolder`] if this holder was left out; [`DkgError::WrongShare`]
/// if a value cannot be opened or the sum does not fit (a bug).
pub fn share_of(
    session: &Session,
    resolution: &Resolution,
    deals: &[Deal],
    me: &HolderSecret,
    me_index: u16,
) -> Result<KeyShare, DkgError> {
    session.check()?;
    let context = session.context();
    if resolution.context != context
        || !resolution
            .record
            .holders
            .iter()
            .any(|h| h.holder.index == me_index && h.holder.is_me(me))
    {
        return Err(DkgError::NotAHolder);
    }
    let dealers = session.dealers();
    let mut sum = Scalar::ZERO;
    for &i in &resolution.dealers {
        let dealer = dealers
            .iter()
            .find(|d| d.holder.index == i)
            .ok_or(DkgError::WrongShare)?;
        let deal = deals
            .iter()
            .find(|d| d.dealer == i && dealer.holder.signed(&d.digest(&context), &d.signature))
            .ok_or(DkgError::WrongShare)?;
        let checked =
            check_deal(session, dealer, deal, &context).map_err(|_| DkgError::WrongShare)?;
        let (ephemeral, masked) = checked.sealed.get(&me_index).ok_or(DkgError::WrongShare)?;
        let mut shared = ephemeral * me.seal_secret();
        let opened = unseal(&context, i, me_index, ephemeral, &shared, masked);
        shared.zeroize();
        let mut value = opened
            .filter(|v| base(v) == commitments_at(&checked.commitments, me_index))
            .ok_or(DkgError::WrongShare)?;
        let weight = if session.from.is_some() {
            lagrange_at_zero(&resolution.dealers, i).ok_or(DkgError::WrongShare)?
        } else {
            Scalar::ONE
        };
        sum += value * weight;
        value.zeroize();
    }
    let share = KeyShare {
        index: me_index,
        secret: sum,
    };
    sum.zeroize();
    if share.fits(&resolution.record) {
        Ok(share)
    } else {
        Err(DkgError::WrongShare)
    }
}

/// A holder of a key as the record lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HolderKey {
    /// Who.
    pub holder: Holder,
    /// Its public share `x_j · G`.
    #[serde(with = "wire::hex32")]
    pub public: [u8; 32],
    /// Its signature over the record's digest; holders without one are not
    /// asked.
    #[serde(with = "wire::hex64_opt", default)]
    pub confirmation: Option<[u8; 64]>,
}

/// The public record of a shared key: what clients load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRecord {
    /// The session that made it.
    #[serde(with = "wire::hex32")]
    pub context: [u8; 32],
    /// Holders needed.
    pub threshold: u16,
    /// The key `k · G`.
    #[serde(with = "wire::hex32")]
    pub key: [u8; 32],
    /// The holders.
    pub holders: Vec<HolderKey>,
}

impl KeyRecord {
    /// What confirmations sign: everything but the confirmations and the
    /// addresses (an address may change, the key does not).
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut list = Vec::new();
        for h in &self.holders {
            list.extend_from_slice(&h.holder.index.to_be_bytes());
            list.extend_from_slice(&h.holder.sign);
            list.extend_from_slice(&h.holder.seal);
            list.extend_from_slice(&h.public);
        }
        hash32(
            "record",
            &[
                &self.context,
                &self.threshold.to_be_bytes(),
                &self.key,
                &list,
            ],
        )
    }

    /// A short name of the key: the first 16 bytes of the digest of its
    /// point and threshold, the same for every record of one key.
    #[must_use]
    pub fn key_id(&self) -> [u8; 16] {
        let full = hash32("key-id", &[&self.key]);
        let mut id = [0u8; 16];
        for (to, from) in id.iter_mut().zip(full.iter()) {
            *to = *from;
        }
        id
    }

    /// This holder's confirmation of the record.
    #[must_use]
    pub fn confirm(&self, me: &HolderSecret) -> [u8; 64] {
        me.sign(&hash32("confirm", &[&self.digest()]))
    }

    /// Puts a holder's confirmation in, if it is valid.
    ///
    /// # Errors
    /// [`DkgError::NotAHolder`] for an unknown holder or a wrong signature.
    pub fn add_confirmation(&mut self, index: u16, signature: [u8; 64]) -> Result<(), DkgError> {
        let message = hash32("confirm", &[&self.digest()]);
        let entry = self
            .holders
            .iter_mut()
            .find(|h| h.holder.index == index)
            .ok_or(DkgError::NotAHolder)?;
        if entry.holder.signed(&message, &signature) {
            entry.confirmation = Some(signature);
            Ok(())
        } else {
            Err(DkgError::NotAHolder)
        }
    }

    /// The holders that confirmed, by rising index.
    #[must_use]
    pub fn active(&self) -> Vec<&HolderKey> {
        let message = hash32("confirm", &[&self.digest()]);
        self.holders
            .iter()
            .filter(|h| {
                h.confirmation
                    .is_some_and(|s| h.holder.signed(&message, &s))
            })
            .collect()
    }

    /// Checks the record: well formed, a quorum of confirmations ([`KeyRecord::quorum`]), and the
    /// public shares of all holders lie on one polynomial of degree `t − 1`
    /// whose value at zero is the key.
    ///
    /// # Errors
    /// What is wrong.
    pub fn check(&self) -> Result<(), DkgError> {
        let holders: Vec<Holder> = self.holders.iter().map(|h| h.holder.clone()).collect();
        check_holders(&holders, self.threshold)?;
        let key = point(&self.key).ok_or(DkgError::Malformed("key not a point"))?;
        let mut publics = Vec::with_capacity(self.holders.len());
        for h in &self.holders {
            publics.push((
                h.holder.index,
                point(&h.public).ok_or(DkgError::Malformed("public share not a point"))?,
            ));
        }
        let t = usize::from(self.threshold);
        let base_set: Vec<u16> = publics.iter().take(t).map(|(i, _)| *i).collect();
        let at = |x: u16| -> Option<RistrettoPoint> {
            let mut acc = RistrettoPoint::identity();
            for (i, p) in publics.iter().take(t) {
                acc += p * lagrange_at(&base_set, *i, x)?;
            }
            Some(acc)
        };
        if at(0) != Some(key) {
            return Err(DkgError::Malformed("public shares do not give the key"));
        }
        for (i, p) in publics.iter().skip(t) {
            if at(*i) != Some(*p) {
                return Err(DkgError::Malformed("public shares not on one polynomial"));
            }
        }
        let confirmed = self.active().len();
        let needed = self.quorum();
        if confirmed < needed {
            return Err(DkgError::Unconfirmed { confirmed, needed });
        }
        Ok(())
    }

    /// Confirmations a record needs to stand: more than `(n + t − 1) / 2`,
    /// and at least `t`. Two records of one ceremony then share more than
    /// `t − 1` confirming holders – and an honest holder confirms only one
    /// – so while fewer than `t` holders cheat, at most one record can
    /// stand, whatever a cheating board shows each holder (3 of 5: 4).
    #[must_use]
    pub fn quorum(&self) -> usize {
        quorum(self.holders.len(), usize::from(self.threshold))
    }

    /// A record of one holder that holds the whole secret: the start of a
    /// handing-on from a key that one service held (ADR 0013 a, `LocalKey`)
    /// to share holders, with the same person keys. `holder` signs it.
    #[must_use]
    pub fn whole(secret: &Scalar, holder: &HolderSecret, url: &str) -> (Self, KeyShare) {
        let key = bytes(&base(secret));
        let mut record = Self {
            context: hash32("whole", &[&key]),
            threshold: 1,
            key,
            holders: alloc::vec![HolderKey {
                holder: holder.public(1, url),
                public: key,
                confirmation: None,
            }],
        };
        let signature = record.confirm(holder);
        if let Some(h) = record.holders.first_mut() {
            h.confirmation = Some(signature);
        }
        (
            record,
            KeyShare {
                index: 1,
                secret: *secret,
            },
        )
    }
}

/// The key itself from `t` shares: for tests and for a test of a ceremony,
/// never in a service.
#[doc(hidden)]
#[must_use]
pub fn rebuild_for_tests(shares: &[&KeyShare]) -> Option<Scalar> {
    let set: Vec<u16> = shares.iter().map(|s| s.index).collect();
    let mut sum = Scalar::ZERO;
    for s in shares {
        sum += s.secret * lagrange_at_zero(&set, s.index)?;
    }
    Some(sum)
}
