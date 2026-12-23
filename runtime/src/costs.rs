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

//! What the calls cost whose pallets estimate it by hand – market, works,
//! kudos, family, holders (tasks 2.13, 2.14, 2.33, 2.49) – measured on this
//! runtime, with the ledger, the claims and the holds they really work
//! with. A pallet of its own would have to imitate all of that.
//!
//! `scripts/benchmark-pallet.sh costs runtime/src/measured.rs` writes the
//! numbers, and a test holds every estimate against them
//! (`tests::what_was_estimated_by_hand_is_enough`).
//!
//! The accounts slept for 400 days and 16 versions of the rules, the most a
//! call catches up on; the purse is full, the lists are as long as they get.

use alloc::vec::Vec;
use codec::Encode as _;

use capita_core::escrow::{Delivery, Verdict as Sale};
use capita_core::types::{AccountId as CoreId, Amount, Date, Timestamp};
use capita_goods::case::{Check, Finding, Verdict};
use capita_goods::fingerprint::ContentHash;
use frame_benchmarking::v2::*;
use frame_support::dispatch::DispatchResult;
use frame_support::traits::Hooks;
use pallet_capita::benchmarking::{later, member, setup};
use pallet_capita_credential::benchmarking::{claim, listed, sign};
use sp_core::crypto::KeyTypeId;
use sp_runtime::traits::Dispatchable;

use crate::{
    AccountId, Capita, Credential, Family, Holders, Kudos, Market, Runtime, RuntimeCall,
    RuntimeOrigin, Works,
};

/// Not a pallet of the chain: the place of these benchmarks.
pub struct Pallet<T>(core::marker::PhantomData<T>);

/// The chain is this runtime.
pub trait Config: frame_system::Config {}
impl Config for Runtime {}

/// The one-time and service keys in the keystore of the benchmarks.
const KEY: KeyTypeId = KeyTypeId(*b"cost");
const DAY: u64 = 86_400;
const ITEM: [u8; 32] = [7; 32];
const PRICE: Amount = Amount::from_cents(100);

/// As many buyers and sellers as a block settles sales.
const BUYERS: [&str; 5] = ["buyer 0", "buyer 1", "buyer 2", "buyer 3", "buyer 4"];
const SELLERS: [&str; 5] = ["seller 0", "seller 1", "seller 2", "seller 3", "seller 4"];

fn by(who: &AccountId) -> RuntimeOrigin {
    RuntimeOrigin::signed(who.clone())
}

fn id(who: &AccountId) -> CoreId {
    Capita::id(who.clone())
}

/// The clock of the first day, the market open.
fn first_day() {
    setup::<Runtime>();
    crate::configs::MarketOpen::set(&true);
    crate::configs::MarketCountSales::set(&true);
}

/// Buyer and seller number `n`, and the seller's registered work.
fn traders(n: u8) -> (AccountId, AccountId, [u8; 32]) {
    let buyer = member::<Runtime>(BUYERS[usize::from(n)], 10 + n);
    let seller = member::<Runtime>(SELLERS[usize::from(n)], 20 + n);
    let mut item = ITEM;
    item[0] = n;
    registered(ContentHash(item), id(&seller));
    (buyer, seller, item)
}

fn registered(item: ContentHash, seller: CoreId) {
    pallet_capita_works::Works::<Runtime>::insert(
        item,
        pallet_capita_works::Work {
            seller,
            registered: Capita::now(),
            prints: [1; 32],
            stolen: false,
        },
    );
}

/// A sale the seller sent: its number, buyer and seller.
fn sent(n: u8, delivery: Delivery) -> Result<(u64, AccountId, AccountId), BenchmarkError> {
    let (buyer, seller, item) = traders(n);
    let number = pallet_capita_market::NextNumber::<Runtime>::get();
    Market::buy(by(&buyer), seller.clone(), item, [n; 32], PRICE, delivery)?;
    Market::sent(by(&seller), number)?;
    Ok((number, buyer, seller))
}

fn stage(number: u64) -> Option<capita_core::escrow::Stage> {
    pallet_capita_market::Purchases::<Runtime>::get(number).map(|sale| sale.stage)
}

fn one_time_key() -> sp_core::ed25519::Public {
    sp_io::crypto::ed25519_generate(KEY, None)
}

/// Seller `n` offers a file somebody else registered: held until its time
/// is up, then a violation. The number of the case.
fn held(n: u8) -> Result<(u64, AccountId), BenchmarkError> {
    let seller = member::<Runtime>(SELLERS[usize::from(n)], 20 + n);
    let item = ContentHash([n; 32]);
    registered(item, CoreId([0xee; 32]));
    let case = pallet_capita_works::NextCase::<Runtime>::get();
    Works::offer(by(&seller), item)?;
    Ok((case, seller))
}

/// A verified parent, 400 days on; the claim of an identity service for a
/// child born in 2020, made out to the account of `family` and `mark`.
fn child_of(
    family: &AccountId,
    mark: pallet_capita_family::Mark,
    serial: u8,
) -> Result<
    (
        AccountId,
        capita_credential::types::Claim,
        capita_credential::types::Signature,
    ),
    BenchmarkError,
> {
    let (issuer, signer) = listed::<Runtime>();
    let child = AccountId::from(pallet_capita_family::child_account(
        &family.clone().into(),
        &mark,
    ));
    let mut claim = claim::<Runtime>(issuer, serial, &child, 99);
    claim.level = capita_core::attributes::VerificationLevel(1);
    claim.born = Date::new(2020, 6, 15).ok();
    let bytes = capita_credential::encoding::claim_bytes(&Credential::audience(), &claim);
    let signature = sign(&signer, &bytes)?;
    Ok((child, claim, signature))
}

/// Most people of a circle.
const MOST: u32 = 15;

/// A full circle in office. Holders need no account of a person.
fn circle() -> Result<Vec<AccountId>, BenchmarkError> {
    setup::<Runtime>();
    let people: Vec<AccountId> = (0..MOST).map(|n| account("holder", n, 0)).collect();
    pallet_capita_holders::Holders::<Runtime>::put(pallet_capita_holders::Circle {
        people: people
            .clone()
            .try_into()
            .map_err(|_| "a circle has too many people")?,
        needed: MOST / 2 + 1,
    });
    Ok(people)
}

/// The longest call holders may propose.
fn long_call() -> RuntimeCall {
    frame_system::Call::remark {
        remark: alloc::vec![7; 4_090],
    }
    .into()
}

/// As many plans as a circle may have open, of the longest calls.
fn plans(people: &[AccountId]) {
    let until = Capita::now().secs() + 7 * DAY;
    let call: Vec<u8> = long_call().encode();
    let numbers = 0..MOST * pallet_capita_holders::PLANS_PER_HOLDER;
    for (number, who) in numbers.clone().zip(people.iter().cycle()) {
        pallet_capita_holders::Plans::<Runtime>::insert(
            number,
            pallet_capita_holders::Plan {
                by: who.clone(),
                call: call.clone().try_into().unwrap_or_default(),
                agreed: alloc::vec![who.clone()].try_into().unwrap_or_default(),
                enough_since: None,
                until,
                version: crate::VERSION.spec_version,
            },
        );
    }
    pallet_capita_holders::NextPlan::<Runtime>::put(numbers.end);
}

fn done(call: impl Into<RuntimeCall>, origin: RuntimeOrigin) -> DispatchResult {
    call.into()
        .dispatch(origin)
        .map(|_| ())
        .map_err(|e| e.error)
}

#[cfg(test)]
fn with_keys() -> sp_io::TestExternalities {
    let mut ext = crate::tests::new_ext(sp_genesis_builder::DEV_RUNTIME_PRESET);
    ext.register_extension(sp_keystore::KeystoreExt::new(
        sp_keystore::testing::MemoryKeystore::new(),
    ));
    ext
}

/// What the benchmarks of the other pallets ask of this runtime works: on a
/// chain without a clock, too.
#[test]
fn the_helper_opens_accounts_and_makes_persons() {
    use pallet_capita_door::Rules as _;
    use pallet_capita_writers::BenchmarkHelper as _;
    with_keys().execute_with(|| {
        crate::benchmarks::Bench::person(&AccountId::from([5; 32]));
        assert!(Capita::status_of(&CoreId([5; 32])).is_some());
        assert!(crate::identity::CapitaPurchases::can_buy(&AccountId::from(
            [5; 32]
        )));
    });
}

#[benchmarks]
mod benchmarks {
    use super::*;

    /// A purchase of a registered work.
    #[benchmark]
    fn market_buy() -> Result<(), BenchmarkError> {
        first_day();
        let (buyer, seller, item) = traders(0);
        later::<Runtime>();
        #[block]
        {
            Market::buy(by(&buyer), seller, item, [0; 32], PRICE, Delivery::Digital)?;
        }
        assert!(stage(0).is_some());
        Ok(())
    }

    /// The buyer has the goods: the seller is paid, the sale counts.
    #[benchmark]
    fn market_confirm() -> Result<(), BenchmarkError> {
        first_day();
        let (number, buyer, _) = sent(0, Delivery::Shipping)?;
        later::<Runtime>();
        #[block]
        {
            Market::confirm(by(&buyer), number)?;
        }
        assert_eq!(stage(number), Some(capita_core::escrow::Stage::Paid));
        Ok(())
    }

    /// The decider ends a dispute for the buyer and puts the violation on
    /// the seller's record.
    #[benchmark]
    fn market_decide() -> Result<(), BenchmarkError> {
        first_day();
        let (number, buyer, _) = sent(0, Delivery::Shipping)?;
        Market::complain(by(&buyer), number, [0; 32])?;
        later::<Runtime>();
        #[block]
        {
            Market::decide(RuntimeOrigin::root(), number, Sale::Refund, true)?;
        }
        assert_eq!(stage(number), Some(capita_core::escrow::Stage::Refunded));
        Ok(())
    }

    /// A block in which as many sales as it settles are due, each paid.
    #[benchmark]
    fn market_block() -> Result<(), BenchmarkError> {
        first_day();
        let mut sales = Vec::new();
        for n in 0..5 {
            sales.push(sent(n, Delivery::Digital)?.0);
        }
        let due = pallet_capita_market::DueOn::<Runtime>::iter_keys()
            .map(|(day, _)| day)
            .min();
        later::<Runtime>();
        pallet_capita_market::DueFrom::<Runtime>::set(due);
        #[block]
        {
            Market::on_initialize(1);
        }
        for number in sales {
            assert_eq!(stage(number), Some(capita_core::escrow::Stage::Paid));
        }
        Ok(())
    }

    /// One more offer of a seller with as many open ones as allowed but one.
    #[benchmark]
    fn works_offer() -> Result<(), BenchmarkError> {
        first_day();
        let seller = member::<Runtime>("seller", 1);
        let most = crate::configs::GoodsRules::get().open_offers;
        for n in 1..u8::try_from(most).map_err(|_| BenchmarkError::Stop("too many"))? {
            Works::offer(by(&seller), ContentHash([n; 32]))?;
        }
        let item = ContentHash([0xff; 32]);
        registered(item, CoreId([0xee; 32]));
        let case = pallet_capita_works::NextCase::<Runtime>::get();
        later::<Runtime>();
        #[block]
        {
            Works::offer(by(&seller), item)?;
        }
        assert!(pallet_capita_works::Cases::<Runtime>::contains_key(case));
        Ok(())
    }

    /// A checking service finds nothing: the work is registered.
    #[benchmark]
    fn works_found() -> Result<(), BenchmarkError> {
        first_day();
        let seller = member::<Runtime>("seller", 1);
        let item = ContentHash(ITEM);
        let key = one_time_key();
        Works::set_checker(RuntimeOrigin::root(), 0, Some(key.0))?;
        let case = pallet_capita_works::NextCase::<Runtime>::get();
        Works::offer(by(&seller), item)?;
        let check = Check {
            service: 0,
            case,
            item,
            prints: [3; 32],
            finding: Finding::New,
        };
        let signature = sp_io::crypto::ed25519_sign(KEY, &key, &check.bytes(&Works::audience()))
            .ok_or(BenchmarkError::Stop("no key in the keystore"))?;
        #[block]
        {
            Works::found(RuntimeOrigin::none(), check, signature.0)?;
        }
        assert!(pallet_capita_works::Works::<Runtime>::contains_key(item));
        Ok(())
    }

    /// The decider: stolen. The case ends, the seller goes on the ladder.
    #[benchmark]
    fn works_decide() -> Result<(), BenchmarkError> {
        first_day();
        let (case, seller) = held(1)?;
        #[block]
        {
            Works::decide(RuntimeOrigin::root(), case, Verdict::Stolen, [0; 32])?;
        }
        assert!(pallet_capita_works::Records::<Runtime>::contains_key(id(
            &seller
        )));
        Ok(())
    }

    /// A block in which as many cases as it settles are over.
    #[benchmark]
    fn works_block() -> Result<(), BenchmarkError> {
        first_day();
        let mut cases = Vec::new();
        for n in 0..5 {
            cases.push(held(n)?.0);
        }
        let due = pallet_capita_works::DueOn::<Runtime>::iter_keys()
            .map(|(day, _)| day)
            .min();
        later::<Runtime>();
        pallet_capita_works::DueFrom::<Runtime>::set(due);
        #[block]
        {
            Works::on_initialize(1);
        }
        for case in cases {
            assert!(!pallet_capita_works::Cases::<Runtime>::contains_key(case));
        }
        Ok(())
    }

    /// A reservation of a giver whose others, as many as allowed, are all
    /// over: every key is forgotten.
    #[benchmark]
    fn kudos_reserve() -> Result<(), BenchmarkError> {
        first_day();
        let giver = member::<Runtime>("giver", 1);
        for _ in 0..crate::configs::KudosMaxOpen::get() {
            Kudos::reserve(by(&giver), one_time_key().0, PRICE)?;
        }
        later::<Runtime>();
        let key = one_time_key();
        #[block]
        {
            Kudos::reserve(by(&giver), key.0, PRICE)?;
        }
        assert_eq!(
            pallet_capita_kudos::Open::<Runtime>::get(id(&giver)).len(),
            1
        );
        Ok(())
    }

    /// Kudos claimed: the last reservation that lives, the others are over.
    #[benchmark]
    fn kudos_claim() -> Result<(), BenchmarkError> {
        first_day();
        let giver = member::<Runtime>("giver", 1);
        let receiver = member::<Runtime>("receiver", 2);
        let mut key = one_time_key();
        for _ in 0..crate::configs::KudosMaxOpen::get() {
            key = one_time_key();
            Kudos::reserve(by(&giver), key.0, PRICE)?;
        }
        later::<Runtime>();
        pallet_capita_kudos::Open::<Runtime>::mutate(id(&giver), |open| {
            if let Some(last) = open.last_mut() {
                last.until = Timestamp::from_secs(Capita::now().secs() + DAY);
            }
        });
        let message = capita_core::kudos::claim_message(&key.0, &id(&receiver));
        let signature = sp_io::crypto::ed25519_sign(KEY, &key, &message)
            .ok_or(BenchmarkError::Stop("no key in the keystore"))?;
        #[block]
        {
            Kudos::claim(by(&receiver), key.0, signature.0)?;
        }
        assert!(!pallet_capita_kudos::Givers::<Runtime>::contains_key(key.0));
        Ok(())
    }

    /// A parent opens the account of a child.
    #[benchmark]
    fn family_add_child() -> Result<(), BenchmarkError> {
        first_day();
        let parent = member::<Runtime>("parent", 1);
        later::<Runtime>();
        let mark = [1; 16];
        let (child, claim, signature) = child_of(&parent, mark, 1)?;
        #[block]
        {
            Family::add_child(by(&parent), mark, claim, signature, false)?;
        }
        assert!(Capita::has_person(&id(&child)));
        Ok(())
    }

    /// The other parent asks for the account of the child.
    #[benchmark]
    fn family_ask_for_child() -> Result<(), BenchmarkError> {
        first_day();
        let first = member::<Runtime>("parent", 1);
        let other = member::<Runtime>("other parent", 2);
        later::<Runtime>();
        let mark = [1; 16];
        let (child, claim, signature) = child_of(&first, mark, 1)?;
        Family::add_child(by(&first), mark, claim, signature, false)?;
        let (_, claim, signature) = child_of(&other, mark, 2)?;
        #[block]
        {
            Family::add_child(by(&other), mark, claim, signature, true)?;
        }
        assert!(pallet_capita_credential::Moves::<Runtime>::contains_key(
            &child
        ));
        Ok(())
    }

    /// A parent acts for a child: what comes on top of the call itself, here
    /// one that ends at its first look (no move waits).
    #[benchmark]
    fn holders_accept() -> Result<(), BenchmarkError> {
        // The last of a full circle, while the one before has all its plans.
        let people = circle()?;
        plans(&people);
        let needed = MOST / 2 + 1;
        Holders::appoint(RuntimeOrigin::root(), people.clone(), needed)?;
        let hash = pallet_capita_holders::Appointed::<Runtime>::get()
            .map(|(circle, _)| circle.using_encoded(sp_io::hashing::blake2_256))
            .ok_or("no circle appointed")?;
        for who in people.iter().skip(1) {
            Holders::accept(by(who), hash)?;
        }
        #[block]
        {
            Holders::accept(by(&people[0]), hash)?;
        }
        assert_eq!(pallet_capita_holders::Plans::<Runtime>::count(), 0);
        Ok(())
    }

    #[benchmark]
    fn holders_propose() -> Result<(), BenchmarkError> {
        // Every plan but one is open, each as long as a call may be.
        let people = circle()?;
        plans(&people);
        pallet_capita_holders::Plans::<Runtime>::remove(0);
        let call = long_call();
        #[block]
        {
            Holders::propose(by(&people[0]), alloc::boxed::Box::new(call))?;
        }
        assert_eq!(
            pallet_capita_holders::Plans::<Runtime>::count(),
            MOST * pallet_capita_holders::PLANS_PER_HOLDER
        );
        Ok(())
    }

    #[benchmark]
    fn holders_agree() -> Result<(), BenchmarkError> {
        let people = circle()?;
        plans(&people);
        let hash = sp_io::hashing::blake2_256(&long_call().encode());
        #[block]
        {
            Holders::agree(by(&people[1]), 0, hash)?;
        }
        Ok(())
    }

    #[benchmark]
    fn family_act_for() -> Result<(), BenchmarkError> {
        first_day();
        let parent = member::<Runtime>("parent", 1);
        later::<Runtime>();
        let mark = [1; 16];
        let (child, claim, signature) = child_of(&parent, mark, 1)?;
        Family::add_child(by(&parent), mark, claim, signature, false)?;
        let call = pallet_capita_family::Call::<Runtime>::act_for {
            child,
            call: alloc::boxed::Box::new(pallet_capita_credential::Call::stop_move {}.into()),
        };
        let ended;
        #[block]
        {
            ended = done(call, by(&parent));
        }
        assert_eq!(
            ended,
            Err(pallet_capita_credential::Error::<Runtime>::NoMove.into())
        );
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, with_keys(), crate::Runtime);
}
