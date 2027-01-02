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

//! No fees: who may send what, free (rules diary 32,
//! `docs/adr/0029-free-quota-instead-of-fees.md`).
//!
//! Wiring only. `pallet-capita-quota` counts; this file tells it who a
//! sender is and what a key without a person may send, and puts it at the
//! two ways into the chain: the nonce check of signed transactions
//! (`crate::nonce`) and the actions of device keys (`pallet-capita-keys`,
//! [`KeysGate`]). The third way, the voucher of a euro door, needs no
//! quota: each payment in euro redeems once.

use capita_core::quota::Sender;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionPriority};

use crate::{AccountId, Capita, Family, Holders, Quota, Runtime, RuntimeCall};

/// Who stands behind a key, and what a key without a person may send.
pub struct WhoSends;

impl pallet_capita_quota::Senders<AccountId, RuntimeCall> for WhoSends {
    /// - The key of the authority (sudo on the test chains) is the one
    ///   service: it keeps the lists and the rules, and is not counted.
    /// - A holder (ADR 0101), or somebody appointed to be one, counts as a
    ///   person for the calls of that duty and for nothing else.
    /// - A seller without an ID who answers a purchase (ADR 0153) sends as
    ///   often as a person, counted apart.
    ///   So does who takes part in a quarrel (ADR 0196).
    /// - A helper who passes on what a card signed (ADR 0195) does so as
    ///   often as a person, counted apart: a village does not use up what
    ///   the helper has for themselves. The card's account is counted too.
    /// - An account bound to a person – verified once by a document check –
    ///   is that person, also while its claim has lapsed or it is locked:
    ///   one person, one quota.
    /// - Everything else is a key nobody stands behind.
    fn sender(who: &AccountId, call: Option<&RuntimeCall>) -> Sender {
        let duty = matches!(
            call,
            Some(RuntimeCall::Holders(
                pallet_capita_holders::Call::accept { .. }
                    | pallet_capita_holders::Call::propose { .. }
                    | pallet_capita_holders::Call::agree { .. }
                    | pallet_capita_holders::Call::take_back { .. }
                    | pallet_capita_holders::Call::run { .. }
            ))
        );
        if pallet_sudo::Key::<Runtime>::get().as_ref() == Some(who) {
            Sender::Service
        } else if matches!(
            call,
            Some(RuntimeCall::Keys(pallet_capita_keys::Call::carry { .. }))
        ) && Family::is_helper(who)
        {
            Sender::Answer
        } else if (duty && Holders::is_known(who)) || Capita::has_person(&Capita::id(who.clone())) {
            Sender::Person
        } else if call
            .is_some_and(|call| answers_a_buyer(who, call) || crate::deciders::quarrels(who, call))
        {
            Sender::Answer
        } else {
            Sender::NewKey
        }
    }

    /// "Open an account and present its claim": open the account, present
    /// the claim or prove a verification step (ADR 0120), and – a lost key – ask for the move of the account,
    /// withdraw that, complete it after the waiting time. Nothing else: no
    /// payment, no second device, no remark. (Verification is no longer
    /// paid in Capita: rule 5 v0.33, ADR 0036.) While
    /// `market.corner.without_id` is on: also hand in works for the 1-cent
    /// corner, say whose they are, and sell them together.
    fn open_to_new_keys(call: &RuntimeCall) -> bool {
        let sells = matches!(
            call,
            RuntimeCall::Works(
                pallet_capita_works::Call::offer { .. }
                    | pallet_capita_works::Call::offer_many { .. }
                    | pallet_capita_works::Call::object { .. }
                    | pallet_capita_works::Call::pack { .. }
            )
        );
        if sells {
            return crate::configs::MarketWithoutId::get();
        }
        matches!(
            call,
            RuntimeCall::Capita(pallet_capita::Call::open { .. })
                | RuntimeCall::Credential(
                    pallet_capita_credential::Call::present { .. }
                        | pallet_capita_credential::Call::prove { .. }
                        | pallet_capita_credential::Call::request_move { .. }
                        | pallet_capita_credential::Call::stop_move { .. }
                        | pallet_capita_credential::Call::complete_move { .. }
                )
        )
    }
}

/// Whether `call` is the seller's part of a running sale of `who`: once
/// „sent", or giving the Capita back. Each needs a buyer first.
fn answers_a_buyer(who: &AccountId, call: &RuntimeCall) -> bool {
    use capita_core::escrow::Stage;
    use pallet_capita_market::{Call, Purchases};
    let (number, sent) = match call {
        RuntimeCall::Market(Call::sent { number }) => (number, true),
        RuntimeCall::Market(Call::give_back { number }) => (number, false),
        _ => return false,
    };
    Purchases::<Runtime>::get(number).is_some_and(|sale| {
        let waits = if sent {
            sale.stage == Stage::Waiting
        } else {
            sale.stage.open()
        };
        waits && Capita::resolve(sale.seller) == Capita::id(who.clone())
    })
}

/// The quota at the actions of device keys.
pub struct KeysGate;

impl pallet_capita_keys::Gate<AccountId, RuntimeCall> for KeysGate {
    fn check(
        who: &AccountId,
        call: &RuntimeCall,
        in_block: bool,
    ) -> Result<TransactionPriority, InvalidTransaction> {
        Quota::check(who, call, in_block)
    }

    fn spend(who: &AccountId, call: &RuntimeCall) -> Result<(), InvalidTransaction> {
        Quota::spend(who, call)
    }
}
