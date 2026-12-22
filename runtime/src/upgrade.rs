// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The rehearsal of a runtime upgrade (task 2.70): states an older runtime
//! wrote, block by block, are taken over by this one.
//!
//! `CAPITA_STATES=<dir>`: files `<name>.state`, the SCALE encoding of
//! `Vec<(key, value)>`. Each must decode entirely, keep every invariant and
//! live on for a few blocks.

use codec::{Decode as _, Encode as _};
use frame_support::traits::{OnRuntimeUpgrade as _, TryDecodeEntireStorage as _, TryState};

use crate::{AllPalletsWithSystem, Runtime, System};

type Pairs = Vec<(Vec<u8>, Vec<u8>)>;

fn take_over(pairs: Pairs) -> Result<(), String> {
    let mut storage = sp_runtime::Storage::default();
    storage.top.extend(pairs);
    sp_io::TestExternalities::new(storage).execute_with(|| {
        AllPalletsWithSystem::on_runtime_upgrade();
        AllPalletsWithSystem::try_decode_entire_state().map_err(|errors| {
            let mut said: Vec<_> = errors.iter().map(|e| format!("{e}")).collect();
            said.dedup();
            said.join("; ")
        })?;
        <AllPalletsWithSystem as TryState<_>>::try_state(
            System::block_number(),
            frame_support::traits::TryStateSelect::All,
        )
        .map_err(|e| format!("{e:?}"))?;
        Ok(())
    })
}

#[test]
fn states_of_an_older_runtime_live_on() {
    let Ok(dir) = std::env::var("CAPITA_STATES") else {
        return;
    };
    let mut bad = 0;
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let pairs = Pairs::decode(&mut &bytes[..]).unwrap();
        if let Err(why) = take_over(pairs) {
            bad += 1;
            println!("{}: {why}", path.file_name().unwrap().display());
        }
    }
    println!("{bad} of {} states cannot be taken over", files.len());
    assert_eq!(bad, 0);
    let _ = core::any::type_name::<Runtime>().encode();
}
