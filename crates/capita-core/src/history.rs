// Capita Money – the rules of money, shared by every host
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

//! How far back an account needs the rules, and how an account that slept
//! across many versions of them catches up (ADR 0043).
//!
//! Every version of the rules is kept: with the claim window off nothing
//! lapses, so a claim may reach back across any number of them. A host
//! loads only the versions in force from the moment the accounts of a
//! call reach back to ([`reaches_back_to`]) – at most
//! [`MAX_VERSIONS_PER_CALL`]. An account that reaches back further catches
//! up first, version window by version window ([`plan_catch_up`]): that
//! changes nothing it is entitled to or owes, only when it is accounted.

use crate::account::{AccountState, AccountStatus};
use crate::demurrage;
use crate::errors::CoreError;
use crate::issuance::{accrue_span, lapse, set_aside};
use crate::params::{check_sequence, Params};
use crate::plan::{begin, Plan};
use crate::ports::PayoutDays;
use crate::types::Timestamp;

/// Most versions of the rules one call loads: those in force from the
/// moment its accounts reach back to, up to now.
pub const MAX_VERSIONS_PER_CALL: u32 = 16;

/// Most versions enacted ahead of time that are not in force yet. Every
/// call reads them on its way back to the version in force.
pub const MAX_PENDING_VERSIONS: u32 = 4;

/// The earliest moment whose rules a call on `state` at `now` needs: where
/// its issuance was accounted up to, if the call accounts what the account
/// is entitled to (`accounted`: a claim, a change of its verification,
/// step or status) and it accrues; where its demurrage was settled, if
/// demurrage is charged now (`charging`). A closed account needs none but
/// the rules of `now`.
pub fn reaches_back_to(
    state: &AccountState,
    accounted: bool,
    charging: bool,
    now: Timestamp,
) -> Timestamp {
    let mut t = now;
    if state.status == AccountStatus::Closed {
        return t;
    }
    if accounted && state.status.accrues() {
        t = t.min(state.issuance.paid_until);
    }
    if charging {
        t = t.min(state.demurrage_settled_at);
    }
    t
}

/// Plans the catch-up of an account up to `upto`, the start of a version of
/// the rules (or `now`): what a call at `now` would account across the time
/// before `upto`, accounted already – nothing more, nothing less.
///
/// - Demurrage, if `current` (the rules in force at `now`) charges it: the
///   account is settled up to `upto`, version by version, exactly as one
///   settlement now would charge that time – nothing moved on the account
///   since (every payment settles first).
/// - Issuance, if the account accrues: with the claim window of `current`
///   off, what accrued up to `upto` – but not later than `now` minus the
///   ripening of `current`, as a claim now would – is set aside, ripe one
///   ripening after that moment, so a claim from now on mints it. With a
///   claim window, the time any claim from now on would let lapse is
///   accounted as lapsed.
///
/// `list`: the versions in force from the moment the account reaches back
/// to up to `upto`.
pub fn plan_catch_up(
    state: &AccountState,
    balance: crate::types::Balance,
    list: &[Params],
    current: &Params,
    days: &dyn PayoutDays,
    upto: Timestamp,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    if state.status == AccountStatus::Closed {
        return Err(CoreError::AccountNotActive(state.status));
    }
    let starts_a_version = list.iter().any(|p| p.valid_from == upto);
    if upto > now || !(upto == now || starts_a_version) {
        return Err(CoreError::OutOfRange(
            "catch-up only up to the start of a version or now",
        ));
    }

    let mut charged = crate::types::Amount::ZERO;
    if !current.demurrage.rate.is_zero() && next.demurrage_settled_at < upto {
        charged = demurrage::settle_to(&mut next, balance, list, upto)?;
        if upto < now {
            // One settlement now would start the next version afresh.
            next.demurrage_carry = 0;
        }
    }

    if state.status.accrues() {
        if let Ok(horizon) = now.checked_sub(current.ripening) {
            let target = upto.min(horizon);
            if current.claim_window.is_zero() {
                let accrued = accrue_span(&next, next.issuance, list, days, target)?;
                next.issuance = accrued.issuance;
                next.years = accrued.years;
                set_aside(&mut next, current, accrued.amount, target)?;
            } else if let Ok(gone) = horizon.checked_sub(current.claim_window) {
                let start = target.min(gone);
                if start > next.issuance.paid_until {
                    let mut iss = next.issuance;
                    lapse(&next, &mut iss, list, start)?;
                    next.issuance = iss;
                }
            }
        }
    }

    let mut plan = Plan::of(next);
    demurrage::burn(&mut plan, charged, now)?;
    Ok(plan)
}
