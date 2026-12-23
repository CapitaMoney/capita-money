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

//! Everybody does anything: a few people with many keys, children, thieves'
//! keys, a careless authority and a clock that jumps throw calls of every
//! money, identity and market pallet at the runtime, in random order. After
//! each call the invariants of all pallets hold and no Capita has appeared
//! or vanished; at the end, once the authority has cleared up, nothing is
//! stuck.
//!
//! `CAPITA_CHAOS_SEEDS=1000 cargo test --release … chaos` looks longer.

use std::collections::BTreeSet;

use capita_core::account::AccountStatus;
use capita_core::attributes::VerificationLevel;
use capita_core::escrow::{Delivery, Verdict as Sale};
use capita_core::types::{Amount, Date, Timestamp};
use capita_credential::encoding::{claim_bytes, revocation_bytes};
use capita_credential::types::{Claim, IssuerId, Revocation, Serial, Signature, SubjectRef};
use capita_economy::people::Dice;
use capita_goods::case::{Check, Finding, Verdict as Work};
use capita_goods::fingerprint::ContentHash;
use capita_goods::sanction::Offence;
use codec::{Decode as _, Encode as _};
use frame_support::dispatch::GetDispatchInfo as _;
use frame_support::traits::Hooks as _;
use sp_core::{ed25519, Pair as _};
use sp_runtime::traits::Dispatchable as _;
use sp_runtime::transaction_validity::TransactionSource;

use crate::genesis_config_presets::DEV_ISSUER_SEED;
use crate::{
    AccountId, Capita, Credential, Executive, Identity, Market, Membership, Runtime, RuntimeCall,
    RuntimeOrigin, System, UncheckedExtrinsic, Works,
};

const DAY: u64 = 86_400;
/// Grown-ups, then children.
const PEOPLE: u32 = 9;
const GROWN: u32 = 6;
/// Keys anybody opens an account with.
const KEYS: u32 = 16;
/// 2027-01-15.
const T0: u64 = 1_800_000_000;

struct Chaos {
    dice: Dice,
    serial: u64,
    issued: Vec<Claim>,
    kudos: u32,
    /// Accounts that ever existed: the keys, and those of children.
    known: BTreeSet<AccountId>,
    log: Vec<String>,
}

fn key(n: u32) -> AccountId {
    AccountId::from(sp_io::hashing::blake2_256(&n.to_le_bytes()))
}

fn once(n: u32) -> ed25519::Pair {
    ed25519::Pair::from_seed(&sp_io::hashing::blake2_256(
        &[b"kudos", &n.to_le_bytes()[..]].concat(),
    ))
}

fn checker() -> ed25519::Pair {
    ed25519::Pair::from_seed(&[42; 32])
}

fn signed(claim: &Claim) -> Signature {
    let bytes = claim_bytes(&Credential::audience(), claim);
    Signature::Ed25519(ed25519::Pair::from_seed(&DEV_ISSUER_SEED).sign(&bytes).0)
}

fn family_of(parent: &AccountId) -> AccountId {
    pallet_capita_family::FamilyOf::<Runtime>::get(parent).unwrap_or_else(|| parent.clone())
}

fn status(who: &AccountId) -> Option<AccountStatus> {
    Capita::status_of(&Capita::id(who.clone()))
}

impl Chaos {
    /// The first day of a test chain, with the market open.
    fn begin(seed: u64) -> Self {
        System::set_block_number(1);
        pallet_timestamp::Now::<Runtime>::put(T0 * 1_000);
        crate::configs::MarketOpen::set(&true);
        crate::configs::MarketCountSales::set(&true);
        Capita::catch_up_days();
        assert!(root(pallet_capita_works::Call::set_checker {
            service: 0,
            key: Some(checker().public().0),
        }));
        Self {
            dice: Dice::new(seed),
            serial: 0,
            issued: Vec::new(),
            kudos: 0,
            known: (0..KEYS).map(key).collect(),
            log: Vec::new(),
        }
    }

    fn below(&mut self, end: u32) -> u32 {
        self.dice.below(end)
    }

    fn anybody(&mut self) -> AccountId {
        let at = self.below(u32::try_from(self.known.len()).unwrap());
        self.known.iter().nth(at as usize).unwrap().clone()
    }

    fn cents(&mut self, who: &AccountId) -> Amount {
        let has = pallet_capita::Balances::<Runtime>::get(Capita::id(who.clone())).cents();
        let has = u32::try_from(has.clamp(0, 1_000_000)).unwrap();
        Amount::from_cents(u64::from(match self.below(6) {
            0 => has,
            1 => has.saturating_add(1),
            2 => 0,
            _ => self.below(has.saturating_add(2)),
        }))
    }

    /// The date of birth of a person: grown-ups, a child that turns 14
    /// soon, and two small ones.
    fn born(person: u32) -> Date {
        let year = match person {
            6 => 2013,
            7 => 2020,
            8 => 2026,
            n => 1950 + u16::try_from(n).unwrap() * 9,
        };
        Date::new(year, 1 + u8::try_from(person).unwrap(), 28).unwrap()
    }

    fn claim(&mut self, person: u32, subject: &AccountId, level: u8) -> Claim {
        self.serial += 1;
        let mut serial = [0; 16];
        serial[..8].copy_from_slice(&self.serial.to_le_bytes());
        let now = Credential::now();
        let days = 1 + u64::from(self.below(400));
        let claim = Claim {
            issuer: IssuerId(0),
            serial: Serial(serial),
            subject: Capita::id(subject.clone()),
            subject_ref: SubjectRef(sp_io::hashing::blake2_256(&[
                b'p',
                u8::try_from(person).unwrap(),
            ])),
            replaces: None,
            level: VerificationLevel(level),
            residence: None,
            born: Some(Self::born(person)),
            attributes: vec![],
            issued_at: now,
            expires_at: Some(Timestamp::from_secs(now.secs() + days * DAY)),
        };
        self.issued.push(claim.clone());
        claim
    }

    /// One call and who sends it; `None`: root.
    #[allow(clippy::too_many_lines)]
    fn call(&mut self) -> (Option<AccountId>, RuntimeCall) {
        let who = self.anybody();
        let to = self.anybody();
        let document = capita_rules::alpha::DOCUMENT_LEVEL;
        let sale = pallet_capita_market::NextNumber::<Runtime>::get();
        let sale = sale.saturating_sub(1 + u64::from(self.below(8)));
        let case = pallet_capita_works::NextCase::<Runtime>::get();
        let case = case.saturating_sub(1 + u64::from(self.below(5)));
        let item = [u8::try_from(self.below(4)).unwrap(); 32];
        let user = |call: RuntimeCall| (Some(who.clone()), call);
        match self.below(46) {
            0 | 1 => user(pallet_capita::Call::open {}.into()),
            2..=4 => user(pallet_capita::Call::claim {}.into()),
            5..=7 => {
                let amount = self.cents(&who);
                user(pallet_capita::Call::transfer { to, amount }.into())
            }
            8 if self.below(4) == 0 => user(pallet_capita::Call::close {}.into()),
            9 if self.below(3) == 0 => user(pallet_capita::Call::freeze_own {}.into()),
            10..=14 => {
                let (person, level) = (self.below(PEOPLE), [1, document][self.below(2) as usize]);
                let claim = self.claim(person, &who, level);
                let signature = signed(&claim);
                user(
                    pallet_capita_credential::Call::present {
                        claim,
                        signature,
                        name: None,
                    }
                    .into(),
                )
            }
            15 | 16 => {
                let (person, level) = (self.below(PEOPLE), [1, document][self.below(2) as usize]);
                let claim = self.claim(person, &who, level);
                let signature = signed(&claim);
                user(
                    pallet_capita_credential::Call::request_move {
                        claim,
                        signature,
                        name: None,
                    }
                    .into(),
                )
            }
            17 => user(pallet_capita_credential::Call::stop_move {}.into()),
            18 | 19 => user(pallet_capita_credential::Call::complete_move { from: to }.into()),
            20 => (
                None,
                pallet_capita_credential::Call::decide_move {
                    from: to,
                    grant: self.below(2) == 0,
                }
                .into(),
            ),
            21 => user(pallet_capita_credential::Call::renew {}.into()),
            22 => user(pallet_capita_credential::Call::drop_invalid { account: to }.into()),
            23 if !self.issued.is_empty() && self.below(3) == 0 => {
                let at = self.below(u32::try_from(self.issued.len()).unwrap());
                let revocation = Revocation {
                    issuer: IssuerId(0),
                    serial: self.issued[at as usize].serial,
                };
                let bytes = revocation_bytes(&Credential::audience(), &revocation);
                let signature =
                    Signature::Ed25519(ed25519::Pair::from_seed(&DEV_ISSUER_SEED).sign(&bytes).0);
                user(
                    pallet_capita_credential::Call::revoke {
                        revocation,
                        signature,
                    }
                    .into(),
                )
            }
            24 => (
                None,
                pallet_capita::Call::set_status {
                    account: to,
                    status: match self.below(8) {
                        0 => AccountStatus::Closed,
                        1..=3 => AccountStatus::Frozen,
                        4 => AccountStatus::HolderFrozen,
                        _ => AccountStatus::Active,
                    },
                }
                .into(),
            ),
            25 | 26 => {
                let amount = self.cents(&who);
                self.kudos += 1;
                user(
                    pallet_capita_kudos::Call::reserve {
                        key: once(self.kudos).public().0,
                        amount,
                    }
                    .into(),
                )
            }
            27 | 28 => {
                let pair = once(self.kudos.saturating_sub(self.below(6)));
                let message =
                    capita_core::kudos::claim_message(&pair.public().0, &Capita::id(who.clone()));
                user(
                    pallet_capita_kudos::Call::claim {
                        key: pair.public().0,
                        signature: pair.sign(&message).0,
                    }
                    .into(),
                )
            }
            29..=31 => {
                let amount = self.cents(&who);
                let delivery = [Delivery::Digital, Delivery::PickUp, Delivery::Shipping]
                    [self.below(3) as usize];
                let order = [u8::try_from(self.below(12)).unwrap(); 32];
                user(
                    pallet_capita_market::Call::buy {
                        seller: to,
                        item,
                        order,
                        amount,
                        delivery,
                    }
                    .into(),
                )
            }
            32..=35 => {
                let Some(of) = pallet_capita_market::Purchases::<Runtime>::get(sale) else {
                    return user(pallet_capita_market::Call::settle { number: sale }.into());
                };
                let buyer = AccountId::from(Capita::resolve(of.buyer).0);
                let seller = AccountId::from(Capita::resolve(of.seller).0);
                match self.below(8) {
                    0 | 1 => (
                        Some(seller),
                        pallet_capita_market::Call::sent { number: sale }.into(),
                    ),
                    2 => (
                        Some(buyer),
                        pallet_capita_market::Call::confirm { number: sale }.into(),
                    ),
                    3 => (
                        Some(buyer),
                        pallet_capita_market::Call::complain {
                            number: sale,
                            reason: [1; 32],
                        }
                        .into(),
                    ),
                    4 => (
                        Some(buyer),
                        pallet_capita_market::Call::cancel { number: sale }.into(),
                    ),
                    5 => (
                        Some(seller),
                        pallet_capita_market::Call::give_back { number: sale }.into(),
                    ),
                    6 => (
                        None,
                        pallet_capita_market::Call::sanction { number: sale }.into(),
                    ),
                    _ => (
                        None,
                        pallet_capita_market::Call::decide {
                            number: sale,
                            verdict: [Sale::Refund, Sale::Release][self.below(2) as usize],
                            violation: self.below(2) == 0,
                        }
                        .into(),
                    ),
                }
            }
            36 => user(
                pallet_capita_works::Call::offer {
                    item: ContentHash(item),
                }
                .into(),
            ),
            37 => {
                let item = pallet_capita_works::Cases::<Runtime>::get(case)
                    .map_or(ContentHash(item), |c| c.item);
                let check = Check {
                    service: 0,
                    case,
                    item,
                    prints: [3; 32],
                    finding: if self.below(3) == 0 {
                        Finding::Alike(ContentHash([9; 32]))
                    } else {
                        Finding::New
                    },
                };
                let signature = checker().sign(&check.bytes(&Works::audience())).0;
                // Without a signer: root stands for "nobody" in the log.
                (
                    None,
                    pallet_capita_works::Call::found { check, signature }.into(),
                )
            }
            38 => match self.below(5) {
                0 => {
                    let seller = pallet_capita_works::Cases::<Runtime>::get(case)
                        .map_or(who.clone(), |c| {
                            AccountId::from(Capita::resolve(c.seller).0)
                        });
                    (
                        Some(seller),
                        pallet_capita_works::Call::object {
                            number: case,
                            reason: [0; 32],
                        }
                        .into(),
                    )
                }
                1 => (
                    None,
                    pallet_capita_works::Call::decide {
                        number: case,
                        verdict: [Work::Sellers, Work::Mistake, Work::Stolen]
                            [self.below(3) as usize],
                        reason: [0; 32],
                    }
                    .into(),
                ),
                2 => (
                    None,
                    pallet_capita_works::Call::take_down {
                        item: ContentHash(item),
                        on_purpose: self.below(2) == 0,
                        reason: [0; 32],
                    }
                    .into(),
                ),
                3 => (
                    None,
                    pallet_capita_works::Call::sanction {
                        member: to,
                        offence: Offence::LeakedCopy,
                        reason: [0; 32],
                    }
                    .into(),
                ),
                _ => (
                    None,
                    pallet_capita_works::Call::forgive { member: to }.into(),
                ),
            },
            39 | 40 => {
                let mark = [u8::try_from(self.below(2)).unwrap(); 16];
                let child = AccountId::from(pallet_capita_family::child_account(
                    &family_of(&who).into(),
                    &mark,
                ));
                self.known.insert(child.clone());
                let person = GROWN + self.below(PEOPLE - GROWN);
                let claim = self.claim(person, &child, 1);
                let signature = signed(&claim);
                user(
                    pallet_capita_family::Call::add_child {
                        mark,
                        claim,
                        signature,
                        moving: self.below(2) == 0,
                    }
                    .into(),
                )
            }
            41 | 42 => {
                let child =
                    pallet_capita_family::OfFamily::<Runtime>::iter_key_prefix(family_of(&who))
                        .next()
                        .unwrap_or_else(|| to.clone());
                let inner: RuntimeCall = match self.below(4) {
                    0 => pallet_capita_credential::Call::stop_move {}.into(),
                    1 => pallet_capita::Call::claim {}.into(),
                    _ => pallet_capita::Call::transfer {
                        to,
                        amount: self.cents(&child),
                    }
                    .into(),
                };
                user(
                    pallet_capita_family::Call::act_for {
                        child,
                        call: Box::new(inner),
                    }
                    .into(),
                )
            }
            43 => {
                let amount = self.cents(&who);
                match self.below(4) {
                    0 => user(
                        pallet_capita::Call::offer_loan {
                            borrower: to,
                            amount,
                        }
                        .into(),
                    ),
                    1 => user(pallet_capita::Call::accept_loan { lender: to }.into()),
                    2 => user(pallet_capita::Call::repay { amount }.into()),
                    _ => (
                        None,
                        pallet_capita::Call::set_credit_line {
                            account: to,
                            limit: Amount::from_cents(500),
                        }
                        .into(),
                    ),
                }
            }
            44 => (
                None,
                pallet_capita::Call::purchase {
                    account: to,
                    amount: Amount::from_cents(777),
                }
                .into(),
            ),
            _ => user(pallet_capita_market::Call::settle { number: sale }.into()),
        }
    }

    fn wait(&mut self) {
        let secs = match self.below(4) {
            0 => u64::from(self.below(7_200)),
            1 | 2 => u64::from(self.below(5)) * DAY + 1,
            _ => u64::from(self.below(60)) * DAY,
        };
        pass(secs);
    }

    fn say(&mut self, what: String) {
        self.log.push(what);
        if self.log.len() > 12 {
            self.log.remove(0);
        }
    }
}

/// Calls and hooks by name: how often, the most each took and claimed, and
/// the worst share of its claim one used (task 2.70).
#[derive(Default)]
struct Cost {
    times: u32,
    longest: std::time::Duration,
    claimed: std::time::Duration,
    share: u64,
}

std::thread_local! {
    static COSTS: core::cell::RefCell<std::collections::BTreeMap<String, Cost>> = core::cell::RefCell::default();
}

fn note(name: &str, took: std::time::Duration, claimed: frame_support::weights::Weight) {
    // One picosecond of reference time is a weight of one.
    let claimed = std::time::Duration::from_nanos(claimed.ref_time() / 1_000);
    COSTS.with_borrow_mut(|costs| {
        let cost = costs.entry(name.into()).or_default();
        cost.times += 1;
        cost.longest = cost.longest.max(took);
        cost.claimed = cost.claimed.max(claimed);
        let share = took.as_nanos() * 100 / claimed.as_nanos().max(1);
        cost.share = cost.share.max(u64::try_from(share).unwrap());
    });
}

/// Runs a hook and holds its time against the weight it says it used.
fn hook(name: &str, run: impl FnOnce() -> frame_support::weights::Weight) {
    let start = std::time::Instant::now();
    let claimed = run();
    note(name, start.elapsed(), claimed);
}

/// The clock goes on by `secs`, and the blocks do what falls due.
pub(crate) fn pass(secs: u64) {
    let from = System::block_number();
    let to = from + 1 + u32::try_from(secs / 6).unwrap();
    let now = Capita::now().secs() + secs;
    pallet_timestamp::Now::<Runtime>::put(now * 1_000);
    Capita::catch_up_days();
    let mut due: BTreeSet<u32> = pallet_membership::MembershipsExpireOn::<Runtime>::iter_keys()
        .chain(pallet_identity::IdentityChangeSchedule::<Runtime>::iter_keys())
        .filter(|block| (from + 1..=to).contains(block))
        .collect();
    due.insert(to);
    for block in due {
        System::set_block_number(block);
        hook("Identity hook", || Identity::on_initialize(block));
        hook("Membership hook", || Membership::on_initialize(block));
        hook("Market hook", || Market::on_initialize(block));
        hook("Works hook", || Works::on_initialize(block));
    }
}

/// What must hold whatever happened.
pub(crate) fn holds() -> Result<(), String> {
    #[cfg(feature = "try-runtime")]
    {
        let block = System::block_number();
        for (pallet, result) in [
            ("capita", Capita::try_state(block)),
            ("credential", Credential::try_state(block)),
            ("identity", Identity::try_state(block)),
            ("membership", Membership::try_state(block)),
            ("funnel", crate::Funnel::try_state(block)),
            ("kudos", crate::Kudos::try_state(block)),
            ("market", Market::try_state(block)),
            ("works", Works::try_state(block)),
        ] {
            result.map_err(|e| format!("{pallet}: {e:?}"))?;
        }
    }
    let now = Capita::now();
    for (id, state) in pallet_capita::Accounts::<Runtime>::iter() {
        let free = Capita::free(&id, now)
            .map_err(|e| format!("{e:?}"))?
            .cents();
        let line = i64::try_from(state.loan.credit_line.cents()).unwrap();
        if free + line < 0 {
            return Err(format!("{id:?} holds back more than it has: {free}"));
        }
        let balance = pallet_capita::Balances::<Runtime>::get(id).cents();
        if state.status == AccountStatus::Closed && balance > 0 {
            return Err(format!(
                "{balance} cents nobody can reach on the closed {id:?}"
            ));
        }
    }
    for (child, (family, _)) in pallet_capita_family::Children::<Runtime>::iter() {
        if !pallet_capita_family::OfFamily::<Runtime>::contains_key(&family, &child) {
            return Err("a child its family does not know".into());
        }
    }
    for (family, child, _) in pallet_capita_family::OfFamily::<Runtime>::iter() {
        if pallet_capita_family::Children::<Runtime>::get(&child).map(|c| c.0) != Some(family) {
            return Err("a family with a child that is not its own".into());
        }
    }
    Ok(())
}

fn root(call: impl Into<RuntimeCall>) -> bool {
    call.into().dispatch(RuntimeOrigin::root()).is_ok()
}

/// The authority clears up: every dispute is decided, every freeze and ban
/// lifted, everybody verified again. Then no sale and no move is left open,
/// and everybody who leads no child can leave.
fn nothing_is_stuck(chaos: &mut Chaos) -> Result<(), String> {
    for account in chaos.known.clone() {
        while root(pallet_capita_works::Call::forgive {
            member: account.clone(),
        }) {}
        while root(pallet_capita_market::Call::forgive {
            seller: account.clone(),
        }) {}
        if status(&account) == Some(AccountStatus::Frozen) {
            root(pallet_capita::Call::set_status {
                account: account.clone(),
                status: AccountStatus::Active,
            });
        }
        root(pallet_capita_credential::Call::decide_move {
            from: account,
            grant: false,
        });
    }
    pass(60 * DAY);
    for from in pallet_capita_credential::Moves::<Runtime>::iter_keys().collect::<Vec<_>>() {
        let done: RuntimeCall =
            pallet_capita_credential::Call::complete_move { from: from.clone() }.into();
        done.dispatch(RuntimeOrigin::signed(key(0)))
            .map_err(|e| format!("a move that never ends: {:?}", e.error))?;
    }
    for account in chaos.known.clone() {
        let id = Capita::id(account.clone());
        if status(&account) == Some(AccountStatus::HolderFrozen) {
            root(pallet_capita::Call::set_status {
                account: account.clone(),
                status: AccountStatus::Active,
            });
        }
        if status(&account) != Some(AccountStatus::Active) || !Capita::has_person(&id) {
            continue;
        }
        // The same person again: found by trying them all.
        let verified = (0..PEOPLE).any(|person| {
            let mut claim = chaos.claim(person, &account, 1);
            claim.expires_at = Some(Timestamp::from_secs(claim.issued_at.secs() + 400 * DAY));
            let signature = signed(&claim);
            let call: RuntimeCall = pallet_capita_credential::Call::present {
                claim,
                signature,
                name: None,
            }
            .into();
            call.dispatch(RuntimeOrigin::signed(account.clone()))
                .is_ok()
        });
        if !verified {
            return Err(format!("{account:?} cannot be verified again"));
        }
    }
    for number in 0..pallet_capita_market::NextNumber::<Runtime>::get() {
        root(pallet_capita_market::Call::decide {
            number,
            verdict: Sale::Release,
            violation: false,
        });
    }
    for _ in 0..30 {
        pass(7 * DAY);
        holds()?;
    }
    if let Some((number, sale)) =
        pallet_capita_market::Purchases::<Runtime>::iter().find(|(_, sale)| sale.stage.open())
    {
        return Err(format!("sale {number} never ends: {sale:?}"));
    }
    // Children first: whoever leads one stays.
    for account in chaos.known.clone() {
        if pallet_capita_family::Children::<Runtime>::contains_key(&account)
            && Capita::has_person(&Capita::id(account.clone()))
        {
            root(pallet_capita::Call::set_status {
                account,
                status: AccountStatus::Closed,
            });
        }
    }
    for account in chaos.known.clone() {
        if status(&account) != Some(AccountStatus::Active) {
            continue;
        }
        let call: RuntimeCall = pallet_capita::Call::close {}.into();
        call.dispatch(RuntimeOrigin::signed(account.clone()))
            .map_err(|e| format!("{account:?} can never leave: {:?}", e.error))?;
    }
    holds()?;
    let left = pallet_capita::TotalSupply::<Runtime>::get();
    if left != 0 {
        return Err(format!("everybody has left, {left} cents stay"));
    }
    Ok(())
}

/// One storm. Returns how many calls went through, by name.
fn storm(seed: u64, steps: u32) -> std::collections::BTreeMap<String, u32> {
    let mut done = std::collections::BTreeMap::<String, u32>::new();
    crate::tests::new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let mut chaos = Chaos::begin(seed);
        for step in 0..steps {
            if chaos.below(7) == 0 {
                chaos.wait();
                chaos.say(format!("-- {}", Capita::now().secs()));
            } else {
                let (who, call) = chaos.call();
                let name = format!("{call:?}");
                let origin = match (&who, &call) {
                    (Some(who), _) => RuntimeOrigin::signed(who.clone()),
                    (None, RuntimeCall::Works(pallet_capita_works::Call::found { .. })) => {
                        RuntimeOrigin::none()
                    }
                    (None, _) => RuntimeOrigin::root(),
                };
                let claimed = call.get_dispatch_info().call_weight;
                let start = std::time::Instant::now();
                let result = call.dispatch(origin).map(|_| ()).map_err(|e| e.error);
                if result.is_ok() {
                    let short: String = name.chars().take_while(|c| *c != '{').collect();
                    note(&short, start.elapsed(), claimed);
                }
                if result.is_ok() {
                    let name: String = name.chars().take_while(|c| *c != '{').collect();
                    *done.entry(name).or_default() += 1;
                }
                chaos.say(format!("{who:?}: {name}\n      {result:?}"));
            }
            if let Err(broken) = holds() {
                panic!(
                    "seed {seed}, step {step}: {broken}\n{}",
                    chaos.log.join("\n")
                );
            }
        }
        if let Err(stuck) = nothing_is_stuck(&mut chaos) {
            panic!("seed {seed}, after the storm: {stuck}");
        }
    });
    done
}

#[test]
fn whatever_everybody_does_the_books_hold_and_nothing_is_stuck() {
    let seeds = std::env::var("CAPITA_CHAOS_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(12);
    let from = std::env::var("CAPITA_CHAOS_FROM")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let mut done = std::collections::BTreeMap::<String, u32>::new();
    for seed in from..from + seeds {
        for (name, times) in storm(seed, 1_200) {
            *done.entry(name).or_default() += times;
        }
    }
    println!("{done:#?}");
    // Read it from a build with optimisation (`--release`); native code, the
    // state in memory (`docs/adr/0082-chain-in-operation.md`).
    COSTS.with_borrow(|costs| {
        let mut costs: Vec<_> = costs.iter().collect();
        costs.sort_by_key(|(_, cost)| core::cmp::Reverse(cost.share));
        println!("used of its claim | longest | claimed | times | call");
        for (name, cost) in costs {
            println!(
                "{:>5} % | {:?} | {:?} | {} | {name}",
                cost.share, cost.longest, cost.claimed, cost.times
            );
        }
    });
}

/// Any call at all, from bytes that mean nothing: pieces that decode often –
/// small numbers, the largest ones, accounts that exist – in any order.
fn nonsense(chaos: &mut Chaos) -> Option<RuntimeCall> {
    let mut bytes = vec![
        u8::try_from(chaos.below(100)).unwrap(),
        u8::try_from(chaos.below(32)).unwrap(),
    ];
    while bytes.len() < 300 {
        match chaos.below(8) {
            0 => bytes.extend_from_slice(chaos.anybody().as_ref()),
            1 => bytes.extend([0xff; 8]),
            2 => bytes.extend(chaos.dice.throw().to_le_bytes()),
            3 => bytes.push(4 * u8::try_from(chaos.below(5)).unwrap()),
            4 => bytes.push(u8::try_from(chaos.below(256)).unwrap()),
            5 => bytes.extend([0; 32]),
            _ => bytes.push(u8::try_from(chaos.below(4)).unwrap()),
        }
    }
    RuntimeCall::decode(&mut &bytes[..]).ok()
}

/// Whoever writes to the chain writes bytes. Whatever they decode to is
/// refused or done, signed by a member or by nobody: no call may crash, and
/// the books hold.
#[test]
fn nonsense_from_strangers_is_refused_or_done() {
    let rounds: u32 = std::env::var("CAPITA_CHAOS_CALLS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(60_000);
    let (mut read, mut done) = (0_u32, std::collections::BTreeMap::<String, u32>::new());
    crate::tests::new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let mut chaos = Chaos::begin(7);
        // Members and money first.
        for _ in 0..400 {
            let (Some(who), call) = chaos.call() else {
                continue;
            };
            let _ = call.dispatch(RuntimeOrigin::signed(who));
        }
        holds().unwrap();
        for _ in 0..rounds {
            let Some(call) = nonsense(&mut chaos) else {
                continue;
            };
            read += 1;
            let bare = UncheckedExtrinsic::new_bare(call.clone());
            let bytes = bare.encode();
            assert_eq!(UncheckedExtrinsic::decode(&mut &bytes[..]).unwrap(), bare);
            let _ = Executive::validate_transaction(
                TransactionSource::External,
                bare,
                System::block_hash(0),
            );
            let _ = call.get_dispatch_info();
            let name: String = format!("{call:?}").chars().take(60).collect();
            let who = chaos.anybody();
            if call.dispatch(RuntimeOrigin::signed(who)).is_ok() {
                holds().unwrap_or_else(|broken| panic!("{name}: {broken}"));
                let name = name.chars().take_while(|c| !"{( ".contains(*c)).collect();
                *done.entry(name).or_default() += 1;
            }
        }
    });
    println!("{read} calls, done: {done:?}");
    assert!(read > rounds / 50, "the bytes hardly ever mean a call");
}
