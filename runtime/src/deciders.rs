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

//! Who decides on this chain (task 7.7, ADR 0191): the rules of
//! `deciders.*`, what can be decided, and among whom lots are drawn.
//!
//! The four places where somebody decides stay as they are, with the
//! authority as the one who does. A decision of the board or of a jury is
//! carried out here in its name.

use alloc::vec;
use alloc::vec::Vec;

use capita_ballot::Point;
use capita_core::account::AccountStatus;
use capita_core::escrow::{Stage as SaleStage, Verdict as SaleVerdict};
use capita_core::types::AccountId as CoreId;
use capita_goods::case::{Case as WorkCase, Stage as WorkStage, Verdict as WorkVerdict};
use capita_goods::sanction::Action;
use capita_rules::alpha;
use frame_support::dispatch::GetDispatchInfo as _;
use frame_support::weights::Weight;
use frame_system::RawOrigin;
use pallet_capita_ballot::CouncilState;
use pallet_capita_deciders::{Look, Rules, Shift, Subject};
use sp_runtime::{DispatchError, DispatchResult};

use crate::configs::ShiftBlocks;
use crate::{
    AccountId, Ballot, Capita, Credential, Deciders, Market, Runtime, RuntimeCall, RuntimeOrigin,
    Works, SLOT_DURATION,
};

/// The rules of `deciders.*` in `rules/alpha.toml`; times in whole shifts.
#[must_use]
pub fn rules() -> Rules {
    let shift = u64::from(ShiftBlocks::get())
        .saturating_mul(SLOT_DURATION)
        .checked_div(1000)
        .unwrap_or(1)
        .max(1);
    let shifts = |secs: u64| Shift::try_from(secs.div_ceil(shift)).unwrap_or(Shift::MAX);
    Rules {
        on: alpha::DECIDERS_ON,
        jury_from: alpha::DECIDERS_JURY_FROM,
        seats: alpha::DECIDERS_JURY_SEATS,
        answer_within: shifts(alpha::DECIDERS_ANSWER_WITHIN.secs()),
        wait_for_lot: shifts(alpha::DECIDERS_WAIT_FOR_LOT.secs()),
        count_within: shifts(alpha::DECIDERS_COUNT_WITHIN.secs()),
        redraws: alpha::DECIDERS_REDRAWS,
        min_secrets: alpha::DECIDERS_FEWEST_SECRETS,
        draws_per_shift: alpha::DECIDERS_DRAWS_PER_SHIFT,
        open_per_person: alpha::DECIDERS_OPEN_PER_PERSON,
    }
}

/// A case about a work: its seller, whoever has it in the registry, and
/// whoever reported it.
fn about(case: &WorkCase) -> Look<AccountId> {
    let mut parties = vec![AccountId::from(case.seller.0)];
    if let Some(work) = pallet_capita_works::Works::<Runtime>::get(case.item) {
        if work.seller != case.seller {
            parties.push(AccountId::from(work.seller.0));
        }
    }
    parties.extend(case.stage.finder().map(|finder| AccountId::from(finder.0)));
    Look {
        parties,
        answers: 3,
        board_only: false,
    }
}

/// What can be decided, and what follows.
pub struct Quarrels;

impl pallet_capita_deciders::Subjects<AccountId> for Quarrels {
    fn look(subject: &Subject<AccountId>) -> Option<Look<AccountId>> {
        let account = |id: CoreId| AccountId::from(id.0);
        match subject {
            // 0 = the seller is paid, 1 = the buyer gets the Capita back,
            // 2 = and it goes on the seller's record
            Subject::Sale(number) => {
                let sale = pallet_capita_market::Purchases::<Runtime>::get(number)?;
                (sale.stage == SaleStage::Complained).then(|| Look {
                    parties: vec![account(sale.buyer), account(sale.seller)],
                    answers: 3,
                    board_only: false,
                })
            }
            // 0 = the seller's own, 1 = an honest mistake, 2 = stolen
            Subject::Work(number) => {
                let case = pallet_capita_works::Cases::<Runtime>::get(number)?;
                matches!(case.stage, WorkStage::Objected | WorkStage::Disputed { .. })
                    .then(|| about(&case))
            }
            // The same answers; 0 and 1 take the violation back.
            Subject::Late(number) => {
                let case = pallet_capita_works::Cases::<Runtime>::get(number)?;
                matches!(case.stage, WorkStage::Late { .. }).then(|| about(&case))
            }
            // 0 = back to the old key, 1 = the move is granted. Rule 15: the
            // board, and later a second identity service; never a jury.
            Subject::Move(from) => {
                let pending = pallet_capita_credential::Moves::<Runtime>::get(from)?;
                pending.disputed.is_some().then(|| Look {
                    parties: vec![from.clone(), pending.to],
                    answers: 2,
                    board_only: true,
                })
            }
            // 0 = the offer stays, 1 = it is taken down. Once for each
            // version of an offer: a changed one has another hash.
            Subject::Offer(hash) => {
                (!pallet_capita_deciders::Offers::<Runtime>::contains_key(hash)).then(|| Look {
                    parties: Vec::new(),
                    answers: 2,
                    board_only: false,
                })
            }
        }
    }

    fn carry_out(subject: &Subject<AccountId>, answer: u8, file: [u8; 32]) -> DispatchResult {
        let authority = || RuntimeOrigin::from(RawOrigin::Root);
        let unknown = Err(DispatchError::Other("no such answer"));
        match subject {
            Subject::Sale(number) => {
                let (verdict, violation) = match answer {
                    0 => (SaleVerdict::Release, false),
                    1 => (SaleVerdict::Refund, false),
                    2 => (SaleVerdict::Refund, true),
                    _ => return unknown,
                };
                Market::decide(authority(), *number, verdict, violation)
            }
            Subject::Work(number) | Subject::Late(number) => {
                let verdict = match answer {
                    0 => WorkVerdict::Sellers,
                    1 => WorkVerdict::Mistake,
                    2 => WorkVerdict::Stolen,
                    _ => return unknown,
                };
                Works::decide(authority(), *number, verdict, file)
            }
            Subject::Move(from) => match answer {
                0 | 1 => Credential::decide_move(authority(), from.clone(), answer == 1),
                _ => unknown,
            },
            // the hosts read it from the ledger
            Subject::Offer(_) => Ok(()),
        }
    }

    /// The dearest of the three calls.
    fn weight() -> Weight {
        let sale = pallet_capita_market::Call::<Runtime>::decide {
            number: 0,
            verdict: SaleVerdict::Refund,
            violation: true,
        };
        let work = pallet_capita_works::Call::<Runtime>::decide {
            number: 0,
            verdict: WorkVerdict::Stolen,
            reason: [0; 32],
        };
        let key = pallet_capita_credential::Call::<Runtime>::decide_move {
            from: AccountId::from([0; 32]),
            grant: true,
        };
        sale.get_dispatch_info()
            .call_weight
            .max(work.get_dispatch_info().call_weight)
            .max(key.get_dispatch_info().call_weight)
    }
}

/// The verified members, by their places on the ledger.
pub struct Jurors;

impl pallet_capita_deciders::Members<AccountId> for Jurors {
    fn count() -> u32 {
        pallet_capita::Places::<Runtime>::get()
    }

    /// Nobody whose account is locked, and nobody banned from selling: who
    /// stands on the ladder does not judge others meanwhile.
    fn at(place: u32) -> Option<AccountId> {
        let member = pallet_capita::PlaceAt::<Runtime>::get(place)?;
        let fit = Capita::status_of(&member) == Some(AccountStatus::Active)
            && Market::allows(&Market::first(&member), Action::Sell, Capita::now());
        fit.then(|| AccountId::from(member.0))
    }

    fn person(account: &AccountId) -> AccountId {
        AccountId::from(Market::first(&CoreId(account.clone().into())).0)
    }

    fn speaks(account: &AccountId) -> bool {
        Capita::status_of(&CoreId(account.clone().into())) == Some(AccountStatus::Active)
    }
}

/// Whether `call` is the part of `who` in a quarrel: their words, where they
/// are sent from, or the case itself. Somebody else is in it with them, so a
/// key nobody stands behind – a seller without an ID, the new key of a
/// stopped move – is heard as well.
pub fn quarrels(who: &AccountId, call: &RuntimeCall) -> bool {
    use pallet_capita_deciders::{Call, Cases, Members as _, PartyTo};
    let RuntimeCall::Deciders(call) = call else {
        return false;
    };
    let person = Jurors::person(who);
    match call {
        Call::say { subject, .. } => {
            Cases::<Runtime>::get(subject).is_some_and(|case| case.parties.contains(&person))
        }
        Call::set_desk { .. } => PartyTo::<Runtime>::iter_key_prefix(&person)
            .next()
            .is_some(),
        Call::open { subject, .. } => {
            !Cases::<Runtime>::contains_key(subject)
                && <Quarrels as pallet_capita_deciders::Subjects<AccountId>>::look(subject)
                    .is_some_and(|look| look.parties.iter().any(|p| Jurors::person(p) == person))
        }
        _ => false,
    }
}

/// The trustees of the secret ballot open the sum of a jury's answers too
/// (ADR 0196): the council standing ready when the case was opened.
pub struct SecretBallot;

impl pallet_capita_deciders::Trustees<AccountId> for SecretBallot {
    fn chain() -> [u8; 32] {
        Ballot::chain()
    }

    fn ready() -> Option<(u32, Point)> {
        let council = Ballot::ready_council()?;
        let key = pallet_capita_ballot::Councils::<Runtime>::get(council)?.key?;
        Some((council, key))
    }

    fn needed(council: u32) -> Option<u16> {
        pallet_capita_ballot::Councils::<Runtime>::get(council)
            .filter(|c| c.state == CouncilState::Ready)
            .map(|c| c.threshold)
    }

    fn trustee(council: u32, who: &AccountId) -> Option<(u16, Point)> {
        let c = pallet_capita_ballot::Councils::<Runtime>::get(council)?;
        let slot = c.trustees.iter().position(|trustee| trustee == who)?;
        let number = u16::try_from(slot).ok()?.checked_add(1)?;
        if !Ballot::left_in(&c).contains(&number) {
            return None;
        }
        let share = pallet_capita_ballot::ShareKeys::<Runtime>::get(council, number)?;
        Some((number, share))
    }
}

/// The number of the shift now.
pub struct ShiftNow;

impl frame_support::traits::Get<Shift> for ShiftNow {
    fn get() -> Shift {
        pallet_capita_writers::CurrentShift::<Runtime>::get()
    }
}

/// Lots are drawn as soon as a shift ends, before anybody can do anything.
pub struct Lots;

impl pallet_capita_writers::OnChance for Lots {
    fn on_chance(chance: &pallet_capita_writers::Chance) {
        <Deciders as pallet_capita_writers::OnChance>::on_chance(chance);
    }
}
