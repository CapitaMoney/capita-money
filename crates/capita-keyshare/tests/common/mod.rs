// Capita Money – capita-keyshare tests: a ceremony in memory.
// SPDX-License-Identifier: AGPL-3.0-only

#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use capita_keyshare::dkg::{rebuild_for_tests, Opened};
use capita_keyshare::{
    answer, open, resolve, share_of, Answer, Ask, Complaint, Deal, DkgError, Gate, Holder,
    HolderSecret, Holders, KeyRecord, KeyShare, Resolution, Session,
};
use curve25519_dalek::scalar::Scalar;
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;

pub fn rng(seed: u64) -> ChaCha20Rng {
    ChaCha20Rng::seed_from_u64(seed)
}

/// A share holder of the tests.
pub struct Party {
    pub index: u16,
    pub seed: [u8; 32],
    pub secret: HolderSecret,
}

impl Party {
    pub fn new(index: u16, tag: u8) -> Self {
        let mut seed = [tag; 32];
        seed[0] = u8::try_from(index & 0xff).unwrap();
        seed[1] = u8::try_from(index >> 8).unwrap();
        Self {
            index,
            seed,
            secret: HolderSecret::from_seed(&seed),
        }
    }

    /// The seal secret, recomputed from the seed (the crate keeps it
    /// private; the derivation is public): what a lying holder knows.
    pub fn seal_secret(&self) -> Scalar {
        capita_keyshare::group::hash_scalar("holder-seal", &[&self.seed])
    }

    pub fn public(&self) -> Holder {
        self.secret
            .public(self.index, &format!("http://holder-{}", self.index))
    }
}

pub fn parties(indices: &[u16], tag: u8) -> Vec<Party> {
    indices.iter().map(|&i| Party::new(i, tag)).collect()
}

pub fn session(t: u16, parties: &[Party], from: Option<KeyRecord>, id: u8) -> Session {
    Session {
        id: [id; 32],
        threshold: t,
        holders: parties.iter().map(Party::public).collect(),
        from,
    }
}

/// What a ceremony ends with.
pub struct Outcome {
    pub resolution: Resolution,
    pub shares: BTreeMap<u16, KeyShare>,
    pub record: KeyRecord,
    pub complaints: Vec<Complaint>,
}

/// How dealers misbehave: a function that may change a dealer's deal
/// (re-signing is up to the cheat).
pub type Cheat<'a> = &'a dyn Fn(u16, &mut Deal);

/// Runs deal → complain → blame → shares → confirmations.
/// `dealers`: (dealer party, old share) – for a new key the holders
/// themselves with `None`.
pub fn ceremony(
    s: &Session,
    dealers: &[(&Party, Option<&KeyShare>)],
    holders: &[Party],
    cheat: Cheat<'_>,
    extra_complaints: &[Complaint],
    seed: u64,
) -> Result<Outcome, DkgError> {
    let mut r = rng(seed);
    let mut deals = Vec::new();
    for (party, old) in dealers {
        let old_secret = old.map(|o| share_scalar(o));
        let mut deal = Deal::make(s, &party.secret, party.index, old_secret.as_ref(), &mut r)?;
        cheat(party.index, &mut deal);
        deals.push(deal);
    }
    let mut complaints = Vec::new();
    for h in holders {
        for d in &deals {
            if let Some(Opened::Complain(c)) = open(s, d, &h.secret, h.index, &mut r)? {
                complaints.push(c);
            }
        }
    }
    complaints.extend_from_slice(extra_complaints);
    let resolution = resolve(s, &deals, &complaints)?;
    let mut shares = BTreeMap::new();
    let mut record = resolution.record.clone();
    for h in holders {
        if let Ok(share) = share_of(s, &resolution, &deals, &h.secret, h.index) {
            let sig = record.confirm(&h.secret);
            record.add_confirmation(h.index, sig).unwrap();
            shares.insert(h.index, share);
        }
    }
    record.check()?;
    Ok(Outcome {
        resolution,
        shares,
        record,
        complaints,
    })
}

/// The scalar of a share (through its hexadecimal form: the crate keeps it
/// private).
pub fn share_scalar(share: &KeyShare) -> Scalar {
    let bytes: [u8; 32] = capita_keyshare::wire::unhex_n(&share.to_hex()).unwrap();
    Scalar::from_canonical_bytes(bytes).unwrap()
}

pub fn rebuild(shares: &[&KeyShare]) -> Scalar {
    rebuild_for_tests(shares).unwrap()
}

/// Holders in memory, each with its gate; `bad` holders answer with a
/// wrong share.
pub struct LocalHolders {
    pub shares: BTreeMap<u16, KeyShare>,
    pub record: KeyRecord,
    pub gates: RefCell<BTreeMap<u16, Gate>>,
    pub bad: Vec<u16>,
    pub silent: Vec<u16>,
    pub now: u64,
}

impl LocalHolders {
    pub fn new(shares: BTreeMap<u16, KeyShare>, record: KeyRecord, client: [u8; 32]) -> Self {
        let gates = shares
            .keys()
            .map(|&i| {
                let mut clients = BTreeMap::new();
                clients.insert(client, "test issuer".to_owned());
                (i, Gate::new(clients, 1000, 300))
            })
            .collect();
        Self {
            shares,
            record,
            gates: RefCell::new(gates),
            bad: Vec::new(),
            silent: Vec::new(),
            now: 0,
        }
    }
}

impl Holders for LocalHolders {
    fn ask_all(&self, holders: &[&Holder], ask: &Ask) -> Vec<Result<Answer, String>> {
        let mut r = rng(99);
        holders
            .iter()
            .map(|h| {
                if self.silent.contains(&h.index) {
                    return Err("offline".to_owned());
                }
                let share = self.shares.get(&h.index).ok_or("no share")?;
                let now = if self.now == 0 { ask.time } else { self.now };
                self.gates
                    .borrow_mut()
                    .get_mut(&h.index)
                    .ok_or("no gate")?
                    .admit(ask, &self.record.key_id(), now)
                    .map_err(|e| e.code().to_owned())?;
                let mut a =
                    answer(share, &self.record, ask, &mut r).map_err(|e| e.code().to_owned())?;
                if self.bad.contains(&h.index) {
                    // A cheating holder: the element of another exponent,
                    // with the honest proof.
                    let mut el = capita_keyshare::group::point(&a.evaluated[0].element).unwrap();
                    el += curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT;
                    a.evaluated[0].element = capita_keyshare::group::bytes(&el);
                }
                Ok(a)
            })
            .collect()
    }
}
