// SPDX-License-Identifier: AGPL-3.0-only
//! The single-party setup of the membership proof, for test chains only:
//! `cargo run --release -p capita-ballot --features prove --example test_setup -- 20`.
//!
//! Writes the proving key for the app (`app/features/voting/keys/`) and the
//! verifying key for the chain (`crates/capita-ballot/keys/`). The randomness
//! comes from the operating system and is dropped at the end; whoever runs
//! this could still have kept it and forge membership proofs. Binding votes
//! need keys from a multi-party ceremony (ADR 0035).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use capita_ballot::snark::prove::setup;
use std::path::Path;

fn main() {
    let depth: u8 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let keys = setup(depth, &mut rand::rngs::OsRng).expect("setup");
    let pk = root.join(format!("app/features/voting/keys/census-{depth}.pk"));
    let vk = root.join(format!("crates/capita-ballot/keys/census-{depth}.vk"));
    std::fs::create_dir_all(pk.parent().unwrap()).unwrap();
    std::fs::create_dir_all(vk.parent().unwrap()).unwrap();
    std::fs::write(&pk, &keys.proving).unwrap();
    std::fs::write(&vk, &keys.verifying).unwrap();
    println!(
        "{} ({} bytes)\n{} ({} bytes)",
        pk.display(),
        keys.proving.len(),
        vk.display(),
        keys.verifying.len()
    );
}
