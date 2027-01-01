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

//! Cards with a PIN for people without a phone (task 2.9, ADR 0195; rules
//! `card.*`).
//!
//! Wiring only. `pallet-capita-keys` checks what a card signed and through
//! whose phone; here stands whose phone may do that, and what a card may do.

use frame_support::weights::Weight;

use crate::{configs::CardOn, AccountId, Family, Runtime, RuntimeCall};

/// The cards for the keys pallet.
pub struct Cards;

impl pallet_capita_keys::Cards<AccountId, RuntimeCall> for Cards {
    /// A card opens an account, is verified, moves, claims, pays and gives
    /// its word for somebody. It does not vote (the voting secret cannot lie
    /// on it), sell, chat or change keys.
    fn check(
        carrier: &AccountId,
        call: &RuntimeCall,
    ) -> Result<u64, pallet_capita_keys::CardRefusal> {
        use pallet_capita_keys::CardRefusal::{NotACarrier, NotForCards, Off};
        if !CardOn::get() {
            return Err(Off);
        }
        let carries = if capita_rules::alpha::CARD_MEMBERS_CARRY {
            crate::family::level(carrier) >= capita_rules::alpha::DOCUMENT_LEVEL
        } else {
            Family::is_helper(carrier)
        };
        if !carries {
            return Err(NotACarrier);
        }
        match call {
            RuntimeCall::Capita(pallet_capita::Call::transfer { amount, .. }) => Ok(amount.cents()),
            RuntimeCall::Capita(
                pallet_capita::Call::open { .. } | pallet_capita::Call::claim { .. },
            )
            | RuntimeCall::Credential(
                pallet_capita_credential::Call::present { .. }
                | pallet_capita_credential::Call::prove { .. }
                | pallet_capita_credential::Call::request_move { .. }
                | pallet_capita_credential::Call::stop_move { .. }
                | pallet_capita_credential::Call::complete_move { .. },
            )
            | RuntimeCall::Family(pallet_capita_family::Call::vouch { .. }) => Ok(0),
            _ => Err(NotForCards),
        }
    }

    /// The switch, the family and role of the carrier, their account.
    fn weight() -> Weight {
        <Runtime as frame_system::Config>::DbWeight::get().reads(6)
    }
}
