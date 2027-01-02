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
//! kudos, family, holders, deciders (tasks 2.13, 2.14, 2.33, 2.49, 2.97) –
//! measured on this runtime, with the ledger, the claims and the holds they really work
//! with. A pallet of its own would have to imitate all of that.
//!
//! Also what a writer's misbehaviour costs, in the largest shift and with
//! real proofs, and what 15 more versions of the rules do (task 2.89, ADR
//! 0171).
//!
//! `scripts/benchmark-pallet.sh costs runtime/src/measured.rs` writes the
//! numbers, and a test holds every estimate against them
//! (`tests::what_was_estimated_by_hand_is_enough`).
//!
//! The accounts slept for 400 days and 16 versions of the rules, the most a
//! call catches up on; the purse is full, the lists are as long as they get.

use alloc::vec::Vec;
use capita_ballot::jury::{make, JuryContext};
use capita_ballot::trustee::{side::partials, Partial};
use capita_ballot::Point;
use codec::Encode as _;
use curve25519_dalek::constants::RISTRETTO_BASEPOINT_POINT as G;
use curve25519_dalek::scalar::Scalar;

use capita_core::escrow::{Delivery, Verdict as Sale};
use capita_core::types::{AccountId as CoreId, Amount, Date, Timestamp};
use capita_goods::case::{Check, Finding, Stage, Verdict};
use capita_goods::fingerprint::ContentHash;
use frame_benchmarking::v2::*;
use frame_support::dispatch::DispatchResult;
use frame_support::traits::{Get, Hooks, KeyOwnerProofSystem as _};
use frame_support::BoundedVec;
use pallet_capita::benchmarking::{later, member, setup};
use pallet_capita::migrations::{Ends, PlaceEach, Years};
use pallet_capita::walk::Convert;
use pallet_capita_credential::benchmarking::{claim, listed, sign};
use pallet_capita_deciders::{Cases as Quarrels, Subject};
use pallet_capita_writers::{Chance, OnChance as _};
use rand_chacha::rand_core::SeedableRng as _;
use rand_chacha::ChaCha20Rng;
use sp_core::crypto::KeyTypeId;
use sp_runtime::traits::Dispatchable;
use sp_runtime::RuntimeAppPublic as _;

use crate::{
    AccountId, Capita, Credential, Deciders, Family, Historical, Holders, Identity, Kudos, Market,
    Runtime, RuntimeCall, RuntimeOrigin, System, Works, Writers,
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

/// A full package of `seller`'s works, which begin with `n`: its name.
fn packed(n: u8, seller: &AccountId) -> Result<[u8; 32], BenchmarkError> {
    let works = many(n, seller)?;
    let package = Works::package_name(&id(seller), &works);
    Works::pack(by(seller), works)?;
    Ok(package)
}

/// As many works of `seller` as a package takes.
fn many(
    n: u8,
    seller: &AccountId,
) -> Result<
    frame_support::BoundedVec<
        ContentHash,
        frame_support::traits::ConstU32<{ pallet_capita_works::MOST_IN_PACKAGE }>,
    >,
    BenchmarkError,
> {
    let mut works = Vec::new();
    for w in 0..pallet_capita_works::MOST_IN_PACKAGE {
        let mut item = [n; 32];
        item[1..5].copy_from_slice(&w.to_be_bytes());
        registered(ContentHash(item), id(seller));
        works.push(ContentHash(item));
    }
    works
        .try_into()
        .map_err(|_| BenchmarkError::Stop("too many"))
}

/// As if enough different people had bought there for every place but one.
fn grown(seller: CoreId) {
    let rules = crate::configs::MarketCorner::get();
    let buyers = rules.most.saturating_sub(rules.places).saturating_sub(1);
    let shop = capita_goods::corner::Shop { taken: 0, buyers };
    pallet_capita_works::Shops::<Runtime>::insert(seller, shop);
}

/// A buyer, a seller without an ID and a full package of works that all
/// stand in the 1-cent corner.
fn in_corner(n: u8) -> Result<(AccountId, AccountId, [u8; 32]), BenchmarkError> {
    crate::configs::MarketWithoutId::set(&true);
    let (buyer, seller, _) = traders(n);
    let item = packed(n, &seller)?;
    let first = id(&seller);
    let package = pallet_capita_works::Packages::<Runtime>::get(item);
    let package = package.ok_or(BenchmarkError::Stop("no package"))?;
    for (place, work) in (1..).zip(&package.works) {
        pallet_capita_works::Places::<Runtime>::insert(first, work, place);
    }
    pallet_capita_works::Shops::<Runtime>::insert(first, capita_goods::corner::Shop::default());
    pallet_capita::Accounts::<Runtime>::mutate(first, |state| {
        if let Some(state) = state {
            state.person = None;
        }
    });
    Ok((buyer, seller, item))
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

/// The slot of the block now, in the present shift.
const SLOT: u64 = 1_000;

/// The largest shift there is: every anchor and as many people as write in
/// one, each with a node and its keys, all on duty. The keys of the last.
fn full_shift() -> Result<(Vec<AccountId>, crate::SessionKeys), BenchmarkError> {
    use pallet_capita_writers::{BenchmarkHelper as _, Config as Shifts};
    use sp_consensus_aura::{Slot, AURA_ENGINE_ID};

    setup::<Runtime>();
    pallet_capita_writers::Anchors::<Runtime>::kill();
    let anchors: u32 = <Runtime as Shifts>::MaxAnchors::get();
    let people: u32 = <Runtime as Shifts>::PerShift::get();
    let mut writers = Vec::new();
    let mut nodes = Vec::new();
    for n in 0..anchors + people {
        let who: AccountId = account("writer", n, 0);
        if n < anchors {
            Writers::add_anchor(RuntimeOrigin::root(), who.clone())?;
        } else {
            crate::benchmarks::Bench::person(&who);
        }
        let (keys, proof) = crate::benchmarks::Bench::node_keys(&who);
        Writers::join(by(&who), keys.clone(), proof)?;
        writers.push(who);
        nodes.push(keys);
    }
    let shift = 5;
    let aura: Vec<_> = nodes.iter().map(|keys| keys.aura.clone()).collect();
    pallet_aura::Authorities::<Runtime>::put(BoundedVec::truncate_from(aura));
    pallet_session::Validators::<Runtime>::put(&writers);
    pallet_session::CurrentIndex::<Runtime>::put(shift);
    pallet_grandpa::CurrentSetId::<Runtime>::put(1);
    pallet_grandpa::SetIdSession::<Runtime>::insert(1, shift);
    pallet_grandpa::SetIdSession::<Runtime>::insert(0, shift - 1);
    pallet_capita_writers::CurrentShift::<Runtime>::put(shift);
    pallet_capita_writers::ShiftStarts::<Runtime>::insert(shift, Slot::from(SLOT - 10));
    let digest = sp_runtime::Digest {
        logs: alloc::vec![sp_runtime::DigestItem::PreRuntime(
            AURA_ENGINE_ID,
            Slot::from(SLOT).encode()
        )],
    };
    System::set_block_number(19);
    System::initialize(&20, &Default::default(), &digest);
    let last = nodes.pop().ok_or("nobody writes")?;
    Ok((writers, last))
}

/// A header for [`SLOT`] with `state` as its state root, sealed by `key`.
fn sealed(state: u8, key: &sp_consensus_aura::sr25519::AuthorityId) -> Option<crate::Header> {
    use sp_consensus_aura::{Slot, AURA_ENGINE_ID};
    use sp_runtime::traits::Header as _;
    let mut header = crate::Header::new(
        19,
        Default::default(),
        crate::Hash::repeat_byte(state),
        Default::default(),
        sp_runtime::Digest {
            logs: alloc::vec![sp_runtime::DigestItem::PreRuntime(
                AURA_ENGINE_ID,
                Slot::from(SLOT).encode()
            )],
        },
    );
    let signature = key.sign(&header.hash())?;
    let seal = sp_runtime::DigestItem::Seal(AURA_ENGINE_ID, signature.encode());
    header.digest_mut().push(seal);
    Some(header)
}

/// A vote of `key` for the block `hash` in round 7 of the present writers.
fn vote(
    hash: u8,
    key: &sp_consensus_grandpa::AuthorityId,
) -> Option<(
    finality_grandpa::Prevote<crate::Hash, crate::BlockNumber>,
    sp_consensus_grandpa::AuthoritySignature,
)> {
    let vote = finality_grandpa::Prevote {
        target_hash: crate::Hash::repeat_byte(hash),
        target_number: 19,
    };
    let said = sp_consensus_grandpa::localized_payload(
        7,
        1,
        &finality_grandpa::Message::Prevote(vote.clone()),
    );
    Some((vote, key.sign(&said)?))
}

/// A board of the most members, each with an account; the rules on, and a
/// jury however few members there are.
fn board() -> Result<Vec<AccountId>, BenchmarkError> {
    crate::configs::DecidersRules::set(&pallet_capita_deciders::Rules {
        on: true,
        jury_from: 0,
        ..crate::deciders::rules()
    });
    let all: Vec<AccountId> = (0..pallet_capita_deciders::MOST_SEATS)
        .map(|n| account("board", n, 0))
        .collect();
    for who in &all {
        Capita::open(by(who))?;
    }
    Deciders::set_board(
        RuntimeOrigin::root(),
        BoundedVec::truncate_from(all.clone()),
    )?;
    Ok(all)
}

/// A complaint about sale `n`, as the ledger names it, and who complained.
fn complained(n: u8) -> Result<(Subject<AccountId>, AccountId), BenchmarkError> {
    let (number, buyer, _) = sent(n, Delivery::Shipping)?;
    Market::complain(by(&buyer), number, [0; 32])?;
    Ok((Subject::Sale(number), buyer))
}

fn opens(who: &AccountId, subject: &Subject<AccountId>) -> DispatchResult {
    Deciders::open(by(who), subject.clone(), [1; 32], BoundedVec::new())
}

/// The share of trustee `number`: on a line, or whatever curve the number of
/// those who are needed asks for.
fn share(number: u16) -> Scalar {
    let x = Scalar::from(u64::from(number));
    // scalars of the group: no overflow
    #[allow(clippy::arithmetic_side_effects)]
    (0..capita_rules::alpha::VOTING_THRESHOLD).fold(Scalar::ZERO, |sum, n| {
        sum * x + Scalar::from(u64::from(n) + 3)
    })
}

/// A full council of trustees that stands ready.
fn trustees() -> Vec<AccountId> {
    // scalar times point in the group: no overflow
    #[allow(clippy::arithmetic_side_effects)]
    let public = |secret: Scalar| Point::of(&(secret * G));
    let most = capita_rules::alpha::VOTING_TRUSTEES;
    let all: Vec<AccountId> = (0..u32::from(most))
        .map(|n| account("trustee", n, 0))
        .collect();
    let flags = BoundedVec::truncate_from(alloc::vec![true; usize::from(most)]);
    pallet_capita_ballot::Councils::<Runtime>::insert(
        0,
        pallet_capita_ballot::Council {
            trustees: BoundedVec::truncate_from(all.clone()),
            threshold: capita_rules::alpha::VOTING_THRESHOLD,
            box_keys: BoundedVec::truncate_from(
                alloc::vec![Some(public(Scalar::ONE)); usize::from(most)],
            ),
            dealt: flags.clone(),
            checked: flags,
            out: BoundedVec::truncate_from(alloc::vec![None; usize::from(most)]),
            state: pallet_capita_ballot::CouncilState::Ready,
            step_ends: 0,
            key: Some(public(share(0))),
        },
    );
    pallet_capita_ballot::NextCouncil::<Runtime>::put(1);
    for number in 1..=most {
        pallet_capita_ballot::ShareKeys::<Runtime>::insert(0, number, public(share(number)));
    }
    all
}

fn dice() -> ChaCha20Rng {
    ChaCha20Rng::seed_from_u64(0x00ca_5e97)
}

/// Five people drawn for the open case.
fn drawn(subject: &Subject<AccountId>) -> Result<Vec<AccountId>, BenchmarkError> {
    let people: Vec<AccountId> = (0..u32::from(crate::deciders::rules().seats))
        .map(|n| account("juror", n, 0))
        .collect();
    for who in &people {
        Capita::open(by(who))?;
        pallet_capita_deciders::Sits::<Runtime>::insert(who, subject);
    }
    Quarrels::<Runtime>::mutate(subject, |case| {
        if let Some(case) = case {
            case.votes =
                BoundedVec::truncate_from(people.iter().map(|who| (who.clone(), None)).collect());
        }
    });
    Ok(people)
}

/// What the phone of somebody drawn makes of the answer „refund".
fn sealed_answer(
    who: &AccountId,
    subject: &Subject<AccountId>,
) -> Result<capita_ballot::jury::SecretAnswer, BenchmarkError> {
    let case = Quarrels::<Runtime>::get(subject).ok_or("no case")?;
    let ballot = pallet_capita_deciders::Ballots::<Runtime>::get(subject).ok_or("no jury")?;
    let juror = who.encode();
    let context = JuryContext {
        scope: Deciders::scope(subject, &case),
        key: ballot.key,
        answers: case.answers,
        juror: &juror,
    };
    make::answer(&context, 2, &mut dice()).map_err(|_| BenchmarkError::Stop("no answer"))
}

/// The part of the sum trustee `number` opens.
fn part(
    number: u16,
    subject: &Subject<AccountId>,
) -> Result<BoundedVec<Partial, frame_support::traits::ConstU32<8>>, BenchmarkError> {
    let case = Quarrels::<Runtime>::get(subject).ok_or("no case")?;
    let ballot = pallet_capita_deciders::Ballots::<Runtime>::get(subject).ok_or("no jury")?;
    let scope = Deciders::scope(subject, &case);
    partials(&scope, number, &share(number), &ballot.sum, &mut dice())
        .map(BoundedVec::truncate_from)
        .map_err(|_| BenchmarkError::Stop("no part"))
}

/// A reported work of a full package, its seller and who found it.
fn reported() -> Result<(u64, AccountId, AccountId, ContentHash), BenchmarkError> {
    crate::configs::GoodsRules::set(&capita_goods::GoodsParams {
        reports: true,
        ..crate::configs::GoodsRules::get()
    });
    let seller = member::<Runtime>("seller", 1);
    let finder = member::<Runtime>("finder", 2);
    let works = many(1, &seller)?;
    let item = *works.last().ok_or("an empty package")?;
    let package = Works::package_name(&id(&seller), &works);
    Works::pack(by(&seller), works)?;
    later::<Runtime>();
    let number = pallet_capita_works::NextCase::<Runtime>::get();
    Works::report(by(&finder), item, Some(package), [0; 32])?;
    Ok((number, seller, finder, item))
}

/// Somebody the helper named, whose role runs, verified.
fn helper() -> Result<AccountId, BenchmarkError> {
    let helper = member::<Runtime>("helper", 1);
    Family::accredit(RuntimeOrigin::root(), helper.clone(), true)?;
    Ok(helper)
}

/// The barred one is off the list, without keys.
fn is_barred(who: &AccountId) -> bool {
    !pallet_session::NextKeys::<Runtime>::contains_key(who)
        && Identity::identity_index_of(who).is_some_and(|person| {
            pallet_capita_writers::Blacklist::<Runtime>::contains_key(person)
                && !pallet_capita_writers::Candidates::<Runtime>::contains_key(person)
        })
}

/// What a report costs a block: looked at before the block takes it, and
/// once more when it runs.
fn report(call: RuntimeCall) -> DispatchResult {
    use sp_runtime::traits::ValidateUnsigned as _;
    Runtime::pre_dispatch(&call).map_err(|_| sp_runtime::DispatchError::Other("refused"))?;
    done(call, RuntimeOrigin::none())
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

    /// A purchase of a full package: every work in it is asked for.
    #[benchmark]
    fn market_buy_package() -> Result<(), BenchmarkError> {
        first_day();
        let (buyer, seller, _) = traders(0);
        let item = packed(0, &seller)?;
        later::<Runtime>();
        #[block]
        {
            Market::buy(by(&buyer), seller, item, [0; 32], PRICE, Delivery::Digital)?;
        }
        assert!(stage(0).is_some());
        Ok(())
    }

    /// A block in which full packages are due, each paid.
    #[benchmark]
    fn market_block_of_packages() -> Result<(), BenchmarkError> {
        first_day();
        let mut sales = Vec::new();
        for n in 0..5 {
            let (buyer, seller, _) = traders(n);
            let item = packed(n, &seller)?;
            let number = pallet_capita_market::NextNumber::<Runtime>::get();
            let way = Delivery::Digital;
            Market::buy(by(&buyer), seller.clone(), item, [n; 32], PRICE, way)?;
            Market::sent(by(&seller), number)?;
            sales.push(number);
        }
        // Later than the hold on the earnings of new works.
        for number in &sales {
            let sale = pallet_capita_market::Purchases::<Runtime>::get(number);
            let mut sale = sale.ok_or(BenchmarkError::Stop("no sale"))?;
            sale.stage = capita_core::escrow::Stage::Accepted;
            pallet_capita_market::Purchases::<Runtime>::insert(number, sale);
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

    /// A seller registers a full package.
    #[benchmark]
    fn works_pack() -> Result<(), BenchmarkError> {
        first_day();
        let seller = member::<Runtime>("seller", 1);
        let works = many(1, &seller)?;
        let package = Works::package_name(&id(&seller), &works);
        later::<Runtime>();
        #[block]
        {
            Works::pack(by(&seller), works)?;
        }
        assert!(pallet_capita_works::Packages::<Runtime>::contains_key(
            package
        ));
        Ok(())
    }

    /// A seller without an ID, a full package of works of the 1-cent corner:
    /// for each the registration and the place are asked for.
    #[benchmark]
    fn corner_buy_package() -> Result<(), BenchmarkError> {
        first_day();
        let (buyer, seller, item) = in_corner(0)?;
        later::<Runtime>();
        let price = Amount::from_cents(1);
        #[block]
        {
            Market::buy(by(&buyer), seller, item, [0; 32], price, Delivery::Digital)?;
        }
        assert!(stage(0).is_some());
        Ok(())
    }

    /// The same package goes to the buyer, whose first purchase there opens
    /// a place; the seller has just shown an ID and is paid.
    #[benchmark]
    fn corner_confirm_package() -> Result<(), BenchmarkError> {
        first_day();
        let (buyer, seller, item) = in_corner(0)?;
        let price = Amount::from_cents(1);
        Market::buy(
            by(&buyer),
            seller.clone(),
            item,
            [0; 32],
            price,
            Delivery::Digital,
        )?;
        crate::configs::MarketWithoutId::set(&false);
        let first = id(&seller);
        pallet_capita::Accounts::<Runtime>::mutate(first, |state| {
            if let Some(state) = state {
                state.person = Some(capita_core::types::PersonId([9; 32]));
            }
        });
        Market::sent(by(&seller), 0)?;
        later::<Runtime>();
        #[block]
        {
            Market::confirm(by(&buyer), 0)?;
        }
        assert_eq!(stage(0), Some(capita_core::escrow::Stage::Paid));
        let shop = pallet_capita_works::Shops::<Runtime>::get(first);
        assert_eq!(shop.map(|shop| shop.buyers), Some(1));
        Ok(())
    }

    /// As many works at once as a call takes go into the corner.
    #[benchmark]
    fn works_enter() -> Result<(), BenchmarkError> {
        first_day();
        let seller = member::<Runtime>("seller", 1);
        let works: Vec<_> = many(1, &seller)?
            .into_iter()
            .take(pallet_capita_works::MOST_AT_ONCE as usize)
            .collect();
        grown(id(&seller));
        let works: BoundedVec<_, _> = works
            .try_into()
            .map_err(|_| BenchmarkError::Stop("too many"))?;
        later::<Runtime>();
        #[block]
        {
            Works::enter(by(&seller), works)?;
        }
        let shop = pallet_capita_works::Shops::<Runtime>::get(id(&seller));
        assert_eq!(
            shop.map(|shop| shop.used()),
            Some(pallet_capita_works::MOST_AT_ONCE)
        );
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

    /// A block in which as many cases as it settles run out of time: each
    /// seller goes on the ladder.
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
        // Judged by time alone: each waits on, in case the seller objects late.
        for case in cases {
            let stage = pallet_capita_works::Cases::<Runtime>::get(case).map(|case| case.stage);
            assert!(matches!(stage, Some(Stage::Missed { punished: true, .. })));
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

    /// An update converts one account ...
    #[benchmark]
    fn update_account() -> Result<(), BenchmarkError> {
        setup::<Runtime>();
        let who = id(&member::<Runtime>("member", 1));
        let state = pallet_capita::Accounts::<Runtime>::get(who).ok_or("no account")?;
        let key = pallet_capita::Accounts::<Runtime>::hashed_key_for(who);
        // The form before ADR 0120: the same without its last field.
        let mut old = state.encode();
        old.truncate(old.len() - state.years.encode().len());
        frame_support::storage::unhashed::put_raw(&key, &old);
        #[block]
        {
            <Years<Runtime> as Convert>::convert(&key);
        }
        assert!(pallet_capita::Accounts::<Runtime>::contains_key(who));
        Ok(())
    }

    /// ... and takes one member off the counts, whose verification was taken
    /// back: more work than noting the day it ends.
    #[benchmark]
    fn update_member() -> Result<(), BenchmarkError> {
        setup::<Runtime>();
        let who = id(&member::<Runtime>("member", 1));
        pallet_capita::Accounts::<Runtime>::mutate(who, |state| {
            if let Some(state) = state {
                state.level = capita_core::attributes::VerificationLevel(0);
            }
        });
        let key = pallet_capita::Members::<Runtime>::hashed_key_for(who);
        #[block]
        {
            <Ends<Runtime> as Convert>::convert(&key);
        }
        assert!(!pallet_capita::Members::<Runtime>::contains_key(who));
        Ok(())
    }

    /// ... or notes the day it ends.
    #[benchmark]
    fn update_member_end() -> Result<(), BenchmarkError> {
        setup::<Runtime>();
        let who = id(&member::<Runtime>("member", 1));
        let key = pallet_capita::Members::<Runtime>::hashed_key_for(who);
        #[block]
        {
            <Ends<Runtime> as Convert>::convert(&key);
        }
        assert!(pallet_capita::Members::<Runtime>::contains_key(who));
        Ok(())
    }

    /// Two blocks of one writer for one slot, reported in the shift they were
    /// written in: the keys of all its writers are read.
    #[benchmark]
    fn writers_two_blocks() -> Result<(), BenchmarkError> {
        let (writers, keys) = full_shift()?;
        let proof = pallet_capita_writers::BlockEquivocationProof {
            offender: keys.aura.clone(),
            slot: SLOT.into(),
            first_header: sealed(1, &keys.aura).ok_or("no key in the keystore")?,
            second_header: sealed(2, &keys.aura).ok_or("no key in the keystore")?,
        };
        let key_owner_proof =
            Historical::prove((sp_consensus_aura::sr25519::AuthorityId::ID, keys.aura))
                .ok_or("the key writes in this shift")?;
        let call = pallet_capita_writers::Call::report_block_equivocation {
            proof: alloc::boxed::Box::new(proof),
            key_owner_proof,
        };
        #[block]
        {
            report(call.into())?;
        }
        assert!(writers.last().is_some_and(is_barred));
        Ok(())
    }

    /// Two votes of one writer in one round about what is final.
    #[benchmark]
    fn writers_two_votes() -> Result<(), BenchmarkError> {
        let (writers, keys) = full_shift()?;
        let proof = sp_consensus_grandpa::EquivocationProof::new(
            1,
            sp_consensus_grandpa::Equivocation::Prevote(finality_grandpa::Equivocation {
                round_number: 7,
                identity: keys.grandpa.clone(),
                first: vote(1, &keys.grandpa).ok_or("no key in the keystore")?,
                second: vote(2, &keys.grandpa).ok_or("no key in the keystore")?,
            }),
        );
        let key_owner_proof = Historical::prove((sp_consensus_grandpa::KEY_TYPE, keys.grandpa))
            .ok_or("the key votes in this shift")?;
        let call = pallet_grandpa::Call::report_equivocation_unsigned {
            equivocation_proof: alloc::boxed::Box::new(proof),
            key_owner_proof,
        };
        #[block]
        {
            report(call.into())?;
        }
        assert!(writers.last().is_some_and(is_barred));
        Ok(())
    }

    /// What follows from either: barred, off the list, the keys gone.
    #[benchmark]
    fn writers_punish() -> Result<(), BenchmarkError> {
        let (writers, _) = full_shift()?;
        let writer = writers.last().ok_or("nobody writes")?;
        #[block]
        {
            Writers::punish(writer);
        }
        assert!(is_barred(writer));
        Ok(())
    }

    /// The last final block a writer saw, after all others of the shift said
    /// it for theirs.
    #[benchmark]
    fn writers_note_finality() -> Result<(), BenchmarkError> {
        let (writers, _) = full_shift()?;
        let reports: Vec<_> = writers.iter().map(|who| (who.clone(), 1, 1)).collect();
        pallet_capita_writers::FinalityReports::<Runtime>::put(BoundedVec::truncate_from(reports));
        #[block]
        {
            Writers::note_finality(RuntimeOrigin::none(), 18)?;
        }
        assert!(pallet_capita_writers::FinalityReports::<Runtime>::get()
            .iter()
            .any(|(_, _, seen)| *seen == 18));
        Ok(())
    }

    /// The ledger's part of a renewed claim, for somebody who slept 400 days
    /// while the rules stayed the same …
    #[benchmark]
    fn rules_1_version() -> Result<(), BenchmarkError> {
        let (account, statement) = pallet_capita::benchmarking::slept::<Runtime>(1);
        #[block]
        {
            Capita::do_attest(account, Some(statement))?;
        }
        Ok(())
    }

    /// … and while they changed as often as a call can look back on.
    #[benchmark]
    fn rules_16_versions() -> Result<(), BenchmarkError> {
        let most = capita_core::history::MAX_VERSIONS_PER_CALL;
        let (account, statement) = pallet_capita::benchmarking::slept::<Runtime>(most);
        #[block]
        {
            Capita::do_attest(account, Some(statement))?;
        }
        Ok(())
    }

    /// The last one of a full board answers, and it is carried out: the buyer
    /// has the money back, and it stands on the seller's record.
    #[benchmark]
    fn deciders_answer() -> Result<(), BenchmarkError> {
        first_day();
        let board = board()?;
        let (subject, _) = complained(0)?;
        opens(&board[0], &subject)?;
        for (who, said) in board.iter().skip(1).zip([0, 2].into_iter().cycle()) {
            Deciders::answer(by(who), subject.clone(), Some(said))?;
        }
        assert!(Quarrels::<Runtime>::contains_key(&subject));
        later::<Runtime>();
        #[block]
        {
            Deciders::answer(by(&board[0]), subject.clone(), Some(2))?;
        }
        assert!(!Quarrels::<Runtime>::contains_key(&subject));
        Ok(())
    }

    /// A buyer opens a case for a jury, where one that is settled stood.
    #[benchmark]
    fn deciders_open() -> Result<(), BenchmarkError> {
        first_day();
        board()?;
        trustees();
        let (subject, buyer) = complained(0)?;
        opens(&buyer, &subject)?;
        drawn(&subject)?;
        // Somebody else is party to it now: the case of before is over.
        Quarrels::<Runtime>::mutate(&subject, |case| {
            if let Some(case) = case {
                case.parties = BoundedVec::truncate_from(alloc::vec![buyer.clone()]);
            }
        });
        #[block]
        {
            opens(&buyer, &subject)?;
        }
        assert!(Quarrels::<Runtime>::get(&subject)
            .is_some_and(|case| case.seats > 0 && case.votes.is_empty()));
        Ok(())
    }

    /// The last one drawn answers, sealed: the proofs are checked.
    #[benchmark]
    fn deciders_answer_sealed() -> Result<(), BenchmarkError> {
        first_day();
        board()?;
        trustees();
        let (subject, buyer) = complained(0)?;
        opens(&buyer, &subject)?;
        let people = drawn(&subject)?;
        let (last, others) = people.split_last().ok_or("nobody drawn")?;
        for who in others {
            let answer = sealed_answer(who, &subject)?;
            Deciders::answer_sealed(by(who), subject.clone(), answer)?;
        }
        let answer = sealed_answer(last, &subject)?;
        #[block]
        {
            Deciders::answer_sealed(by(last), subject.clone(), answer)?;
        }
        assert!(part(1, &subject).is_ok());
        Ok(())
    }

    /// The last trustee who is needed opens the sum, and the answer is
    /// carried out.
    #[benchmark]
    fn deciders_count() -> Result<(), BenchmarkError> {
        first_day();
        board()?;
        let council = trustees();
        let (subject, buyer) = complained(0)?;
        opens(&buyer, &subject)?;
        for who in drawn(&subject)? {
            let answer = sealed_answer(&who, &subject)?;
            Deciders::answer_sealed(by(&who), subject.clone(), answer)?;
        }
        let needed = capita_rules::alpha::VOTING_THRESHOLD;
        for (number, who) in (1..needed).zip(&council) {
            Deciders::count(by(who), subject.clone(), part(number, &subject)?)?;
        }
        let last = part(needed, &subject)?;
        let who = council.get(usize::from(needed) - 1).ok_or("no trustee")?;
        later::<Runtime>();
        #[block]
        {
            Deciders::count(by(who), subject.clone(), last)?;
        }
        assert!(!Quarrels::<Runtime>::contains_key(&subject));
        Ok(())
    }

    /// A shift ends, and five cases at once get a jury. Anybody has a place
    /// among the members but is unfit: every try is made.
    #[benchmark]
    fn deciders_lots() -> Result<(), BenchmarkError> {
        first_day();
        board()?;
        trustees();
        for n in 0..5 {
            let (subject, buyer) = complained(n)?;
            opens(&buyer, &subject)?;
        }
        let rules = crate::deciders::rules();
        let now = pallet_capita_writers::CurrentShift::<Runtime>::get().saturating_add(1);
        #[block]
        {
            Deciders::on_chance(&Chance {
                shift: now,
                opened: rules.min_secrets,
                mix: [7; 32],
            });
        }
        assert_eq!(Quarrels::<Runtime>::iter().count(), 5);
        Ok(())
    }

    /// A finder reports one work of a full package.
    #[benchmark]
    fn works_report() -> Result<(), BenchmarkError> {
        first_day();
        let (number, _, finder, item) = reported()?;
        // once more, as if nobody had
        pallet_capita_works::Cases::<Runtime>::remove(number);
        pallet_capita_works::ReportOf::<Runtime>::remove(item);
        let package = pallet_capita_works::Packages::<Runtime>::iter_keys().next();
        #[block]
        {
            Works::report(by(&finder), item, package, [0; 32])?;
        }
        assert!(pallet_capita_works::ReportOf::<Runtime>::contains_key(item));
        Ok(())
    }

    /// The seller answers it.
    #[benchmark]
    fn works_object() -> Result<(), BenchmarkError> {
        first_day();
        let (number, seller, _, _) = reported()?;
        #[block]
        {
            Works::object(by(&seller), number, [0; 32])?;
        }
        let case = pallet_capita_works::Cases::<Runtime>::get(number);
        assert!(matches!(
            case.map(|case| case.stage),
            Some(Stage::Disputed { .. })
        ));
        Ok(())
    }

    /// The decider: stolen. The seller goes on the ladder, the finder gets
    /// a share of what the seller earns next.
    #[benchmark]
    fn works_decide_report() -> Result<(), BenchmarkError> {
        first_day();
        let (number, seller, _, item) = reported()?;
        Works::object(by(&seller), number, [0; 32])?;
        #[block]
        {
            Works::decide(RuntimeOrigin::root(), number, Verdict::Stolen, [0; 32])?;
        }
        assert!(pallet_capita_works::Works::<Runtime>::get(item).is_some_and(|work| work.stolen));
        Ok(())
    }

    /// The phone of a helper passes on what a card signed: a payment.
    #[benchmark]
    fn keys_carry() -> Result<(), BenchmarkError> {
        use p256::ecdsa::signature::Signer as _;
        first_day();
        crate::configs::CardOn::set(&true);
        let helper = helper()?;
        let chip = p256::ecdsa::SigningKey::from_slice(&[7; 32])
            .map_err(|_| BenchmarkError::Stop("no key"))?;
        let point = chip.verifying_key().to_encoded_point(true);
        let key = capita_keys::types::DeviceKey::Card(
            point
                .as_bytes()
                .try_into()
                .map_err(|_| BenchmarkError::Stop("33 bytes"))?,
        );
        let holder = AccountId::from(capita_keys::encoding::account_of(&key));
        let call: RuntimeCall = pallet_capita::Call::open {}.into();
        let seen = System::block_number();
        System::set_block_number(seen + 1);
        frame_system::BlockHash::<Runtime>::insert(seen, crate::Hash::repeat_byte(5));
        let challenge = capita_keys::encoding::carry_challenge(
            &crate::Keys::audience(),
            &holder.clone().into(),
            &helper.clone().into(),
            0,
            &[5; 32],
            &sp_io::hashing::blake2_256(&call.encode()),
        );
        let signature: p256::ecdsa::Signature = chip.sign(&challenge);
        let proof = capita_keys::types::Proof::Card(signature.to_bytes().into());
        let call = alloc::boxed::Box::new(call);
        #[block]
        {
            crate::Keys::carry(by(&helper), holder.clone(), key, call, 0, seen, proof)?;
        }
        assert!(Capita::status_of(&id(&holder)).is_some());
        Ok(())
    }

    /// The last word for somebody without a document: a helper's.
    #[benchmark]
    fn family_vouch() -> Result<(), BenchmarkError> {
        first_day();
        crate::configs::VouchingOn::set(&true);
        let helper = helper()?;
        let who: AccountId = account("newcomer", 0, 0);
        Capita::open(by(&who))?;
        for n in 0..4 {
            let other = member::<Runtime>(BUYERS[usize::from(n)], 10 + n);
            Family::vouch(by(&other), who.clone())?;
        }
        #[block]
        {
            Family::vouch(by(&helper), who.clone())?;
        }
        assert_eq!(pallet_capita_family::Words::<Runtime>::get(&who).len(), 5);
        Ok(())
    }

    /// A helper whose word was false vouches for nobody any more.
    #[benchmark]
    fn family_bar() -> Result<(), BenchmarkError> {
        first_day();
        let helper = helper()?;
        #[block]
        {
            Family::bar(RuntimeOrigin::root(), helper.clone(), true)?;
        }
        assert!(!Family::is_helper(&helper));
        Ok(())
    }

    /// An update gives a member of before a place in the lot (ADR 0191).
    #[benchmark]
    fn update_place() -> Result<(), BenchmarkError> {
        setup::<Runtime>();
        let who = id(&member::<Runtime>("member", 1));
        let key = pallet_capita::Members::<Runtime>::hashed_key_for(who);
        let places = pallet_capita::Places::<Runtime>::get();
        for place in 0..places {
            pallet_capita::PlaceAt::<Runtime>::remove(place);
        }
        pallet_capita::PlaceOf::<Runtime>::remove(who);
        pallet_capita::Places::<Runtime>::put(0);
        #[block]
        {
            <PlaceEach<Runtime> as Convert>::convert(&key);
        }
        assert_eq!(pallet_capita::Places::<Runtime>::get(), 1);
        Ok(())
    }

    impl_benchmark_test_suite!(Pallet, with_keys(), crate::Runtime);
}
