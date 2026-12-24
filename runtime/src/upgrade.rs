// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The rehearsal of a runtime upgrade (task 2.70, ADR 0082): states an older
//! runtime wrote are taken over by this one.
//!
//! `runtime/states/<spec_version>/*.state` hold the SCALE encoding of
//! `Vec<(key, value)>`, written by the tests of that runtime. Each must
//! decode entirely after the update, keep every invariant and live on for a
//! year. `CAPITA_STATES=<dir>` tries others.

use std::path::{Path, PathBuf};

use codec::Decode as _;
use frame_support::traits::{GetStorageVersion as _, StorageVersion, TryDecodeEntireStorage as _};
use frame_support::traits::{TryState, TryStateSelect};

use crate::{chaos, AllPalletsWithSystem, Capita, Executive, System};

type Pairs = Vec<(Vec<u8>, Vec<u8>)>;

fn states(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(states(&path));
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

fn everything_is_read() -> Result<(), String> {
    AllPalletsWithSystem::try_decode_entire_state().map_err(|errors| {
        let said: std::collections::BTreeSet<_> = errors.iter().map(|e| format!("{e}")).collect();
        said.into_iter().collect::<Vec<_>>().join("; ")
    })?;
    <AllPalletsWithSystem as TryState<_>>::try_state(System::block_number(), TryStateSelect::All)
        .map_err(|e| format!("{e:?}"))
}

fn storage(path: &Path) -> sp_io::TestExternalities {
    let bytes = std::fs::read(path).unwrap();
    let mut storage = sp_runtime::Storage::default();
    storage.top.extend(Pairs::decode(&mut &bytes[..]).unwrap());
    sp_io::TestExternalities::new(storage)
}

fn take_over(path: &Path) -> Result<(), String> {
    storage(path).execute_with(|| {
        Executive::execute_on_runtime_upgrade();
        everything_is_read()?;
        if Capita::on_chain_storage_version() != Capita::in_code_storage_version() {
            return Err("the version of the records was not raised".into());
        }
        // A second update changes nothing.
        let before = sp_io::storage::root(sp_core::storage::StateVersion::V1);
        Executive::execute_on_runtime_upgrade();
        if before != sp_io::storage::root(sp_core::storage::StateVersion::V1) {
            return Err("a second update changes the records again".into());
        }
        for _ in 0..12 {
            chaos::pass(30 * 86_400);
            chaos::holds()?;
        }
        Ok(())
    })
}

#[test]
fn states_of_an_older_runtime_live_on() {
    let dir = std::env::var_os("CAPITA_STATES").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("states"),
        PathBuf::from,
    );
    let files = states(&dir);
    let mut bad = 0;
    for path in &files {
        if let Err(why) = take_over(path) {
            bad += 1;
            println!("{}: {why}", path.display());
        }
    }
    println!("{bad} of {} states cannot be taken over", files.len());
    assert!(!files.is_empty());
    assert_eq!(bad, 0);
}

/// Without the step, the rules of the chain are gone: what this test is for.
#[test]
fn an_older_state_needs_the_update() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("states/22/ledger.state");
    storage(&path).execute_with(|| {
        assert_eq!(Capita::on_chain_storage_version(), StorageVersion::new(0));
        assert!(everything_is_read().is_err());
    });
}

/// Chains started between ADR 0050 and this step have version 0 and records
/// of the new form already: they stay as they are.
#[test]
fn records_that_are_new_already_stay() {
    crate::tests::new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let rules = pallet_capita::ParamsVersions::<crate::Runtime>::get(0);
        assert!(rules.is_some());
        StorageVersion::new(0).put::<Capita>();
        Executive::execute_on_runtime_upgrade();
        assert_eq!(
            pallet_capita::ParamsVersions::<crate::Runtime>::get(0),
            rules
        );
        assert_eq!(
            Capita::on_chain_storage_version(),
            Capita::in_code_storage_version()
        );
        everything_is_read().unwrap();
    });
}

/// Members of a chain older than the years of life (ADR 0120): nothing is
/// paid by the update, the gift they had counts as year 1, and the rules go
/// on as they were.
#[test]
fn members_from_before_the_years_of_life_keep_what_they_have() {
    use capita_core::account::AccountStatus;
    use pallet_capita::{Accounts, Balances, ParamsVersions};
    type Runtime = crate::Runtime;

    let mut members = 0;
    for name in ["states/32/storm-1.state", "states/32/storm-2.state"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        storage(&path).execute_with(|| {
            assert_eq!(Capita::on_chain_storage_version(), StorageVersion::new(1));
            let balances: Vec<_> = Balances::<Runtime>::iter().collect();
            Executive::execute_on_runtime_upgrade();
            let mut after: Vec<_> = Balances::<Runtime>::iter().collect();
            after.sort_by_key(|(id, _)| *id);
            let mut before = balances;
            before.sort_by_key(|(id, _)| *id);
            assert_eq!(before, after);
            for rules in ParamsVersions::<Runtime>::iter_values() {
                assert!(!rules.issuance.years.on && rules.issuance.dose.signals);
            }
            for state in Accounts::<Runtime>::iter_values() {
                let years = state.years;
                assert!(years.locked.is_zero());
                let Some(until) = years.until else {
                    continue;
                };
                assert!(state.born.is_some() && state.welcome_gift_made);
                assert!(years.paid >> until.min(1) & 1 == 1);
                if state.status == AccountStatus::Active {
                    members += 1;
                }
            }
        });
    }
    assert!(members > 5, "{members}");
}
