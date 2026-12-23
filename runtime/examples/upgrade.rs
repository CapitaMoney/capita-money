// SPDX-License-Identifier: AGPL-3.0-only
//! The transaction that puts a new runtime on a local test chain, signed
//! by its root key (Alice – public on purpose, `genesis_config_presets.rs`):
//!
//! `cargo run -p capita-runtime --example upgrade -- <new.wasm> <genesis hash> <spec_version> <transaction_version> <nonce>`
//!
//! The versions are those of the chain as it runs now. Used by
//! `tools/network/rehearsal.sh` (ADR 0082).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use capita_runtime::{
    nonce, Runtime, RuntimeCall, Signature, SignedPayload, TxExtension, UncheckedExtrinsic,
};
use codec::Encode as _;
use frame_support::weights::Weight;
use sp_core::H256;
use sp_keyring::Sr25519Keyring::Alice;
use sp_runtime::{generic::Era, MultiAddress};
use std::fmt::Write as _;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [wasm, genesis, spec, tx, nonce] = args.as_slice() else {
        panic!("<new.wasm> <genesis hash> <spec_version> <transaction_version> <nonce>");
    };
    let code = std::fs::read(wasm).expect("the new runtime");
    let genesis: H256 = genesis.parse().expect("the hash of block 0");
    let call = RuntimeCall::Sudo(pallet_sudo::Call::sudo_unchecked_weight {
        call: Box::new(frame_system::Call::set_code { code }.into()),
        weight: Weight::from_parts(1_000_000_000, 0),
    });
    let extension: TxExtension = (
        frame_system::AuthorizeCall::<Runtime>::new(),
        frame_system::CheckNonZeroSender::<Runtime>::new(),
        frame_system::CheckSpecVersion::<Runtime>::new(),
        frame_system::CheckTxVersion::<Runtime>::new(),
        frame_system::CheckGenesis::<Runtime>::new(),
        frame_system::CheckEra::<Runtime>::from(Era::Immortal),
        nonce::CheckNonce::<Runtime>(nonce.parse().unwrap()),
        frame_system::CheckWeight::<Runtime>::new(),
        frame_system::WeightReclaim::<Runtime>::new(),
    );
    let said = (
        (),
        (),
        spec.parse().unwrap(),
        tx.parse().unwrap(),
        genesis,
        genesis,
        (),
        (),
        (),
    );
    let payload = SignedPayload::from_raw(call.clone(), extension.clone(), said);
    let signature = payload.using_encoded(|bytes| Alice.sign(bytes));
    let signed = UncheckedExtrinsic::new_signed(
        call,
        MultiAddress::Id(Alice.to_account_id()),
        Signature::Sr25519(signature),
        extension,
    );
    // Not `HexDisplay`: it shortens what is long.
    let hex = signed
        .encode()
        .iter()
        .fold(String::from("0x"), |mut all, byte| {
            let _ = write!(all, "{byte:02x}");
            all
        });
    println!("{hex}");
}
