// Capita Money – runtime of the test chain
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

//! The sudo key as the holders' pallet sees it (rule 43, ADR 0101).

use frame_support::traits::Contains;

use crate::{Runtime, RuntimeCall};

/// The one key the circle of holders replaces.
pub struct SudoKey;

impl pallet_capita_holders::MasterKey for SudoKey {
    fn exists() -> bool {
        pallet_sudo::Key::<Runtime>::exists()
    }
    fn retire() {
        pallet_sudo::Key::<Runtime>::kill();
    }
    fn forget_upgrade() {
        // The SDK has no function for it.
        let place = frame_support::storage::storage_prefix(b"System", b"AuthorizedUpgrade");
        frame_support::storage::unhashed::kill(&place);
    }
}

/// Nothing of the sudo pallet: root could make a new master key by it, or
/// speak as any account – and so accept and agree in the name of holders.
pub struct NotSudo;

impl Contains<RuntimeCall> for NotSudo {
    fn contains(call: &RuntimeCall) -> bool {
        matches!(call, RuntimeCall::Sudo(_))
    }
}
