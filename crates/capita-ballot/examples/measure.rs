//! Sizes and times of the membership proof at a depth: `cargo run --release -p capita-ballot --features prove --example measure -- 20`.
#![allow(clippy::unwrap_used, missing_docs)]
use ark_bn254::Fr;
use capita_ballot::census::{commitment, path_and_root, poseidon, scope};
use capita_ballot::snark::prove::{constraints, prove, proving_key, setup, Membership};
use capita_ballot::snark::{Groth16Poseidon, MembershipProof, MembershipPublic};
use capita_ballot::Field32;
use rand_chacha::rand_core::SeedableRng;
use std::time::Instant;
fn main() {
    let depth: u8 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20);
    let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(1);
    let t = Instant::now();
    let p = poseidon();
    println!("poseidon params: {:?}", t.elapsed());
    println!("constraints: {}", constraints(depth).unwrap());
    let t = Instant::now();
    let keys = setup(depth, &mut rng).unwrap();
    println!("setup: {:?}", t.elapsed());
    println!(
        "proving key: {} bytes, verifying key: {} bytes",
        keys.proving.len(),
        keys.verifying.len()
    );
    let t = Instant::now();
    let pk = proving_key(&keys.proving).unwrap();
    println!("read pk: {:?}", t.elapsed());
    let leaves: Vec<Fr> = (1..=100u64).map(|s| commitment(&p, &Fr::from(s))).collect();
    let t = Instant::now();
    let (path, root) = path_and_root(&p, depth, &leaves, 5).unwrap();
    println!("tree of 100: {:?}", t.elapsed());
    let sc = scope(&[0; 32], 1);
    let n = capita_ballot::census::nullifier(&p, &Fr::from(6u64), &sc.decode().unwrap());
    let st = Membership {
        depth,
        poseidon: p.clone(),
        public: [root, n, sc.decode().unwrap(), Fr::from(9u64)],
        secret: Fr::from(6u64),
        path,
    };
    let t = Instant::now();
    let proof = prove(&pk, st, &mut rng).unwrap();
    println!("prove: {:?}", t.elapsed());
    let public = MembershipPublic {
        root: Field32::of(&root),
        nullifier: Field32::of(&n),
        scope: sc,
        digest: Field32::of(&Fr::from(9u64)),
    };
    let t = Instant::now();
    Groth16Poseidon::verify(&keys.verifying, &proof, &public).unwrap();
    println!("verify: {:?}", t.elapsed());
}
