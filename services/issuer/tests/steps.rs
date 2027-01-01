// Capita Money – capita-issuer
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

//! The interface for verification steps besides the document (ADR 0120),
//! with a bank and a letter service that exist only here.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;

use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use capita_core::attributes::VerificationLevel;
use capita_core::issuance::years::{step_stated, StepKind, StepRule, YearsParams};
use capita_core::types::Timestamp;
use capita_credential::check::{check_claim, Crypto};
use capita_credential::types::{
    Audience, Issuer, IssuerId, IssuerStatus, PublicKey, Realm, Signature,
};
use capita_issuer::issue::{Payment, Rules, Service, Settings};
use capita_issuer::steps::{Proven, Started, StepCheck, StepClaim, StepRefusal};
use capita_issuer::store::MemoryStore;
use capita_person_key::canonical::Basis;
use capita_person_key::LocalKey;

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;
const AUDIENCE: Audience = Audience([7; 32]);

struct Host;

impl Crypto for Host {
    fn verify(key: &PublicKey, message: &[u8], signature: &Signature) -> bool {
        let (PublicKey::Ed25519(key), Signature::Ed25519(signature)) = (key, signature) else {
            return false;
        };
        let signature = ed25519_dalek::Signature::from_bytes(signature);
        ed25519_dalek::VerifyingKey::from_bytes(key)
            .is_ok_and(|key| key.verify_strict(message, &signature).is_ok())
    }

    fn hash(data: &[u8]) -> [u8; 32] {
        Blake2b::<U32>::digest(data).into()
    }
}

/// A bank to which one cent was sent, by reference text.
#[derive(Default)]
struct PlayedBank {
    open: BTreeMap<u64, [u8; 32]>,
    /// From which bank account the cent of a session came.
    arrived: BTreeMap<u64, String>,
}

impl StepCheck for PlayedBank {
    fn kind(&self) -> StepKind {
        StepKind::BankCent
    }

    fn start(&mut self, account: &[u8; 32], _to: &str, _now: u64) -> Result<Started, StepRefusal> {
        let session = self.open.len() as u64;
        self.open.insert(session, *account);
        Ok(Started {
            session,
            hint: format!("REF {session}"),
        })
    }

    fn finish(
        &mut self,
        session: u64,
        account: &[u8; 32],
        _code: &str,
        _now: u64,
    ) -> Result<Proven, StepRefusal> {
        if self.open.get(&session) != Some(account) {
            return Err(StepRefusal::Unknown);
        }
        let iban = self.arrived.remove(&session).ok_or(StepRefusal::Waiting)?;
        self.open.remove(&session);
        Proven::new(&iban).ok_or(StepRefusal::Unreadable)
    }
}

/// A letter with a code.
#[derive(Default)]
struct PlayedPost(BTreeMap<u64, ([u8; 32], String)>);

impl StepCheck for PlayedPost {
    fn kind(&self) -> StepKind {
        StepKind::AddressLetter
    }

    fn start(&mut self, account: &[u8; 32], to: &str, _now: u64) -> Result<Started, StepRefusal> {
        Proven::new(to).ok_or(StepRefusal::Unreadable)?;
        let session = self.0.len() as u64;
        self.0.insert(session, (*account, to.to_owned()));
        Ok(Started {
            session,
            hint: String::new(),
        })
    }

    fn finish(
        &mut self,
        session: u64,
        account: &[u8; 32],
        code: &str,
        _now: u64,
    ) -> Result<Proven, StepRefusal> {
        let (of, to) = self.0.get(&session).ok_or(StepRefusal::Unknown)?;
        if of != account {
            return Err(StepRefusal::Unknown);
        }
        if code != "1234" {
            return Err(StepRefusal::WrongCode);
        }
        Proven::new(to).ok_or(StepRefusal::Unreadable)
    }
}

fn service() -> Service<LocalKey, MemoryStore> {
    let settings = Settings {
        audience: AUDIENCE,
        issuer: IssuerId(0),
        rules: Rules {
            basis: Basis::NameBirthdate,
            minimum_age: 0,
            validity: 365 * DAY,
            claim_min: 0,
            renew_window: 0,
            sessions_per_day: 0,
            level: 1,
            face_dedup: false,
            child_level: 1,
            own_check_from_age: 14,
            parent_check_until_age: 18,
            vouching: false,
        },
        payment: Payment::Off,
        allow_name_change: true,
    };
    let key = LocalKey::from_secret(&[1; 32]).unwrap();
    Service::new(settings, key, vec![], &[2; 32], MemoryStore::default())
}

fn rules(on: bool) -> YearsParams {
    let step = |kind| StepRule {
        kind,
        years: 1,
        open: kind != StepKind::Selfie,
    };
    YearsParams {
        on,
        steps: StepKind::ALL.map(step).to_vec(),
        ..YearsParams::off()
    }
}

/// What the chain makes of the claim: the step, and whose it is.
fn on_chain(made: &StepClaim) -> (StepKind, [u8; 32]) {
    let key = ed25519_dalek::SigningKey::from_bytes(&[2; 32]);
    let issuer = Issuer {
        did: String::new().into(),
        keys: vec![PublicKey::Ed25519(key.verifying_key().to_bytes())],
        realm: Realm(0),
        max_level: VerificationLevel(1),
        residence: false,
        attributes: StepKind::ALL.map(StepKind::attribute).to_vec(),
        max_validity: None,
        status: IssuerStatus::Active,
    };
    let stated = check_claim::<Host>(
        &made.claim,
        &Signature::Ed25519(made.signature),
        IssuerId(0),
        &issuer,
        &AUDIENCE,
        Timestamp::from_secs(NOW),
    )
    .unwrap();
    assert_eq!((stated.born, stated.residence), (None, None));
    let step = step_stated(&stated.attributes).unwrap().unwrap();
    (step, stated.person.0)
}

#[test]
fn a_cent_and_a_letter_end_in_a_claim_the_chain_takes() {
    let (service, me) = (service(), [3; 32]);
    let mut bank = PlayedBank::default();
    let begun = bank.start(&me, "", NOW).unwrap();
    let look = |bank: &mut PlayedBank, who| bank.finish(begun.session, who, "", NOW);
    assert_eq!(look(&mut bank, &me), Err(StepRefusal::Waiting));
    bank.arrived
        .insert(begun.session, "de89 3704 0044 0532 0130 00".into());
    assert_eq!(look(&mut bank, &[4; 32]), Err(StepRefusal::Unknown));
    let proven = look(&mut bank, &me).unwrap();
    assert_eq!(look(&mut bank, &me), Err(StepRefusal::Unknown), "once");
    let made = service
        .step(&rules(true), bank.kind(), me, &proven, NOW)
        .unwrap();
    let (step, cent) = on_chain(&made);
    assert_eq!(step, StepKind::BankCent);

    // The same bank account, written another way, for another person: the
    // chain sees the same reference and refuses it.
    let again = Proven::new("DE89370400440532013000").unwrap();
    let second = service.step(&rules(true), StepKind::BankCent, [5; 32], &again, NOW);
    assert_eq!(on_chain(&second.unwrap()).1, cent);

    let mut post = PlayedPost::default();
    assert_eq!(post.start(&me, " ", NOW), Err(StepRefusal::Unreadable));
    let session = post.start(&me, "Weg 1, 10115 Berlin", NOW).unwrap().session;
    let wrong = post.finish(session, &me, "0000", NOW);
    assert_eq!(wrong, Err(StepRefusal::WrongCode));
    let proven = post.finish(session, &me, "1234", NOW).unwrap();
    let made = service.step(&rules(true), post.kind(), me, &proven, NOW);
    let (step, letter) = on_chain(&made.unwrap());
    assert_eq!(step, StepKind::AddressLetter);
    assert_ne!(letter, cent);
    // The same text proven by two steps is two references.
    let other = service.step(&rules(true), StepKind::Email, me, &proven, NOW);
    assert_ne!(on_chain(&other.unwrap()).1, letter);
}

#[test]
fn what_the_rules_do_not_offer_is_not_signed() {
    let proven = Proven::new("somebody").unwrap();
    let ask = |rules: &YearsParams, kind| service().step(rules, kind, [3; 32], &proven, NOW);
    for (rules, kind) in [
        (rules(false), StepKind::BankCent),
        (rules(true), StepKind::Selfie),
        (rules(true), StepKind::Document),
        (YearsParams::off(), StepKind::Email),
    ] {
        assert_eq!(ask(&rules, kind), Err(StepRefusal::Closed), "{kind:?}");
    }
    assert_eq!(format!("{proven:?}"), "Proven(…)");
}
