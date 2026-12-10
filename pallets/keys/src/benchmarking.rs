// Capita Money – pallet-capita-keys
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
//! The dearest proof is a passkey's: the longest authenticator data and
//! client data a proof may carry, the fields of the client data behind a
//! filler (each is searched for), the relying party and the origin last on
//! the longest lists, then SHA-256 and P-256 in the runtime. The passkeys
//! of the benchmarks sign inside the runtime (`p256`).
//!
//! `act` and `open` come as transactions without signer: a block checks
//! them twice, before the call (`pre_dispatch`, with the gate) and in it.
//! Both are measured. The inner call is the cheapest one the gate lets a
//! key without a person send ([`crate::BenchmarkHelper::new_key_call`]) –
//! the dearest way through the gate; its own weight is added when they are
//! charged.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use capita_keys::check::{MAX_AUTHENTICATOR_DATA, MAX_CLIENT_DATA};
use capita_keys::encoding::{account_of, act_challenge, add_challenge, base64url};
use capita_keys::types::{DeviceKey, PasskeyProof, Proof};
use codec::Encode;
use frame_benchmarking::v2::*;
use frame_support::traits::{EnsureOrigin, Get, UnfilteredDispatchable};
use frame_support::unsigned::ValidateUnsigned;
use frame_support::BoundedVec;
use frame_system::RawOrigin;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::SigningKey;

use crate::*;

/// The relying party of the benchmarks: the last on the list.
const RP: &[u8] = b"app.capitamoney.example";

/// The origin of the benchmarks: as long as an origin may be, the last on
/// the list.
fn origin() -> Vec<u8> {
    let mut origin = b"https://app.".to_vec();
    let room = 128usize.saturating_sub(origin.len().saturating_add(8));
    origin.extend(core::iter::repeat_n(b'o', room));
    origin.extend_from_slice(b".example");
    origin
}

/// The longest lists of sites, with the site of the benchmarks last.
fn sites() -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let parties = <MaxRelyingParties as Get<u32>>::get() as usize;
    let origins = <MaxOrigins as Get<u32>>::get() as usize;
    let mut rp: Vec<Vec<u8>> = (1..parties)
        .map(|i| {
            let mut id = vec![b'r'; 250];
            id.push(b'0'.saturating_add(i as u8));
            id
        })
        .collect();
    rp.push(RP.to_vec());
    let mut list: Vec<Vec<u8>> = (1..origins)
        .map(|i| {
            let mut o = origin();
            if let Some(last) = o.last_mut() {
                *last = b'0'.saturating_add(i as u8);
            }
            o
        })
        .collect();
    list.push(origin());
    (rp, list)
}

fn policy<T: Config>() {
    let (rp, origins) = sites();
    Pallet::<T>::store_policy(rp, origins).expect("the lists fit");
}

/// A passkey of a phone: its secret and the key on chain.
fn passkey(n: u8) -> (SigningKey, DeviceKey) {
    let secret = SigningKey::from_slice(&[n.max(1); 32]).expect("a scalar below the order");
    let point = secret.verifying_key().to_encoded_point(true);
    let key: [u8; 33] = point.as_bytes().try_into().expect("33 bytes compressed");
    (secret, DeviceKey::Passkey(key))
}

/// The dearest passkey assertion over `challenge`.
fn assertion(secret: &SigningKey, challenge: &[u8; 32]) -> Proof {
    let mut data = sp_io::hashing::sha2_256(RP).to_vec();
    // user present and verified, counter, then extensions up to the limit
    data.extend_from_slice(&[0x05, 0, 0, 0, 1]);
    data.resize(MAX_AUTHENTICATOR_DATA, 0xa0);
    let mut tail = b"\",\"type\":\"webauthn.get\",\"challenge\":\"".to_vec();
    tail.extend(base64url(challenge));
    tail.extend_from_slice(b"\",\"origin\":\"");
    tail.extend(origin());
    tail.extend_from_slice(b"\"}");
    let mut client = b"{\"filler\":\"".to_vec();
    let room = MAX_CLIENT_DATA.saturating_sub(client.len().saturating_add(tail.len()));
    client.extend(core::iter::repeat_n(b'f', room));
    client.extend(tail);
    let mut message = data.clone();
    message.extend_from_slice(&sp_io::hashing::sha2_256(&client));
    let signature: p256::ecdsa::Signature = secret.sign(&message);
    let mut raw = [0u8; 64];
    raw.copy_from_slice(&signature.to_bytes());
    Proof::Passkey(PasskeyProof {
        authenticator_data: data,
        client_data_json: client,
        signature: raw,
    })
}

fn account_id<T: Config>(key: &DeviceKey) -> T::AccountId {
    T::AccountId::from(account_of(key))
}

/// An account with the most keys, all passkeys; key `i` is `passkey(i +
/// 1)`, the first the home key. Its secrets.
fn full<T: Config>(nonce: u32) -> (T::AccountId, Vec<(SigningKey, DeviceKey)>) {
    let keys: Vec<_> = (1..=T::MaxKeys::get()).map(|i| passkey(i as u8)).collect();
    let account = account_id::<T>(&keys[0].1);
    for (_, key) in &keys {
        KeyOwner::<T>::insert(key, &account);
    }
    Keys::<T>::insert(
        &account,
        BoundedVec::<DeviceKey, T::MaxKeys>::truncate_from(keys.iter().map(|(_, k)| *k).collect()),
    );
    Nonce::<T>::insert(&account, nonce);
    (account, keys)
}

fn challenge_to_act<T: Config>(
    account: &T::AccountId,
    nonce: u32,
    call: &<T as Config>::RuntimeCall,
) -> [u8; 32] {
    let raw: [u8; 32] = account.clone().into();
    act_challenge(
        &Pallet::<T>::audience(),
        &raw,
        nonce,
        &sp_io::hashing::blake2_256(&call.encode()),
    )
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A first key opens its account and acts once.
    #[benchmark]
    fn open() -> Result<(), BenchmarkError> {
        policy::<T>();
        let (secret, key) = passkey(1);
        let account = account_id::<T>(&key);
        let inner = T::BenchmarkHelper::new_key_call();
        let proof = assertion(&secret, &challenge_to_act::<T>(&account, 0, &inner));
        let call = Call::<T>::open {
            key,
            call: Box::new(inner),
            proof,
        };
        #[block]
        {
            Pallet::<T>::pre_dispatch(&call)
                .map_err(|_| BenchmarkError::Stop("the action was refused"))?;
            call.dispatch_bypass_filter(RawOrigin::None.into())?;
        }
        assert_eq!(Nonce::<T>::get(&account), 1);
        Ok(())
    }

    /// The home key of an account with the most keys acts: a claim of
    /// another key to become the home key is refused on the way.
    #[benchmark]
    fn act() -> Result<(), BenchmarkError> {
        policy::<T>();
        let nonce = 7;
        let (account, keys) = full::<T>(nonce);
        HomeClaim::<T>::insert(&account, (keys[keys.len() - 1].1, 0));
        let (secret, key) = &keys[0];
        let inner = T::BenchmarkHelper::new_key_call();
        let proof = assertion(secret, &challenge_to_act::<T>(&account, nonce, &inner));
        let call = Call::<T>::act {
            account: account.clone(),
            key: *key,
            call: Box::new(inner),
            nonce,
            proof,
        };
        #[block]
        {
            Pallet::<T>::pre_dispatch(&call)
                .map_err(|_| BenchmarkError::Stop("the action was refused"))?;
            call.dispatch_bypass_filter(RawOrigin::None.into())?;
        }
        assert_eq!(Nonce::<T>::get(&account), nonce + 1);
        assert!(!HomeClaim::<T>::contains_key(&account));
        Ok(())
    }

    /// The last free place of an account goes to a new passkey, which
    /// proves that it is held.
    #[benchmark]
    fn add_key() -> Result<(), BenchmarkError> {
        policy::<T>();
        let (account, mut keys) = full::<T>(1);
        let (_, last) = keys.pop().expect("at least one key");
        Keys::<T>::mutate(&account, |k| k.retain(|x| *x != last));
        KeyOwner::<T>::remove(last);
        let (secret, key) = passkey(T::MaxKeys::get() as u8);
        let raw: [u8; 32] = account.clone().into();
        let possession = assertion(
            &secret,
            &add_challenge(&Pallet::<T>::audience(), &raw, &key),
        );
        Acting::<T>::put(keys[0].1);
        #[extrinsic_call]
        _(RawOrigin::Signed(account.clone()), key, possession);
        assert_eq!(Keys::<T>::get(&account).len(), T::MaxKeys::get() as usize);
        Ok(())
    }

    /// The home key removes the last of the most keys, which had asked to
    /// become the home key.
    #[benchmark]
    fn remove_key() -> Result<(), BenchmarkError> {
        let (account, keys) = full::<T>(1);
        let last = keys[keys.len() - 1].1;
        HomeClaim::<T>::insert(&account, (last, 0));
        Acting::<T>::put(keys[0].1);
        #[extrinsic_call]
        _(RawOrigin::Signed(account.clone()), last);
        assert!(!KeyOwner::<T>::contains_key(last));
        assert!(!HomeClaim::<T>::contains_key(&account));
        Ok(())
    }

    /// The last of the most keys asks to become the home key.
    #[benchmark]
    fn claim_home() -> Result<(), BenchmarkError> {
        let (account, keys) = full::<T>(1);
        Acting::<T>::put(keys[keys.len() - 1].1);
        #[extrinsic_call]
        _(RawOrigin::Signed(account.clone()));
        assert!(HomeClaim::<T>::contains_key(&account));
        Ok(())
    }

    /// The last of the most keys becomes the home key after waiting.
    #[benchmark]
    fn take_home() -> Result<(), BenchmarkError> {
        let (account, keys) = full::<T>(1);
        let last = keys[keys.len() - 1].1;
        HomeClaim::<T>::insert(&account, (last, 0));
        T::BenchmarkHelper::set_time(T::HomeDelay::get());
        Acting::<T>::put(last);
        #[extrinsic_call]
        _(RawOrigin::Signed(account.clone()));
        assert!(Pallet::<T>::is_home(&account, &last));
        Ok(())
    }

    /// The home key of an account with the most keys says no.
    #[benchmark]
    fn refuse_home() -> Result<(), BenchmarkError> {
        let (account, keys) = full::<T>(1);
        Acting::<T>::put(keys[0].1);
        #[extrinsic_call]
        _(RawOrigin::Signed(account));
        Ok(())
    }

    /// The longest lists of sites.
    #[benchmark]
    fn set_policy() -> Result<(), BenchmarkError> {
        let origin =
            T::PolicyOrigin::try_successful_origin().map_err(|_| BenchmarkError::Weightless)?;
        let (rp, origins) = sites();
        #[extrinsic_call]
        _(origin as T::RuntimeOrigin, rp, origins);
        assert_eq!(
            Origins::<T>::get().len(),
            <MaxOrigins as Get<u32>>::get() as usize
        );
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, crate::mock::new_test_ext(), crate::mock::Test);
}
