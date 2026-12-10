// Capita Money – pallet-capita-credential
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

//! Benchmarks of every call of the pallet (frame-benchmarking v2), each in
//! its worst case. `scripts/benchmark-pallet.sh` runs them in the runtime
//! and writes `weights.rs`.
//!
//! The dearest issuer has the most keys, Sr25519, and signs with the last
//! one (every key is tried in turn), the longest name, the most attribute
//! keys; the dearest claim states everything: residence, birth (which makes
//! a first verification pay the welcome gift), the most attributes, those
//! last on the issuer's list. The neighbours of the runtime – identities
//! and monetary rules – are measured with the pallet: a person becomes a
//! member identity, an account moves with everything on it. Issuer keys
//! are made in the keystore the benchmark command of the node provides
//! (the tests give one too).

use alloc::vec;
use alloc::vec::Vec;

use capita_core::attributes::{AttrKey, AttrValue, Attribute, Residence, VerificationLevel};
use capita_core::types::{AccountId as CoreId, CountryCode, Date, Duration, Timestamp};
use capita_credential::encoding::{claim_bytes, revocation_bytes};
use capita_credential::types::{
    Claim, Issuer, IssuerId, IssuerStatus, PublicKey, Realm, Revocation, Serial, Signature,
    SubjectRef, MAX_ATTRIBUTES, MAX_ATTRIBUTE_KEYS, MAX_DID_LEN, MAX_KEYS,
};
use frame_benchmarking::v2::*;
use frame_support::traits::{EnsureOrigin, Get};
use frame_system::RawOrigin;
use sp_core::crypto::KeyTypeId;
use sp_core::sr25519::Public;

use crate::*;

/// Key type of the issuer keys in the keystore of the benchmarks.
const ISSUER: KeyTypeId = KeyTypeId(*b"cred");

/// The clock of the benchmarks: 2026-12-01 00:00 UTC.
const NOW: u64 = 1_796_083_200;

const YEAR: u64 = 365 * 86_400;

/// The highest level the claims of the benchmarks state.
const LEVEL: VerificationLevel = VerificationLevel(3);

/// The dearest issuer of realm `realm`, its keys new in the keystore; and
/// the key that signs, the last.
fn dearest(realm: u32) -> (Issuer, Public) {
    let keys: Vec<Public> = (0..MAX_KEYS)
        .map(|_| sp_io::crypto::sr25519_generate(ISSUER, None))
        .collect();
    let signer = keys[keys.len() - 1];
    let mut did = b"did:web:id.".to_vec();
    did.resize(MAX_DID_LEN, b'i');
    let issuer = Issuer {
        did,
        keys: keys.iter().map(|k| PublicKey::Sr25519(k.0)).collect(),
        realm: Realm(realm),
        max_level: LEVEL,
        residence: true,
        attributes: (0..MAX_ATTRIBUTE_KEYS as u16).map(AttrKey).collect(),
        max_validity: Some(Duration::from_secs(2 * YEAR)),
        status: IssuerStatus::Active,
    };
    (issuer, signer)
}

/// The dearest issuer on the list: its number and the key that signs.
fn listed<T: Config>() -> (IssuerId, Public) {
    let (issuer, signer) = dearest(7);
    let id = NextIssuer::<T>::get();
    Issuers::<T>::insert(IssuerId(id), issuer);
    NextIssuer::<T>::put(id.saturating_add(1));
    (IssuerId(id), signer)
}

/// The dearest claim of `issuer` for `subject` about person `person`.
fn claim<T: Config>(issuer: IssuerId, serial: u8, subject: &T::AccountId, person: u8) -> Claim {
    let now = Pallet::<T>::now();
    let first = (MAX_ATTRIBUTE_KEYS - MAX_ATTRIBUTES) as u16;
    Claim {
        issuer,
        serial: Serial([serial; 16]),
        subject: CoreId(subject.clone().into()),
        subject_ref: SubjectRef([person; 32]),
        replaces: None,
        level: LEVEL,
        residence: Some(Residence {
            country: CountryCode(*b"DE"),
            proven_at: now,
        }),
        born: Date::new(1970, 6, 15).ok(),
        attributes: (0..MAX_ATTRIBUTES as u16)
            .map(|i| Attribute {
                key: AttrKey(first + i),
                value: AttrValue(u64::MAX),
            })
            .collect(),
        issued_at: now,
        expires_at: Some(Timestamp::from_secs(now.secs() + YEAR)),
    }
}

fn sign<T: Config>(signer: &Public, bytes: &[u8]) -> Result<Signature, BenchmarkError> {
    sp_io::crypto::sr25519_sign(ISSUER, signer, bytes)
        .map(|s| Signature::Sr25519(s.0))
        .ok_or(BenchmarkError::Stop("no key in the keystore"))
}

fn signed_claim<T: Config>(
    issuer: IssuerId,
    signer: &Public,
    serial: u8,
    subject: &T::AccountId,
    person: u8,
) -> Result<(Claim, Signature), BenchmarkError> {
    let claim = claim::<T>(issuer, serial, subject, person);
    let signature = sign::<T>(signer, &claim_bytes(&Pallet::<T>::audience(), &claim))?;
    Ok((claim, signature))
}

/// The longest name an identity may have.
fn name(letter: u8) -> Option<Vec<u8>> {
    Some(vec![letter; 42])
}

/// Account `name` opened with the monetary rules, at the clock of the
/// benchmarks.
fn opened<T: Config>(name: &'static str) -> T::AccountId {
    T::BenchmarkHelper::set_time(NOW);
    let who = account(name, 0, 0);
    T::BenchmarkHelper::open(&who);
    who
}

/// An account that presented the dearest claim (serial 1, person 1).
fn holder<T: Config>() -> Result<(T::AccountId, IssuerId, Public), BenchmarkError> {
    let (issuer, signer) = listed::<T>();
    let who = opened::<T>("holder");
    let (claim, signature) = signed_claim::<T>(issuer, &signer, 1, &who, 1)?;
    Pallet::<T>::present(
        RawOrigin::Signed(who.clone()).into(),
        claim,
        signature,
        name(b'a'),
    )?;
    Ok((who, issuer, signer))
}

/// A holder whose person verified again under a new key and asked for the
/// move of the account: old and new account.
fn moving<T: Config>() -> Result<(T::AccountId, T::AccountId), BenchmarkError> {
    let (from, issuer, signer) = holder::<T>()?;
    let to = opened::<T>("new key");
    let (claim, signature) = signed_claim::<T>(issuer, &signer, 2, &to, 1)?;
    Pallet::<T>::request_move(
        RawOrigin::Signed(to.clone()).into(),
        claim,
        signature,
        name(b'b'),
    )?;
    Ok((from, to))
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A first claim: the account becomes a member identity and its person
    /// is recorded with the monetary rules.
    #[benchmark]
    fn present() -> Result<(), BenchmarkError> {
        let (issuer, signer) = listed::<T>();
        let who = opened::<T>("holder");
        let (claim, signature) = signed_claim::<T>(issuer, &signer, 1, &who, 1)?;
        #[extrinsic_call]
        _(RawOrigin::Signed(who.clone()), claim, signature, name(b'a'));
        assert!(Credentials::<T>::contains_key(&who));
        Ok(())
    }

    /// The membership is renewed with the claim held.
    #[benchmark]
    fn renew() -> Result<(), BenchmarkError> {
        let (who, _, _) = holder::<T>()?;
        #[extrinsic_call]
        _(RawOrigin::Signed(who));
        Ok(())
    }

    /// The issuer takes back the claim an account holds: the claim no
    /// longer counts for it.
    #[benchmark]
    fn revoke() -> Result<(), BenchmarkError> {
        let (who, issuer, signer) = holder::<T>()?;
        let revocation = Revocation {
            issuer,
            serial: Serial([1; 16]),
        };
        let signature = sign::<T>(
            &signer,
            &revocation_bytes(&Pallet::<T>::audience(), &revocation),
        )?;
        let caller: T::AccountId = account("caller", 0, 0);
        #[extrinsic_call]
        _(RawOrigin::Signed(caller), revocation, signature);
        assert!(!Credentials::<T>::contains_key(&who));
        Ok(())
    }

    /// A claim of a struck off issuer is dropped.
    #[benchmark]
    fn drop_invalid() -> Result<(), BenchmarkError> {
        let (who, issuer, _) = holder::<T>()?;
        Issuers::<T>::mutate(issuer, |i| {
            if let Some(i) = i {
                i.status = IssuerStatus::Revoked;
            }
        });
        let caller: T::AccountId = account("caller", 0, 0);
        #[extrinsic_call]
        _(RawOrigin::Signed(caller), who.clone());
        assert!(!Credentials::<T>::contains_key(&who));
        Ok(())
    }

    /// The person verified again under a new key and asks for the move of
    /// the account.
    #[benchmark]
    fn request_move() -> Result<(), BenchmarkError> {
        let (from, issuer, signer) = holder::<T>()?;
        let to = opened::<T>("new key");
        let (claim, signature) = signed_claim::<T>(issuer, &signer, 2, &to, 1)?;
        #[extrinsic_call]
        _(RawOrigin::Signed(to), claim, signature, name(b'b'));
        assert!(Moves::<T>::contains_key(&from));
        Ok(())
    }

    /// The old key stops the move: the account is locked until the second
    /// check decides.
    #[benchmark]
    fn stop_move() -> Result<(), BenchmarkError> {
        let (from, _) = moving::<T>()?;
        #[extrinsic_call]
        _(RawOrigin::Signed(from.clone()));
        assert!(Moves::<T>::get(&from).is_some_and(|m| m.disputed.is_some()));
        Ok(())
    }

    /// The move is due: person, money and membership go to the new account.
    #[benchmark]
    fn complete_move() -> Result<(), BenchmarkError> {
        let (from, to) = moving::<T>()?;
        T::BenchmarkHelper::set_time(NOW + T::MoveDelay::get());
        let caller: T::AccountId = account("caller", 0, 0);
        #[extrinsic_call]
        _(RawOrigin::Signed(caller), from.clone());
        assert!(!Moves::<T>::contains_key(&from));
        assert!(Credentials::<T>::contains_key(&to));
        Ok(())
    }

    /// The board grants a stopped move: it happens.
    #[benchmark]
    fn decide_move() -> Result<(), BenchmarkError> {
        let board =
            T::BoardOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)?;
        let (from, to) = moving::<T>()?;
        Pallet::<T>::stop_move(RawOrigin::Signed(from.clone()).into())?;
        #[extrinsic_call]
        _(board as T::RuntimeOrigin, from.clone(), true);
        assert!(Credentials::<T>::contains_key(&to));
        Ok(())
    }

    /// The dearest issuer is put on the list.
    #[benchmark]
    fn register_issuer() -> Result<(), BenchmarkError> {
        let origin =
            T::RegistryOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)?;
        let (issuer, _) = dearest(9);
        let id = NextIssuer::<T>::get();
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, issuer);
        assert!(Issuers::<T>::contains_key(IssuerId(id)));
        Ok(())
    }

    /// The dearest issuer is replaced by another, suspended.
    #[benchmark]
    fn update_issuer() -> Result<(), BenchmarkError> {
        let origin =
            T::RegistryOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)?;
        let (id, _) = listed::<T>();
        let (mut issuer, _) = dearest(7);
        issuer.status = IssuerStatus::Suspended;
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, id, issuer);
        assert_eq!(
            Issuers::<T>::get(id).map(|i| i.status),
            Some(IssuerStatus::Suspended)
        );
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
