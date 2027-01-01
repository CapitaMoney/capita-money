// Capita Money – capita-runtime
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

//! An account closes by itself long after the last verification of its
//! person, who may come back (ADR 0193): with whole blocks and signed
//! transactions.

use capita_core::account::AccountStatus;
use capita_core::types::{Date, PersonId};

use super::*;
use crate::configs::CloseAfter;

const DAY: u64 = 86_400;

fn stands(who: Sr25519Keyring) -> Option<AccountStatus> {
    Capita::status_of(&core_id(who))
}

fn holder(person: Sr25519Keyring) -> Option<PersonId> {
    pallet_capita::Accounts::<Runtime>::get(core_id(person)).and_then(|state| state.person)
}

/// A claim about Charlie, the person, for the key `subject`.
fn about_charlie(subject: Sr25519Keyring, serial: u8, days: u64) -> Claim {
    Claim {
        subject_ref: claim(Charlie, 2, 1, 1).subject_ref,
        born: Date::new(1990, 5, 17).ok(),
        ..claim(subject, 2, serial, days)
    }
}

#[test]
fn an_account_closes_by_itself_and_its_person_comes_back() {
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        CloseAfter::set(&100);
        start_block(1, 0);
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        assert_ok!(run(
            Charlie,
            1,
            present(about_charlie(Charlie, 1, 365), None)
        ));
        end_block();
        start_block(2, 30 * DAY);
        assert_ok!(run(Charlie, 2, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), 100, "the welcome gift");
        end_block();

        start_block(3, 464 * DAY);
        assert_eq!(stands(Charlie), Some(AccountStatus::Active));
        assert_eq!(balance(Charlie), 100);
        end_block();
        start_block(4, 466 * DAY);
        assert_eq!(stands(Charlie), Some(AccountStatus::Closed));
        assert_eq!(balance(Charlie), 0);
        end_block();

        // With the same key.
        start_block(5, 500 * DAY);
        assert_ok!(run(
            Charlie,
            3,
            present(about_charlie(Charlie, 2, 30), None)
        ));
        assert_eq!(stands(Charlie), Some(AccountStatus::Active));
        assert_eq!(balance(Charlie), 0, "the gift came once");
        end_block();

        // And again, years later, with a new one.
        start_block(6, 700 * DAY);
        assert_eq!(stands(Charlie), Some(AccountStatus::Closed));
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let person = holder(Charlie);
        assert!(person.is_some());
        // As for every new key: a check without a face is not enough.
        let weak = Claim {
            level: VerificationLevel(1),
            ..about_charlie(Dave, 3, 365)
        };
        assert_eq!(
            run(Dave, 1, present(weak.clone(), None)),
            Err(pallet_capita_credential::Error::<Runtime>::LevelTooLow.into())
        );
        let document = Claim {
            level: VerificationLevel(capita_rules::alpha::DOCUMENT_LEVEL),
            ..weak
        };
        assert_ok!(run(Dave, 2, present(document, None)));
        assert_eq!(holder(Dave), person);
        assert_eq!(stands(Dave), Some(AccountStatus::Active));
        assert_eq!(stands(Charlie), Some(AccountStatus::Closed));
        end_block();
        // Whoever moved away has no account any more; the new key is one.
        start_block(7, 701 * DAY);
        assert!(run(Dave, 3, pallet_capita::Call::claim {}).is_ok());
        assert_eq!(balance(Dave), 0);
        end_block();
    });
}
