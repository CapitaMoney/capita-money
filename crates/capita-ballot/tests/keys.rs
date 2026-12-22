// SPDX-License-Identifier: AGPL-3.0-only
//! The keys of the test chains: the app's proving key and the chain's
//! verifying key belong together, and a ballot made with the one passes
//! the other.
#![cfg(feature = "prove")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, missing_docs)]

use ark_bn254::Fr;
use capita_ballot::ballot::make::{ballot, Vote, Voter};
use capita_ballot::census::{commitment, path_and_root, poseidon, scope};
use capita_ballot::snark::prove::{proving_key, verifying_key_of};
use capita_ballot::snark::{Groth16Poseidon, MembershipProof};
use capita_ballot::{Field32, Point, PollContext};
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;
use rand_chacha::rand_core::SeedableRng;

const DEPTH: u8 = 20;
const VK: &[u8] = include_bytes!("../keys/census-20.vk");

#[test]
fn shipped_keys_belong_together() {
    let pk_bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../app/features/voting/keys/census-20.pk"
    ))
    .unwrap();
    let pk = proving_key(&pk_bytes).unwrap();
    assert_eq!(verifying_key_of(&pk).unwrap(), VK);
    Groth16Poseidon::check_key(VK).unwrap();

    let p = poseidon();
    let secrets: Vec<Fr> = (1..=3u64).map(Fr::from).collect();
    let leaves: Vec<Fr> = secrets.iter().map(|s| commitment(&p, s)).collect();
    let (path, root) = path_and_root(&p, DEPTH, &leaves, 2).unwrap();
    let ctx = PollContext {
        scope: scope(&[0; 32], 0),
        key: Point::of(&(Scalar::from(5u64) * G)),
        root: Field32::of(&root),
        options: 2,
        min: 1,
        max: 1,
    };
    let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(1);
    let voter = Voter {
        secret: secrets[2],
        path,
        depth: DEPTH,
        proving_key: &pk,
    };
    let b = ballot(
        &ctx,
        &voter,
        Vote::Choose(&[true, false]),
        1,
        None,
        &mut rng,
    )
    .unwrap();
    assert_eq!(b.verify::<Groth16Poseidon>(&ctx, None, VK), Ok(()));
}
