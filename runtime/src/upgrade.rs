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
//!
//! What takes more than one block (task 2.89, ADR 0170) is rehearsed on a
//! made-up chain of 100 000 people, with an interruption in the middle.

use std::path::{Path, PathBuf};

use codec::Decode as _;
use frame_support::migrations::{FailedMigrationHandler as _, MultiStepMigrator as _};
use frame_support::traits::{GetStorageVersion as _, StorageVersion, TryDecodeEntireStorage as _};
use frame_support::traits::{TryState, TryStateSelect};

use crate::updates::{Failed, Halt, Paused};
use crate::{chaos, AllPalletsWithSystem, Capita, Executive, Runtime, System, Updates};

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

/// The update, and the blocks its conversions take; answers how many.
fn update() -> u32 {
    Executive::execute_on_runtime_upgrade();
    let mut blocks = 0;
    while Updates::ongoing() {
        Updates::step();
        blocks += 1;
    }
    System::reset_events();
    blocks
}

fn take_over(path: &Path) -> Result<(), String> {
    storage(path).execute_with(|| {
        update();
        everything_is_read()?;
        if Capita::on_chain_storage_version() != Capita::in_code_storage_version() {
            return Err("the version of the records was not raised".into());
        }
        // A second update changes nothing.
        let before = sp_io::storage::root(sp_core::storage::StateVersion::V1);
        update();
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
        update();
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
    let mut members = 0;
    for name in ["states/32/storm-1.state", "states/32/storm-2.state"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        storage(&path).execute_with(|| {
            assert_eq!(Capita::on_chain_storage_version(), StorageVersion::new(1));
            let balances: Vec<_> = Balances::<Runtime>::iter().collect();
            update();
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

/// Whose verification had run out before the update has a day from then on,
/// the ledger closes nothing while the rule is off, and closes them once it
/// is on and their time is up (ADR 0193).
#[test]
fn who_ran_out_before_the_update_has_a_day_after_it() {
    use capita_core::account::AccountStatus;
    use pallet_capita::{ClosedUntil, LapsedMembers, LapsedOn, Rested};
    let (mut found, mut closed) = (0, 0);
    for name in ["states/44/storm-1.state", "states/44/storm-2.state"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        storage(&path).execute_with(|| {
            assert_eq!(Capita::on_chain_storage_version(), StorageVersion::new(4));
            let before: Vec<_> = LapsedMembers::<Runtime>::iter_keys().collect();
            update();
            assert_eq!(LapsedMembers::<Runtime>::iter().count(), before.len());
            let last = ClosedUntil::<Runtime>::get().unwrap();
            for id in &before {
                let day = LapsedMembers::<Runtime>::get(id).unwrap();
                let born = pallet_capita::Accounts::<Runtime>::get(id).unwrap().born;
                let grown = born
                    .and_then(|born| born.birthday(18)?.day_number())
                    .unwrap_or(0); // before 1970
                assert!(day <= last + 1 || day == grown, "{day} after {last}");
                assert!(LapsedOn::<Runtime>::contains_key(day, id));
            }
            found += before.len();
            chaos::pass(30 * 86_400);
            assert_eq!(Rested::<Runtime>::iter().count(), 0, "off");
            crate::configs::CloseAfter::set(&31);
            for _ in 0..4 {
                chaos::pass(30 * 86_400);
                chaos::holds().unwrap();
            }
            let today = ClosedUntil::<Runtime>::get().unwrap() + 1;
            for id in &before {
                if Rested::<Runtime>::contains_key(id) {
                    closed += 1;
                    continue;
                }
                // Whoever is still open has a reason.
                let state = pallet_capita::Accounts::<Runtime>::get(id).unwrap();
                let who = crate::AccountId::from(id.0);
                let day = LapsedMembers::<Runtime>::get(id);
                let child = state.born.is_some_and(|born| {
                    let last = capita_core::types::Date::from_day_number(today).unwrap();
                    born.age_on(last) < 19
                });
                let held = <crate::kudos::Holders as pallet_capita::Holds>::promised(id);
                let kept = child
                    || held
                    || crate::Family::leads(&who)
                    || !matches!(
                        state.status,
                        AccountStatus::Active | AccountStatus::HolderFrozen
                    );
                assert!(kept, "{day:?} of {today}: {state:?}");
            }
        });
    }
    assert!(found > 2 && closed > 0, "{closed} of {found}");
}

// ------------------------------------------- more people than one block converts

mod many {
    use capita_core::account::AccountState;
    use capita_core::types::{AccountId as CoreId, Amount, Balance, PersonId, Timestamp};
    use codec::Encode as _;
    use frame_support::traits::{Get as _, Hooks as _};
    use pallet_capita::{Accounts, AgeCounts, Balances, BirthdayCohorts, Members, PersonAccount};
    use sp_consensus_aura::{Slot, AURA_ENGINE_ID};
    use sp_runtime::traits::Header as _;
    use sp_runtime::{Digest, DigestItem, ExtrinsicInclusionMode};

    use super::*;
    use crate::{Header, RuntimeCall, UncheckedExtrinsic, SLOT_DURATION};

    /// `CAPITA_PEOPLE` tries others.
    fn people() -> u32 {
        std::env::var("CAPITA_PEOPLE").map_or(100_000, |n| n.parse().unwrap())
    }

    fn made_up(n: u32) -> CoreId {
        CoreId(sp_io::hashing::blake2_256(
            &[b"made up", &n.to_le_bytes()[..]].concat(),
        ))
    }

    /// The account in the form before ADR 0120: the same without its last
    /// field.
    fn old_form(state: &AccountState) -> Vec<u8> {
        let mut bytes = state.encode();
        bytes.truncate(bytes.len() - state.years.encode().len());
        bytes
    }

    /// A chain of runtime 32 with `people` more members, each with a Capita
    /// or two. The verification of every tenth ran out.
    fn crowded(people: u32) -> sp_io::TestExternalities {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("states/32/storm-1.state");
        // What a member looks like, seen with the eyes of today.
        let (who, model) = storage(&path).execute_with(|| {
            update();
            Members::<Runtime>::iter_keys()
                .filter_map(|id| Accounts::<Runtime>::get(id).map(|state| (id, state)))
                .find(|(_, state)| {
                    state.person.is_some() && state.born.is_some() && state.loan.lender.is_none()
                })
                .unwrap()
        });
        let mut ext = storage(&path);
        ext.execute_with(|| {
            assert_eq!(Capita::on_chain_storage_version(), StorageVersion::new(1));
            let (now, born) = (Capita::now().secs(), model.born.unwrap());
            assert_eq!(Members::<Runtime>::get(who), Some(born));
            let mut minted = 0;
            for n in 0..people {
                let id = made_up(n);
                let person = PersonId(id.0);
                let until = if n % 10 == 0 {
                    now - 86_400
                } else {
                    now + 86_400 * u64::from(30 + n % 700)
                };
                let state = AccountState {
                    id,
                    person: Some(person),
                    level_until: Some(Timestamp::from_secs(until)),
                    held_until: None,
                    ..model.clone()
                };
                let key = Accounts::<Runtime>::hashed_key_for(id);
                sp_io::storage::set(&key, &old_form(&state));
                let cents = 100 + n % 100;
                minted += u128::from(cents);
                Balances::<Runtime>::insert(id, Balance::from_cents(i64::from(cents)));
                PersonAccount::<Runtime>::insert(person, id);
                Members::<Runtime>::insert(id, born);
            }
            pallet_capita::VerifiedMembers::<Runtime>::mutate(|all| *all += u64::from(people));
            BirthdayCohorts::<Runtime>::mutate((born.month(), born.day()), born.year(), |all| {
                *all += people;
            });
            let last = pallet_capita::ClosedUntil::<Runtime>::get().unwrap();
            let last = capita_core::types::Date::from_day_number(last).unwrap();
            AgeCounts::<Runtime>::mutate(born.age_on(last), |all| *all += people);
            pallet_capita::TotalSupply::<Runtime>::mutate(|all| *all += minted);
            pallet_capita::PublicTotals::<Runtime>::mutate(|totals| totals.issued += minted);
        });
        ext.commit_all().unwrap();
        ext
    }

    /// The next block, as a writer makes it, `secs` after the last one;
    /// answers what it takes and what weight it has.
    fn block(ext: &mut sp_io::TestExternalities, secs: u64) -> (ExtrinsicInclusionMode, u64) {
        let done = ext.execute_with(|| {
            let now = (Capita::now().secs() + secs) * 1_000 / SLOT_DURATION * SLOT_DURATION;
            let slot = Slot::from(now / SLOT_DURATION);
            let digest = Digest {
                logs: vec![DigestItem::PreRuntime(AURA_ENGINE_ID, slot.encode())],
            };
            let number = System::block_number() + 1;
            let header = Header::new(
                number,
                Default::default(),
                Default::default(),
                System::parent_hash(),
                digest,
            );
            let mode = Executive::initialize_block(&header);
            let clock = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now });
            Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(clock))
                .unwrap()
                .unwrap();
            Executive::inherents_applied();
            crate::Writers::on_finalize(number);
            pallet_timestamp::Pallet::<Runtime>::on_finalize(number);
            pallet_aura::Pallet::<Runtime>::on_finalize(number);
            pallet_grandpa::Pallet::<Runtime>::on_finalize(number);
            let used = System::block_weight().total().ref_time();
            (mode, used)
        });
        ext.commit_all().unwrap();
        done
    }

    /// The same chain on a node that was stopped and started again.
    fn restarted(ext: &mut sp_io::TestExternalities) -> sp_io::TestExternalities {
        let pairs: Pairs = ext.execute_with(|| {
            let mut pairs = Vec::new();
            let mut at = Vec::new();
            while let Some(key) = sp_io::storage::next_key(&at) {
                pairs.push((key.clone(), sp_io::storage::get(&key).unwrap().to_vec()));
                at = key;
            }
            pairs
        });
        let mut storage = sp_runtime::Storage::default();
        storage.top.extend(pairs);
        sp_io::TestExternalities::new(storage)
    }

    fn payment() -> RuntimeCall {
        RuntimeCall::Capita(pallet_capita::Call::transfer {
            to: made_up(2).0.into(),
            amount: Amount::from_cents(1),
        })
    }

    fn sent(call: RuntimeCall) -> Result<(), sp_runtime::DispatchError> {
        use sp_runtime::traits::Dispatchable as _;
        call.dispatch(crate::RuntimeOrigin::signed(made_up(1).0.into()))
            .map(|_| ())
            .map_err(|e| e.error)
    }

    /// 100 000 members, a day that ends in the middle, a node that restarts,
    /// a block thrown away: nobody loses anything, and no block is overfull.
    #[test]
    fn a_crowd_is_converted_over_many_blocks() {
        let people = people();
        let mut ext = crowded(people);
        let (supply, day) = ext.execute_with(|| {
            (
                pallet_capita::TotalSupply::<Runtime>::get(),
                pallet_capita::ClosedUntil::<Runtime>::get(),
            )
        });
        let limit = crate::configs::RuntimeBlockWeights::get()
            .max_block
            .ref_time();
        let mut blocks = 0;
        loop {
            // The clock passes midnight while the records are converted.
            let secs = if blocks == 2 { 86_400 } else { 6 };
            let started = std::time::Instant::now();
            let (mode, used) = block(&mut ext, secs);
            blocks += 1;
            assert!(mode == ExtrinsicInclusionMode::OnlyInherents);
            assert!(used <= limit, "block {blocks} claims {used} of {limit}");
            if std::env::var_os("CAPITA_SHOW").is_some() {
                println!(
                    "block {blocks}: claims {} ms, took {:?}",
                    used / 1_000_000_000,
                    started.elapsed()
                );
            }
            if blocks == 3 {
                ext = restarted(&mut ext);
                // A block nobody built upon: the next one does the same again.
                let thrown = ext.execute_with(|| {
                    let root = || sp_io::storage::root(sp_core::storage::StateVersion::V1);
                    sp_io::storage::start_transaction();
                    Updates::step();
                    let first = root();
                    sp_io::storage::rollback_transaction();
                    sp_io::storage::start_transaction();
                    Updates::step();
                    let second = root();
                    sp_io::storage::rollback_transaction();
                    first == second
                });
                assert!(thrown);
            }
            let ongoing = ext.execute_with(|| {
                if !Updates::ongoing() {
                    return false;
                }
                // Meanwhile: no payment, no day closed.
                assert!(Paused::get());
                assert_eq!(
                    sent(payment()),
                    Err(frame_system::Error::<Runtime>::CallFiltered.into())
                );
                assert_eq!(pallet_capita::ClosedUntil::<Runtime>::get(), day);
                true
            });
            if !ongoing {
                break;
            }
        }
        println!("{people} members: {blocks} blocks");
        assert!(people < 50_000 || blocks > 5, "{blocks} blocks");
        // The first block afterwards takes everything again. The day that
        // ended meanwhile closes once those whose verification ran out are
        // off the counts, as after a halt.
        let mut after = 0;
        while !ext.execute_with(Capita::ready) {
            let (mode, used) = block(&mut ext, 6);
            after += 1;
            assert!(mode == ExtrinsicInclusionMode::AllExtrinsics);
            assert!(
                used <= limit && after < 50 + people / 400,
                "{after} blocks, {used}"
            );
        }
        println!("{after} more until everybody can pay");
        ext.execute_with(|| {
            assert!(!Paused::get());
            assert!(pallet_capita::ClosedUntil::<Runtime>::get() > day);
            assert_eq!(
                Capita::on_chain_storage_version(),
                Capita::in_code_storage_version()
            );
            assert_eq!(pallet_capita::TotalSupply::<Runtime>::get(), supply);
            for n in (0..people).step_by(997) {
                let id = made_up(n);
                let state = Accounts::<Runtime>::get(id).unwrap();
                assert_eq!(state.person, Some(PersonId(id.0)));
                let cents = i64::from(100 + n % 100);
                assert_eq!(Balances::<Runtime>::get(id).cents(), cents);
                assert_eq!(Members::<Runtime>::contains_key(id), n % 10 != 0);
            }
            assert_eq!(sent(payment()), Ok(()));
            System::reset_events();
            everything_is_read().unwrap();
        });
    }

    /// A conversion that fails: the chain stays closed for the members and
    /// open for the authority, whose next update goes on where it stopped.
    #[test]
    fn a_failed_conversion_waits_for_a_repair() {
        // Two blocks are enough for a part of them.
        let mut ext = crowded(12_000);
        block(&mut ext, 6);
        ext.execute_with(|| {
            assert!(Updates::ongoing());
            // What `pallet-migrations` does when a step fails (with
            // `try-runtime` it panics instead).
            assert!(matches!(
                Halt::failed(Some(1)),
                frame_support::migrations::FailedMigrationHandling::ForceUnstuck
            ));
            pallet_migrations::Cursor::<Runtime>::kill();
        });
        let (mode, _) = block(&mut ext, 86_400);
        assert!(mode == ExtrinsicInclusionMode::AllExtrinsics);
        ext.execute_with(|| {
            assert!(Paused::get() && !Capita::ready());
            let refused = Err(frame_system::Error::<Runtime>::CallFiltered.into());
            assert_eq!(sent(payment()), refused);
            // Whose account is not readable cannot open it anew.
            assert_eq!(sent(pallet_capita::Call::open {}.into()), refused);
            let paid = UncheckedExtrinsic::new_bare(payment());
            assert_eq!(
                crate::updates::refused(&paid),
                Some(
                    sp_runtime::transaction_validity::InvalidTransaction::Custom(
                        crate::updates::UPDATING
                    )
                )
            );
            // The authority is heard, and brings another runtime.
            let remark = frame_system::Call::remark { remark: Vec::new() };
            let repair = pallet_sudo::Call::sudo {
                call: Box::new(remark.into()),
            };
            assert!(
                crate::updates::refused(&UncheckedExtrinsic::new_bare(repair.into())).is_none()
            );
            // Without the master key the circle names the program and anybody
            // brings it: that has to get in too.
            let program = vec![1, 2, 3];
            System::authorize_upgrade(
                crate::RuntimeOrigin::root(),
                sp_core::hashing::blake2_256(&program).into(),
            )
            .unwrap();
            let bring =
                |code| RuntimeCall::from(frame_system::Call::apply_authorized_upgrade { code });
            let brought = UncheckedExtrinsic::new_bare(bring(program.clone()));
            assert!(crate::updates::refused(&brought).is_none());
            let taken = |code| {
                <System as sp_runtime::traits::ValidateUnsigned>::validate_unsigned(
                    sp_runtime::transaction_validity::TransactionSource::External,
                    &frame_system::Call::apply_authorized_upgrade { code },
                )
            };
            assert!(taken(program).is_ok() && taken(vec![4]).is_err());
            // Another call of the same part of the chain stays out.
            assert_eq!(
                sent(frame_system::Call::remark { remark: Vec::new() }.into()),
                refused
            );
            System::set_block_number(System::block_number() + 1);
            update();
            assert!(!Failed::exists() && !Paused::get());
            Capita::catch_up_days();
            System::reset_events();
            everything_is_read().unwrap();
            assert_eq!(sent(payment()), Ok(()));
        });
    }
}
