// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Ratings in the chat on the test chain (task 2.73, ADR 0173): a real proof
//! from a phone's secret and the ballot's own census. The attack cases stand
//! with the pallet (`pallets/ratings/src/tests.rs`).

use super::*;
use crate::configs::RatingsRules;
use capita_ballot::ballot::make::Voter;
use capita_ballot::census::{commitment, path_and_root, poseidon, secret_from};
use capita_ballot::petition::make::proof;
use capita_ballot::ratings;
use capita_ballot::snark::prove::proving_key;
use capita_ballot::wire::Field32;
use capita_ratings::{Report, Row};
use pallet_capita_ratings::{Call, Current, Months, Rules};
use rand_chacha::rand_core::SeedableRng;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::from("0x"), |s, b| s + &format!("{b:02x}"))
}

#[test]
fn ratings_are_off_in_the_alpha() {
    assert!(!crate::ratings::rules().on);
    dev().execute_with(|| {
        charlie_is_verified();
        assert_eq!(Current::<Runtime>::get(), None);
    });
}

/// Written by this test: `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime a_report_on_the_test_chain`. `app/tests/ratings.test.mjs`
/// makes the same call with the app's own module.
#[test]
fn a_report_on_the_test_chain() {
    dev().execute_with(|| {
        RatingsRules::set(&Rules {
            on: true,
            period: 3_600,
            fewest: 1,
            ..crate::ratings::rules()
        });
        charlie_is_verified();
        // Nobody is in the census: nothing opens.
        start_block(2, 6);
        assert_eq!(Current::<Runtime>::get(), None);
        let secret = secret_from(&[7; 64]);
        let mine = Field32::of(&commitment(&poseidon(), &secret));
        let level = capita_rules::alpha::DOCUMENT_LEVEL;
        assert_ok!(run(
            Charlie,
            2,
            present(claim(Charlie, level, 2, 730), None)
        ));
        let register = pallet_capita_ballot::Call::register { commitment: mine };
        assert_ok!(run(Charlie, 3, register));
        end_block();

        start_block(3, 12);
        let round = Current::<Runtime>::get().unwrap();
        assert_eq!(round.voters, 1);
        let leaves: Vec<_> = pallet_capita_ballot::Leaves::<Runtime>::get(0)
            .iter()
            .map(|l| l.commitment.decode().unwrap())
            .collect();
        let (path, root) = path_and_root(&poseidon(), 20, &leaves, 0).unwrap();
        assert_eq!(Field32::of(&root), round.root);
        let pk = proving_key(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../app/features/voting/keys/census-20.pk"
            ))
            .unwrap(),
        )
        .unwrap();
        let voter = Voter {
            secret,
            path,
            depth: 20,
            proving_key: &pk,
        };
        let genesis = crate::Ballot::chain();
        let mut report = Report::default();
        report.rows[1] = Row {
            read: 300,
            rated: [40, 0, 2, 0, 1, 0, 0, 0],
        };
        let scope = ratings::scope(&genesis, round.month);
        let digest = ratings::digest(&scope, &report.to_bytes());
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([9; 32]);
        let (nullifier, proof) = proof(&voter, &round.root, &scope, &digest, &mut rng).unwrap();
        let call = RuntimeCall::Ratings(Call::report {
            month: round.month,
            report,
            nullifier,
            proof: proof.clone(),
        });
        // Somebody on the way changes a number: the proof does not hold.
        let mut changed = report;
        changed.rows[1].rated[3] = 40;
        let changed = RuntimeCall::Ratings(Call::report {
            month: round.month,
            report: changed,
            nullifier,
            proof,
        });
        assert!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(changed)).is_err());
        let bare = UncheckedExtrinsic::new_bare(call.clone());
        assert_ok!(Executive::apply_extrinsic(bare.clone()).unwrap());
        assert!(Executive::apply_extrinsic(bare).is_err());
        let sums = Months::<Runtime>::get(round.month);
        assert_eq!((sums.rows[1].raters, sums.rows[1].read), (1, 300));
        assert_eq!(sums.rows[1].rated[..5], [40, 0, 2, 0, 1]);
        end_block();

        let made = serde_json::to_string_pretty(&serde_json::json!({
            "note": "Written by runtime/src/tests/ratings.rs (a_report_on_the_test_chain). Do not edit.",
            "genesis": hex(&genesis),
            "month": round.month,
            "round": {
                "at": hex(&Current::<Runtime>::hashed_key()),
                "value": hex(&round.encode()),
                "censusSize": round.census_size, "voters": round.voters, "until": round.until,
            },
            "secret": Field32::of(&secret),
            "root": round.root,
            "leaf": mine,
            "report": hex(&report.to_bytes()),
            "random": hex(&[9; 32]),
            "nullifier": nullifier,
            "call": hex(&call.encode()),
        }))
        .unwrap()
            + "\n";
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app/features/voting/ratings-vectors.json"
        );
        if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
            std::fs::write(path, &made).unwrap();
        }
        assert!(
            std::fs::read_to_string(path).unwrap_or_default() == made,
            "app/features/voting/ratings-vectors.json is not what the runtime writes now: \
             CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime a_report_on_the_test_chain"
        );
    });
}
