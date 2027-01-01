// Capita Money – capita-core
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

//! Life of an account: opening, verification, ladder step, status.
//!
//! Whenever something changes that the issuance rate depends on, everything
//! accrued so far is first accounted under the old conditions
//! (`carry_forward`). No change reaches back in time.

use alloc::vec;
use alloc::vec::Vec;

use crate::account::{AccountState, AccountStatus, CapRamp, IssuanceState, LoanState};
use crate::attributes::{Attestation, VerificationLevel};
use crate::errors::CoreError;
use crate::issuance::years::{self, step_stated, YearsOfLife};
use crate::issuance::{cap_at, carry_forward, effective_rate, level_at, take_birth};
use crate::params::{check_sequence, in_force_at, ClosedBalance, Params};
use crate::plan::{begin, next_op, require_active, require_settled, Plan};
use crate::ports::{BurnReason, Event, LedgerOp, PayoutDays, TierGate};
use crate::types::{AccountId, Amount, Balance, Rate, TierId, Timestamp};

/// Plans the opening of a new account: lowest ladder step, unverified. No
/// Capita before the first verification (rule 5 v0.33; the welcome gift
/// comes with it, ADR 0036).
pub fn plan_open(id: AccountId, params: &Params, now: Timestamp) -> Result<Plan, CoreError> {
    let first = params
        .ladder
        .first()
        .ok_or(CoreError::InvalidParams("ladder is empty"))?;
    let mut state = AccountState {
        id,
        person: None,
        status: AccountStatus::Active,
        opened_at: now,
        tier: first.id,
        tier_since: now,
        level: VerificationLevel(0),
        level_until: None,
        residence: None,
        born: None,
        welcome_gift_made: false,
        held_until: None,
        cap_ramp: CapRamp {
            from: Rate::new(params.caps.global_cap, params.caps.period)?,
            since: now,
        },
        issuance: IssuanceState {
            anchor: now,
            rate: Rate::ZERO,
            paid_since_anchor: Amount::ZERO,
            paid_until: now,
            last_claim: now,
            carried: Amount::ZERO,
            carried_ripe_at: now,
        },
        loan: LoanState::default(),
        demurrage_settled_at: now,
        demurrage_carry: 0,
        last_seen: now,
        next_op_seq: 0,
        revision: 1,
        years: YearsOfLife::default(),
    };
    state.issuance.rate = effective_rate(params, &state, now)?;
    let events = vec![Event::AccountOpened {
        account: id,
        at: now,
    }];
    Ok(Plan {
        state,
        ops: Vec::new(),
        events,
    })
}

/// Plans what follows from a statement of the identity provider.
///
/// - `attestation` `None`: the verification was revoked or never existed;
///   the account counts as unverified from `now`.
/// - Otherwise the account is bound to the person, and level, validity and
///   residence are taken over. `held_by_person` is the account the person
///   already holds, if any (`AccountStore::account_of`): one person, one
///   account.
///
/// A statement with `replaces` rebinds: an account bound to the identifier
/// named there is bound to the new one from now on (the person changed
/// name, or the identity services changed the secret of their person keys).
/// The host keeps the old identifier pointing at the account, so that
/// nobody can open a second account under it.
///
/// A move to another country restarts the seniority ramp from the cap
/// reached so far: to a poorer country the local cap applies at once, to a
/// richer one the difference is ramped up from the day of the move.
///
/// A statement with a date of birth starts issuance by age (ADR 0026): the
/// first one that verifies the account sets its one-time amount aside, and
/// birthdays count from `now`. The host pays the amount at once by planning
/// a claim right after. A date of birth after `now` is refused.
///
/// Offene Frage: A2b – details of residence and localisation. An attestation
/// without residence leaves a residence proven earlier untouched.
pub fn plan_attest(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    attestation: Option<&Attestation>,
    held_by_person: Option<AccountId>,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    if state.status == AccountStatus::Closed {
        return Err(CoreError::AccountNotActive(state.status));
    }
    let params = in_force_at(list, now)?;
    let Some(att) = attestation else {
        if level_at(state, now) != VerificationLevel(0) {
            carry_forward(&mut next, list, days, now)?;
        }
        next.level = VerificationLevel(0);
        next.level_until = None;
        return Ok(Plan::of(next));
    };
    if att.issued_at > now || att.expires_at.is_some_and(|end| end <= now) {
        return Err(CoreError::AttestationNotValid);
    }
    // A step (ADR 0120) says nothing about who somebody is.
    if step_stated(&att.attributes)?.is_some() {
        return Err(CoreError::AttestationNotValid);
    }
    // Bound to another identifier: only if this statement says that the
    // person was known under exactly that one before.
    if state
        .person
        .is_some_and(|p| p != att.person && att.replaces != Some(p))
    {
        return Err(CoreError::PersonMismatch);
    }
    if held_by_person.is_some_and(|other| other != state.id) {
        return Err(CoreError::DuplicatePerson);
    }
    let moved = match (state.residence, att.residence) {
        (Some(old), Some(new)) => old.country != new.country,
        (None, Some(_)) => true,
        (_, None) => false,
    };
    let born_changed = att.born.is_some_and(|born| state.born != Some(born));
    // The full payout may begin now (ADR 0120): birthdays before it are
    // accounted as what they were.
    let begins = state.years.until.is_none();
    if moved || born_changed || begins || level_at(state, now) != att.level {
        carry_forward(&mut next, list, days, now)?;
    }
    if state.residence.is_some() && moved {
        next.cap_ramp = CapRamp {
            from: Rate::new(cap_at(params, state, now)?, params.caps.period)?,
            since: now,
        };
    }
    next.person = Some(att.person);
    next.level = att.level;
    next.level_until = att.expires_at;
    if att.residence.is_some() {
        next.residence = att.residence;
    }
    if level_at(state, now) < params.issuance.min_level {
        years::resume(&mut next, now);
    }
    take_birth(&mut next, params, days, att.born, now)?;
    Ok(Plan::of(next))
}

/// The step a verification leads to: the highest one the level of the
/// account reaches and the gate has unlocked, if it is above its own
/// (ADR 0060). `None`: it stays where it is.
///
/// Only upwards: when a verification runs out or gets weaker, the lower
/// step counts by itself ([`crate::issuance::step_rate`]).
#[must_use]
pub fn step_reached(
    state: &AccountState,
    params: &Params,
    gate: &impl TierGate,
    now: Timestamp,
) -> Option<TierId> {
    let level = level_at(state, now);
    params
        .ladder
        .iter()
        .rev()
        .take_while(|step| step.id != state.tier)
        .find(|step| step.min_level <= level && gate.unlocked(step.id, now))
        .map(|step| step.id)
        .filter(|_| state.status == AccountStatus::Active)
}

/// Plans a move to another step of the ladder (up or down).
///
/// The step must exist, the verification level must reach it, and the gate
/// must have unlocked it (Offene Frage: B3 – default [`crate::ports::NoGate`]).
pub fn plan_set_tier(
    state: &AccountState,
    list: &[Params],
    days: &dyn PayoutDays,
    gate: &impl TierGate,
    to: TierId,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    require_active(state)?;
    let params = in_force_at(list, now)?;
    let step = params
        .ladder
        .iter()
        .find(|s| s.id == to)
        .ok_or(CoreError::UnknownTier)?;
    if step.min_level > level_at(state, now) {
        return Err(CoreError::LevelTooLow);
    }
    if !gate.unlocked(to, now) {
        return Err(CoreError::TierGated);
    }
    if to == state.tier {
        return Ok(Plan::of(next));
    }
    carry_forward(&mut next, list, days, now)?;
    next.tier = to;
    next.tier_since = now;
    let mut plan = Plan::of(next);
    plan.events.push(Event::TierChanged {
        account: state.id,
        from: state.tier,
        to,
        at: now,
    });
    Ok(plan)
}

/// Plans the return of a person whose account closed by itself after a long
/// time without a verification (rule 20): the account opens again, empty.
/// The years of life paid stay paid, and the time it was closed brings
/// nothing (rule 14). The host decides who may return, and plans what the
/// new statement of the identity service changes right after.
pub fn plan_reopen(
    state: &AccountState,
    list: &[Params],
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    if state.status != AccountStatus::Closed {
        return Err(CoreError::AccountNotActive(state.status));
    }
    let params = in_force_at(list, now)?;
    let mut next = begin(state, now)?;
    next.status = AccountStatus::Active;
    next.demurrage_settled_at = now;
    next.demurrage_carry = 0;
    next.issuance.anchor = now;
    next.issuance.paid_since_anchor = Amount::ZERO;
    next.issuance.paid_until = now;
    next.issuance.rate = effective_rate(params, &next, now)?;
    years::resume(&mut next, now);
    Ok(Plan {
        state: next,
        ops: Vec::new(),
        events: vec![Event::StatusChanged {
            account: state.id,
            from: state.status,
            to: AccountStatus::Active,
            at: now,
        }],
    })
}

/// Plans a change of the life-cycle state.
///
/// - Freezing by the authority sets aside what accrued so far; a frozen
///   account accrues nothing and cannot claim. Reopening restarts accrual
///   at `now`.
/// - A lock – by the holder, or while a stopped move waits for the second
///   check (rules diary 15, ADR 0028) – keeps spending and claiming shut
///   and leaves the entitlement alone: it accrues on, for the next claim
///   of whoever holds the account then.
/// - Closing is final. What was accrued or set aside lapses; a positive
///   balance is burnt if `closed_balance` says so. Recorded debt stays on
///   record.
///
/// Offene Frage: B5 – death, exit, duplicate: who may freeze or close, and
/// what happens to balance and debt. The defaults destroy nothing.
pub fn plan_set_status(
    state: &AccountState,
    balance: Balance,
    list: &[Params],
    days: &dyn PayoutDays,
    to: AccountStatus,
    now: Timestamp,
) -> Result<Plan, CoreError> {
    check_sequence(list)?;
    let mut next = begin(state, now)?;
    if state.status == AccountStatus::Closed {
        return Err(CoreError::AccountNotActive(state.status));
    }
    if to == state.status {
        return Ok(Plan::of(next));
    }
    let params = in_force_at(list, now)?;
    if state.status.accrues() && !to.accrues() {
        carry_forward(&mut next, list, days, now)?;
    }
    let mut ops = Vec::new();
    let mut events = vec![Event::StatusChanged {
        account: state.id,
        from: state.status,
        to,
        at: now,
    }];
    match to {
        AccountStatus::Active
        | AccountStatus::HolderFrozen
        | AccountStatus::Disputed
        | AccountStatus::Moving { .. } => {
            if !state.status.accrues() {
                // Nothing accrues for the time spent frozen by the authority.
                next.issuance.anchor = now;
                next.issuance.paid_since_anchor = Amount::ZERO;
                next.issuance.paid_until = now;
                next.issuance.rate = effective_rate(params, &next, now)?;
                years::resume(&mut next, now);
            }
        }
        AccountStatus::Frozen => {}
        AccountStatus::Closed => {
            next.issuance.carried = Amount::ZERO;
            // Nothing is left that could stay in the account, or come later
            // with a document: whoever comes back starts empty (ADR 0193).
            next.years.locked = Amount::ZERO;
            next.years.held = Amount::ZERO;
            let rest = balance.positive_part();
            if params.closed_balance == ClosedBalance::Burn && !rest.is_zero() {
                require_settled(state, params, now)?;
                ops.push(LedgerOp::Burn {
                    id: next_op(&mut next)?,
                    from: state.id,
                    amount: rest,
                    reason: BurnReason::AccountClosed,
                });
                events.push(Event::Burnt {
                    account: state.id,
                    amount: rest,
                    reason: BurnReason::AccountClosed,
                    at: now,
                });
            }
        }
    }
    next.status = to;
    Ok(Plan {
        state: next,
        ops,
        events,
    })
}
