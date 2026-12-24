// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The petition door on the test chain (rule 22, ADR 0130): real proofs from
//! a phone's secret, the ballot's own census, a poll the chain opens. The
//! attack cases stand with the pallet (`pallets/petition/src/tests.rs`).

use super::*;
use crate::configs::{PetitionRules, PollMinDuration};
use capita_ballot::ballot::make::Voter;
use capita_ballot::census::{commitment, path_and_root, poseidon, secret_from};
use capita_ballot::petition::{self, make::proof};
use capita_ballot::snark::prove::proving_key;
use capita_ballot::wire::{Field32, Point};
use frame_support::BoundedVec;
use pallet_capita_petition::{
    Call, Dues, NextPetition, NextRoll, Petitions, Proposals, Removed, Reports, Rolls, Rules,
    Signers, Stage, TopicStates, WordsOf,
};
use rand_chacha::rand_core::SeedableRng;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::from("0x"), |s, b| s + &format!("{b:02x}"))
}

/// The door open, and minutes in place of months.
fn quick() -> Rules {
    Rules {
        on: true,
        roll_every: 1_200,
        fewest: 1,
        collect: 120,
        companions: 60,
        discussion: 60,
        report_ordinary: 60,
        proposal: 60,
        answer_max: 600,
        vote: 60,
        quorum_fewest: 1,
        ..crate::petition::rules()
    }
}

/// A block at `secs`, and the next one open: what fell due in between is
/// done at its start, by the clock of the block before.
fn later(number: BlockNumber, secs: u64) {
    start_block(number, secs);
    end_block();
    start_block(number + 1, secs + 6);
}

#[test]
fn the_door_is_shut_in_the_alpha() {
    assert!(!crate::petition::rules().on);
    dev().execute_with(|| {
        charlie_is_verified();
        assert_eq!(NextRoll::<Runtime>::get(), 0);
        assert_eq!(Dues::<Runtime>::iter().count(), 0);
    });
    // Every rule of the register is a topic, and something new.
    use pallet_capita_petition::Topics as _;
    assert_eq!(crate::petition::Topics::core(b"no-debt"), Some(true));
    assert_eq!(crate::petition::Topics::core(b"new"), Some(true));
    assert_eq!(crate::petition::Topics::core(b"promo-league"), Some(false));
    assert_eq!(crate::petition::Topics::core(b"no-debts"), None);
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_petition_on_the_test_chain() {
    let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(130);
    dev().execute_with(|| {
        PetitionRules::set(&quick());
        PollMinDuration::set(&60);
        charlie_is_verified();
        // The census is empty: there is no roll yet.
        start_block(2, 6);
        assert_eq!(NextRoll::<Runtime>::get(), 0);
        let secret = secret_from(&[7; 64]);
        let mine = Field32::of(&commitment(&poseidon(), &secret));
        let level = capita_rules::alpha::DOCUMENT_LEVEL;
        assert_ok!(run(Charlie, 2, present(claim(Charlie, level, 2, 730), None)));
        assert_ok!(run(
            Charlie,
            3,
            pallet_capita_ballot::Call::register { commitment: mine }
        ));
        // A council whose key stands (how it is made: the poll's test).
        let key = Point::of(&curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT);
        let five = |v: bool| BoundedVec::truncate_from(vec![v; 5]);
        pallet_capita_ballot::Councils::<Runtime>::insert(
            0,
            pallet_capita_ballot::Council {
                trustees: BoundedVec::truncate_from(
                    (1..=5u8).map(|j| AccountId::from([100 + j; 32])).collect(),
                ),
                threshold: 3,
                box_keys: BoundedVec::truncate_from(vec![Some(key); 5]),
                dealt: five(true),
                checked: five(true),
                out: BoundedVec::truncate_from(vec![None; 5]),
                state: pallet_capita_ballot::CouncilState::Ready,
                step_ends: 0,
                key: Some(key),
            },
        );
        pallet_capita_ballot::NextCouncil::<Runtime>::put(1);
        end_block();

        start_block(3, 12);
        let (roll_id, roll) = crate::Petition::roll().unwrap();
        assert_eq!((roll_id, roll.voters, roll.members), (0, 1, 1));
        let leaves: Vec<_> = pallet_capita_ballot::Leaves::<Runtime>::get(0)
            .iter()
            .map(|l| l.commitment.decode().unwrap())
            .collect();
        let (path, root) = path_and_root(&poseidon(), 20, &leaves, 0).unwrap();
        assert_eq!(Field32::of(&root), roll.root);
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

        // opened and signed without a name
        let (topic, title, text) = (
            "promo-league",
            "End the promo league",
            "It rewards those who are loud already.",
        );
        let scope = petition::opening_scope(&genesis, 0);
        let digest =
            petition::opening_digest(&scope, topic.as_bytes(), title.as_bytes(), text.as_bytes());
        let (opener, opening) = proof(&voter, &roll.root, &scope, &digest, &mut rng).unwrap();
        let open = RuntimeCall::Petition(Call::open {
            roll: 0,
            topic: topic.as_bytes().to_vec().try_into().unwrap(),
            title: title.into(),
            text: text.into(),
            nullifier: opener,
            proof: opening,
        });
        let bare = UncheckedExtrinsic::new_bare(open.clone());
        assert_ok!(Executive::apply_extrinsic(bare.clone()).unwrap());
        assert!(Executive::apply_extrinsic(bare).is_err());
        let scope = petition::signing_scope(&genesis, 0);
        let digest = petition::signing_digest(&scope);
        let (signer, signature) = proof(&voter, &roll.root, &scope, &digest, &mut rng).unwrap();
        assert_ne!(signer, opener);
        let sign = RuntimeCall::Petition(Call::sign {
            petition: 0,
            nullifier: signer,
            proof: signature,
        });
        let bare = UncheckedExtrinsic::new_bare(sign.clone());
        assert_ok!(Executive::apply_extrinsic(bare.clone()).unwrap());
        assert!(Executive::apply_extrinsic(bare).is_err());
        end_block();

        // the way to the vote; what the app reads on it
        let raw = |key: Vec<u8>| {
            serde_json::json!({
                "at": hex(&key),
                "value": sp_io::storage::get(&key).map(|v| hex(&v)).unwrap_or_default(),
            })
        };
        let collecting = raw(Petitions::<Runtime>::hashed_key_for(0));
        let round = raw(TopicStates::<Runtime>::hashed_key_for(
            pallet_capita_petition::Topic::try_from(topic.as_bytes().to_vec()).unwrap(),
        ));
        later(4, 132);
        assert_eq!(
            Petitions::<Runtime>::get(0).unwrap().stage,
            Stage::Discussion
        );
        end_block();
        later(6, 204);
        sudo(
            0,
            Call::report {
                petition: 0,
                lawful: true,
                supported: false,
                core: false,
                text: b"Lawful. Studies say little.".to_vec(),
                basis: b"https://systr.app/research/league".to_vec(),
            },
        );
        end_block();
        later(8, 276);
        sudo(
            1,
            Call::propose {
                petition: 0,
                text: b"The promo league ends.".to_vec(),
            },
        );
        end_block();
        later(10, 348);
        assert_eq!(
            Petitions::<Runtime>::get(0).unwrap().stage,
            Stage::Vote { poll: 0 }
        );
        let poll = pallet_capita_ballot::Polls::<Runtime>::get(0).unwrap();
        assert_eq!(poll.question.to_vec(), title.as_bytes());
        assert_eq!(
            poll.options.iter().map(|o| o.to_vec()).collect::<Vec<_>>(),
            vec![b"Yes".to_vec(), b"No".to_vec()]
        );
        assert_eq!((poll.min, poll.max, poll.eligible), (1, 1, 1));
        end_block();
        // Counted (how: the poll's test).
        pallet_capita_ballot::Polls::<Runtime>::mutate(0, |p| {
            p.as_mut().unwrap().result = Some(BoundedVec::truncate_from(vec![1, 0]));
        });
        later(12, 420);
        let done = Petitions::<Runtime>::get(0).unwrap();
        assert_eq!((done.stage, done.counts), (Stage::Accepted, Some((1, 0))));
        assert_eq!(Dues::<Runtime>::iter().count(), 0);
        sudo(
            2,
            Call::take_down {
                petition: 0,
                reason: pallet_capita_petition::Reason::Law,
            },
        );
        assert!(pallet_capita_ballot::Polls::<Runtime>::get(0).unwrap().question.is_empty());
        let removed = raw(Removed::<Runtime>::hashed_key_for(0));
        assert!(WordsOf::<Runtime>::get(0).is_none());
        WordsOf::<Runtime>::insert(
            0,
            pallet_capita_petition::Words {
                title: BoundedVec::truncate_from(title.into()),
                text: BoundedVec::truncate_from(text.into()),
            },
        );
        end_block();

        let made = serde_json::to_string_pretty(&serde_json::json!({
            "pallet": 32,
            "calls": { "open": 0, "sign": 1 },
            "openCall": hex(&open.encode()),
            "signCall": hex(&sign.encode()),
            "genesis": hex(&genesis),
            "secret": Field32::of(&secret),
            "leaf": mine,
            "opener": opener,
            "signer": signer,
            "topic": topic, "title": title, "text": text,
            "rules": { "at": hex(&PetitionRules::key()), "value": hex(&quick().encode()) },
            "nextRoll": raw(NextRoll::<Runtime>::hashed_key().to_vec()),
            "roll": raw(Rolls::<Runtime>::hashed_key_for(0)),
            "rollIs": { "root": roll.root, "censusSize": 1, "censusVersion": roll.census_version, "voters": 1, "members": 1, "from": roll.from, "until": roll.until, "keptUntil": roll.kept_until },
            "nextPetition": raw(NextPetition::<Runtime>::hashed_key().to_vec()),
            "collecting": collecting,
            "round": round,
            "done": raw(Petitions::<Runtime>::hashed_key_for(0)),
            "steps": done.steps.iter().map(|(_, at)| at).collect::<Vec<_>>(),
            "words": raw(WordsOf::<Runtime>::hashed_key_for(0)),
            "report": raw(Reports::<Runtime>::hashed_key_for(0)),
            "proposal": raw(Proposals::<Runtime>::hashed_key_for(0)),
            "removed": removed,
            "signed": raw(Signers::<Runtime>::hashed_key_for(0, signer)),
        }))
        .unwrap()
            + "\n";
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app/features/voting/petition-vectors.json"
        );
        if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
            std::fs::write(path, &made).unwrap();
        }
        let file = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            file == made,
            "app/features/voting/petition-vectors.json is not what the runtime writes now: \
             CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime a_petition_on"
        );
    });
}
