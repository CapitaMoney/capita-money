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
use capita_core::attributes::{AttrValue, Attribute, VerificationLevel};
use capita_core::escrow::{Delivery, Verdict as Sale};
use capita_core::issuance::policy::PayoutPolicy;
use capita_core::issuance::years::StepKind;
use capita_core::quota::Sender;
use capita_core::types::{AccountId as CoreId, Amount, Date, Timestamp};
use capita_credential::encoding::{claim_bytes, revocation_bytes};
use capita_credential::types::{Claim, IssuerId, Realm, Revocation, Serial, Signature, SubjectRef};
use capita_economy::people::Dice;
use capita_goods::case::{Check, Finding, Verdict as Work};
use capita_goods::fingerprint::ContentHash;
use capita_goods::sanction::Offence;
use codec::{Decode as _, Encode as _};
use frame_support::dispatch::GetDispatchInfo as _;
use frame_support::traits::Hooks as _;
use pallet_capita_credential::HostCrypto;
use pallet_capita_quota::Senders as _;
use sp_core::{ed25519, Pair as _};
use sp_runtime::traits::Dispatchable as _;
use sp_runtime::transaction_validity::TransactionSource;

use crate::genesis_config_presets::DEV_ISSUER_SEED;
use crate::quota::WhoSends;
use crate::{
    AccountId, Capita, Credential, Executive, Identity, Market, Membership, Runtime, RuntimeCall,
    RuntimeOrigin, System, UncheckedExtrinsic, Works,
};

const DAY: u64 = 86_400;
/// People of one generation: grown-ups, then children. Who leaves is gone for
/// good, so new people keep coming ([`Chaos::grow`]).
const PEOPLE: u32 = 9;
const GROWN: u32 = 6;
/// Keys each generation opens accounts with.
const KEYS: u32 = 12;
/// Steps until the next generation.
const GENERATION: u32 = 150;
/// 2027-01-15.
const T0: u64 = 1_800_000_000;

struct Chaos {
    dice: Dice,
    serial: u64,
    issued: Vec<Claim>,
    kudos: u32,
    /// Accounts that ever existed: the keys, and those of children.
    known: BTreeSet<AccountId>,
    generations: u32,
    /// Whom each key was last verified as: mostly the same person comes back.
    was: std::collections::BTreeMap<AccountId, u32>,
    /// What people do who stand together: one after the other.
    next: std::collections::VecDeque<(Option<AccountId>, RuntimeCall)>,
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

fn has_money(who: &AccountId) -> bool {
    pallet_capita::Balances::<Runtime>::get(Capita::id(who.clone())).cents() > 0
}

/// Verified with a document, now.
fn verified(who: &AccountId) -> bool {
    Capita::level_of(&Capita::id(who.clone())).0 >= capita_rules::alpha::DOCUMENT_LEVEL
}

/// Whose account closed by itself: verified again, it opens (ADR 0193).
fn rested(who: &AccountId) -> bool {
    pallet_capita::Rested::<Runtime>::contains_key(Capita::id(who.clone()))
}

/// May offer works in the 1-cent corner, without an ID.
fn sells_without_id(who: &AccountId) -> bool {
    use pallet_capita_works::{Accounts as _, Selling};
    crate::market::Sellers::selling(&Capita::id(who.clone())) == Some(Selling::InCorner)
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
        crate::configs::MarketWithoutId::set(&true);
        // A round of ratings opens and ends with every month (ADR 0173).
        crate::configs::RatingsRules::set(&pallet_capita_ratings::Rules {
            on: true,
            fewest: 1,
            ..crate::ratings::rules()
        });
        // Every quarrel can go before a board or a jury (ADR 0191).
        crate::configs::DecidersRules::set(&pallet_capita_deciders::Rules {
            on: true,
            jury_from: 8,
            seats: 3,
            open_per_person: 1_000,
            ..crate::deciders::rules()
        });
        // What a jury said in secret, trustees open (ADR 0196).
        crate::tests::deciders::a_council_stands();
        // And every registered work be reported (ADR 0192).
        crate::configs::GoodsRules::set(&capita_goods::GoodsParams {
            reports: true,
            open_reports: 1_000,
            ..crate::configs::GoodsRules::get()
        });
        // People without a document are vouched for (ADR 0195).
        crate::configs::VouchingOn::set(&true);
        // Accounts close by themselves, soon enough to see it (ADR 0193).
        crate::configs::CloseAfter::set(&45);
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
            generations: 1,
            was: std::collections::BTreeMap::new(),
            next: std::collections::VecDeque::new(),
            log: Vec::new(),
        }
    }

    fn below(&mut self, end: u32) -> u32 {
        self.dice.below(end)
    }

    /// Any key at all, with an account or without.
    fn any_key(&mut self) -> AccountId {
        let at = self.below(u32::try_from(self.known.len()).unwrap());
        self.known.iter().nth(at as usize).unwrap().clone()
    }

    /// Mostly somebody with an account that works.
    fn anybody(&mut self) -> AccountId {
        let mut who = self.any_key();
        for _ in 0..self.below(40) {
            if status(&who) == Some(AccountStatus::Active) {
                break;
            }
            who = self.any_key();
        }
        who
    }

    /// Mostly somebody of whom `is` holds.
    fn somebody(&mut self, is: impl Fn(&AccountId) -> bool) -> AccountId {
        let mut who = self.anybody();
        for _ in 0..self.below(40) {
            if is(&who) {
                break;
            }
            who = self.any_key();
        }
        who
    }

    /// New people with new keys.
    fn grow(&mut self) {
        let first = self.generations * KEYS;
        self.known.extend((first..first + KEYS).map(key));
        self.generations += 1;
    }

    /// The `n`th of one of the last two generations.
    fn person(&mut self, n: u32) -> u32 {
        (self.generations - 1).saturating_sub(self.below(2)) * PEOPLE + n
    }

    /// Who `who` says to be: mostly who they were before.
    fn person_of(&mut self, who: &AccountId) -> u32 {
        let before = self.was.get(who).copied();
        let n = self.below(PEOPLE);
        match before {
            Some(person) if self.below(8) > 0 => person,
            _ => self.person(n),
        }
    }

    fn level(&mut self) -> u8 {
        [1, capita_rules::alpha::DOCUMENT_LEVEL][usize::from(self.below(4) > 0)]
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
        let kind = person % PEOPLE;
        let year = match kind {
            6 => 2013,
            7 => 2020,
            8 => 2026,
            n => 1950 + u16::try_from(n).unwrap() * 9,
        };
        Date::new(year, 1 + u8::try_from(kind).unwrap(), 28).unwrap()
    }

    /// The key the identity service gives a person.
    fn pseudonym(person: u32) -> [u8; 32] {
        sp_io::hashing::blake2_256(&[b"p", &person.to_le_bytes()[..]].concat())
    }

    fn claim(&mut self, person: u32, subject: &AccountId, level: u8) -> Claim {
        self.serial += 1;
        let mut serial = [0; 16];
        serial[..8].copy_from_slice(&self.serial.to_le_bytes());
        let now = Credential::now();
        let days = match self.below(4) {
            0 => 1 + u64::from(self.below(100)),
            _ => 366,
        };
        let claim = Claim {
            issuer: IssuerId(0),
            serial: Serial(serial),
            subject: Capita::id(subject.clone()),
            subject_ref: SubjectRef(Self::pseudonym(person)),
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

    /// Somebody without a document, a helper and two others who know them,
    /// and the identity service: in one place, one after the other (ADR
    /// 0195). Now and then a word is missing, or the person has an account.
    fn stand_together(&mut self) {
        use pallet_capita_family::Call;
        let subject = self.somebody(|who| {
            status(who) == Some(AccountStatus::Active)
                && !Capita::has_person(&Capita::id(who.clone()))
        });
        let free = |person: &u32| {
            let subject = SubjectRef(Self::pseudonym(*person));
            let person = capita_credential::check::person_id::<HostCrypto>(Realm(0), &subject);
            Capita::holder_of(&person).is_none()
        };
        let young = (self.generations - 1) * PEOPLE;
        let person = match (young..young + GROWN).find(free) {
            Some(person) if self.below(5) > 0 => person,
            _ => self.person_of(&subject),
        };
        let members: Vec<_> = self
            .known
            .iter()
            .filter(|who| verified(who) && **who != subject)
            .cloned()
            .collect();
        let (mut helpers, mut others): (Vec<_>, Vec<_>) =
            members.into_iter().partition(crate::Family::is_helper);
        if helpers.is_empty() {
            if let Some(who) = others.pop() {
                let call = Call::accredit {
                    who: who.clone(),
                    accredited: true,
                };
                self.next.push_back((None, call.into()));
                helpers.push(who);
            }
        }
        let first = self.below(8) as usize;
        let enough = capita_rules::alpha::VOUCHERS as usize;
        let first = first.min(others.len());
        others.rotate_left(first);
        for by in helpers
            .into_iter()
            .take(1)
            .chain(others.into_iter().take(enough))
        {
            if self.below(12) > 0 {
                let who = subject.clone();
                self.next.push_back((Some(by), Call::vouch { who }.into()));
            }
        }
        let claim = self.claim(person, &subject, 1);
        let signature = signed(&claim);
        self.was.insert(subject.clone(), person);
        self.next.push_back((
            Some(subject),
            pallet_capita_credential::Call::present {
                claim,
                signature,
                name: None,
            }
            .into(),
        ));
    }

    /// One call and who sends it; `None`: root.
    #[allow(clippy::too_many_lines)]
    fn call(&mut self) -> (Option<AccountId>, RuntimeCall) {
        if let Some(next) = self.next.pop_front() {
            return next;
        }
        // Who can do it mostly tries it: a storm of refusals tests little.
        let what = self.below(60);
        let who = match what {
            5..=7 | 25 | 26 | 29..=31 => self.somebody(has_money),
            13 | 14 => self.somebody(rested),
            36 if self.below(2) == 0 => self.somebody(sells_without_id),
            27 | 28 | 36 | 39 | 40 | 48..=50 | 55..=57 => self.somebody(verified),
            41 | 42 => self.somebody(|who| {
                let family = family_of(who);
                pallet_capita_family::OfFamily::<Runtime>::iter_key_prefix(family)
                    .next()
                    .is_some()
            }),
            17 => self.somebody(|who| {
                pallet_capita_credential::Moves::<Runtime>::contains_key(who)
                    || pallet_capita_credential::MoveOf::<Runtime>::contains_key(who)
            }),
            _ => self.anybody(),
        };
        let to = match what {
            29..=31 => self.somebody(verified),
            18..=20 => {
                self.somebody(|who| pallet_capita_credential::Moves::<Runtime>::contains_key(who))
            }
            _ => self.anybody(),
        };
        let sale = pallet_capita_market::NextNumber::<Runtime>::get();
        let back = u32::try_from(sale).unwrap().clamp(1, 8);
        let sale = sale.saturating_sub(1 + u64::from(self.below(back)));
        let case = pallet_capita_works::NextCase::<Runtime>::get();
        let back = u32::try_from(case).unwrap().clamp(1, 5);
        let case = case.saturating_sub(1 + u64::from(self.below(back)));
        let item = [u8::try_from(self.below(4)).unwrap(); 32];
        let user = |call: RuntimeCall| (Some(who.clone()), call);
        match what {
            0 | 1 => (Some(self.any_key()), pallet_capita::Call::open {}.into()),
            2..=4 => user(pallet_capita::Call::claim {}.into()),
            5..=7 => {
                let amount = self.cents(&who);
                user(pallet_capita::Call::transfer { to, amount }.into())
            }
            8 if self.below(4) == 0 => user(pallet_capita::Call::close {}.into()),
            9 if self.below(3) == 0 => user(pallet_capita::Call::freeze_own {}.into()),
            10..=14 => {
                let (person, level) = (self.person_of(&who), self.level());
                self.was.insert(who.clone(), person);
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
                // Somebody lost a phone: the person of another account.
                let (person, level) = (self.person_of(&to), self.level());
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
                // Packages too, once there are some.
                let packages = pallet_capita_works::Packages::<Runtime>::iter_keys();
                let item = match self.below(3) {
                    0 => packages.last().unwrap_or(item),
                    _ => item,
                };
                // In the 1-cent corner, for what the place allows, or more.
                let corner = pallet_capita_works::Places::<Runtime>::iter().last();
                if let Some((seller, work, place)) = corner.filter(|_| self.below(3) == 0) {
                    let most = u64::from(place).saturating_add(u64::from(self.below(4) == 0));
                    return user(
                        pallet_capita_market::Call::buy {
                            seller: AccountId::from(Capita::resolve(seller).0),
                            item: work.0,
                            order,
                            amount: Amount::from_cents(most),
                            delivery: Delivery::Digital,
                        }
                        .into(),
                    );
                }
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
            36 if self.below(3) == 0 => {
                // Whoever has a work puts it into the corner, or takes it out.
                let works = pallet_capita_works::Works::<Runtime>::iter();
                let Some((item, work)) = works.last() else {
                    return user(
                        pallet_capita_works::Call::offer {
                            item: ContentHash(item),
                        }
                        .into(),
                    );
                };
                let place = pallet_capita_works::Places::<Runtime>::get(work.seller, item);
                let seller = AccountId::from(Capita::resolve(work.seller).0);
                let works = vec![item].try_into().unwrap();
                let call = match place {
                    None => pallet_capita_works::Call::enter { works },
                    Some(_) => pallet_capita_works::Call::leave { works },
                };
                (Some(seller), call.into())
            }
            36 if self.below(3) == 0 => {
                // Three at once: one of them often waits already.
                let items = [item, [7; 32], [8; 32]].map(ContentHash).to_vec();
                let items = items.try_into().unwrap();
                user(pallet_capita_works::Call::offer_many { items }.into())
            }
            36 if self.below(3) == 0 => {
                // Whoever has two works sells them together.
                let mut of = std::collections::BTreeMap::<_, Vec<_>>::new();
                for (item, work) in pallet_capita_works::Works::<Runtime>::iter() {
                    of.entry(work.seller).or_default().push(item);
                }
                // One who may: the storm bans many.
                let may = |seller: &capita_core::types::AccountId| {
                    use pallet_capita_works::Accounts as _;
                    crate::market::Sellers::selling(&Capita::resolve(*seller)).is_some()
                };
                let two = of
                    .into_iter()
                    .find(|(seller, works)| works.len() > 1 && may(seller));
                let (seller, mut works) = two.unwrap_or((Capita::id(who.clone()), vec![]));
                works.sort();
                let seller = Capita::resolve(seller);
                (
                    Some(AccountId::from(seller.0)),
                    pallet_capita_works::Call::pack {
                        works: works.try_into().unwrap(),
                    }
                    .into(),
                )
            }
            36 => user(
                pallet_capita_works::Call::offer {
                    item: ContentHash(item),
                }
                .into(),
            ),
            37 => {
                // Mostly about a case that waits: else hardly a work gets in.
                let waits = pallet_capita_works::Cases::<Runtime>::iter_keys().next();
                let case = waits.filter(|_| self.below(4) > 0).unwrap_or(case);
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
                let kid = GROWN + self.below(PEOPLE - GROWN);
                let person = self.person(kid);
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
                    1 => {
                        let offers = pallet_capita::LoanOffers::<Runtime>::iter_keys();
                        let nobody = Capita::id(who);
                        let (lender, borrower) = offers.last().unwrap_or((nobody, nobody));
                        (
                            Some(AccountId::from(borrower.0)),
                            pallet_capita::Call::accept_loan {
                                lender: AccountId::from(lender.0),
                            }
                            .into(),
                        )
                    }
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
            44..=47 => (
                None,
                pallet_capita::Call::purchase {
                    account: to,
                    amount: Amount::from_cents(7_777),
                }
                .into(),
            ),
            48..=50 => user(
                pallet_capita_ballot::Call::register {
                    commitment: capita_ballot::wire::Field32(core::array::from_fn(|n| {
                        if n < 4 {
                            u8::try_from(self.below(256)).unwrap()
                        } else {
                            0
                        }
                    })),
                }
                .into(),
            ),
            51..=53 => {
                // One verification step, sometimes with somebody else's face.
                let person = match self.below(5) {
                    0 => self.person_of(&to),
                    _ => self.person_of(&who),
                };
                let step = self.dice.below(StepKind::ALL.len() as u32);
                let mut claim = self.claim(person, &who, 1);
                claim.born = None;
                claim.attributes = vec![Attribute {
                    key: StepKind::ALL[step as usize].attribute(),
                    value: AttrValue(1),
                }];
                let signature = signed(&claim);
                user(pallet_capita_credential::Call::prove { claim, signature }.into())
            }
            55..=58 => {
                use pallet_capita_family::{Helpers, Words};
                // Enough words for one person, now and then.
                let waiting = Words::<Runtime>::iter()
                    .filter(|(_, words)| !words.is_empty())
                    .max_by_key(|(_, words)| words.len())
                    .map(|(who, _)| who);
                let whom = waiting.filter(|_| self.below(5) > 0).unwrap_or(to);
                match what {
                    58 if self.below(3) == 0 && self.below(4) == 0 => {
                        let barred = self.below(2) == 0;
                        (None, pallet_capita_family::Call::bar { who, barred }.into())
                    }
                    58 => {
                        let who = self.somebody(verified);
                        let accredited = self.below(4) > 0;
                        (
                            None,
                            pallet_capita_family::Call::accredit { who, accredited }.into(),
                        )
                    }
                    57 => {
                        let helper = Helpers::<Runtime>::iter_keys()
                            .find_map(|name| {
                                pallet_capita_family::FamilyOf::<Runtime>::iter()
                                    .find(|(who, of)| *of == name && crate::Family::is_helper(who))
                            })
                            .map_or(who, |(helper, _)| helper);
                        (
                            Some(helper),
                            pallet_capita_family::Call::vouch { who: whom }.into(),
                        )
                    }
                    _ => user(pallet_capita_family::Call::vouch { who: whom }.into()),
                }
            }
            59 => {
                self.stand_together();
                match self.next.pop_front() {
                    Some(first) => first,
                    None => user(pallet_capita::Call::claim {}.into()),
                }
            }
            _ if self.below(2) == 0 => {
                // Everything that waits, as an app sends it after the ID.
                let waits = pallet_capita_market::Purchases::<Runtime>::iter()
                    .filter(|(_, sale)| sale.stage == capita_core::escrow::Stage::Accepted)
                    .map(|(number, _)| number)
                    .take(pallet_capita_market::MOST_AT_ONCE as usize);
                let numbers = waits.collect::<Vec<_>>().try_into().unwrap();
                user(pallet_capita_market::Call::settle_many { numbers }.into())
            }
            _ => user(pallet_capita_market::Call::settle { number: sale }.into()),
        }
    }

    fn wait(&mut self) {
        let secs = match self.below(4) {
            0 => u64::from(self.below(7_200)),
            1 | 2 => u64::from(self.below(5)) * DAY + 1,
            _ if self.below(4) == 0 => u64::from(self.below(60)) * DAY,
            _ => DAY / 2,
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
/// the shares of its claim each used (task 2.70).
#[derive(Default)]
struct Cost {
    times: u32,
    longest: std::time::Duration,
    claimed: std::time::Duration,
    shares: Vec<u64>,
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
        cost.shares.push(u64::try_from(share).unwrap());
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
        hook("Ballot hook", || crate::Ballot::on_initialize(block));
        hook("Petition hook", || crate::Petition::on_initialize(block));
        hook("Ratings hook", || crate::Ratings::on_initialize(block));
    }
    shifts(to);
}

/// The shifts of the writers up to block `to` end, each with a chance.
fn shifts(to: u32) {
    use pallet_capita_writers::{Chance, CurrentShift, OnChance};
    if !crate::configs::DecidersRules::get().on {
        return;
    }
    let now = to / crate::HOURS;
    while CurrentShift::<Runtime>::get() < now {
        let shift = CurrentShift::<Runtime>::get();
        CurrentShift::<Runtime>::put(shift + 1);
        crate::deciders::Lots::on_chance(&Chance {
            shift,
            opened: 5,
            mix: sp_io::hashing::blake2_256(&shift.encode()),
        });
    }
}

/// Somebody opens a case about whatever is there to decide, everybody asked
/// answers or not, and the board changes now and then (ADR 0191). With a
/// dice of its own: the storm around it stays the same.
fn quarrels(seed: u64, step: u32, done: &mut std::collections::BTreeMap<String, u32>) {
    use pallet_capita_deciders::{Board, Cases, Subject, Subjects};
    let dice = sp_io::hashing::blake2_256(&(seed, step).encode());
    let members: Vec<AccountId> = pallet_capita::PlaceAt::<Runtime>::iter_values()
        .map(|id| AccountId::from(id.0))
        .collect();
    if members.is_empty() {
        return;
    }
    let some = |n: usize| members[usize::from(dice[n]) % members.len()].clone();
    if Board::<Runtime>::get().is_empty() || dice[0] < 4 {
        let mut board = vec![some(1), some(2), some(3)];
        board.sort();
        board.dedup();
        let board = board.try_into().unwrap();
        crate::Deciders::set_board(RuntimeOrigin::root(), board).unwrap();
    }
    let sales = pallet_capita_market::Purchases::<Runtime>::iter_keys().map(Subject::Sale);
    let cases: Vec<_> = pallet_capita_works::Cases::<Runtime>::iter_keys().collect();
    let late = cases.clone().into_iter().map(Subject::Late);
    let works = cases.into_iter().map(Subject::Work);
    let moves = pallet_capita_credential::Moves::<Runtime>::iter_keys().map(Subject::Move);
    let offer = std::iter::once(Subject::Offer([dice[4]; 32]));
    let all = sales.chain(works).chain(moves).chain(offer).chain(late);
    for (n, subject) in all.enumerate() {
        // Most quarrels end in the other ways.
        if !dice[(n + 7) % 32].is_multiple_of(8) {
            continue;
        }
        let Some(look) = crate::deciders::Quarrels::look(&subject) else {
            continue;
        };
        let board = Board::<Runtime>::get();
        // parties are named by their first key, and act with the one they have
        let now = |who: &AccountId| AccountId::from(Capita::resolve(CoreId(who.clone().into())).0);
        let who = now(look.parties.first().or(board.first()).unwrap());
        // Only the board says who else is party to it: the owner of an offer.
        let others = match subject {
            Subject::Offer(_) => vec![some(5)],
            _ => vec![],
        };
        let opened = crate::Deciders::open(
            RuntimeOrigin::signed(who),
            subject,
            dice,
            others.try_into().unwrap(),
        );
        let locked = pallet_capita_deciders::Error::<Runtime>::Locked;
        assert!(
            opened.is_ok() || opened == Err(already()) || opened == Err(locked.into()),
            "{opened:?}"
        );
    }
    let open: Vec<_> = Cases::<Runtime>::iter().collect();
    for (n, (subject, case)) in open.into_iter().enumerate() {
        let asked: Vec<AccountId> = if case.seats == 0 {
            Board::<Runtime>::get().into_inner()
        } else {
            case.votes.iter().map(|(who, _)| who.clone()).collect()
        };
        let now = |who: AccountId| AccountId::from(Capita::resolve(CoreId(who.into())).0);
        // The sides say their word, and everybody names a desk (ADR 0196).
        for (m, who) in case.parties.iter().chain(&asked).enumerate() {
            let who = RuntimeOrigin::signed(now(who.clone()));
            let _ = crate::Deciders::say(who.clone(), subject.clone(), dice);
            if dice[(9 + m) % 32].is_multiple_of(2) {
                let desk = pallet_capita_deciders::Desk {
                    box_key: dice,
                    sign_key: dice,
                };
                let _ = crate::Deciders::set_desk(who, desk);
            }
        }
        for (m, who) in asked.into_iter().enumerate() {
            let (juror, who) = (who.clone().into(), now(who));
            let lot = dice[(5 + n * 3 + m) % 32];
            if case.seats > 0 && lot % 18 > 3 {
                let sealed = crate::tests::deciders::sealed_by(juror, &subject, lot % case.answers);
                let said = RuntimeCall::from(sealed).dispatch(RuntimeOrigin::signed(who));
                // Refused to somebody who said it before or whose account is
                // locked, never for the proofs.
                let bad = pallet_capita_deciders::Error::<Runtime>::BadSeal.into();
                assert!(said.map_err(|e| e.error) != Err(bad), "{subject:?}");
                if said.is_ok() {
                    *done
                        .entry("Deciders(Call::answer_sealed".into())
                        .or_default() += 1;
                }
                continue;
            }
            let answer = match lot % 18 {
                0..=2 => Some(lot % case.answers),
                3 => None,
                _ => continue,
            };
            // Refused: answered already, a party, or it is decided.
            let _ = crate::Deciders::answer(RuntimeOrigin::signed(who), subject.clone(), answer);
        }
        // The trustees, each when they like; refused until all have answered.
        for number in (1..=5).filter(|m| !dice[(n + m) % 32].is_multiple_of(3)) {
            if pallet_capita_deciders::Ballots::<Runtime>::contains_key(&subject) {
                let number = u16::try_from(number).unwrap();
                let _ = crate::tests::deciders::counts(number, &subject);
                if !Cases::<Runtime>::contains_key(&subject) {
                    *done.entry("Deciders(Call::count".into()).or_default() += 1;
                }
            }
        }
    }
}

/// Members report registered works, sellers answer or say nothing, and object
/// late (ADR 0192). With a dice of its own, like the quarrels.
fn finders(seed: u64, step: u32) {
    use capita_goods::case::Stage;
    use pallet_capita_market::NextNumber;
    use pallet_capita_works::{CaseOf, Cases, Prices, Works as Registry};
    let dice = sp_io::hashing::blake2_256(&(seed, step, "finders").encode());
    let some = |n: usize, of: usize| usize::from(dice[n]) % of.max(1);
    let by = |id: CoreId| RuntimeOrigin::signed(AccountId::from(Capita::resolve(id).0));
    let members: Vec<_> = pallet_capita::PlaceAt::<Runtime>::iter_values().collect();
    let works: Vec<_> = Registry::<Runtime>::iter().collect();
    // A few works of a few sellers; the service finds nothing against them.
    let (author, item) = (
        members.get(some(8, members.len().min(3))),
        ContentHash(dice),
    );
    if let (Some(author), true) = (author, works.len() < 12 && dice[9] < 64) {
        let _ = Works::offer(by(*author), item);
        if let Some(case) = CaseOf::<Runtime>::get(Market::first(author), item) {
            let check = Check {
                service: 0,
                case,
                item,
                prints: [0; 32],
                finding: Finding::New,
            };
            let signature = checker().sign(&check.bytes(&Works::audience())).0;
            Works::found(RuntimeOrigin::none(), check, signature).unwrap();
        }
    }
    // Whoever sells several works has something held when one is found stolen.
    if let (Some(who), Some((item, work)), true) = (
        members.get(some(3, members.len())),
        works.get(some(4, works.len())),
        dice[5] < 160,
    ) {
        let (number, seller) = (NextNumber::<Runtime>::get(), Capita::resolve(work.seller));
        let (cents, way) = (1 + u64::from(dice[6] % 50), Delivery::Digital);
        let cents = Amount::from_cents(cents);
        // Refused: their own, a ban, no Capita left …
        if Market::buy(
            by(*who),
            AccountId::from(seller.0),
            item.0,
            dice,
            cents,
            way,
        )
        .is_ok()
        {
            let _ = Market::sent(by(seller), number);
        }
    }
    let sold: Vec<_> = Prices::<Runtime>::iter_keys()
        .map(|(item, _)| ContentHash(item))
        .filter(|item| Registry::<Runtime>::contains_key(item))
        .collect();
    let works = match works.into_iter().map(|(item, _)| item) {
        all if sold.is_empty() || dice[7] < 64 => all.collect(),
        _ => sold,
    };
    if let (Some(who), Some(item)) = (
        members.get(some(0, members.len())),
        works.get(some(1, works.len())),
    ) {
        let within = pallet_capita_works::Packages::<Runtime>::iter()
            .find(|(_, package)| dice[2] < 128 && package.works.contains(item))
            .map(|(name, _)| name);
        // Refused: their own, looked at already, a pause, not registered …
        let _ = Works::report(by(*who), *item, within, dice);
    }
    for (n, (number, case)) in Cases::<Runtime>::iter().enumerate() {
        let speaks = match case.stage {
            Stage::Reported(_) => 48,
            Stage::Disputed { heard: false, .. } => 24,
            Stage::Missed { .. } => 32,
            _ => continue,
        };
        if dice[(n + 5) % 32] < speaks {
            let _ = Works::object(by(case.seller), number, dice);
        }
        // The authority is quicker than any board.
        if case.stage.about_registered() && dice[(n + 11) % 32] < 24 {
            let _ = Works::decide(RuntimeOrigin::root(), number, Work::Stolen, dice);
        }
    }
}

fn already() -> sp_runtime::DispatchError {
    pallet_capita_deciders::Error::<Runtime>::OpenAlready.into()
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
            ("petition", crate::Petition::try_state(block)),
            ("ratings", crate::Ratings::try_state(block)),
            ("deciders", crate::Deciders::try_state(block)),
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
    // One place in the census for one person, and each place somebody's.
    let mut places: Vec<u32> = pallet_capita_ballot::LeafOf::<Runtime>::iter_values()
        .map(|place| place.leaf)
        .collect();
    places.sort_unstable();
    let mut living: Vec<u32> = Vec::new();
    for page in 0..=pallet_capita_ballot::LeafCount::<Runtime>::get() / pallet_capita_ballot::PAGE {
        for (at, leaf) in (0..).zip(pallet_capita_ballot::Leaves::<Runtime>::get(page)) {
            if leaf.removed.is_none() {
                living.push(page * pallet_capita_ballot::PAGE + at);
            }
        }
    }
    if places != living {
        return Err(format!(
            "places of voters {places:?}, but living {living:?}"
        ));
    }
    // Every other place waits to be filled again.
    let (first, end) = pallet_capita_ballot::EmptiedEnds::<Runtime>::get();
    let count = |n: usize| u32::try_from(n).unwrap();
    let voters = pallet_capita_ballot::Voters::<Runtime>::get();
    if count(living.len()) != voters
        || pallet_capita_ballot::LeafCount::<Runtime>::get() - voters != end - first
        || count(pallet_capita_ballot::Emptied::<Runtime>::iter_keys().count()) != end - first
    {
        return Err(format!("{voters} voters, but living {living:?}"));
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

/// Less than a document counts only for children, and for people others stand
/// for (ADR 0195). Of a chain that began with that rule: older ones have
/// members from before it, until their verification ends.
fn somebody_stands_for_everybody() -> Result<(), String> {
    for (id, state) in pallet_capita::Accounts::<Runtime>::iter() {
        let who = AccountId::from(id.0);
        let weak = state.level.0 > 0 && state.level.0 < capita_rules::alpha::DOCUMENT_LEVEL;
        if weak
            && !pallet_capita_family::Children::<Runtime>::contains_key(&who)
            && !pallet_capita_family::Vouched::<Runtime>::contains_key(&who)
        {
            return Err(format!("nobody stands for {who:?}, who has no document"));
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
        if matches!(
            status(&account),
            Some(AccountStatus::Frozen | AccountStatus::HolderFrozen)
        ) {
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
        // With a document, or as somebody others stand for.
        let level = match pallet_capita_family::Children::<Runtime>::contains_key(&account)
            || pallet_capita_family::Vouched::<Runtime>::contains_key(&account)
        {
            true => 1,
            false => capita_rules::alpha::DOCUMENT_LEVEL,
        };
        // The same person again: found by trying them all.
        let verified = (0..PEOPLE * chaos.generations).any(|person| {
            let mut claim = chaos.claim(person, &account, level);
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
    // Tried in vain often enough, the next try may be a year away; whoever
    // does not want to wait asks.
    let numbers = pallet_capita_market::Purchases::<Runtime>::iter_keys();
    for number in numbers.collect::<Vec<_>>() {
        let _ = Market::settle(RuntimeOrigin::signed(key(0)), number);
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

/// What has to work at least once in twelve storms. (No loan is ever made:
/// the rules allow no credit line yet.)
const EVERYTHING: &[&str] = &[
    "Ballot(Call::register",
    "Capita(Call::claim",
    "Capita(Call::close",
    "Capita(Call::freeze_own",
    "Capita(Call::offer_loan",
    "Capita(Call::open",
    "Capita(Call::purchase",
    "Capita(Call::set_status",
    "Capita(Call::transfer",
    "Credential(Call::complete_move",
    "Credential(Call::present",
    "Credential(Call::prove",
    "Credential(Call::renew",
    "Credential(Call::request_move",
    "Credential(Call::revoke",
    "Credential(Call::stop_move",
    "Deciders(Call::answer_sealed",
    "Deciders(Call::count",
    "Family(Call::act_for",
    "Family(Call::add_child",
    "Family(Call::bar",
    "Family(Call::vouch",
    "Kudos(Call::claim",
    "Kudos(Call::reserve",
    "Market(Call::buy",
    "Market(Call::give_back",
    "Market(Call::sent",
    "Market(Call::settle_many",
    "Works(Call::enter",
    "Works(Call::found",
    "Works(Call::leave",
    "Works(Call::offer",
    "Works(Call::offer_many",
    "Works(Call::pack",
    "Works(Call::sanction",
    "a case lapsed",
    "a closed person came back",
    "a person without a document was verified",
    "a finder was paid",
    "a jury decided",
    "a late objection was decided",
    "a report was wrong",
    "a work was reported",
    "an account closed by itself",
    "the board decided",
];

/// Writes the whole state, as `upgrade.rs` reads it: what a later runtime
/// has to take over (ADR 0082). To be made before a stored record changes
/// its form: `CAPITA_SAVE_STATES=<dir> CAPITA_CHAOS_SEEDS=2 cargo test … chaos`.
fn save(path: &std::path::Path) {
    let mut pairs = Vec::<(Vec<u8>, Vec<u8>)>::new();
    let mut key = Vec::new();
    while let Some(next) = sp_io::storage::next_key(&key) {
        let value = sp_io::storage::get(&next).unwrap_or_default();
        pairs.push((next.clone(), value.to_vec()));
        key = next;
    }
    std::fs::write(path, pairs.encode()).unwrap();
}

/// Two of three storms rage while every year of life pays once (ADR 0120):
/// the past flowing in after the document, or a year claimed by each step.
fn years_of_life(seed: u64) {
    pallet_capita::ParamsVersions::<Runtime>::mutate(0, |rules| {
        let rules = &mut rules.as_mut().unwrap().issuance;
        if seed.is_multiple_of(3) {
            return;
        }
        rules.policy.payout = PayoutPolicy::AgeLadder;
        rules.years.on = true;
        if seed % 3 == 2 {
            rules.years.back_pay_days = 0;
            rules.years.next_year_days = 60;
            for step in &mut rules.years.steps {
                step.open = true;
                step.years = u8::from(step.kind != StepKind::Email);
            }
        }
        assert_eq!(rules.years.validate(true), Ok(()));
    });
}

/// One storm. Returns how many calls went through, by name.
fn storm(seed: u64, steps: u32) -> std::collections::BTreeMap<String, u32> {
    let mut done = std::collections::BTreeMap::<String, u32>::new();
    crate::tests::new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let mut chaos = Chaos::begin(seed);
        years_of_life(seed);
        for step in 0..steps {
            if step % GENERATION == GENERATION - 1 {
                chaos.grow();
            }
            if chaos.below(7) == 0 {
                chaos.wait();
                chaos.say(format!("-- {}", Capita::now().secs()));
            } else {
                let (who, call) = chaos.call();
                let name = format!("{call:?}");
                let short: String = name.chars().take_while(|c| *c != '{').collect();
                let short = short.trim_end_matches([' ', ')']).to_owned();
                let origin = match (&who, &call) {
                    (Some(who), _) => RuntimeOrigin::signed(who.clone()),
                    (None, RuntimeCall::Works(pallet_capita_works::Call::found { .. })) => {
                        RuntimeOrigin::none()
                    }
                    (None, _) => RuntimeOrigin::root(),
                };
                let claimed = call.get_dispatch_info().call_weight;
                // What a key nobody stands behind may not send never comes in.
                if who.as_ref().is_some_and(|who| {
                    WhoSends::sender(who, Some(&call)) == Sender::NewKey
                        && !WhoSends::open_to_new_keys(&call)
                }) {
                    continue;
                }
                let start = std::time::Instant::now();
                let result = call.dispatch(origin).map(|_| ()).map_err(|e| e.error);
                if result.is_ok() {
                    note(&short, start.elapsed(), claimed);
                }
                *done
                    .entry(match &result {
                        Ok(()) => short,
                        Err(sp_runtime::DispatchError::Module(m)) => {
                            format!("{short} refused: {}", m.message.unwrap_or("?"))
                        }
                        Err(other) => format!("{short} refused: {other:?}"),
                    })
                    .or_default() += 1;
                chaos.say(format!("{who:?}: {name}\n      {result:?}"));
            }
            if step % 4 == 0 {
                quarrels(seed, step, &mut done);
                finders(seed, step);
            }
            // Looking at everything costs most of the time.
            if step % 3 > 0 {
                continue;
            }
            if let Err(broken) = holds().and_then(|()| somebody_stands_for_everybody()) {
                panic!(
                    "seed {seed}, step {step}: {broken}\n{}",
                    chaos.log.join("\n")
                );
            }
        }
        if let Some(dir) = std::env::var_os("CAPITA_SAVE_STATES") {
            save(&std::path::Path::new(&dir).join(format!("storm-{seed}.state")));
        }
        if let Err(stuck) = nothing_is_stuck(&mut chaos) {
            panic!("seed {seed}, after the storm: {stuck}");
        }
        for event in frame_system::Pallet::<Runtime>::events() {
            use capita_core::ports::Event as Rule;
            use pallet_capita::Event as Money;
            use pallet_capita_credential::Event as Claimed;
            use pallet_capita_deciders::{Event, Subject};
            use pallet_capita_market::Event as Sale;
            use pallet_capita_works::Event as Work;
            let name = match event.event {
                crate::RuntimeEvent::Capita(Money::ClosedByItself { .. }) => {
                    "an account closed by itself"
                }
                crate::RuntimeEvent::Capita(Money::Rule(Rule::StatusChanged {
                    from: AccountStatus::Closed,
                    ..
                })) => "a closed person came back",
                crate::RuntimeEvent::Credential(Claimed::Presented { account, level, .. })
                    if level.0 == 1
                        && pallet_capita_family::Vouched::<Runtime>::contains_key(&account) =>
                {
                    "a person without a document was verified"
                }
                crate::RuntimeEvent::Market(Sale::Rewarded { .. }) => "a finder was paid",
                crate::RuntimeEvent::Market(Sale::RewardDue { .. }) => "a finder is owed",
                crate::RuntimeEvent::Works(Work::Report { .. }) => "a work was reported",
                crate::RuntimeEvent::Works(Work::Stays { .. }) => "a report was wrong",
                crate::RuntimeEvent::Deciders(Event::Decided {
                    subject: Subject::Late(_),
                    ..
                }) => "a late objection was decided",
                crate::RuntimeEvent::Deciders(Event::Decided { jury: true, .. }) => {
                    "a jury decided"
                }
                crate::RuntimeEvent::Deciders(Event::Decided { .. }) => "the board decided",
                crate::RuntimeEvent::Deciders(Event::Lapsed { .. }) => "a case lapsed",
                _ => continue,
            };
            *done.entry(name.to_owned()).or_default() += 1;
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
    // A storm in which something never works says nothing about it.
    if seeds >= 12 {
        let never: Vec<_> = EVERYTHING
            .iter()
            .filter(|call| !done.contains_key(**call))
            .collect();
        assert!(never.is_empty(), "never done: {never:?}");
    }
    // Read it from a build with optimisation (`--release`); native code, the
    // state in memory (`docs/adr/0082-chain-in-operation.md`).
    COSTS.with_borrow(|costs| {
        // The longest alone would tell of whatever else the computer did.
        println!("used of its claim: middle | 99 of 100 | most | longest | claimed | times | call");
        for (name, cost) in costs.iter() {
            let mut shares = cost.shares.clone();
            shares.sort_unstable();
            let at = |of_100: usize| shares[(shares.len() - 1) * of_100 / 100];
            println!(
                "{:>5} % | {:>5} % | {:>5} % | {:?} | {:?} | {} | {name}",
                at(50),
                at(99),
                at(100),
                cost.longest,
                cost.claimed,
                cost.times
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
