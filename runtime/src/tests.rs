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

//! The runtime as a whole, natively: genesis presets, real signed
//! transactions through every check, and identity by credentials on the two
//! Duniter pallets.

mod cards;
mod closing;
mod corner;
pub(crate) mod deciders;
mod market;
mod petition;
mod ratings;
mod rehearsal;

use crate::{
    configs::MembershipPeriod,
    genesis_config_presets::{
        self, dev_issuer, test_door, test_issuer, CREATOR_IDTY, DEV_DOOR_KEY, DEV_DOOR_SEED,
        DEV_ISSUER_KEY, DEV_ISSUER_SEED,
    },
    identity::{creator, derived_name, CREATOR_NAME},
    nonce, AccountId, BlockNumber, Capita, Credential, Door, Executive, Header, Identity,
    Membership, Nonce, Runtime, RuntimeCall, RuntimeGenesisConfig, RuntimeOrigin, Signature,
    SignedPayload, System, TxExtension, UncheckedExtrinsic, SLOT_DURATION,
};
use capita_core::account::AccountStatus;
use capita_core::attributes::{Attestation, AttrKey, AttrValue, Attribute, VerificationLevel};
use capita_core::types::{AccountId as CoreId, Date, PersonId, TierId, Timestamp};
use capita_credential::encoding::{claim_bytes, revocation_bytes};
use capita_credential::types::{
    Claim, Issuer, IssuerId, IssuerStatus, PublicKey, Revocation, Serial, SubjectRef,
};
use capita_door::encoding::{bare_extrinsic, redeem_call, voucher_bytes};
use capita_door::types::{DoorId, DoorSignature, PaymentRef, Voucher};
use codec::{Decode, Encode};
use frame_support::{assert_noop, assert_ok};
use pallet_identity::{IdtyName, IdtyStatus};
use serde_json::Value;
use sp_consensus_aura::{Slot, AURA_ENGINE_ID};
use sp_core::Pair as _;
use sp_keyring::Sr25519Keyring::{self, Alice, Bob, Charlie, Dave};
use sp_runtime::traits::Dispatchable as _;
use sp_runtime::{
    generic::Era,
    traits::Header as _,
    transaction_validity::{InvalidTransaction, TransactionValidityError},
    Digest, DigestItem, DispatchError, MultiAddress,
};

/// Start of the test clock, seconds since the Unix epoch.
const T0: u64 = 1_800_000_000;

/// Lays `patch` over `base`, the way the node lays a preset over the default.
fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) => {
            for (key, value) in patch {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, patch) => *base = patch,
    }
}

/// The state a chain starts with under `preset`.
pub(crate) fn new_ext(preset: &str) -> sp_io::TestExternalities {
    let patch = genesis_config_presets::get_preset(&preset.into()).expect("preset exists");
    let mut config = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
    merge(&mut config, serde_json::from_slice(&patch).unwrap());
    let mut ext = sp_io::TestExternalities::default();
    ext.execute_with(|| {
        frame_support::genesis_builder_helper::build_state::<RuntimeGenesisConfig>(
            serde_json::to_vec(&config).unwrap(),
        )
        .unwrap();
    });
    ext
}

fn dev() -> sp_io::TestExternalities {
    new_ext(sp_genesis_builder::DEV_RUNTIME_PRESET)
}

/// Opens block `number` at `secs` after `T0`, the way a block author does:
/// header with the Aura slot, then the time as first transaction.
fn start_block(number: BlockNumber, secs: u64) {
    let now = (T0 + secs) * 1_000;
    let slot = Slot::from(now / SLOT_DURATION);
    let digest = Digest {
        logs: vec![DigestItem::PreRuntime(AURA_ENGINE_ID, slot.encode())],
    };
    let header = Header::new(
        number,
        Default::default(),
        Default::default(),
        System::parent_hash(),
        digest,
    );
    Executive::initialize_block(&header);
    let set_time = RuntimeCall::Timestamp(pallet_timestamp::Call::set { now });
    assert_ok!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(set_time)).unwrap());
    // The blocks a jump of the clock leaves out would have closed the days
    // it reached, DAYS_PER_BLOCK each (ADR 0042).
    Capita::catch_up_days();
}

fn end_block() {
    Executive::finalize_block();
    check();
}

/// Leaves out the blocks up to `number`, which is opened next. Nothing may
/// be due in the blocks left out.
fn skip_to(number: BlockNumber) {
    System::set_block_number(number - 1);
}

/// The invariants of the rules and of the claims hold on the whole state,
/// and identities, memberships and claims agree.
fn check() {
    #[cfg(feature = "try-runtime")]
    {
        assert_eq!(Capita::do_try_state(), Ok(()));
        assert_eq!(Credential::do_try_state(), Ok(()));
    }
    for (idty_index, value) in pallet_identity::Identities::<Runtime>::iter() {
        // identity and membership in step
        assert_eq!(
            value.status == IdtyStatus::Member,
            Membership::is_member(&idty_index)
        );
        // a member is the creator of identities or holds a claim
        if value.status == IdtyStatus::Member && idty_index != CREATOR_IDTY {
            assert!(
                pallet_capita_credential::Credentials::<Runtime>::contains_key(&value.owner_key)
            );
        }
    }
}

/// `call`, signed by `who` as that account's transaction number `nonce`.
fn signed(who: Sr25519Keyring, nonce: Nonce, call: RuntimeCall) -> UncheckedExtrinsic {
    let extension: TxExtension = (
        frame_system::AuthorizeCall::<Runtime>::new(),
        frame_system::CheckNonZeroSender::<Runtime>::new(),
        frame_system::CheckSpecVersion::<Runtime>::new(),
        frame_system::CheckTxVersion::<Runtime>::new(),
        frame_system::CheckGenesis::<Runtime>::new(),
        frame_system::CheckEra::<Runtime>::from(Era::Immortal),
        nonce::CheckNonce::<Runtime>(nonce),
        frame_system::CheckWeight::<Runtime>::new(),
        frame_system::WeightReclaim::<Runtime>::new(),
    );
    let payload = SignedPayload::new(call.clone(), extension.clone()).unwrap();
    let signature = payload.using_encoded(|bytes| who.sign(bytes));
    UncheckedExtrinsic::new_signed(
        call,
        MultiAddress::Id(who.to_account_id()),
        Signature::Sr25519(signature),
        extension,
    )
}

/// Runs a signed transaction inside the open block; fails the test unless
/// the chain accepts it.
#[track_caller]
fn run(
    who: Sr25519Keyring,
    nonce: Nonce,
    call: impl Into<RuntimeCall>,
) -> sp_runtime::DispatchResult {
    Executive::apply_extrinsic(signed(who, nonce, call.into()))
        .expect("the chain accepts the transaction")
}

/// The chain does not let a transaction in: the free quota says no.
fn not_let_in(code: u8) -> TransactionValidityError {
    TransactionValidityError::Invalid(InvalidTransaction::Custom(code))
}

/// What `call` does for a key no person stands behind. As a transaction the
/// chain refuses it – such a key may only open an account and present its
/// claim (rules diary 32); checked here, with the nonce the key is at. The
/// call is then put to the pallets directly: the rule behind it holds all
/// the same, whoever the list lets in one day.
#[track_caller]
fn past_the_door(
    who: Sr25519Keyring,
    nonce: Nonce,
    call: impl Into<RuntimeCall>,
) -> sp_runtime::DispatchResult {
    let call = call.into();
    assert_eq!(
        Executive::apply_extrinsic(signed(who, nonce, call.clone())),
        Err(not_let_in(pallet_capita_quota::NOT_FOR_NEW_KEYS))
    );
    assert_eq!(System::account_nonce(who.to_account_id()), nonce);
    call.dispatch(RuntimeOrigin::signed(who.to_account_id()))
        .map(|_| ())
        .map_err(|e| e.error)
}

/// A call with the authority of root, sent by the holder of the sudo key.
#[track_caller]
fn sudo(nonce: Nonce, call: impl Into<RuntimeCall>) {
    let call = pallet_sudo::Call::sudo {
        call: Box::new(call.into()),
    };
    assert_ok!(run(Alice, nonce, call));
}

fn core_id(who: Sr25519Keyring) -> CoreId {
    Capita::id(who.to_account_id())
}

fn balance(who: Sr25519Keyring) -> i64 {
    pallet_capita::Balances::<Runtime>::get(core_id(who)).cents()
}

fn status(idty_index: u32) -> IdtyStatus {
    Identity::identity(idty_index)
        .expect("identity exists")
        .status
}

/// The verification level the rules hold for `who` right now.
fn level(who: Sr25519Keyring) -> u8 {
    let state = pallet_capita::Accounts::<Runtime>::get(core_id(who)).expect("account is open");
    capita_core::issuance::level_at(&state, Capita::now()).0
}

/// A claim of the identity service of the test chain for `who`, about a
/// person known to it under `who`'s public key as pseudonym: `level`, issued
/// now, valid for `days`. Its number is `serial` in every byte.
fn claim(who: Sr25519Keyring, level: u8, serial: u8, days: u64) -> Claim {
    let now = Credential::now();
    Claim {
        issuer: IssuerId(0),
        serial: Serial([serial; 16]),
        subject: core_id(who),
        subject_ref: SubjectRef(who.public().0),
        replaces: None,
        level: VerificationLevel(level),
        residence: None,
        born: None,
        attributes: vec![],
        issued_at: now,
        expires_at: Some(Timestamp::from_secs(now.secs() + days * 86_400)),
    }
}

/// A helper and two others stand for `who`, who has no document (ADR 0195):
/// claims of level 1 count for them.
fn others_stand_for(who: &AccountId) {
    use pallet_capita_family::Word;
    let word = |n: u8| Word {
        by: AccountId::new([n; 32]),
        at: 0,
        helper: n == 1,
    };
    let words = vec![word(1), word(2), word(3)];
    pallet_capita_family::Vouched::<Runtime>::insert(
        who,
        frame_support::BoundedVec::truncate_from(words),
    );
}

fn issuer_key() -> sp_core::ed25519::Pair {
    sp_core::ed25519::Pair::from_seed(&DEV_ISSUER_SEED)
}

/// The call by which the subject of `claim` presents it, with the signature
/// of the identity service of the test chain.
fn present(claim: Claim, name: Option<&str>) -> pallet_capita_credential::Call<Runtime> {
    let bytes = claim_bytes(&Credential::audience(), &claim);
    pallet_capita_credential::Call::present {
        claim,
        signature: capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0),
        name: name.map(|name| name.as_bytes().to_vec()),
    }
}

/// Block 1: Bob opens an account; Charlie opens one and presents a claim
/// of level 2 that is valid for two years – verification is not paid in
/// Capita (rule 5 v0.33). Charlie is identity 2.
fn charlie_is_verified() {
    start_block(1, 0);
    assert_ok!(run(Bob, 0, pallet_capita::Call::open {}));
    assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
    assert_ok!(run(
        Charlie,
        1,
        present(claim(Charlie, 2, 1, 730), Some("Charlie"))
    ));
    end_block();
}

#[test]
fn every_preset_builds_a_consistent_state() {
    // each preset starts with a rule set of the rules files
    use capita_rules::{alpha, dev_fast};
    for (preset, authors, rules, top_level) in [
        (
            sp_genesis_builder::DEV_RUNTIME_PRESET,
            1,
            dev_fast::params(),
            dev_fast::TOP_LEVEL,
        ),
        (
            sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET,
            2,
            alpha::params(),
            alpha::TOP_LEVEL,
        ),
    ] {
        new_ext(preset).execute_with(|| {
            assert_eq!(
                pallet_sudo::Key::<Runtime>::get(),
                Some(Alice.to_account_id())
            );
            assert_eq!(pallet_aura::Authorities::<Runtime>::get().len(), authors);
            // the rules are in force from the first block
            let history = rule_versions();
            assert_eq!(history.len(), 1);
            assert_eq!(history.first(), rules.as_ref());
            // one identity: the creator of identities, a member for good
            assert_eq!(Identity::identities_count(), 1);
            assert_eq!(Identity::identity_index_of(creator()), Some(CREATOR_IDTY));
            assert_eq!(
                Identity::identity_by_did(IdtyName::from(CREATOR_NAME)),
                Some(CREATOR_IDTY)
            );
            assert_eq!(status(CREATOR_IDTY), IdtyStatus::Member);
            assert_eq!(
                Membership::membership(CREATOR_IDTY).map(|data| data.expire_on),
                Some(BlockNumber::MAX)
            );
            // one identity service: that of the test chain
            assert_eq!(
                pallet_capita_credential::Issuers::<Runtime>::get(IssuerId(0)),
                Some(test_issuer(top_level))
            );
            assert_eq!(pallet_capita_credential::NextIssuer::<Runtime>::get(), 1);
            check();
        });
    }
    assert!(genesis_config_presets::get_preset(&"no such preset".into()).is_none());
}

#[test]
fn the_key_of_the_test_identity_service_is_the_published_one() {
    assert_eq!(DEV_ISSUER_KEY, PublicKey::Ed25519(issuer_key().public().0));
    assert_eq!(dev_issuer().validate(), Ok(()));
    assert!(dev_issuer().did.starts_with(b"did:key:z6Mk"));
}

#[test]
fn a_new_key_sends_transactions_without_fee_and_each_runs_once() {
    dev().execute_with(|| {
        start_block(1, 0);
        // Charlie: no identity, no funds, never seen by the chain.
        assert_eq!(System::account_nonce(Charlie.to_account_id()), 0);
        let open = signed(Charlie, 0, pallet_capita::Call::open {}.into());
        assert_ok!(Executive::apply_extrinsic(open.clone()).unwrap());
        assert!(pallet_capita::Accounts::<Runtime>::contains_key(core_id(
            Charlie
        )));
        assert_eq!(System::account_nonce(Charlie.to_account_id()), 1);
        // the same transaction a second time: refused, not run
        assert_eq!(
            Executive::apply_extrinsic(open),
            Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
        );
        // a transaction that skips a number waits; it does not run early
        let early = signed(Charlie, 5, pallet_capita::Call::open {}.into());
        assert_eq!(
            Executive::apply_extrinsic(early),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Future
            ))
        );
        // a signature by another key is refused
        let mut forged = signed(Charlie, 1, pallet_capita::Call::open {}.into());
        forged.function = pallet_capita::Call::close {}.into();
        assert_eq!(
            Executive::apply_extrinsic(forged),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::BadProof
            ))
        );
        end_block();
    });
}

/// The rules themselves (`rules/alpha.toml`, preset `local_testnet`), with
/// no number expected: whatever the file says, a verified person on the
/// highest step is issued what that step gives over the time a claim
/// reaches back, and an account without verification what the first step
/// gives.
#[test]
fn the_alpha_rules_run_on_the_chain_whatever_their_numbers() {
    let rules = capita_rules::alpha::params().expect("checked by the build");
    let (first, top) = (rules.ladder[0], rules.ladder[rules.ladder.len() - 1]);
    let elapsed = rules.caps.period.secs();
    let counted = capita_core::types::Duration::from_secs(match rules.claim_window.secs() {
        0 => elapsed,
        window => elapsed.min(window),
    });
    let due = |step: &capita_core::params::LadderStep| {
        let cents = step.rate.accrued(counted).unwrap().cents();
        i64::try_from(cents.min(rules.caps.global_cap.cents())).unwrap()
    };

    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        start_block(1, 0);
        assert_ok!(run(Bob, 0, pallet_capita::Call::open {}));
        // Charlie: verified at the highest level of the ladder, on its top
        // step (no date of birth: no welcome gift)
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        let level = capita_rules::alpha::TOP_LEVEL.0;
        assert_ok!(run(
            Charlie,
            1,
            present(claim(Charlie, level, 1, 730), None)
        ));
        // by itself: no second call (ADR 0060)
        let id = Capita::id(Charlie.to_account_id());
        let state = pallet_capita::Accounts::<Runtime>::get(id).unwrap();
        assert_eq!(state.tier, top.id);
        // Dave: an account and nothing else
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        assert_eq!((balance(Charlie), balance(Dave)), (0, 0));
        end_block();

        // one cap period later
        start_block(2, elapsed);
        assert_ok!(run(Charlie, 2, pallet_capita::Call::claim {}));
        assert_ok!(past_the_door(Dave, 1, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), due(&top));
        assert_eq!(balance(Dave), due(&first));
        end_block();
    });
}

/// The payout schedule under the alpha rules, from the identity service's
/// claim to the ledger (ADR 0036): the first verification sets the welcome
/// gift aside, the first claim after the new-member hold brings it (ADR
/// 0044); sales between members make room; a birthday pays that
/// day's amount per weighted year times the age weight. The numbers come
/// from the rules file and the chain's own live numbers.
#[test]
fn a_verified_person_is_paid_from_the_market_under_the_alpha_rules() {
    use capita_core::issuance::schedule::{birthday_payout, welcome_gift};
    let rules = capita_rules::alpha::params().expect("checked by the build");
    let cents = |amount: capita_core::types::Amount| i64::try_from(amount.cents()).unwrap();
    let born = Date::new(1990, 5, 17).unwrap();
    let elder = Date::new(1950, 1, 1).unwrap();
    let dated = |who, serial, born| Claim {
        born: Some(born),
        ..claim(who, capita_rules::alpha::TOP_LEVEL.0, serial, 300)
    };
    let today = || {
        let day = capita_core::types::Date::of(Capita::now()).unwrap();
        pallet_capita::DayRecords::<Runtime>::get(day.day_number().unwrap()).unwrap()
    };

    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        // The test clock starts on 15 January 2027: Charlie is 36, Dave 77.
        let age = born.age_on(Date::of(Timestamp::from_secs(T0)).unwrap());
        assert_eq!(age, 36);
        start_block(1, 0);
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        assert_eq!(balance(Charlie), 0);
        // Presenting the claim sets the gift aside; the new-member hold
        // (ADR 0044) keeps it from being created for a week.
        assert_ok!(run(Charlie, 1, present(dated(Charlie, 1, born), None)));
        let gift = cents(welcome_gift(
            &rules.issuance.welcome,
            today().paid_per_weighted_year(),
        ));
        assert_eq!(gift, cents(rules.issuance.welcome.seed));
        assert_eq!(balance(Charlie), 0);
        let state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(state.born, Some(born));
        assert!(state.welcome_gift_made);
        let hold = u64::from(rules.issuance.new_member_hold_days) * 86_400;
        assert_eq!(hold, 7 * 86_400);
        assert_eq!(state.held_until, Some(Timestamp::from_secs(T0 + hold)));
        assert_eq!(
            run(Charlie, 2, pallet_capita::Call::claim {}),
            Err(pallet_capita::Error::<Runtime>::OnHold.into())
        );
        // Dave joins too. Neither is a member yet. (Verified without a date
        // of birth one would be no member and get no gift: pallet tests.)
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        assert_ok!(run(Dave, 1, present(dated(Dave, 4, elder), None)));
        assert_eq!(pallet_capita::VerifiedMembers::<Runtime>::get(), 0);
        end_block();

        // The hold is over: the first claim brings the gift, and the two
        // are members.
        start_block(2, hold);
        assert_ok!(run(Charlie, 3, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), gift);
        assert_ok!(run(Dave, 2, pallet_capita::Call::claim {}));
        assert_eq!(pallet_capita::VerifiedMembers::<Runtime>::get(), 2);
        // Dave sells Charlie something: the market (here root) records it.
        let total_weight = 18 + 77;
        let sold = 100 * (total_weight + 2);
        sudo(
            0,
            pallet_capita::Call::record_sale {
                buyer: Charlie.to_account_id(),
                seller: Dave.to_account_id(),
                item: [1; 32],
                amount: capita_core::types::Amount::from_cents(sold),
            },
        );
        end_block();

        // A newer claim a day later: no second gift. The sale made room:
        // revenue minus the two seeds, over 18 + 77 weighted years: 1.00.
        start_block(3, hold + 86_400);
        assert_ok!(run(Charlie, 4, present(dated(Charlie, 3, born), None)));
        assert_ok!(run(Charlie, 5, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), gift);
        assert_eq!(
            pallet_capita::UncoveredRoom::<Runtime>::get().cents(),
            sold - 200
        );
        assert_eq!(
            pallet_capita::DistributionBaseline::<Runtime>::get().cents(),
            100
        );
        end_block();

        // The second before the 37th birthday (17 May 2027, 00:00 UTC).
        let birthday = born.birthday(37).and_then(Date::start).unwrap().secs() - T0;
        start_block(4, birthday - 1);
        assert_ok!(run(Charlie, 6, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), gift);
        end_block();
        // The birthday: min(37, 18) × that day's amount, at most the cap.
        start_block(5, birthday + 5);
        assert_ok!(run(Charlie, 7, pallet_capita::Call::claim {}));
        let paid = today().paid_per_weighted_year();
        assert_eq!(paid.cents(), 100);
        let payout = cents(birthday_payout(&rules.issuance, 37, None, paid).unwrap());
        assert_eq!(payout, 1_800);
        assert_eq!(balance(Charlie), gift + payout);
        // Claimed once.
        assert_ok!(run(Charlie, 8, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), gift + payout);
        end_block();

        // Charlie passes 90 % of the payout to Dave within the time: the
        // funnel count notes it (ADR 0046) – one sender, no notice yet.
        start_block(6, birthday + 86_400);
        let passed = capita_core::types::Amount::from_cents(1_620);
        let to = Dave.to_account_id();
        assert_ok!(run(
            Charlie,
            9,
            pallet_capita::Call::transfer { to, amount: passed }
        ));
        let pass = pallet_capita_funnel::Passes::<Runtime>::get(core_id(Charlie)).unwrap();
        assert!(pass.passed);
        assert_eq!(pass.payout.cents(), 1_800);
        assert_eq!(pass.to, Some(core_id(Dave)));
        assert_eq!(
            pallet_capita_funnel::Senders::<Runtime>::get(core_id(Dave)),
            1
        );
        end_block();

        // Kudos reserved for a site without an account (ADR 0048): 1.00 of
        // Charlie's stay in the account, locked; the site's owner joins
        // (here: Dave) and claims with the secret from Charlie's mail.
        start_block(7, birthday + 2 * 86_400);
        use sp_core::Pair as _;
        let one_time = sp_core::ed25519::Pair::from_seed(&[0x4b; 32]);
        let key = one_time.public().0;
        let before = balance(Charlie);
        let reserved = capita_core::types::Amount::from_cents(100);
        assert_ok!(run(
            Charlie,
            10,
            pallet_capita_kudos::Call::reserve {
                key,
                amount: reserved
            }
        ));
        assert_eq!(balance(Charlie), before);
        let too_much = capita_core::types::Amount::from_cents(u64::try_from(before).unwrap() - 99);
        let to = Dave.to_account_id();
        assert!(run(
            Charlie,
            11,
            pallet_capita::Call::transfer {
                to,
                amount: too_much
            }
        )
        .is_err());
        assert_eq!(balance(Charlie), before);
        let dave_before = balance(Dave);
        let message = capita_core::kudos::claim_message(&key, &core_id(Dave));
        let signature = one_time.sign(&message).0;
        assert_ok!(run(
            Dave,
            3,
            pallet_capita_kudos::Call::claim { key, signature }
        ));
        assert_eq!(balance(Charlie), before - 100);
        assert_eq!(balance(Dave), dave_before + 100);
        crate::Kudos::do_try_state().unwrap();

        // Charlie buys from Dave (escrow, ADR 0057): refused while
        // `market.open` is off, held once root opened the market.
        let buy = |order: u8| pallet_capita_market::Call::<Runtime>::buy {
            seller: Dave.to_account_id(),
            item: [1; 32],
            order: [order; 32],
            amount: reserved,
            delivery: capita_core::escrow::Delivery::Shipping,
        };
        assert!(run(Charlie, 12, buy(1)).is_err());
        crate::configs::MarketOpen::set(&true);
        let revenue = pallet_capita::MarketRevenueLast365Days::<Runtime>::get();
        assert_ok!(run(Charlie, 13, buy(1)));
        assert_eq!(balance(Charlie), before - 100);
        assert_eq!(
            crate::Capita::spendable(&core_id(Charlie)).cents(),
            u64::try_from(before - 200).unwrap()
        );
        // the account cannot be closed under the seller
        assert!(run(Charlie, 14, pallet_capita::Call::close {}).is_err());
        assert_ok!(run(Dave, 4, pallet_capita_market::Call::sent { number: 0 }));
        assert_ok!(run(
            Charlie,
            15,
            pallet_capita_market::Call::confirm { number: 0 }
        ));
        assert_eq!(balance(Charlie), before - 200);
        assert_eq!(balance(Dave), dave_before + 200);
        // not counted as market revenue: `market.count_sales` is off
        assert_eq!(
            pallet_capita::MarketRevenueLast365Days::<Runtime>::get(),
            revenue
        );
        crate::Market::do_try_state().unwrap();

        // Dave offers a work (registry, ADR 0058); a checking service finds
        // nothing like it and says so without an account of its own.
        use capita_goods::case::{Check, Finding};
        use capita_goods::fingerprint::ContentHash;
        let service = sp_core::ed25519::Pair::from_seed(&[9; 32]);
        let item = ContentHash([7; 32]);
        assert_ok!(crate::Works::set_checker(
            RuntimeOrigin::root(),
            0,
            Some(service.public().0)
        ));
        assert_ok!(run(Dave, 5, pallet_capita_works::Call::offer { item }));
        let check = Check {
            service: 0,
            case: 0,
            item,
            prints: [0; 32],
            finding: Finding::New,
        };
        let signature = service.sign(&check.bytes(&crate::Works::audience())).0;
        let found = RuntimeCall::from(pallet_capita_works::Call::found { check, signature });
        assert_ok!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(
            found
        )));
        // only Dave sells it now
        assert!(crate::Works::for_sale(&item.0, &core_id(Dave)));
        assert!(!crate::Works::for_sale(&item.0, &core_id(Charlie)));
        // under a full ban (rule 27) nobody sends to Dave, and he to nobody
        for _ in 0..3 {
            assert_ok!(crate::Works::sanction(
                RuntimeOrigin::root(),
                Dave.to_account_id(),
                capita_goods::sanction::Offence::LeakedCopy,
                [0; 32]
            ));
        }
        let pay = |to: Sr25519Keyring| pallet_capita::Call::<Runtime>::transfer {
            to: to.to_account_id(),
            amount: reserved,
        };
        let barred = Err(pallet_capita::Error::<Runtime>::Barred.into());
        assert_eq!(run(Charlie, 16, pay(Dave)), barred);
        assert_eq!(run(Dave, 6, pay(Charlie)), barred);
        assert!(crate::Capita::spendable(&core_id(Dave)).is_zero());
        assert_ok!(run(Dave, 7, pallet_capita::Call::claim {}));
        crate::Works::do_try_state().unwrap();
        end_block();
    });
}

#[test]
fn the_rules_run_on_the_chain_from_opening_to_claim() {
    dev().execute_with(|| {
        start_block(1, 0);
        // Bob opens an account; Charlie opens one. No Capita before a
        // verification (rule 5 v0.33).
        assert_ok!(run(Bob, 0, pallet_capita::Call::open {}));
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        assert_eq!((balance(Bob), balance(Charlie)), (0, 0));
        // … the identity service (here: root) attests level 1 …
        let attestation = Attestation {
            replaces: None,
            person: PersonId([7; 32]),
            level: VerificationLevel(2),
            residence: None,
            born: None,
            attributes: vec![],
            issued_at: Capita::now(),
            expires_at: None,
        };
        sudo(
            0,
            pallet_capita::Call::attest {
                account: Charlie.to_account_id(),
                attestation: Some(attestation),
            },
        );
        // … and Charlie moves to the ladder step of that level.
        assert_ok!(run(
            Charlie,
            1,
            pallet_capita::Call::set_tier { tier: TierId(1) }
        ));
        // only root may attest: the same call from Charlie fails and changes nothing
        assert_noop!(
            RuntimeCall::from(pallet_capita::Call::attest {
                account: Charlie.to_account_id(),
                attestation: None
            })
            .dispatch(RuntimeOrigin::signed(Charlie.to_account_id())),
            DispatchError::BadOrigin
        );
        end_block();

        // One hour of block time later: 60 minutes at 1 cent.
        start_block(2, 3_600);
        assert_ok!(run(Charlie, 2, pallet_capita::Call::claim {}));
        // the hour at 1 cent a minute; Charlie came without a date of birth
        // (no welcome gift)
        assert_eq!(balance(Charlie), 60);
        // a payment, without fee
        assert_ok!(run(
            Charlie,
            3,
            pallet_capita::Call::transfer {
                to: Bob.to_account_id(),
                amount: capita_core::types::Amount::from_cents(25),
            }
        ));
        assert_eq!((balance(Charlie), balance(Bob)), (35, 25));
        assert_eq!(pallet_capita::TotalSupply::<Runtime>::get(), 60);
        end_block();
    });
}

#[test]
fn a_person_becomes_a_member_by_presenting_a_claim() {
    dev().execute_with(|| {
        charlie_is_verified();
        // an identity under the chosen name, a membership of one period
        let charlie: AccountId = Charlie.to_account_id();
        assert_eq!(Identity::identity_index_of(&charlie), Some(2));
        assert_eq!(
            Identity::identity_by_did(IdtyName::from("Charlie")),
            Some(2)
        );
        assert_eq!(status(2), IdtyStatus::Member);
        assert_eq!(
            Membership::membership(2).map(|data| data.expire_on),
            Some(1 + MembershipPeriod::get())
        );
        // the rules know a person and a level; nothing else about Charlie
        let state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert!(state.person.is_some());
        assert_eq!(level(Charlie), 2);

        // the level opens the ladder step: one hour at 1 cent per minute
        start_block(2, 6);
        assert_ok!(run(
            Charlie,
            2,
            pallet_capita::Call::set_tier { tier: TierId(1) }
        ));
        end_block();
        start_block(3, 3_606);
        assert_ok!(run(Charlie, 3, pallet_capita::Call::claim {}));
        assert_eq!(balance(Charlie), 60);

        // Dave: the claim of somebody else is of no use, …
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        assert_eq!(
            run(Dave, 1, present(claim(Charlie, 2, 2, 730), None)),
            Err(pallet_capita_credential::Error::<Runtime>::NotSubject.into())
        );
        // … one made out to Dave about the person Charlie is none either, …
        let mut second = claim(Dave, 2, 3, 730);
        second.subject_ref = SubjectRef(Charlie.public().0);
        assert_eq!(
            run(Dave, 2, present(second, None)),
            Err(pallet_capita::Error::<Runtime>::DuplicatePerson.into())
        );
        // … and no member creates an identity by hand, as Duniter's do.
        let create = pallet_identity::Call::create_identity {
            owner_key: Dave.to_account_id(),
        };
        assert_eq!(
            run(Charlie, 4, create.clone()),
            Err(DispatchError::Other(
                "identities are created by presenting a claim"
            ))
        );
        assert_eq!(
            past_the_door(Dave, 3, create),
            Err(pallet_identity::Error::<Runtime>::IdtyIndexNotFound.into())
        );
        assert_eq!(Identity::identity_index_of(Dave.to_account_id()), None);

        // With a claim of its own, and no name chosen, Dave is identity 3
        // under a name derived from the key.
        assert_ok!(run(Dave, 3, present(claim(Dave, 2, 4, 30), None)));
        let name = derived_name(&Dave.to_account_id());
        assert_eq!(name.0.len(), 42);
        assert!(name.0.starts_with(b"0x"));
        assert_eq!(Identity::identity_by_did(name.clone()), Some(3));
        assert_eq!(level(Dave), 2);
        // such names are reserved, and a name is taken once
        let taken = String::from_utf8(derived_name(&Bob.to_account_id()).0).unwrap();
        assert_eq!(
            run(Bob, 1, present(claim(Bob, 2, 5, 30), Some(&taken))),
            Err(DispatchError::Other("names starting with 0x are reserved"))
        );
        assert_eq!(
            run(Bob, 2, present(claim(Bob, 2, 5, 30), Some("Charlie"))),
            Err(pallet_identity::Error::<Runtime>::IdtyNameAlreadyExist.into())
        );
        assert_eq!(
            run(Bob, 3, present(claim(Bob, 2, 5, 30), Some("no spaces"))),
            Err(pallet_identity::Error::<Runtime>::IdtyNameInvalid.into())
        );
        assert_eq!(Identity::identity_index_of(Bob.to_account_id()), None);
        assert_eq!(level(Bob), 0);
        end_block();
    });
}

#[test]
fn a_claim_needs_an_open_account() {
    dev().execute_with(|| {
        start_block(1, 0);
        assert_eq!(
            run(Dave, 0, present(claim(Dave, 2, 1, 30), None)),
            Err(pallet_capita::Error::<Runtime>::NoAccount.into())
        );
        assert_eq!(Identity::identities_count(), 1);
        end_block();
    });
}

#[test]
fn a_membership_that_runs_out_takes_the_level_until_renewed() {
    dev().execute_with(|| {
        charlie_is_verified();
        // One membership period later, to the block: Duniter's membership
        // pallet ends the membership, the identity follows, and the rules
        // count Charlie as unverified although the claim still holds.
        let period = u64::from(MembershipPeriod::get());
        skip_to(1 + MembershipPeriod::get());
        start_block(1 + MembershipPeriod::get(), period * 6);
        assert!(!Membership::is_member(&2));
        assert_eq!(status(2), IdtyStatus::NotMember);
        assert_eq!(level(Charlie), 0);
        assert!(
            pallet_capita_credential::Credentials::<Runtime>::contains_key(Charlie.to_account_id())
        );
        // Charlie renews with the claim held: no new signature needed.
        assert_ok!(run(Charlie, 2, pallet_capita_credential::Call::renew {}));
        assert!(Membership::is_member(&2));
        assert_eq!(status(2), IdtyStatus::Member);
        assert_eq!(level(Charlie), 2);
        end_block();

        // A renewal before the membership ran out extends it.
        start_block(2 + MembershipPeriod::get(), period * 6 + 6);
        assert_ok!(run(Charlie, 3, pallet_capita_credential::Call::renew {}));
        assert_eq!(
            Membership::membership(2).map(|data| data.expire_on),
            Some(2 + 2 * MembershipPeriod::get())
        );
        end_block();

        // Two years after its issue the claim itself has run out: the rules
        // drop the level on their own, no renewal helps, and anybody may
        // clear the claim away, which ends the membership.
        start_block(3 + MembershipPeriod::get(), 730 * 86_400);
        assert_eq!(level(Charlie), 0);
        assert_eq!(
            run(Charlie, 4, pallet_capita_credential::Call::renew {}),
            Err(pallet_capita_credential::Error::<Runtime>::NoLongerCounts.into())
        );
        assert!(Membership::is_member(&2));
        assert_ok!(past_the_door(
            Dave,
            0,
            pallet_capita_credential::Call::drop_invalid {
                account: Charlie.to_account_id()
            }
        ));
        assert!(!Membership::is_member(&2));
        assert_eq!(status(2), IdtyStatus::NotMember);
        // A new claim makes the same identity a member again.
        assert_ok!(run(Charlie, 5, present(claim(Charlie, 2, 2, 30), None)));
        assert_eq!(
            Identity::identity_index_of(Charlie.to_account_id()),
            Some(2)
        );
        assert_eq!(status(2), IdtyStatus::Member);
        assert_eq!(level(Charlie), 2);
        end_block();
    });
}

#[test]
fn an_identity_service_takes_a_claim_back_or_is_struck_off() {
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        assert_ok!(run(Dave, 1, present(claim(Dave, 2, 2, 30), None)));

        // The service takes the claim of Charlie back; anybody hands the
        // revocation in.
        let revocation = Revocation {
            issuer: IssuerId(0),
            serial: Serial([1; 16]),
        };
        let bytes = revocation_bytes(&Credential::audience(), &revocation);
        let signature = capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0);
        assert_ok!(run(
            Dave,
            2,
            pallet_capita_credential::Call::revoke {
                revocation,
                signature
            }
        ));
        assert!(!Membership::is_member(&2));
        assert_eq!(status(2), IdtyStatus::NotMember);
        assert_eq!(level(Charlie), 0);
        // the account itself stays as it is
        let state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(state.status, AccountStatus::Active);
        assert_eq!(
            run(Charlie, 2, pallet_capita_credential::Call::renew {}),
            Err(pallet_capita_credential::Error::<Runtime>::NoCredential.into())
        );

        // Root strikes the whole service off the list: what it stated stops
        // counting as soon as somebody clears each claim away.
        let drop_dave = pallet_capita_credential::Call::drop_invalid {
            account: Dave.to_account_id(),
        };
        assert_eq!(
            run(Charlie, 3, drop_dave.clone()),
            Err(pallet_capita_credential::Error::<Runtime>::StillCounts.into())
        );
        // only root keeps the list
        let struck_off = pallet_capita_credential::Call::update_issuer {
            id: IssuerId(0),
            issuer: Issuer {
                status: IssuerStatus::Revoked,
                ..dev_issuer()
            },
        };
        assert_noop!(
            RuntimeCall::from(struck_off.clone())
                .dispatch(RuntimeOrigin::signed(Charlie.to_account_id())),
            DispatchError::BadOrigin
        );
        sudo(0, struck_off);
        assert_ok!(run(Charlie, 4, drop_dave));
        assert!(!Membership::is_member(&3));
        assert_eq!(level(Dave), 0);
        assert_eq!(
            run(Charlie, 5, present(claim(Charlie, 2, 3, 30), None)),
            Err(pallet_capita_credential::Error::<Runtime>::IssuerNotActive.into())
        );
        end_block();
    });
}

#[test]
fn a_revoked_identity_freezes_the_account_and_no_identity_moves_to_another_key() {
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        let genesis_hash = System::block_hash(0);

        // Moving the identity to the key of Dave: Dave agrees by signature,
        // the chain refuses – account and claim would stay behind.
        let payload = (
            pallet_identity::NEW_OWNER_KEY_PAYLOAD_PREFIX,
            pallet_identity::IdtyIndexAccountIdPayload {
                genesis_hash: &genesis_hash,
                idty_index: 2u32,
                old_owner_key: &Charlie.to_account_id(),
            },
        );
        let agreed = payload.using_encoded(|bytes| Dave.sign(bytes));
        assert_eq!(
            run(
                Charlie,
                2,
                pallet_identity::Call::change_owner_key {
                    new_key: Dave.to_account_id(),
                    new_key_sig: Signature::Sr25519(agreed),
                }
            ),
            Err(DispatchError::Other(
                "an identity cannot move to another key"
            ))
        );
        assert_eq!(
            Identity::identity_index_of(Charlie.to_account_id()),
            Some(2)
        );
        assert_eq!(Identity::identity_index_of(Dave.to_account_id()), None);

        // Charlie revokes the identity with a signature of the key – what
        // one does when a key is no longer safe. Anybody hands it in.
        let payload = (
            pallet_identity::REVOCATION_PAYLOAD_PREFIX,
            pallet_identity::RevocationPayload {
                genesis_hash,
                idty_index: 2u32,
            },
        );
        let revoked = payload.using_encoded(|bytes| Charlie.sign(bytes));
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        assert_ok!(past_the_door(
            Dave,
            1,
            pallet_identity::Call::revoke_identity {
                idty_index: 2,
                revocation_key: Charlie.to_account_id(),
                revocation_sig: Signature::Sr25519(revoked),
            }
        ));
        assert_eq!(status(2), IdtyStatus::Revoked);
        assert!(!Membership::is_member(&2));
        // the claim counts no longer and the account is locked as by its
        // own holder: no claim, no payment
        assert!(
            !pallet_capita_credential::Credentials::<Runtime>::contains_key(
                Charlie.to_account_id()
            )
        );
        let state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(state.status, AccountStatus::HolderFrozen);
        assert_eq!(
            run(Charlie, 3, pallet_capita::Call::claim {}),
            Err(pallet_capita::Error::<Runtime>::AccountNotActive.into())
        );
        // A revoked identity is final: a new claim for the same key is
        // refused. The account can move to a new key after a new
        // verification (rules diary 15).
        assert_eq!(
            run(Charlie, 4, present(claim(Charlie, 2, 2, 30), None)),
            Err(DispatchError::Other("identity revoked"))
        );
        // root can reopen the account by hand
        sudo(
            0,
            pallet_capita::Call::set_status {
                account: Charlie.to_account_id(),
                status: AccountStatus::Active,
            },
        );
        assert_eq!(level(Charlie), 0);
        end_block();
    });
}

/// The call by which the subject of `claim` asks for the account of the
/// person it names to move to it.
fn request_move(claim: Claim) -> pallet_capita_credential::Call<Runtime> {
    let bytes = claim_bytes(&Credential::audience(), &claim);
    pallet_capita_credential::Call::request_move {
        claim,
        signature: capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0),
        name: None,
    }
}

/// Rules diary 15: the old key stops a move ("this was not me"). That
/// locks the account for both sides – nobody spends – until the second
/// check decides; on the test chains root stands for the board.
#[test]
fn a_stopped_move_locks_the_account_until_the_board_decides() {
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        assert_ok!(run(
            Charlie,
            2,
            pallet_capita::Call::set_tier { tier: TierId(1) }
        ));
        end_block();
        let delay = crate::configs::KeyMoveDelay::get();
        let (charlie, dave): (AccountId, AccountId) =
            (Charlie.to_account_id(), Dave.to_account_id());
        let status = || {
            pallet_capita::Accounts::<Runtime>::get(core_id(Charlie))
                .unwrap()
                .status
        };
        let not_active = Err(pallet_capita::Error::<Runtime>::AccountNotActive.into());

        // Somebody verified as Charlie's person with a new key – Dave's –
        // asks for the account. Charlie's key objects.
        start_block(3, 3_606);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let grant = balance(Dave);
        let mut again = claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 2, 365);
        again.subject_ref = SubjectRef(Charlie.public().0);
        assert_ok!(run(Dave, 1, request_move(again)));
        // Locked at once (owner O52), until the move completes.
        assert!(matches!(
            status(),
            AccountStatus::Moving {
                was_locked: false,
                ..
            }
        ));
        assert_ok!(run(
            Charlie,
            3,
            pallet_capita_credential::Call::stop_move {}
        ));
        assert_eq!(status(), AccountStatus::Disputed);
        // Locked for both sides: the old key cannot pay, claim or close,
        // and the new key holds nothing of the account.
        let pay = pallet_capita::Call::transfer {
            to: Bob.to_account_id(),
            amount: capita_core::types::Amount::from_cents(1),
        };
        assert_eq!(run(Charlie, 4, pay), not_active);
        assert_eq!(run(Charlie, 5, pallet_capita::Call::claim {}), not_active);
        assert_eq!(run(Charlie, 6, pallet_capita::Call::close {}), not_active);
        assert_eq!(level(Dave), 0);
        end_block();

        // The waiting time passes and completes nothing.
        skip_to(10);
        start_block(10, 3_606 + delay);
        let complete = pallet_capita_credential::Call::complete_move {
            from: charlie.clone(),
        };
        assert_eq!(
            run(Bob, 1, complete),
            Err(pallet_capita_credential::Error::<Runtime>::MoveDisputed.into())
        );
        // Neither side decides; the board does. Granted: the account moves.
        let decide = |grant| pallet_capita_credential::Call::decide_move {
            from: charlie.clone(),
            grant,
        };
        assert_eq!(
            past_the_door(Dave, 2, decide(true)),
            Err(DispatchError::BadOrigin)
        );
        assert_eq!(run(Charlie, 7, decide(true)), Err(DispatchError::BadOrigin));
        sudo(0, decide(true));
        let old = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(old.status, AccountStatus::Closed);
        assert_eq!(old.person, None);
        assert_eq!(Identity::identity_index_of(&charlie), None);
        assert!(Identity::identity_index_of(&dave).is_some());
        assert_eq!(level(Dave), capita_rules::alpha::DOCUMENT_LEVEL);
        // What accrued under the old key, the dispute included, is claimed
        // with the new one: a lock is not a sanction.
        assert_ok!(run(Dave, 2, pallet_capita::Call::claim {}));
        let minutes = i64::try_from(delay / 60).unwrap();
        assert!(balance(Dave) >= grant + minutes);
        end_block();
    });
}

/// Refused by the board, the account is the old key's again, as before.
#[test]
fn a_refused_move_returns_the_account_to_the_old_key() {
    dev().execute_with(|| {
        charlie_is_verified();
        let charlie: AccountId = Charlie.to_account_id();
        start_block(2, 3_606);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let mut again = claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 2, 365);
        again.subject_ref = SubjectRef(Charlie.public().0);
        assert_ok!(run(Dave, 1, request_move(again)));
        assert_ok!(run(
            Charlie,
            2,
            pallet_capita_credential::Call::stop_move {}
        ));
        sudo(
            0,
            pallet_capita_credential::Call::decide_move {
                from: charlie.clone(),
                grant: false,
            },
        );
        let state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(state.status, AccountStatus::Active);
        assert!(state.person.is_some());
        assert_eq!(level(Charlie), 2);
        assert_eq!(level(Dave), 0);
        assert!(pallet_capita_credential::Moves::<Runtime>::get(&charlie).is_none());
        assert_ok!(run(Charlie, 3, pallet_capita::Call::claim {}));
        // The holder's own lock ("my key was stolen") is one-way for the
        // key: it cannot claim, and cannot open the account again.
        assert_ok!(run(Charlie, 4, pallet_capita::Call::freeze_own {}));
        assert_eq!(
            run(Charlie, 5, pallet_capita::Call::claim {}),
            Err(pallet_capita::Error::<Runtime>::AccountNotActive.into())
        );
        end_block();
    });
}

/// A name somebody else took while the move waited does not keep the person
/// from the account; one taken from the start is refused, to choose again.
#[test]
fn a_taken_name_does_not_hold_a_move_up() {
    let asks_for = |name: &str| {
        let again = Claim {
            subject_ref: SubjectRef(Charlie.public().0),
            ..claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 2, 365)
        };
        let mut call = request_move(again);
        if let pallet_capita_credential::Call::request_move { name: wanted, .. } = &mut call {
            *wanted = Some(name.as_bytes().to_vec());
        }
        call
    };
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        // Without a waiting time: refused, and nothing has changed.
        let delay = crate::configs::KeyMoveDelay::get();
        crate::configs::KeyMoveDelay::set(&0);
        assert!(run(Dave, 1, asks_for("Charlie")).is_err());
        assert!(Capita::has_person(&core_id(Charlie)));
        crate::configs::KeyMoveDelay::set(&delay);
        assert_ok!(run(Dave, 2, asks_for("Karla")));
        end_block();

        start_block(3, 3_606);
        assert_ok!(run(Eve, 0, pallet_capita::Call::open {}));
        assert_ok!(run(Eve, 1, present(claim(Eve, 2, 3, 365), Some("Karla"))));
        end_block();

        skip_to(10);
        start_block(10, 3_606 + delay);
        let from = Charlie.to_account_id();
        let complete = pallet_capita_credential::Call::complete_move { from };
        assert_ok!(run(Bob, 1, complete));
        end_block();
        let named = |name| pallet_identity::IdentitiesNames::<Runtime>::get(name);
        let (dave, eve) = (Dave.to_account_id(), Eve.to_account_id());
        assert!(Capita::has_person(&core_id(Dave)));
        assert_eq!(
            named(pallet_identity::IdtyName::from("Karla")),
            Identity::identity_index_of(&eve)
        );
        let derived = named(derived_name(&dave));
        assert_eq!(derived, Identity::identity_index_of(&dave));
        assert!(derived.is_some());
    });
}

#[test]
fn a_lost_key_is_replaced_by_verifying_again() {
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        assert_ok!(run(
            Charlie,
            2,
            pallet_capita::Call::set_tier { tier: TierId(1) }
        ));
        end_block();
        let delay = crate::configs::KeyMoveDelay::get();
        assert_eq!(delay, capita_rules::alpha::KEY_MOVE_DELAY.secs());
        let (charlie, dave): (AccountId, AccountId) =
            (Charlie.to_account_id(), Dave.to_account_id());

        // Charlie's key is lost. The person opens an account with a new
        // key – Dave's – is verified again, and asks for the move.
        start_block(3, 3_606);
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let grant = balance(Dave);
        let mut again = claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 2, 365);
        again.subject_ref = SubjectRef(Charlie.public().0);
        // presenting it is refused as ever: one person, one account
        assert_eq!(
            run(Dave, 1, present(again.clone(), None)),
            Err(pallet_capita::Error::<Runtime>::DuplicatePerson.into())
        );
        assert_ok!(run(Dave, 2, request_move(again)));
        // nothing moved yet, and not before the waiting time is over
        assert_eq!(Identity::identity_index_of(&charlie), Some(2));
        assert_eq!(level(Charlie), 2);
        assert_eq!(
            run(
                Bob,
                1,
                pallet_capita_credential::Call::complete_move {
                    from: charlie.clone()
                }
            ),
            Err(pallet_capita_credential::Error::<Runtime>::MoveNotDue.into())
        );
        end_block();

        // After the waiting time anybody completes the move.
        skip_to(10);
        start_block(10, 3_606 + delay);
        assert_ok!(run(
            Bob,
            2,
            pallet_capita_credential::Call::complete_move {
                from: charlie.clone()
            }
        ));
        // the identity went with the person: Charlie's is gone, Dave is a
        // member identity with the level of the new claim
        assert_eq!(Identity::identity_index_of(&charlie), None);
        let dave_index = Identity::identity_index_of(&dave).expect("identity created");
        assert_eq!(status(dave_index), IdtyStatus::Member);
        assert_eq!(level(Dave), capita_rules::alpha::DOCUMENT_LEVEL);
        assert!(pallet_capita_credential::Credentials::<Runtime>::get(&charlie).is_none());
        assert!(pallet_capita_credential::Credentials::<Runtime>::get(&dave).is_some());
        // the old account is closed and bound to nobody
        let old = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert_eq!(old.status, capita_core::account::AccountStatus::Closed);
        assert_eq!(old.person, None);
        assert_eq!(
            past_the_door(Charlie, 3, pallet_capita::Call::claim {}),
            Err(pallet_capita::Error::<Runtime>::AccountNotActive.into())
        );
        // what accrued under the lost key is claimed with the new one: the
        // whole waiting time at 1 cent per minute, and more
        assert_eq!((balance(Charlie), balance(Dave)), (0, grant));
        assert_ok!(run(Dave, 3, pallet_capita::Call::claim {}));
        let minutes = i64::try_from(delay / 60).unwrap();
        assert!(balance(Dave) >= grant + minutes);
        // a payment to the old account reaches the new one
        let before = balance(Dave);
        sudo(
            0,
            pallet_capita::Call::purchase {
                account: Bob.to_account_id(),
                amount: capita_core::types::Amount::from_cents(500),
            },
        );
        assert_ok!(past_the_door(
            Bob,
            3,
            pallet_capita::Call::transfer {
                to: charlie,
                amount: capita_core::types::Amount::from_cents(200),
            }
        ));
        assert_eq!((balance(Charlie), balance(Dave)), (0, before + 200));
        end_block();
    });
}

fn door_key() -> sp_core::ed25519::Pair {
    sp_core::ed25519::Pair::from_seed(&DEV_DOOR_SEED)
}

fn voucher_for(who: Sr25519Keyring, payment: u8, cents: u64) -> (Voucher, DoorSignature) {
    let voucher = Voucher {
        door: DoorId(0),
        payment: PaymentRef([payment; 32]),
        account: core_id(who),
        amount: capita_core::types::Amount::from_cents(cents),
    };
    let bytes = voucher_bytes(&Door::audience(), &voucher);
    (voucher, DoorSignature(door_key().sign(&bytes).0))
}

#[test]
fn the_key_of_the_test_door_is_the_published_one() {
    assert_eq!(DEV_DOOR_KEY, door_key().public().0);
    // the largest payment of the rules, in Capita
    let door = test_door(10_000, 100);
    assert_eq!(door.max_amount.cents(), 10_000);
}

/// Rule 3: Capita are only earned. The door is built (`pallet-capita-door`,
/// its own tests) but switched off by `door.open`: a good voucher of a
/// listed door is refused and mints nothing.
#[test]
fn the_euro_door_is_closed_a_good_voucher_mints_nothing() {
    dev().execute_with(|| {
        start_block(1, 0);
        assert_ok!(run(Bob, 0, pallet_capita::Call::open {}));
        let before = balance(Bob);
        let (voucher, signature) = voucher_for(Bob, 1, 2_500);
        // the bytes a door service writes by hand are the transaction the
        // runtime knows
        let bytes = bare_extrinsic(&redeem_call(23, 0, &voucher, &signature)).unwrap();
        let decoded = UncheckedExtrinsic::decode(&mut &bytes[..]).unwrap();
        let expected = UncheckedExtrinsic::new_bare(
            pallet_capita_door::Call::redeem { voucher, signature }.into(),
        );
        // (the node writes format version 5 itself; it reads version 4)
        assert_eq!(decoded.function, expected.function);
        assert!(matches!(
            decoded.preamble,
            sp_runtime::generic::Preamble::Bare(4)
        ));
        let source = sp_runtime::transaction_validity::TransactionSource::External;
        assert_eq!(
            Executive::validate_transaction(source, decoded, System::parent_hash()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::Custom(1)
            ))
        );
        assert_eq!(balance(Bob), before);
        end_block();
    });
}

/// The app's calls and storage addresses (`app/chain/calls.js`, vectors made
/// by `app/tests/make-call-vectors.mjs`) are the runtime's.
#[test]
fn the_apps_calls_and_storage_addresses_are_the_runtimes() {
    fn bytes(v: &Value) -> Vec<u8> {
        let text = v.as_str().unwrap();
        (2..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }
    fn n<const N: usize>(v: &Value) -> [u8; N] {
        bytes(v).try_into().unwrap()
    }
    fn call(v: &Value) -> RuntimeCall {
        let raw = bytes(v);
        let call = RuntimeCall::decode(&mut &raw[..]).unwrap();
        assert_eq!(call.encode(), raw, "no bytes left over or changed");
        call
    }
    fn claim_of(answer: &Value) -> (Claim, [u8; 64]) {
        let c = &answer["claim"];
        let claim = Claim {
            issuer: IssuerId(u32::try_from(c["issuer"].as_u64().unwrap()).unwrap()),
            serial: Serial(n(&c["serial"])),
            subject: CoreId(n(&c["subject"])),
            subject_ref: SubjectRef(n(&c["subjectRef"])),
            replaces: (!c["replaces"].is_null()).then(|| SubjectRef(n(&c["replaces"]))),
            level: VerificationLevel(u8::try_from(c["level"].as_u64().unwrap()).unwrap()),
            residence: None,
            born: c["born"].as_str().map(|text| {
                let part = |i: usize| text.split('-').nth(i).unwrap();
                Date::new(
                    part(0).parse().unwrap(),
                    part(1).parse().unwrap(),
                    part(2).parse().unwrap(),
                )
                .unwrap()
            }),
            attributes: c["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| Attribute {
                    key: AttrKey(u16::try_from(a["key"].as_u64().unwrap()).unwrap()),
                    value: AttrValue(a["value"].as_u64().unwrap()),
                })
                .collect(),
            issued_at: Timestamp::from_secs(c["issuedAt"].as_u64().unwrap()),
            expires_at: c["expiresAt"].as_u64().map(Timestamp::from_secs),
        };
        (claim, n(&answer["signature"]))
    }
    let v: Value = serde_json::from_str(include_str!("../../app/tests/call-vectors.json")).unwrap();
    let calls = &v["calls"];
    assert!(matches!(
        call(&calls["open"]),
        RuntimeCall::Capita(pallet_capita::Call::open {})
    ));
    for (name, kind) in [("present", 0), ("requestMove", 4)] {
        let (claim, signature) = claim_of(&calls[name]["answer"]);
        let expected = capita_credential::types::Signature::Ed25519(signature);
        match (kind, call(&calls[name]["call"])) {
            (
                0,
                RuntimeCall::Credential(pallet_capita_credential::Call::present {
                    claim: got,
                    signature: sig,
                    name: None,
                }),
            )
            | (
                4,
                RuntimeCall::Credential(pallet_capita_credential::Call::request_move {
                    claim: got,
                    signature: sig,
                    name: None,
                }),
            ) => {
                assert_eq!(got, claim, "{name}");
                assert_eq!(sig, expected, "{name}");
            }
            (_, other) => panic!("{name}: {other:?}"),
        }
    }
    // One verification step proven (ADR 0120).
    let (claim, signature) = claim_of(&calls["prove"]["answer"]);
    assert_eq!(
        capita_core::issuance::years::step_stated(&claim.attributes),
        Ok(Some(capita_core::issuance::years::StepKind::BankCent))
    );
    match call(&calls["prove"]["call"]) {
        RuntimeCall::Credential(pallet_capita_credential::Call::prove {
            claim: got,
            signature: sig,
        }) => {
            assert_eq!(got, claim);
            assert_eq!(sig, capita_credential::types::Signature::Ed25519(signature));
        }
        other => panic!("{other:?}"),
    }
    match call(&calls["addKey"]["call"]) {
        RuntimeCall::Keys(pallet_capita_keys::Call::add_key { key, possession }) => {
            assert_eq!(key.encode(), bytes(&calls["addKey"]["key"]));
            assert_eq!(possession.encode(), bytes(&calls["addKey"]["possession"]));
        }
        other => panic!("{other:?}"),
    }
    match call(&calls["kudosReserve"]["call"]) {
        RuntimeCall::Kudos(pallet_capita_kudos::Call::reserve { key, amount }) => {
            assert_eq!(key.to_vec(), bytes(&calls["kudosReserve"]["key"]));
            assert_eq!(
                amount.cents(),
                calls["kudosReserve"]["cents"].as_u64().unwrap()
            );
        }
        other => panic!("{other:?}"),
    }
    match call(&calls["kudosClaim"]["call"]) {
        RuntimeCall::Kudos(pallet_capita_kudos::Call::claim { key, signature }) => {
            assert_eq!(key.to_vec(), bytes(&calls["kudosClaim"]["key"]));
            assert_eq!(signature.to_vec(), bytes(&calls["kudosClaim"]["signature"]));
        }
        other => panic!("{other:?}"),
    }
    let removed = match call(&calls["removeKey"]["call"]) {
        RuntimeCall::Keys(pallet_capita_keys::Call::remove_key { key }) => {
            assert_eq!(key.encode(), bytes(&calls["removeKey"]["key"]));
            key
        }
        other => panic!("{other:?}"),
    };
    assert!(matches!(
        call(&calls["claimHome"]),
        RuntimeCall::Keys(pallet_capita_keys::Call::claim_home {})
    ));
    assert!(matches!(
        call(&calls["takeHome"]),
        RuntimeCall::Keys(pallet_capita_keys::Call::take_home {})
    ));
    assert!(matches!(
        call(&calls["refuseHome"]),
        RuntimeCall::Keys(pallet_capita_keys::Call::refuse_home {})
    ));
    // Money (ADR 0027): the claim, and a payment to an account.
    assert!(matches!(
        call(&calls["claim"]),
        RuntimeCall::Capita(pallet_capita::Call::claim {})
    ));
    match call(&calls["transfer"]["call"]) {
        RuntimeCall::Capita(pallet_capita::Call::transfer { to, amount }) => {
            assert_eq!(to.encode(), bytes(&calls["transfer"]["to"]));
            assert_eq!(amount.cents(), calls["transfer"]["cents"].as_u64().unwrap());
        }
        other => panic!("{other:?}"),
    }
    // Bringing a sleeping account forward (ADR 0043).
    match call(&calls["catchUp"]["call"]) {
        RuntimeCall::Capita(pallet_capita::Call::catch_up { account, from }) => {
            assert_eq!(account.encode(), bytes(&calls["catchUp"]["account"]));
            assert_eq!(u64::from(from), calls["catchUp"]["from"].as_u64().unwrap());
        }
        other => panic!("{other:?}"),
    }
    let raw: [u8; 32] = n(&v["account"]);
    let account = AccountId::from(raw);
    let at = &v["storage"];
    assert_eq!(
        pallet_capita::DayRecords::<Runtime>::hashed_key_for(
            at["day"]
                .as_u64()
                .map(|d| u32::try_from(d).unwrap())
                .unwrap()
        ),
        bytes(&at["dayRecord"])
    );
    assert_eq!(
        pallet_capita::Balances::<Runtime>::hashed_key_for(CoreId(raw)),
        bytes(&at["balance"])
    );
    assert_eq!(
        pallet_capita::MovedTo::<Runtime>::hashed_key_for(CoreId(raw)),
        bytes(&at["movedTo"])
    );
    assert_eq!(
        pallet_capita::PersonAccount::<Runtime>::hashed_key_for(PersonId(raw)),
        bytes(&at["personAccount"])
    );
    assert_eq!(
        pallet_capita::ParamsCount::<Runtime>::hashed_key().to_vec(),
        bytes(&at["rulesCount"])
    );
    assert_eq!(
        pallet_capita::ParamsVersions::<Runtime>::hashed_key_for(3),
        bytes(&at["rulesVersion"])
    );
    assert_eq!(
        pallet_capita_keys::Keys::<Runtime>::hashed_key_for(&account),
        bytes(&at["keys"])
    );
    assert_eq!(
        pallet_capita_keys::Nonce::<Runtime>::hashed_key_for(&account),
        bytes(&at["nonce"])
    );
    assert_eq!(
        pallet_capita_keys::HomeClaim::<Runtime>::hashed_key_for(&account),
        bytes(&at["homeClaim"])
    );
    assert_eq!(
        pallet_capita_keys::KeyOwner::<Runtime>::hashed_key_for(removed),
        bytes(&at["keyOwner"])
    );
    assert_eq!(
        pallet_capita_credential::Credentials::<Runtime>::hashed_key_for(&account),
        bytes(&at["credential"])
    );
    assert_eq!(
        pallet_capita::Accounts::<Runtime>::hashed_key_for(CoreId(raw)),
        bytes(&at["capitaAccount"])
    );
}

/// What the app reads of the ledger (`app/chain/calls.js`, ADR 0027, ADR
/// 0036): the balance, the state of an account, the rules and the live
/// numbers of a day, as raw storage values of a chain under the alpha
/// rules – after verifications with a date of birth, a sale, a payment and
/// a birthday – next to what the runtime's own types say they mean. The
/// app's tests decode the same bytes (`app/tests/state-vectors.json`,
/// `app/tests/chain-read.test.mjs`).
///
/// The file is written by this test: `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime the_app_reads`. Without the variable the test fails if
/// the file is not what the runtime writes now.
/// The app names the swappable formulas (ADR 0037) by their tag on the
/// chain: its lists (`POLICY_NAMES` in `app/chain/calls.js`) are the core's,
/// in the same order.
#[test]
fn the_app_knows_every_formula_by_its_tag() {
    use capita_core::issuance::policy::{
        BackingPolicy, DistributionPolicy, PayoutPolicy, ReleasePolicy,
    };
    fn list(key: &str, names: impl Iterator<Item = &'static str>) -> String {
        let quoted: Vec<String> = names.map(|n| format!("\"{n}\"")).collect();
        format!("{key}: [{}],", quoted.join(", "))
    }
    let app = include_str!("../../app/chain/calls.js");
    for line in [
        list("payout", PayoutPolicy::ALL.iter().map(|p| p.name())),
        list("backing", BackingPolicy::ALL.iter().map(|p| p.name())),
        list(
            "distribution",
            DistributionPolicy::ALL.iter().map(|p| p.name()),
        ),
        list("release", ReleasePolicy::ALL.iter().map(|p| p.name())),
    ] {
        assert!(app.contains(&line), "app/chain/calls.js lacks {line}");
    }
}

#[test]
fn the_app_reads_the_ledger_as_the_runtime_wrote_it() {
    use capita_core::account::AccountState;
    use capita_core::attributes::Residence;
    use capita_core::issuance::schedule::{BaselineChange, LiveNumbers};
    use capita_core::issuance::years::{StepKind, YearsOfLife};
    use capita_core::params::{in_force_at, AgeGroup, CountryCap, Params, YearlyCap};
    use capita_core::types::{Amount, CountryCode, ParamsVersion, Share};
    use serde_json::json;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold("0x".to_string(), |mut out, b| {
            out.push_str(&format!("{b:02x}"));
            out
        })
    }
    fn raw(key: &[u8]) -> Vec<u8> {
        frame_support::storage::unhashed::get_raw(key).expect("the value is stored")
    }
    fn date(d: Date) -> String {
        format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
    }
    fn country(c: CountryCode) -> String {
        String::from_utf8(c.0.to_vec()).unwrap()
    }
    // What `decodeAccount` of the app answers for `state`.
    fn account_view(state: &AccountState) -> Value {
        json!({
            "person": state.person.is_some(),
            "status": match state.status {
                AccountStatus::Active => "active",
                AccountStatus::Frozen => "frozen",
                AccountStatus::Closed => "closed",
                AccountStatus::HolderFrozen => "holder-frozen",
                AccountStatus::Disputed => "disputed",
                AccountStatus::Moving { .. } => "moving",
            },
            "moveUntil": match state.status {
                AccountStatus::Moving { until, .. } => Some(until.secs()),
                _ => None,
            },
            "openedAt": state.opened_at.secs(),
            "level": state.level.0,
            "levelUntil": state.level_until.map(Timestamp::secs),
            "country": state.residence.map(|r| country(r.country)),
            "born": state.born.map(date),
            "welcomed": state.welcome_gift_made,
            "heldUntil": state.held_until.map(Timestamp::secs),
            "paidUntil": state.issuance.paid_until.secs(),
            "lastClaim": state.issuance.last_claim.secs(),
            "carriedCents": state.issuance.carried.cents(),
            "carriedRipeAt": state.issuance.carried_ripe_at.secs(),
            "demurrageSettledAt": state.demurrage_settled_at.secs(),
            "moves": state.next_op_seq,
            "years": {
                "proven": StepKind::ALL
                    .into_iter()
                    .filter(|step| state.years.has(*step))
                    .map(StepKind::name)
                    .collect::<Vec<_>>(),
                "paid": (0..=127).filter(|y| state.years.paid >> y & 1 == 1).collect::<Vec<u16>>(),
                "until": state.years.until,
                "since": state.years.since.secs(),
                "lockedCents": state.years.locked.cents(),
                "heldCents": state.years.held.cents(),
            },
        })
    }
    fn group_view(g: &AgeGroup) -> Value {
        json!({
            "weightPpm": g.group_weight.ppm(),
            "ageLid": g.age_lid,
            "capCents": match g.yearly_cap {
                YearlyCap::Gni => None,
                YearlyCap::Lowered(amount) => Some(amount.cents()),
            },
        })
    }
    // What `decodeRules` of the app answers for `list`.
    fn rules_view(list: &[Params]) -> Value {
        list.iter()
            .map(|p| {
                let i = &p.issuance;
                json!({
                    "version": p.version.0,
                    "validFrom": p.valid_from.secs(),
                    "issuance": {
                        "minLevel": i.min_level.0,
                        "workingFromAge": i.age_group.working_from_age,
                        "pensionFromAge": i.age_group.pension_from_age,
                        "kids": group_view(&i.age_group.kids),
                        "working": group_view(&i.age_group.working),
                        "pension": group_view(&i.age_group.pension),
                        "gniDefaultCents": i.gni.default.cents(),
                        "gni": i.gni.by_country.iter().map(|c| json!({
                            "country": country(c.country),
                            "cents": c.gni_per_person.cents(),
                            "year": c.year,
                        })).collect::<Vec<_>>(),
                        "stepCents": i.baseline.step.cents(),
                        "backingTargetPpm": i.baseline.backing_target.ppm(),
                        "ceilingStartCents": i.payout_ceiling.start.cents(),
                        "ceilingMaxCents": i.payout_ceiling.max.cents(),
                        "holdDays": i.payout_ceiling.hold_days,
                        "seedCents": i.welcome.seed.cents(),
                        "policy": {
                            "payout": i.policy.payout.name(),
                            "backing": i.policy.backing.name(),
                            "distribution": i.policy.distribution.name(),
                            "release": i.policy.release.name(),
                        },
                        "moneyTargetMonths": i.backing.money_target_months,
                        "newMemberHoldDays": i.new_member_hold_days,
                        "dose": {
                            "startCents": i.dose.start.cents(),
                            "riseCents": i.dose.rise.cents(),
                            "maxCents": i.dose.max.cents(),
                            "stepMonth": i.dose.step_month,
                            "stepDay": i.dose.step_day,
                            "windowDays": i.dose.window_days,
                            "minActiveMembers": i.dose.min_active_members,
                            "unspentHoldAbovePpm": i.dose.unspent_hold_above.ppm(),
                            "emptyRiseAbovePpm": i.dose.empty_rise_above.ppm(),
                            "emptyBelowPpm": i.dose.empty_below.ppm(),
                            "workingAgeLid": i.dose.working_age_lid,
                            "elderlyFactorPpm": i.dose.elderly_factor.ppm(),
                            "signals": i.dose.signals,
                        },
                        "years": {
                            "on": i.years.on,
                            "steps": i.years.steps.iter().map(|s| json!({
                                "kind": s.kind.name(),
                                "years": s.years,
                                "open": s.open,
                            })).collect::<Vec<_>>(),
                            "fullFrom": i.years.full_from.name(),
                            "backPayDays": i.years.back_pay_days,
                            "nextYearDays": i.years.next_year_days,
                        },
                        "unprovenAge": {
                            "lid": i.unproven_age.lid,
                            "provenFrom": i.unproven_age.proven_from.0,
                        },
                    },
                    "claimWindow": p.claim_window.secs(),
                    "demurragePpm": p.demurrage.rate.ppm(),
                    "ripening": p.ripening.secs(),
                })
            })
            .collect()
    }
    // What `decodeDay` of the app answers for the numbers of a day.
    fn day_view(n: &LiveNumbers) -> Value {
        let (kind, cents) = match n.distribution_baseline_change {
            BaselineChange::Same => ("same", 0),
            BaselineChange::Rise(a) => ("rise", a.cents()),
            BaselineChange::Fall(a) => ("fall", a.cents()),
        };
        json!({
            "verifiedMembers": n.verified_members,
            "expectedNewMembers": n.expected_new_members,
            "revenueCents": n.market_revenue_last_365_days.cents(),
            "circulationCents": n.capita_in_circulation.cents(),
            "roomCents": n.uncovered_room.cents(),
            "totalAgeWeight": n.total_age_weight.millionths(),
            "baselineCents": n.distribution_baseline.cents(),
            "ceilingCents": n.payout_ceiling.cents(),
            "change": { "kind": kind, "cents": cents },
            "doseStepCents": n.dose_step.map(Amount::cents),
        })
    }
    // What fell due by `secs` – birthdays, and past years of life that flow
    // in (ADR 0120) –, by the rules themselves and the numbers of the days
    // the chain closed.
    fn due(state: &AccountState, list: &[Params], secs: u64) -> u64 {
        let now = Timestamp::from_secs(secs);
        let upto = now
            .checked_sub(in_force_at(list, now).unwrap().ripening)
            .unwrap();
        let days = pallet_capita::days::ChainDays::<Runtime>::default();
        capita_core::issuance::accrue(state, list, &days, upto)
            .unwrap()
            .amount
            .cents()
    }
    // One account as the app meets it: its storage values, their meaning,
    // and what fell due at some moments.
    fn snapshot(name: &str, who: Sr25519Keyring, list: &[Params], moments: &[u64]) -> Value {
        let id = core_id(who);
        let state = pallet_capita::Accounts::<Runtime>::get(id).unwrap();
        json!({
            "name": name,
            "balance": {
                "bytes": hex(&raw(&pallet_capita::Balances::<Runtime>::hashed_key_for(id))),
                "cents": balance(who),
            },
            "account": {
                "bytes": hex(&raw(&pallet_capita::Accounts::<Runtime>::hashed_key_for(id))),
                "view": account_view(&state),
            },
            "due": moments.iter().map(|secs| json!({
                "at": secs,
                "cents": due(&state, list, *secs),
            })).collect::<Vec<_>>(),
        })
    }
    // The live numbers of a closed day as stored, and what they mean.
    fn day_record(day: u32) -> Value {
        let numbers = pallet_capita::DayRecords::<Runtime>::get(day).unwrap();
        json!({
            "day": day,
            "bytes": hex(&raw(&pallet_capita::DayRecords::<Runtime>::hashed_key_for(day))),
            "view": day_view(&numbers),
        })
    }

    let born = Date::new(1990, 5, 17).unwrap();
    let elder = Date::new(1950, 1, 1).unwrap();
    let mut accounts = Vec::new();
    let mut days = Vec::new();
    let mut rules = Value::Null;
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let list = rule_versions();
        let window = in_force_at(&list, Timestamp::from_secs(T0))
            .unwrap()
            .claim_window
            .secs();
        let dated = |who, serial, born| Claim {
            born: Some(born),
            ..claim(who, capita_rules::alpha::TOP_LEVEL.0, serial, 300)
        };
        // 15 January 2027: Charlie, 36, and Eve, 77, open accounts and are
        // verified (the welcome gift set aside, the new-member hold
        // begins); Dave opens one. A week later the hold is over: both
        // claim the gift, Eve buys from Charlie for 97.00 (recorded by the
        // market, here root); Charlie pays Dave 0.25.
        start_block(1, 0);
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        assert_ok!(run(Charlie, 1, present(dated(Charlie, 1, born), None)));
        assert_ok!(run(Sr25519Keyring::Eve, 0, pallet_capita::Call::open {}));
        assert_ok!(run(
            Sr25519Keyring::Eve,
            1,
            present(dated(Sr25519Keyring::Eve, 2, elder), None)
        ));
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        // Nothing created yet: no balance stored.
        let held = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        assert!(held.held_until.is_some());
        accounts.push(json!({
            "name": "verified, in the new-member hold",
            "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(0).encode()), "cents": 0 },
            "account": {
                "bytes": hex(&raw(&pallet_capita::Accounts::<Runtime>::hashed_key_for(core_id(Charlie)))),
                "view": account_view(&held),
            },
            "due": [],
        }));
        end_block();
        let hold = 7 * 86_400;
        start_block(2, hold);
        assert_ok!(run(Charlie, 2, pallet_capita::Call::claim {}));
        assert_ok!(run(Sr25519Keyring::Eve, 2, pallet_capita::Call::claim {}));
        sudo(
            0,
            pallet_capita::Call::record_sale {
                buyer: Sr25519Keyring::Eve.to_account_id(),
                seller: Charlie.to_account_id(),
                item: [7; 32],
                amount: Amount::from_cents(9_700),
            },
        );
        assert_ok!(run(
            Charlie,
            3,
            pallet_capita::Call::transfer {
                to: Dave.to_account_id(),
                amount: Amount::from_cents(25),
            }
        ));
        end_block();
        let first_day = pallet_capita::ClosedUntil::<Runtime>::get().unwrap();
        days.push(day_record(first_day));

        // The 37th birthday (17 May 2027, 00:00 UTC). Eve's claim closes
        // the days up to it; Charlie's account, unclaimed, is seen from
        // before, from the day itself, from within the claim window and
        // from after.
        let birthday = born.birthday(37).and_then(Date::start).unwrap().secs();
        skip_to(3);
        start_block(3, birthday + 5 - T0);
        assert_ok!(run(Sr25519Keyring::Eve, 3, pallet_capita::Call::claim {}));
        let birthday_day = Date::of(Timestamp::from_secs(birthday))
            .unwrap()
            .day_number()
            .unwrap();
        days.push(day_record(birthday_day));
        // The same numbers with the age ladder in force (ADR 0050), under a
        // far day of its own.
        let mut climbed = pallet_capita::DayRecords::<Runtime>::get(birthday_day).unwrap();
        climbed.dose_step = Some(Amount::from_cents(200));
        days.push(json!({
            "day": birthday_day + 10_000,
            "bytes": hex(&climbed.encode()),
            "view": day_view(&climbed),
        }));
        let moments = [
            birthday - 1,
            birthday,
            birthday + 5,
            birthday + window - 1,
            birthday + window + 1,
        ];
        accounts.push(snapshot("verified, has paid", Charlie, &list, &moments));
        accounts.push(snapshot(
            "not verified, was paid",
            Dave,
            &list,
            &[birthday + 5],
        ));
        // Somebody older whom others stand for: no document proves the age
        // (ADR 0195), the birthday counts up to the lid.
        let mut stood_for = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        let full = due(&stood_for, &list, birthday + 5);
        stood_for.level = VerificationLevel(1);
        stood_for.years.held = Amount::from_cents(700);
        let lid = due(&stood_for, &list, birthday + 5);
        assert!(0 < lid && lid < full || list[0].issuance.age_group.working.age_lid.is_some());
        accounts.push(json!({
            "name": "others stand for them, no document",
            "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(700).encode()), "cents": 700 },
            "account": { "bytes": hex(&stood_for.encode()), "view": account_view(&stood_for) },
            "due": [{ "at": birthday + 5, "cents": lid }],
        }));
        // The birthday: Charlie claims; the money is there, nothing is due.
        let before = balance(Charlie);
        let expected = due(
            &pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap(),
            &list,
            birthday + 5,
        );
        assert_ok!(run(Charlie, 4, pallet_capita::Call::claim {}));
        assert!(expected > 0, "the alpha rules pay birthdays");
        assert!(balance(Charlie) - before >= i64::try_from(expected).unwrap());
        end_block();
        accounts.push(snapshot(
            "after the birthday claim",
            Charlie,
            &list,
            &[birthday + 6, birthday + 86_400],
        ));

        // The same account with everything optional present: a residence, a
        // lender, a level without end, frozen. And rules in two versions,
        // the second with a lowered cap for the working age and a GNI of
        // 10.00 for Germany.
        let mut state = pallet_capita::Accounts::<Runtime>::get(core_id(Charlie)).unwrap();
        state.status = AccountStatus::Frozen;
        state.level_until = None;
        state.residence = Some(Residence {
            country: CountryCode(*b"DE"),
            proven_at: Timestamp::from_secs(T0),
        });
        state.loan.lender = Some(core_id(Dave));
        state.issuance.carried = Amount::from_cents(1_800);
        state.issuance.carried_ripe_at = Timestamp::from_secs(birthday + 86_400);
        accounts.push(json!({
            "name": "every optional field",
            "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(-250).encode()), "cents": -250 },
            "account": { "bytes": hex(&state.encode()), "view": account_view(&state) },
            "due": [],
        }));
        // A new verification claimed it for a new key (ADR 0028, owner O52).
        let mut moving = state.clone();
        moving.status = AccountStatus::Moving {
            until: Timestamp::from_secs(birthday + 7 * 86_400),
            was_locked: true,
        };
        accounts.push(json!({
            "name": "moving to a new key",
            "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(0).encode()), "cents": 0 },
            "account": { "bytes": hex(&moving.encode()), "view": account_view(&moving) },
            "due": [],
        }));
        let mut second = list[list.len() - 1].clone();
        second.version = ParamsVersion(second.version.0 + 1);
        second.valid_from = Timestamp::from_secs(birthday);
        for entry in &mut second.issuance.gni.by_country {
            if entry.country == CountryCode(*b"DE") {
                entry.gni_per_person = Amount::from_cents(1_000);
            }
        }
        second.issuance.policy.payout = capita_core::issuance::policy::PayoutPolicy::AgeLadder;
        second.issuance.age_group.kids.yearly_cap = YearlyCap::Lowered(Amount::from_cents(500));
        second.caps.by_country.push(CountryCap {
            country: CountryCode(*b"DE"),
            gni_per_capita: Amount::from_cents(4_800_000),
            pct: Share::from_ppm(10_000).unwrap(),
        });
        second.sponsor_keys.push(AttrKey(3));
        assert_eq!(second.validate(), Ok(()));
        let mut two = list.clone();
        two.push(second);
        // A resident of Germany under the second version: the cap of 10.00.
        state.status = AccountStatus::Active;
        // That birthday was paid above: once more, for the vector.
        state.years.paid = 1 << 1;
        state.issuance.paid_until = Timestamp::from_secs(birthday - 86_400);
        let capped = due(&state, &two, birthday + 5);
        assert_eq!(capped, 1_000);
        accounts.push(json!({
            "name": "resident of a country with a low cap",
            "rules": {
                "versions": two.iter().map(|p| hex(&p.encode())).collect::<Vec<_>>(),
                "view": rules_view(&two),
            },
            "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(0).encode()), "cents": 0 },
            "account": { "bytes": hex(&state.encode()), "view": account_view(&state) },
            "due": [{ "at": birthday + 5, "cents": capped }],
        }));
        // Every year of life pays once (ADR 0120): year 1 came with a week,
        // the next ones follow; and an account before its document, with one
        // step proven, what that brought locked in it.
        let mut third = two[two.len() - 1].clone();
        third.issuance.years.on = true;
        third.valid_from = Timestamp::from_secs(0);
        assert_eq!(third.validate(), Ok(()));
        let three = vec![third];
        let first = u64::from(birthday_day) * 86_400;
        let flowing = YearsOfLife {
            paid: 1 << 1,
            until: Some(3),
            since: Timestamp::from_secs(first),
            ..state.years
        };
        state.years = flowing;
        state.issuance.paid_until = Timestamp::from_secs(first);
        let early = YearsOfLife {
            proven: 0b11,
            until: None,
            locked: Amount::from_cents(100),
            ..flowing
        };
        for number in 1..=2 {
            let day = birthday_day + 7 * number;
            let numbers = pallet_capita::DayRecords::<Runtime>::get(birthday_day).unwrap();
            pallet_capita::DayRecords::<Runtime>::insert(day, numbers);
            days.push(day_record(day));
        }
        for (name, years) in [
            ("the past flows in", flowing),
            ("a selfie, no document yet", early),
        ] {
            state.years = years;
            let moments = [first + 7 * 86_400 - 1, first + 7 * 86_400, first + 30 * 86_400];
            accounts.push(json!({
                "name": name,
                "rules": {
                    "versions": three.iter().map(|p| hex(&p.encode())).collect::<Vec<_>>(),
                    "view": rules_view(&three),
                },
                "balance": { "bytes": hex(&capita_core::types::Balance::from_cents(100).encode()), "cents": 100 },
                "account": { "bytes": hex(&state.encode()), "view": account_view(&state) },
                "due": moments.map(|at| json!({ "at": at, "cents": due(&state, &three, at) })),
            }));
        }
        let count = pallet_capita::ParamsCount::<Runtime>::get();
        rules = json!({
            "count": hex(&raw(&pallet_capita::ParamsCount::<Runtime>::hashed_key())),
            "versions": (0..count)
                .map(|i| hex(&raw(&pallet_capita::ParamsVersions::<Runtime>::hashed_key_for(i))))
                .collect::<Vec<_>>(),
            "view": rules_view(&list),
        });
    });

    let made = serde_json::to_string_pretty(&json!({
        "note": "Written by runtime/src/tests.rs (the_app_reads_the_ledger_as_the_runtime_wrote_it). Do not edit.",
        "rules": rules,
        "days": days,
        "accounts": accounts,
    }))
    .unwrap()
        + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/tests/state-vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    let file = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        file == made,
        "app/tests/state-vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads"
    );
}

// ------------------------------------------------------------------ quota
//
// No fees (rules diary 12); in their place a free number of transactions
// per verified person and day, and a short list for keys without a person
// (rules diary 32, ADR 0029).

/// Every version of the rules in storage, oldest first.
fn rule_versions() -> Vec<capita_core::params::Params> {
    (0..pallet_capita::ParamsCount::<Runtime>::get())
        .filter_map(pallet_capita::ParamsVersions::<Runtime>::get)
        .collect()
}

use crate::configs::{NewKeyPerDay, NewKeysPerBlock, PersonPerDay};
use crate::{Keys, Quota};
use capita_keys::encoding::{account_of, act_challenge};
use capita_keys::types::{DeviceKey, Proof};
use pallet_capita_quota::{NOT_FOR_NEW_KEYS, PERSON_PRIORITY, SERVICE_PRIORITY, USED_UP};
use sp_runtime::transaction_validity::{TransactionSource, TransactionValidity};

const DAY: u64 = 86_400;

/// What the pool says to a transaction. The pool asks on a copy of the
/// state; here the open block goes on afterwards, so nothing of the asking
/// may stay.
fn pool(tx: UncheckedExtrinsic) -> TransactionValidity {
    frame_support::storage::with_transaction(|| {
        let validity =
            Executive::validate_transaction(TransactionSource::External, tx, System::parent_hash());
        frame_support::storage::TransactionOutcome::Rollback(Ok::<_, DispatchError>(validity))
    })
    .expect("the storage layer opens")
}

fn remark() -> RuntimeCall {
    frame_system::Call::remark { remark: vec![1] }.into()
}

fn pay(to: Sr25519Keyring) -> RuntimeCall {
    pallet_capita::Call::transfer {
        to: to.to_account_id(),
        amount: capita_core::types::Amount::from_cents(1),
    }
    .into()
}

#[test]
fn the_numbers_of_the_quota_are_those_of_the_rules() {
    dev().execute_with(|| {
        assert_eq!(
            Quota::limits(),
            capita_core::quota::Limits {
                person_per_day: capita_rules::alpha::SPAM_PERSON_PER_DAY,
                new_key_per_day: capita_rules::alpha::SPAM_NEW_KEY_PER_DAY,
                new_keys_per_block: capita_rules::alpha::SPAM_NEW_KEYS_PER_BLOCK,
            }
        );
    });
}

#[test]
fn a_key_without_a_person_only_opens_an_account_and_presents_its_claim() {
    dev().execute_with(|| {
        start_block(1, 0);
        let dave = Dave.to_account_id();
        // Never seen by the chain: a payment, a remark, a claim of money are
        // let into no pool and no block, and leave no trace.
        let others: [RuntimeCall; 5] = [
            remark(),
            pay(Bob),
            pallet_capita::Call::claim {}.into(),
            pallet_capita::Call::close {}.into(),
            pallet_capita_credential::Call::renew {}.into(),
        ];
        for call in &others {
            assert_eq!(
                pool(signed(Dave, 0, call.clone())),
                Err(not_let_in(NOT_FOR_NEW_KEYS))
            );
            assert_eq!(
                Executive::apply_extrinsic(signed(Dave, 0, call.clone())),
                Err(not_let_in(NOT_FOR_NEW_KEYS))
            );
        }
        assert!(!frame_system::Account::<Runtime>::contains_key(&dave));
        assert_eq!(Quota::left(&dave), Some(NewKeyPerDay::get()));

        // Opening an account is let in. Nobody stands behind it yet: still
        // nothing else.
        assert!(pool(signed(Dave, 0, pallet_capita::Call::open {}.into())).is_ok());
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        for call in &others {
            assert_eq!(
                Executive::apply_extrinsic(signed(Dave, 1, call.clone())),
                Err(not_let_in(NOT_FOR_NEW_KEYS))
            );
        }
        assert_eq!(System::account_nonce(&dave), 1);

        // A few a day, whatever becomes of them (here: opening again, which
        // fails) – then the day is used up.
        for nonce in 1..NewKeyPerDay::get() {
            assert_eq!(
                run(Dave, nonce, pallet_capita::Call::open {}),
                Err(pallet_capita::Error::<Runtime>::AccountExists.into())
            );
        }
        assert_eq!(Quota::left(&dave), Some(0));
        let more = signed(
            Dave,
            NewKeyPerDay::get(),
            pallet_capita::Call::open {}.into(),
        );
        assert_eq!(pool(more.clone()), Err(not_let_in(USED_UP)));
        assert_eq!(Executive::apply_extrinsic(more), Err(not_let_in(USED_UP)));
        end_block();

        // The next day the claim is presented: a person stands behind the
        // key now, and it sends what a person sends.
        start_block(2, DAY);
        assert_eq!(Quota::left(&dave), Some(NewKeyPerDay::get()));
        let nonce = NewKeyPerDay::get();
        assert_ok!(run(Dave, nonce, present(claim(Dave, 2, 9, 30), None)));
        assert_eq!(Quota::left(&dave), Some(PersonPerDay::get() - 1));
        assert!(pool(signed(Dave, nonce + 1, remark())).is_ok());
        assert_ok!(run(Dave, nonce + 1, remark()));
        assert_ok!(run(Dave, nonce + 2, pallet_capita::Call::claim {}));
        assert_eq!(Quota::left(&dave), Some(PersonPerDay::get() - 3));
        end_block();
    });
}

#[test]
fn a_person_sends_so_many_transactions_a_day_and_the_authority_is_not_counted() {
    dev().execute_with(|| {
        charlie_is_verified();
        let charlie = Charlie.to_account_id();
        // Charlie sent two today, before a person stood behind the key;
        // they count on. With five a day, three are left.
        start_block(2, 60);
        PersonPerDay::set(&5);
        assert_eq!(Quota::left(&charlie), Some(3));
        // whoever has more left comes first; a person before any new key
        assert_eq!(
            pool(signed(Charlie, 2, remark())).unwrap().priority,
            PERSON_PRIORITY + 3
        );
        assert_eq!(
            pool(signed(Dave, 0, pallet_capita::Call::open {}.into()))
                .unwrap()
                .priority,
            u64::from(NewKeyPerDay::get())
        );
        assert_ok!(run(Charlie, 2, remark()));
        assert_ok!(run(Charlie, 3, pallet_capita::Call::claim {}));
        // a call that fails counts as well: it filled the block all the same
        assert!(run(Charlie, 4, pay(Dave)).is_err());
        assert_eq!(Quota::left(&charlie), Some(0));
        let more = signed(Charlie, 5, pallet_capita::Call::claim {}.into());
        assert_eq!(pool(more.clone()), Err(not_let_in(USED_UP)));
        assert_eq!(
            Executive::apply_extrinsic(more.clone()),
            Err(not_let_in(USED_UP))
        );
        assert_eq!(System::account_nonce(&charlie), 5);

        // The key of the authority keeps the lists and the rules: not
        // counted, and first in the pool.
        let alice = Alice.to_account_id();
        assert_eq!(Quota::left(&alice), None);
        for nonce in 0..19 {
            assert_ok!(run(Alice, nonce, remark()));
        }
        assert_eq!(
            pool(signed(Alice, 19, remark())).unwrap().priority,
            SERVICE_PRIORITY
        );
        end_block();

        // The next day of UTC (the test clock starts at 08:00) the same
        // transaction runs.
        start_block(3, 16 * 3_600);
        assert_eq!(Quota::left(&charlie), Some(5));
        assert_ok!(Executive::apply_extrinsic(more).unwrap());
        end_block();
    });
}

#[test]
fn a_block_takes_only_so_many_keys_without_a_person() {
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        NewKeysPerBlock::set(&2);
        let open = || -> RuntimeCall { pallet_capita::Call::open {}.into() };
        assert_ok!(run(Dave, 0, open()));
        assert_ok!(run(Ferdie, 0, open()));
        // The block is full for a third one: it is not wrong, it waits –
        // the pool keeps it, the next block takes it.
        let third = signed(Sr25519Keyring::Eve, 0, open());
        assert!(pool(third.clone()).is_ok());
        assert_eq!(
            Executive::apply_extrinsic(third.clone()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::ExhaustsResources
            ))
        );
        assert_eq!(
            System::account_nonce(Sr25519Keyring::Eve.to_account_id()),
            0
        );
        // persons and the authority are not held up
        assert_ok!(run(Charlie, 2, pallet_capita::Call::claim {}));
        sudo(0, frame_system::Call::remark { remark: vec![] });
        end_block();

        start_block(3, 12);
        assert_ok!(Executive::apply_extrinsic(third).unwrap());
        end_block();
    });
}

/// A device key (Ed25519, as a browser holds one) and the account derived
/// from it.
fn device(n: u8) -> (sp_core::ed25519::Pair, DeviceKey, AccountId) {
    let pair = sp_core::ed25519::Pair::from_seed(&[n; 32]);
    let key = DeviceKey::Ed25519(pair.public().0);
    let account = AccountId::from(account_of(&key));
    (pair, key, account)
}

fn device_proof(n: u8, nonce: u32, call: &RuntimeCall) -> Proof {
    let (pair, _, account) = device(n);
    let raw: [u8; 32] = account.into();
    let challenge = act_challenge(
        &Keys::audience(),
        &raw,
        nonce,
        &sp_io::hashing::blake2_256(&call.encode()),
    );
    Proof::Ed25519(pair.sign(&challenge).0)
}

/// `keys.open`: device key `n` opens its account with `call`.
fn device_opens(n: u8, call: RuntimeCall) -> UncheckedExtrinsic {
    let proof = device_proof(n, 0, &call);
    UncheckedExtrinsic::new_bare(
        pallet_capita_keys::Call::open {
            key: device(n).1,
            call: Box::new(call),
            proof,
        }
        .into(),
    )
}

/// `keys.act`: device key `n` acts for its account.
fn device_acts(n: u8, call: RuntimeCall) -> UncheckedExtrinsic {
    let (_, key, account) = device(n);
    let nonce = pallet_capita_keys::Nonce::<Runtime>::get(&account);
    let proof = device_proof(n, nonce, &call);
    UncheckedExtrinsic::new_bare(
        pallet_capita_keys::Call::act {
            account,
            key,
            call: Box::new(call),
            nonce,
            proof,
        }
        .into(),
    )
}

#[test]
fn the_quota_stands_at_the_actions_of_device_keys_too() {
    dev().execute_with(|| {
        start_block(1, 0);
        let (_, _, account) = device(7);
        let id = Capita::id(account.clone());
        // A device key nobody stands behind opens its account with
        // `capita.open` – with nothing else.
        for call in [remark(), pay(Bob)] {
            let tx = device_opens(7, call);
            assert_eq!(pool(tx.clone()), Err(not_let_in(NOT_FOR_NEW_KEYS)));
            assert_eq!(
                Executive::apply_extrinsic(tx),
                Err(not_let_in(NOT_FOR_NEW_KEYS))
            );
        }
        assert!(pallet_capita_keys::Keys::<Runtime>::get(&account).is_empty());
        let open = device_opens(7, pallet_capita::Call::open {}.into());
        assert!(pool(open.clone()).is_ok());
        assert_ok!(Executive::apply_extrinsic(open).unwrap());
        assert!(pallet_capita::Accounts::<Runtime>::contains_key(id));
        assert_eq!(Quota::left(&account), Some(NewKeyPerDay::get() - 1));
        assert_eq!(Quota::new_keys_in_block(), 1);

        // Open, not verified: no payment, no second device.
        let (_, laptop, _) = device(8);
        let link: RuntimeCall = pallet_capita_keys::Call::add_key {
            key: laptop,
            possession: Proof::Ed25519([0; 64]),
        }
        .into();
        for call in [pay(Bob), link] {
            let tx = device_acts(7, call);
            assert_eq!(pool(tx.clone()), Err(not_let_in(NOT_FOR_NEW_KEYS)));
            assert_eq!(
                Executive::apply_extrinsic(tx),
                Err(not_let_in(NOT_FOR_NEW_KEYS))
            );
        }
        assert_eq!(pallet_capita_keys::Nonce::<Runtime>::get(&account), 1);

        // The claim is presented through the same door …
        let now = Credential::now();
        let claim = Claim {
            issuer: IssuerId(0),
            serial: Serial([7; 16]),
            subject: id,
            subject_ref: SubjectRef([7; 32]),
            replaces: None,
            level: VerificationLevel(2),
            residence: None,
            born: None,
            attributes: vec![],
            issued_at: now,
            expires_at: Some(Timestamp::from_secs(now.secs() + 30 * DAY)),
        };
        let tx = device_acts(7, present(claim, None).into());
        assert!(pool(tx.clone()).is_ok());
        assert_ok!(Executive::apply_extrinsic(tx).unwrap());
        assert!(Capita::has_person(&id));

        // … and a person acts as a person: counted per day, ahead of the
        // keys without one.
        PersonPerDay::set(&4);
        assert_eq!(Quota::left(&account), Some(2));
        let tx = device_acts(7, remark());
        assert_eq!(pool(tx.clone()).unwrap().priority, PERSON_PRIORITY + 2);
        assert_ok!(Executive::apply_extrinsic(tx).unwrap());
        assert_ok!(Executive::apply_extrinsic(device_acts(7, pay(Bob))).unwrap());
        assert_eq!(Quota::left(&account), Some(0));
        let more = device_acts(7, remark());
        assert_eq!(pool(more.clone()), Err(not_let_in(USED_UP)));
        assert_eq!(Executive::apply_extrinsic(more), Err(not_let_in(USED_UP)));
        assert_eq!(pallet_capita_keys::Nonce::<Runtime>::get(&account), 4);
        end_block();
    });
}

#[test]
fn a_block_takes_only_so_many_device_keys_without_a_person() {
    dev().execute_with(|| {
        start_block(1, 0);
        NewKeysPerBlock::set(&2);
        let open = || -> RuntimeCall { pallet_capita::Call::open {}.into() };
        assert_ok!(Executive::apply_extrinsic(device_opens(1, open())).unwrap());
        assert_ok!(Executive::apply_extrinsic(device_opens(2, open())).unwrap());
        let third = device_opens(3, open());
        assert!(pool(third.clone()).is_ok());
        assert_eq!(
            Executive::apply_extrinsic(third.clone()),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::ExhaustsResources
            ))
        );
        assert!(pallet_capita_keys::Keys::<Runtime>::get(device(3).2).is_empty());
        end_block();

        start_block(2, 6);
        assert_ok!(Executive::apply_extrinsic(third).unwrap());
        end_block();
    });
}

// ---------------------------------------------------------------- writers

use crate::{SessionKeys, HOURS};
use pallet_capita_writers::{heartbeat_payload, Heartbeat};
use sp_consensus_aura::sr25519::AuthorityId as AuraId;
use sp_consensus_grandpa::AuthorityId as GrandpaId;
use sp_core::proof_of_possession::ProofOfPossessionGenerator as _;
use sp_keyring::Sr25519Keyring::{Eve, Ferdie};

/// The node of `who`: its two session keys, made from the name.
fn node_of(who: Sr25519Keyring) -> (sp_core::sr25519::Pair, sp_core::ed25519::Pair) {
    let seed = format!("//node-of-{who:?}");
    (
        sp_core::sr25519::Pair::from_string(&seed, None).unwrap(),
        sp_core::ed25519::Pair::from_string(&seed, None).unwrap(),
    )
}

/// What `who` sends to register their node: the keys and each key's proof
/// that it signed `who`'s account, as `author_rotateKeysWithOwner` answers.
fn join_call(who: Sr25519Keyring) -> pallet_capita_writers::Call<Runtime> {
    let (mut aura, mut grandpa) = node_of(who);
    let owner = who.to_account_id().encode();
    let keys = SessionKeys {
        aura: AuraId::from(aura.public()),
        grandpa: GrandpaId::from(grandpa.public()),
    };
    let proof = (
        aura.generate_proof_of_possession(&owner),
        grandpa.generate_proof_of_possession(&owner),
    )
        .encode();
    pallet_capita_writers::Call::join { keys, proof }
}

/// The heartbeat the node of `who` (person `person`) sends in the shift now.
fn heartbeat_of(who: Sr25519Keyring, person: u32) -> UncheckedExtrinsic {
    let shift = pallet_capita_writers::CurrentShift::<Runtime>::get();
    let secret = |of: u32| sp_io::hashing::blake2_256(&(person, of).encode());
    let heartbeat = Heartbeat {
        person,
        shift,
        opens: crate::Writers::seal_due(&person, shift).map(|(sealed, _)| secret(sealed)),
        seals: pallet_capita_writers::seal_of(&person, shift, &secret(shift)),
    };
    let signature = node_of(who).0.sign(&heartbeat_payload(&heartbeat));
    UncheckedExtrinsic::new_bare(RuntimeCall::Writers(
        pallet_capita_writers::Call::heartbeat {
            heartbeat,
            signature: signature.into(),
        },
    ))
}

const FOUR: [Sr25519Keyring; 4] = [Charlie, Dave, Eve, Ferdie];

/// Block 1: Bob is the verification service; blocks 2 to 5: Charlie, Dave,
/// Eve and Ferdie open accounts and verify, one per block (a block takes
/// few transactions of keys without a person) – identities 2 to 5. Each
/// has sent two transactions.
fn four_are_verified() {
    start_block(1, 6);
    assert_ok!(run(Bob, 0, pallet_capita::Call::open {}));
    end_block();
    for (serial, who) in (1u8..).zip(FOUR) {
        let number = BlockNumber::from(serial) + 1;
        start_block(number, u64::from(number) * 6);
        assert_ok!(run(who, 0, pallet_capita::Call::open {}));
        let name = format!("{who:?}");
        assert_ok!(run(
            who,
            1,
            present(claim(who, 2, serial, 730), Some(&name))
        ));
        end_block();
    }
    for (index, who) in (2u32..).zip(FOUR) {
        assert_eq!(
            Identity::identity_index_of(who.to_account_id()),
            Some(index)
        );
    }
}

fn writers_now() -> Vec<AccountId> {
    let mut writers = pallet_session::Validators::<Runtime>::get();
    writers.sort();
    writers
}

/// Opens and closes block `number` of a chain with a block every 6 seconds.
fn block(number: BlockNumber) {
    skip_to(number);
    start_block(number, u64::from(number) * 6);
    end_block();
}

#[test]
fn verified_persons_write_in_shifts_beside_the_anchor_and_drop_out_when_absent() {
    dev().execute_with(|| {
        // the anchor of the development chain writes alone
        assert_eq!(writers_now(), vec![Alice.to_account_id()]);
        assert_eq!(pallet_aura::Authorities::<Runtime>::get().len(), 1);
        four_are_verified();

        // block 6, shift 0: the four register their nodes, which beat
        start_block(6, 36);
        // not a person: refused
        assert_noop!(
            RuntimeCall::from(join_call(Bob)).dispatch(RuntimeOrigin::signed(Bob.to_account_id())),
            pallet_capita_writers::Error::<Runtime>::NotAPerson
        );
        // keys whose proof names another account: refused
        let proof_for_dave = join_call(Dave);
        assert_noop!(
            RuntimeCall::from(proof_for_dave.clone())
                .dispatch(RuntimeOrigin::signed(Charlie.to_account_id())),
            pallet_session::Error::<Runtime>::InvalidProof
        );
        // the session pallet's own calls are closed
        let pallet_capita_writers::Call::join { keys, proof } = proof_for_dave else {
            unreachable!()
        };
        assert_noop!(
            RuntimeCall::Session(pallet_session::Call::set_keys { keys, proof })
                .dispatch(RuntimeOrigin::signed(Dave.to_account_id())),
            frame_system::Error::<Runtime>::CallFiltered
        );
        for who in FOUR {
            assert_ok!(run(who, 2, join_call(who)));
        }
        // only signed by the person's own node key
        assert_eq!(
            Executive::apply_extrinsic(heartbeat_of(Charlie, 3)),
            Err(TransactionValidityError::Invalid(
                InvalidTransaction::BadProof
            ))
        );
        for (index, who) in (2u32..).zip(FOUR) {
            assert_ok!(Executive::apply_extrinsic(heartbeat_of(who, index)).unwrap());
        }
        // once per shift
        assert_eq!(
            Executive::apply_extrinsic(heartbeat_of(Charlie, 2)),
            Err(TransactionValidityError::Invalid(InvalidTransaction::Stale))
        );
        end_block();
        assert_eq!(pallet_capita_writers::Candidates::<Runtime>::count(), 4);

        // shift 1 starts: the writers of shift 2 are chosen from the
        // heartbeats of shift 0 – the anchor and the four
        block(HOURS);
        assert_eq!(writers_now(), vec![Alice.to_account_id()]);
        let mut expected: Vec<AccountId> = FOUR.iter().map(|w| w.to_account_id()).collect();
        expected.push(Alice.to_account_id());
        expected.sort();
        assert_eq!(
            pallet_capita_writers::Planned::<Runtime>::get().into_inner(),
            expected
        );

        // shift 2: they write; Aura and GRANDPA have the new list
        block(2 * HOURS);
        assert_eq!(writers_now(), expected);
        assert_eq!(pallet_aura::Authorities::<Runtime>::get().len(), 5);
        // one change of the GRANDPA list: the anchor alone → the five
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 1);

        // nobody beat in shifts 1 and 2: at shift 3 the anchor is planned
        // alone, and writes alone from shift 4
        block(3 * HOURS);
        block(4 * HOURS);
        assert_eq!(writers_now(), vec![Alice.to_account_id()]);
        assert_eq!(pallet_aura::Authorities::<Runtime>::get().len(), 1);
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 2);
        // still candidates, back with their next heartbeat
        assert_eq!(pallet_capita_writers::Candidates::<Runtime>::count(), 4);
    });
}

#[test]
fn a_candidate_whose_claim_is_taken_back_is_taken_off_at_the_next_shift() {
    dev().execute_with(|| {
        four_are_verified();
        start_block(6, 36);
        assert_ok!(run(Charlie, 2, join_call(Charlie)));
        assert_ok!(run(Dave, 2, join_call(Dave)));
        // the identity service takes the claim of Charlie (serial 1) back
        let revocation = Revocation {
            issuer: IssuerId(0),
            serial: Serial([1; 16]),
        };
        let bytes = revocation_bytes(&Credential::audience(), &revocation);
        let signature = capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0);
        assert_ok!(run(
            Dave,
            3,
            pallet_capita_credential::Call::revoke {
                revocation,
                signature
            }
        ));
        assert!(!Membership::is_member(&2));
        end_block();
        // at the next shift change Charlie is no candidate, the keys are gone
        block(HOURS);
        assert_eq!(pallet_capita_writers::Candidates::<Runtime>::get(2), None);
        assert!(pallet_capita_writers::Candidates::<Runtime>::get(3).is_some());
        assert!(!pallet_session::NextKeys::<Runtime>::contains_key(
            Charlie.to_account_id()
        ));
        // and cannot register again
        start_block(HOURS + 1, u64::from(HOURS + 1) * 6);
        assert_eq!(
            run(Charlie, 3, join_call(Charlie)),
            Err(pallet_capita_writers::Error::<Runtime>::NotAPerson.into())
        );
        end_block();
    });
}

// ------------------------------------------- node network stage 3 (ADR 0049)

/// The four verified register their nodes and beat in shift 0; from shift
/// 2 on they write beside Alice. Block `2 * HOURS` is the last closed.
fn four_write_from_shift_two() {
    four_are_verified();
    start_block(6, 36);
    for who in FOUR {
        assert_ok!(run(who, 2, join_call(who)));
    }
    for (index, who) in (2u32..).zip(FOUR) {
        assert_ok!(Executive::apply_extrinsic(heartbeat_of(who, index)).unwrap());
    }
    end_block();
    block(HOURS);
    block(2 * HOURS);
    assert_eq!(writers_now().len(), 5);
}

/// The slot of block `number` of a chain with a block every 6 seconds.
fn slot_of(number: BlockNumber) -> Slot {
    Slot::from((T0 + u64::from(number) * 6) * 1_000 / SLOT_DURATION)
}

/// A header of block `number` for `slot`, with `state` as its state root,
/// sealed by the Aura key `key` as a node seals it.
fn sealed_header(
    number: BlockNumber,
    slot: Slot,
    state: u8,
    key: &sp_core::sr25519::Pair,
) -> Header {
    let mut header = Header::new(
        number,
        Default::default(),
        sp_core::H256::repeat_byte(state),
        Default::default(),
        Digest {
            logs: vec![DigestItem::PreRuntime(AURA_ENGINE_ID, slot.encode())],
        },
    );
    let signature = key.sign(header.hash().as_ref());
    header
        .digest_mut()
        .push(DigestItem::Seal(AURA_ENGINE_ID, signature.encode()));
    header
}

fn block_report(
    proof: pallet_capita_writers::BlockEquivocationProof<Header, AuraId>,
    key_owner_proof: sp_session::MembershipProof,
) -> UncheckedExtrinsic {
    UncheckedExtrinsic::new_bare(RuntimeCall::Writers(
        pallet_capita_writers::Call::report_block_equivocation {
            proof: Box::new(proof),
            key_owner_proof,
        },
    ))
}

#[test]
fn a_writer_that_wrote_two_blocks_for_one_slot_is_barred() {
    use frame_support::traits::KeyOwnerProofSystem as _;
    dev().execute_with(|| {
        four_write_from_shift_two();
        let number = 2 * HOURS + 3;
        skip_to(number);
        start_block(number, u64::from(number) * 6);
        let (aura, _) = node_of(Charlie);
        let key = AuraId::from(aura.public());
        let key_owner_proof =
            crate::Historical::prove((<AuraId as sp_runtime::RuntimeAppPublic>::ID, key.clone()))
                .expect("Charlie writes in shift 2");
        let proof_for = |slot: Slot| pallet_capita_writers::BlockEquivocationProof {
            offender: key.clone(),
            slot,
            first_header: sealed_header(number - 1, slot, 1, &aura),
            second_header: sealed_header(number - 1, slot, 2, &aura),
        };
        let bad = TransactionValidityError::Invalid(InvalidTransaction::BadProof);
        // a slot of shift 1, where Charlie did not write: refused
        assert_eq!(
            Executive::apply_extrinsic(block_report(
                proof_for(slot_of(HOURS + 5)),
                key_owner_proof.clone()
            )),
            Err(bad)
        );
        // the same block twice proves nothing
        let mut same = proof_for(slot_of(number - 1));
        same.second_header = same.first_header.clone();
        assert_eq!(
            Executive::apply_extrinsic(block_report(same, key_owner_proof.clone())),
            Err(bad)
        );
        // never taken from the network
        assert_eq!(
            pool(block_report(
                proof_for(slot_of(number - 1)),
                key_owner_proof.clone()
            )),
            Err(TransactionValidityError::Invalid(InvalidTransaction::Call))
        );
        // two blocks of Charlie for one slot of shift 2
        let proof = proof_for(slot_of(number - 1));
        assert_ok!(Executive::apply_extrinsic(block_report(
            proof.clone(),
            key_owner_proof.clone()
        ))
        .unwrap());
        // barred, node taken off, keys gone
        assert!(pallet_capita_writers::Blacklist::<Runtime>::contains_key(2));
        assert_eq!(pallet_capita_writers::Candidates::<Runtime>::get(2), None);
        assert!(!pallet_session::NextKeys::<Runtime>::contains_key(
            Charlie.to_account_id()
        ));
        System::assert_has_event(
            pallet_capita_writers::Event::<Runtime>::Equivocated {
                writer: Charlie.to_account_id(),
                person: Some(2),
            }
            .into(),
        );
        // counted once: the keys belong to nobody any more
        assert_eq!(
            Executive::apply_extrinsic(block_report(proof, key_owner_proof)),
            Err(bad)
        );
        end_block();
        // Charlie cannot register again until the authority lifts the bar
        start_block(number + 1, u64::from(number + 1) * 6);
        assert_eq!(
            run(Charlie, 3, join_call(Charlie)),
            Err(pallet_capita_writers::Error::<Runtime>::Blacklisted.into())
        );
        end_block();
    });
}

#[test]
fn a_writer_that_voted_twice_in_one_round_is_barred() {
    use frame_support::traits::KeyOwnerProofSystem as _;
    dev().execute_with(|| {
        four_write_from_shift_two();
        let number = 2 * HOURS + 1;
        start_block(number, u64::from(number) * 6);
        let (_, grandpa) = node_of(Dave);
        let key = GrandpaId::from(grandpa.public());
        let set_id = pallet_grandpa::CurrentSetId::<Runtime>::get();
        let round = 7;
        let vote = |byte: u8| {
            let prevote = finality_grandpa::Prevote {
                target_hash: sp_core::H256::repeat_byte(byte),
                target_number: number - 1,
            };
            let payload = sp_consensus_grandpa::localized_payload(
                round,
                set_id,
                &finality_grandpa::Message::Prevote(prevote.clone()),
            );
            (
                prevote,
                sp_consensus_grandpa::AuthoritySignature::from(grandpa.sign(&payload)),
            )
        };
        let proof = sp_consensus_grandpa::EquivocationProof::new(
            set_id,
            sp_consensus_grandpa::Equivocation::Prevote(finality_grandpa::Equivocation {
                round_number: round,
                identity: key.clone(),
                first: vote(1),
                second: vote(2),
            }),
        );
        let key_owner_proof = crate::Historical::prove((sp_consensus_grandpa::KEY_TYPE, key))
            .expect("Dave votes in shift 2");
        let report = UncheckedExtrinsic::new_bare(RuntimeCall::Grandpa(
            pallet_grandpa::Call::report_equivocation_unsigned {
                equivocation_proof: Box::new(proof),
                key_owner_proof,
            },
        ));
        assert_ok!(Executive::apply_extrinsic(report).unwrap());
        assert!(pallet_capita_writers::Blacklist::<Runtime>::contains_key(3));
        assert_eq!(pallet_capita_writers::Candidates::<Runtime>::get(3), None);
        assert!(!pallet_session::NextKeys::<Runtime>::contains_key(
            Dave.to_account_id()
        ));
        end_block();
    });
}

/// The finality report the writer of a block puts in: the last final block
/// its node saw.
fn finality_seen(finalized: BlockNumber) -> UncheckedExtrinsic {
    UncheckedExtrinsic::new_bare(RuntimeCall::Writers(
        pallet_capita_writers::Call::note_finality { finalized },
    ))
}

#[test]
fn a_shift_whose_finality_stood_still_is_forced_through_without_root() {
    use crate::MINUTES;
    dev().execute_with(|| {
        // shift 1 (from block HOURS, no change of writers): Alice's node
        // saw block 2 as the last final one
        block(HOURS);
        let number = 2 * HOURS - 1;
        skip_to(number);
        start_block(number, u64::from(number) * 6);
        assert_ok!(Executive::apply_extrinsic(finality_seen(2)).unwrap());
        // one report per block
        assert!(Executive::apply_extrinsic(finality_seen(2)).is_err());
        end_block();
        assert_eq!(
            pallet_capita_writers::FinalityReports::<Runtime>::get().into_inner(),
            vec![(Alice.to_account_id(), number, 2)]
        );
        // shift 2 starts: GRANDPA forces the change, voting on from block 2
        block(2 * HOURS);
        let change = pallet_grandpa::PendingChange::<Runtime>::get().expect("a change");
        assert_eq!(change.forced, Some(2));
        assert_eq!(change.delay, MINUTES);
        // nothing to take back: shift 1 began without a change
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 1);
        assert!(pallet_grandpa::Stalled::<Runtime>::get().is_none());
        System::assert_has_event(
            pallet_capita_writers::Event::<Runtime>::StallNoted {
                from: 2,
                writers: 1,
            }
            .into(),
        );
        // the forced change takes effect MINUTES blocks later
        block(2 * HOURS + MINUTES);
        assert!(pallet_grandpa::PendingChange::<Runtime>::get().is_none());

        // shift 2: finality follows the blocks – nothing forced at shift 3
        let number = 3 * HOURS - 1;
        skip_to(number);
        start_block(number, u64::from(number) * 6);
        assert_ok!(Executive::apply_extrinsic(finality_seen(number - 2)).unwrap());
        end_block();
        block(3 * HOURS);
        assert!(pallet_grandpa::PendingChange::<Runtime>::get().is_none());
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 1);
    });
}

#[test]
fn a_change_of_writers_that_never_became_final_is_not_counted_twice() {
    dev().execute_with(|| {
        // shift 2 begins with a change: Alice → the five (set 1)
        four_write_from_shift_two();
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 1);
        // nothing became final since block 2: the change of block 2 * HOURS
        // waits for ever
        let number = 3 * HOURS - 1;
        skip_to(number);
        start_block(number, u64::from(number) * 6);
        assert_ok!(Executive::apply_extrinsic(finality_seen(2)).unwrap());
        end_block();
        block(3 * HOURS);
        let change = pallet_grandpa::PendingChange::<Runtime>::get().expect("a change");
        assert_eq!(change.forced, Some(2));
        // the nodes drop the pending change and count one on from set 0:
        // the forced change is set 1 for them and for the runtime
        assert_eq!(pallet_grandpa::CurrentSetId::<Runtime>::get(), 1);
        assert_eq!(
            pallet_grandpa::SetIdSession::<Runtime>::get(1),
            Some(pallet_session::CurrentIndex::<Runtime>::get())
        );
    });
}

// ---------------------------------------------------------------- children

/// A child from the parent's check to its own (ADR 0052): the parent opens
/// the account and leads it with what is for children; from fourteen on the
/// child's own check takes the account along at once.
#[test]
fn a_parent_leads_the_account_of_a_child_until_its_own_check() {
    let document = capita_rules::alpha::DOCUMENT_LEVEL;
    let family: [u8; 32] = Charlie.to_account_id().into();
    let kid = AccountId::from(pallet_capita_family::child_account(&family, &[1; 16]));
    let signed_claim = |claim: Claim| {
        let bytes = claim_bytes(&Credential::audience(), &claim);
        let signature = capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0);
        (claim, signature)
    };
    let for_kid = |level, serial, born| Claim {
        subject: Capita::id(kid.clone()),
        subject_ref: SubjectRef([77; 32]),
        born: Some(born),
        ..claim(Charlie, level, serial, 300)
    };
    let act = |call: RuntimeCall| pallet_capita_family::Call::act_for {
        child: kid.clone(),
        call: Box::new(call),
    };
    dev().execute_with(|| {
        start_block(1, 0);
        others_stand_for(&Bob.to_account_id());
        for (who, level) in [(Bob, 1), (Charlie, document)] {
            assert_ok!(run(who, 0, pallet_capita::Call::open {}));
            assert_ok!(run(who, 1, present(claim(who, level, level, 730), None)));
        }
        let today = Date::of(Capita::now()).unwrap();
        // Thirteen now, fourteen tomorrow.
        let tomorrow = Date::of(Timestamp::from_secs(T0 + 86_406)).unwrap();
        let born = Date::new(today.year() - 14, tomorrow.month(), tomorrow.day()).unwrap();
        let (offer, signature) = signed_claim(for_kid(1, 9, born));
        let add = pallet_capita_family::Call::add_child {
            mark: [1; 16],
            claim: offer,
            signature,
            moving: false,
        };
        // Bob is not verified by a document of his own.
        assert_eq!(
            run(Bob, 2, add.clone()),
            Err(pallet_capita_family::Error::<Runtime>::ParentNotVerified.into())
        );
        assert_ok!(run(Charlie, 2, add));
        let id = Capita::id(kid.clone());
        // A parent's account does not close under the child.
        assert!(
            <crate::family::Dependants as pallet_capita::Dependants>::any(&Capita::id(
                Charlie.to_account_id()
            ))
        );
        assert!(Capita::has_person(&id));
        assert_eq!(Capita::level_of(&id).0, 1);

        // What is for children …
        assert_ok!(run(Charlie, 3, act(pallet_capita::Call::claim {}.into())));
        // … and what is not: a vote, a loan, closing the account, a move
        // of the account to a key of somebody's choice.
        let own = AccountId::from([5; 32]);
        let (taken, signature) = signed_claim(for_kid(1, 10, born));
        let refused: [RuntimeCall; 4] = [
            pallet_capita_ballot::Call::register {
                commitment: capita_ballot::wire::Field32([1; 32]),
            }
            .into(),
            pallet_capita::Call::set_tier {
                tier: capita_core::types::TierId(0),
            }
            .into(),
            pallet_capita_credential::Call::request_move {
                claim: taken,
                signature,
                name: None,
            }
            .into(),
            pallet_capita_family::Call::act_for {
                child: kid.clone(),
                call: Box::new(pallet_capita::Call::claim {}.into()),
            }
            .into(),
        ];
        for (nonce, call) in (4..).zip(refused) {
            assert_eq!(
                run(Charlie, nonce, act(call)),
                Err(pallet_capita_family::Error::<Runtime>::NotForChildren.into())
            );
        }
        end_block();

        // The child's own check, on its own phone: the account is its own in
        // the same block, and the parent leads it no longer.
        start_block(2, 86_406);
        assert_ok!(Capita::open(RuntimeOrigin::signed(own.clone())));
        let (offer, signature) = signed_claim(Claim {
            subject: Capita::id(own.clone()),
            ..for_kid(document, 11, born)
        });
        assert_ok!(Credential::request_move(
            RuntimeOrigin::signed(own.clone()),
            offer,
            signature,
            None
        ));
        assert_eq!(Capita::level_of(&Capita::id(own.clone())).0, document);
        assert!(!Capita::has_person(&id));
        assert_eq!(
            run(Charlie, 8, act(pallet_capita::Call::claim {}.into())),
            Err(pallet_capita_family::Error::<Runtime>::NotYourChild.into())
        );
        end_block();
    });
}

// ------------------------------------------------------------------ ballot

/// A secret poll on the test chain, from the census to the count (ADR
/// 0035): Charlie, verified, joins the census with a transaction of his own;
/// Dave, not verified, cannot. Five trustees make the key (one complaint,
/// answered in public); a ballot made
/// with the app's proving key travels as a transaction without signer; the
/// block author re-encrypts it; three trustees count. What the app reads and
/// writes is written to `app/features/voting/vectors.json`
/// (`CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime a_secret_poll`);
/// without the variable the test fails if the file is not what the runtime
/// writes now.
#[test]
fn a_secret_poll_on_the_test_chain() {
    use capita_ballot::ballot::make::{ballot, Vote, Voter};
    use capita_ballot::census::{commitment, path_and_root, poseidon, secret_from};
    use capita_ballot::snark::prove::proving_key;
    use capita_ballot::trustee::side;
    use capita_ballot::wire::{Field32, Point};
    use curve25519_dalek::scalar::Scalar;
    use frame_support::inherent::ProvideInherent;
    use rand_chacha::rand_core::SeedableRng;

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .fold(String::from("0x"), |s, b| s + &format!("{b:02x}"))
    }
    let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(35);
    dev().execute_with(|| {
        charlie_is_verified();
        start_block(2, 6);
        others_stand_for(&Charlie.to_account_id());
        assert_ok!(run(Charlie, 2, present(claim(Charlie, 1, 3, 730), None)));
        assert!(!pallet_capita_ballot::VerifyingKey::<Runtime>::get().is_empty());
        let secret = secret_from(&[7; 64]);
        let mine = Field32::of(&commitment(&poseidon(), &secret));
        let register = RuntimeCall::Ballot(pallet_capita_ballot::Call::register { commitment: mine });
        // verified, but not by a document of their own: no vote (ADR 0052)
        assert_eq!(
            register.clone().dispatch(RuntimeOrigin::signed(Charlie.to_account_id())).map_err(|e| e.error),
            Err(pallet_capita_ballot::Error::<Runtime>::NotAPerson.into())
        );
        let level = capita_rules::alpha::DOCUMENT_LEVEL;
        // others stood for him: the document has to prove the date of birth
        assert_eq!(
            run(Charlie, 3, present(claim(Charlie, level, 4, 730), None)),
            Err(pallet_capita_credential::Error::<Runtime>::NotVouched.into())
        );
        let proven = Claim {
            born: Some(Date::new(1990, 5, 17).unwrap()),
            ..claim(Charlie, level, 2, 730)
        };
        assert_ok!(run(Charlie, 4, present(proven, None)));
        assert_ok!(run(Charlie, 5, register.clone()));
        // Dave stands for no person: the quota does not even let it in
        assert_eq!(
            Executive::apply_extrinsic(signed(Dave, 0, register.clone())),
            Err(not_let_in(pallet_capita_quota::NOT_FOR_NEW_KEYS))
        );
        // and were it let in, the pallet would refuse it
        assert_eq!(
            register.clone().dispatch(RuntimeOrigin::signed(Dave.to_account_id())).map_err(|e| e.error),
            Err(pallet_capita_ballot::Error::<Runtime>::NotAPerson.into())
        );

        // five trustees make the election key (their own calls, put to
        // the pallet directly: trustees' accounts are a later question)
        let trustees: Vec<AccountId> = (1..=5u8).map(|j| AccountId::from([100 + j; 32])).collect();
        sudo(0, pallet_capita_ballot::Call::open_council { trustees: trustees.clone() });
        let as_trustee = |j: u16, call: pallet_capita_ballot::Call<Runtime>| {
            RuntimeCall::Ballot(call)
                .dispatch(RuntimeOrigin::signed(trustees[usize::from(j - 1)].clone()))
                .map(|_| ())
                .map_err(|e| e.error)
        };
        let ctx = crate::Ballot::council_context(0);
        let boxes: Vec<_> = (1..=5u16).map(|j| side::box_key(&ctx, j, &mut rng)).collect();
        for (j, (_, key, proof)) in (1..=5u16).zip(&boxes) {
            assert_ok!(as_trustee(j, pallet_capita_ballot::Call::join { council: 0, box_key: *key, proof: *proof }));
        }
        let join_call = RuntimeCall::Ballot(pallet_capita_ballot::Call::join { council: 0, box_key: boxes[0].1, proof: boxes[0].2 });
        let keys: Vec<Option<Point>> = boxes.iter().map(|b| Some(b.1)).collect();
        let dealt: Vec<_> = (1..=5u16).map(|i| side::deal_keeping(&ctx, i, 3, &keys, &mut rng).unwrap()).collect();
        let deals: Vec<_> = dealt.iter().map(|(d, _)| d.clone()).collect();
        for (i, d) in (1..=5u16).zip(&deals) {
            assert_ok!(as_trustee(i, pallet_capita_ballot::Call::deal { council: 0, deal: d.clone() }));
        }
        let shares: Vec<Scalar> = (1..=5u16)
            .map(|j| {
                (1..=5u16)
                    .map(|i| {
                        let d = &deals[usize::from(i - 1)];
                        side::open(&ctx, i, j, &boxes[usize::from(j - 1)].0, &d.boxes[usize::from(j - 1)], &d.commitments).unwrap()
                    })
                    .sum()
            })
            .collect();
        // trustee 2 complains against dealer 4 (wrongly: its share is good);
        // dealer 4 answers with the share in public, the chain checks it
        let check = pallet_capita_ballot::Call::check { council: 0, complaints: vec![4] };
        let check_call = RuntimeCall::Ballot(check.clone());
        assert_ok!(as_trustee(2, check));
        for j in [1u16, 3, 4, 5] {
            assert_ok!(as_trustee(j, pallet_capita_ballot::Call::check { council: 0, complaints: vec![] }));
        }
        let council = pallet_capita_ballot::Councils::<Runtime>::get(0).unwrap();
        assert_eq!(council.state, pallet_capita_ballot::CouncilState::Answering);
        let answers = side::answers(&dealt[3].1, &[2]).unwrap();
        let answer = pallet_capita_ballot::Call::answer { council: 0, shares: answers.clone() };
        let answer_call = RuntimeCall::Ballot(answer.clone());
        assert_ok!(as_trustee(4, answer));
        let council = pallet_capita_ballot::Councils::<Runtime>::get(0).unwrap();
        assert_eq!(council.state, pallet_capita_ballot::CouncilState::Ready);
        assert!(council.out.iter().all(Option::is_none));
        let close_call = RuntimeCall::Ballot(pallet_capita_ballot::Call::close_step { council: 0 });
        sudo(
            1,
            pallet_capita_ballot::Call::create_poll {
                council: 0,
                question: b"Should the market open on Sundays?".to_vec(),
                options: vec![b"Yes".to_vec(), b"No".to_vec()],
                min: 1,
                max: 1,
                duration: capita_rules::alpha::VOTING_MIN_DURATION.secs(),
                proposal: b"Open the market on Sundays too: members asked for it.".to_vec(),
                basis: b"https://systr.app/research/sundays".to_vec(),
            },
        );
        end_block();

        // the phone: the leaves of the poll's census, its own path, a ballot
        start_block(3, 12);
        let poll = pallet_capita_ballot::Polls::<Runtime>::get(0).unwrap();
        let leaves: Vec<_> = crate::Ballot::census_of(&poll).iter().map(|l| l.decode().unwrap()).collect();
        assert_eq!(leaves.len(), 1);
        let (path, root) = path_and_root(&poseidon(), capita_rules::alpha::VOTING_CENSUS_DEPTH, &leaves, 0).unwrap();
        assert_eq!(Field32::of(&root), poll.root);
        let pk_bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../app/features/voting/keys/census-20.pk")).unwrap();
        let pk = proving_key(&pk_bytes).unwrap();
        let voter = Voter { secret, path, depth: 20, proving_key: &pk };
        let context = crate::Ballot::context(&poll);
        let b = ballot(&context, &voter, Vote::Choose(&[true, false]), 1, None, &mut rng).unwrap();
        let cast = RuntimeCall::Ballot(pallet_capita_ballot::Call::cast { poll: 0, ballot: b.clone() });
        let bare = UncheckedExtrinsic::new_bare(cast.clone());
        assert_ok!(Executive::apply_extrinsic(bare.clone()).unwrap());
        // the same ballot twice: refused before it runs
        assert!(Executive::apply_extrinsic(bare).is_err());
        end_block();

        // the block author re-encrypts the fresh ballot
        start_block(4, 18);
        let before = pallet_capita_ballot::Ballots::<Runtime>::get(0, b.nullifier).unwrap();
        let mut data = sp_inherents::InherentData::new();
        data.put_data(pallet_capita_ballot::INHERENT_IDENTIFIER, &[9u8; 32]).unwrap();
        let inherent = crate::Ballot::create_inherent(&data).expect("a fresh ballot to re-encrypt");
        assert_ok!(Executive::apply_extrinsic(UncheckedExtrinsic::new_bare(RuntimeCall::Ballot(inherent))).unwrap());
        let after = pallet_capita_ballot::Ballots::<Runtime>::get(0, b.nullifier).unwrap();
        assert_ne!(before.choices, after.choices);
        end_block();

        // closed: three trustees count
        let closes = poll.closes - T0;
        start_block(5, closes + 6);
        let tally = pallet_capita_ballot::Tally::<Runtime>::get(0).into_inner();
        let digest = capita_ballot::trustee::tally_digest(&tally);
        for j in [1u16, 3] {
            let partials = side::partials(&poll.scope.0, j, &shares[usize::from(j - 1)], &tally, &mut rng).unwrap();
            assert_ok!(as_trustee(j, pallet_capita_ballot::Call::decrypt { poll: 0, tally: digest, partials, counts: None }));
        }
        let partials = side::partials(&poll.scope.0, 5, &shares[4], &tally, &mut rng).unwrap();
        let decrypt = pallet_capita_ballot::Call::decrypt { poll: 0, tally: digest, partials: partials.clone(), counts: Some(vec![1, 0]) };
        let decrypt_call = RuntimeCall::Ballot(decrypt.clone());
        assert_ok!(as_trustee(5, decrypt));
        let counted = pallet_capita_ballot::Polls::<Runtime>::get(0).unwrap();
        assert_eq!(counted.result.clone().unwrap().into_inner(), vec![1, 0]);
        end_block();

        // what the app reads and writes
        let raw = |key: Vec<u8>| sp_io::storage::get(&key).map(|v| hex(&v)).unwrap_or_default();
        let made = serde_json::to_string_pretty(&serde_json::json!({
            "pallet": 26,
            "calls": { "register": 0, "cast": 7 },
            "registerCall": hex(&register.encode()),
            "castCall": hex(&cast.encode()),
            "ballot": b,
            "commitment": mine,
            "now": { "at": hex(&pallet_timestamp::Now::<Runtime>::hashed_key()), "value": raw(pallet_timestamp::Now::<Runtime>::hashed_key().to_vec()) },
            "nextPoll": { "at": hex(&pallet_capita_ballot::NextPoll::<Runtime>::hashed_key()), "value": raw(pallet_capita_ballot::NextPoll::<Runtime>::hashed_key().to_vec()) },
            "poll": {
                "at": hex(&pallet_capita_ballot::Polls::<Runtime>::hashed_key_for(0)),
                "value": raw(pallet_capita_ballot::Polls::<Runtime>::hashed_key_for(0)),
                "question": "Should the market open on Sundays?",
                "options": ["Yes", "No"],
                "min": counted.min, "max": counted.max,
                "opens": counted.opens, "closes": counted.closes,
                "root": counted.root, "censusSize": counted.census_size, "censusVersion": counted.census_version,
                "scope": counted.scope, "key": counted.key, "voters": counted.voters, "eligible": counted.eligible,
                "result": [1, 0],
            },
            "pollText": {
                "at": hex(&pallet_capita_ballot::PollTexts::<Runtime>::hashed_key_for(0)),
                "value": raw(pallet_capita_ballot::PollTexts::<Runtime>::hashed_key_for(0)),
                "proposal": "Open the market on Sundays too: members asked for it.",
                "basis": "https://systr.app/research/sundays",
            },
            "leaves": {
                "at": hex(&pallet_capita_ballot::Leaves::<Runtime>::hashed_key_for(0)),
                "value": raw(pallet_capita_ballot::Leaves::<Runtime>::hashed_key_for(0)),
            },
            "trustee": {
                "council": { "at": hex(&pallet_capita_ballot::Councils::<Runtime>::hashed_key_for(0)), "value": raw(pallet_capita_ballot::Councils::<Runtime>::hashed_key_for(0)) },
                "deal1": { "at": hex(&pallet_capita_ballot::Deals::<Runtime>::hashed_key_for(0, 1)), "value": raw(pallet_capita_ballot::Deals::<Runtime>::hashed_key_for(0, 1)) },
                "tally": { "at": hex(&pallet_capita_ballot::Tally::<Runtime>::hashed_key_for(0)), "value": raw(pallet_capita_ballot::Tally::<Runtime>::hashed_key_for(0)) },
                "partials1": { "at": hex(&pallet_capita_ballot::Partials::<Runtime>::hashed_key_for(0, 1)), "value": raw(pallet_capita_ballot::Partials::<Runtime>::hashed_key_for(0, 1)) },
                "deal4": { "at": hex(&pallet_capita_ballot::Deals::<Runtime>::hashed_key_for(0, 4)), "value": raw(pallet_capita_ballot::Deals::<Runtime>::hashed_key_for(0, 4)) },
                "complaints4": { "at": hex(&pallet_capita_ballot::Complaints::<Runtime>::hashed_key_for(0, 4)), "value": raw(pallet_capita_ballot::Complaints::<Runtime>::hashed_key_for(0, 4)) },
                "shareKey2": { "at": hex(&pallet_capita_ballot::ShareKeys::<Runtime>::hashed_key_for(0, 2)), "value": raw(pallet_capita_ballot::ShareKeys::<Runtime>::hashed_key_for(0, 2)) },
                "join": { "boxKey": boxes[0].1, "proof": boxes[0].2, "call": hex(&join_call.encode()) },
                "check": { "complaints": [4], "call": hex(&check_call.encode()) },
                "answer": { "shares": answers, "call": hex(&answer_call.encode()) },
                "close": { "call": hex(&close_call.encode()) },
                "decrypt": { "tally": hex(&digest), "partials": partials, "counts": [1, 0], "call": hex(&decrypt_call.encode()) },
                "trustees": trustees.iter().map(|t| hex(t.as_ref())).collect::<Vec<_>>(),
            },
            "lastCast": {
                "at": hex(&pallet_capita_ballot::LastCast::<Runtime>::hashed_key_for(0, b.nullifier)),
                "value": raw(pallet_capita_ballot::LastCast::<Runtime>::hashed_key_for(0, b.nullifier)),
            },
            "storedBallot": {
                "at": hex(&pallet_capita_ballot::Ballots::<Runtime>::hashed_key_for(0, b.nullifier)),
                "value": raw(pallet_capita_ballot::Ballots::<Runtime>::hashed_key_for(0, b.nullifier)),
                "round": 1,
            },
        }))
        .unwrap()
            + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/features/voting/vectors.json");
        if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
            std::fs::write(path, &made).unwrap();
        }
        let file = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            file == made,
            "app/features/voting/vectors.json is not what the runtime writes now: \
             CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime a_secret_poll"
        );
    });
}

/// The funnel notice (owner H3, ADR 0046) as the app reads it: the record
/// of a sender and the number of its receiver, as raw storage values of the
/// test chain next to what they mean. `app/tests/funnel.test.mjs` decodes
/// the same bytes and finds them at the same addresses.
///
/// Written by this test: `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime the_app_reads_the_funnel`. Without the variable the test
/// fails if the file is not what the runtime writes now.
#[test]
fn the_app_reads_the_funnel_as_the_runtime_wrote_it() {
    use crate::Funnel;
    use capita_core::types::Amount;
    use frame_support::storage::unhashed::get_raw;
    use serde_json::json;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold("0x".to_string(), |mut out, b| {
            out.push_str(&format!("{b:02x}"));
            out
        })
    }
    let receiver = CoreId([0xf0; 32]);
    let notice_from = capita_rules::alpha::FUNNEL_NOTICE_FROM;
    let mut cases = Vec::new();
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let t0 = Timestamp::from_secs(T0);
        let day = |n: u64| Timestamp::from_secs(T0 + n * 86_400);
        // As many senders as the notice needs pass a payout of 18.00 on.
        for n in 1..=u8::try_from(notice_from).unwrap() {
            let sender = CoreId([n; 32]);
            Funnel::paid_out(&sender, Amount::from_cents(1_800), t0);
            Funnel::paid(&sender, &receiver, Amount::from_cents(1_000), day(1));
            Funnel::paid(&sender, &receiver, Amount::from_cents(700), day(2));
        }
        // One who spent the payout elsewhere: still followed, not counted.
        let elsewhere = CoreId([0xee; 32]);
        Funnel::paid_out(&elsewhere, Amount::from_cents(1_000), t0);
        Funnel::paid(&elsewhere, &receiver, Amount::from_cents(400), day(1));
        assert_eq!(
            pallet_capita_funnel::Senders::<Runtime>::get(receiver),
            notice_from
        );
        Funnel::do_try_state().unwrap();

        for (name, sender) in [("passed on", CoreId([1; 32])), ("not passed on", elsewhere)] {
            let pass = pallet_capita_funnel::Passes::<Runtime>::get(sender).unwrap();
            let key = pallet_capita_funnel::Passes::<Runtime>::hashed_key_for(sender);
            assert_eq!(get_raw(&key), Some(pass.encode()));
            cases.push(json!({
                "name": name,
                "account": hex(&sender.0),
                "pass": {
                    "key": hex(&key),
                    "bytes": hex(&pass.encode()),
                    "view": {
                        "payout": pass.payout.cents(),
                        "at": pass.at.secs(),
                        "to": pass.to.map(|to| hex(&to.0)),
                        "sent": pass.sent.cents(),
                        "passed": pass.passed,
                    },
                },
            }));
        }
        let key = pallet_capita_funnel::Senders::<Runtime>::hashed_key_for(receiver);
        let bytes = get_raw(&key).expect("the number is stored");
        cases.push(json!({
            "name": "receiver",
            "account": hex(&receiver.0),
            "senders": { "key": hex(&key), "bytes": hex(&bytes), "count": notice_from },
        }));
        // A receiver nobody passes to has no value at all.
        assert_eq!(
            get_raw(&pallet_capita_funnel::Senders::<Runtime>::hashed_key_for(
                elsewhere
            )),
            None
        );
    });

    let made = serde_json::to_string_pretty(&json!({
        "note": "Written by runtime/src/tests.rs (the_app_reads_the_funnel_as_the_runtime_wrote_it). Do not edit.",
        "noticeFrom": notice_from,
        "cases": cases,
    }))
    .unwrap()
        + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/features/funnel/vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &made).unwrap();
    }
    let file = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        file == made,
        "app/features/funnel/vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_the_funnel"
    );
}

/// The public sums and the members by age as the app's statistics page reads
/// them (task 2.16): raw storage values of the test chain next to what they
/// mean. `app/tests/statistics.test.mjs` decodes the same bytes and finds
/// them at the same addresses.
///
/// Written by this test: `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime the_app_reads_the_statistics`. Without the variable the
/// test fails if the file is not what the runtime writes now.
#[test]
fn the_app_reads_the_statistics_as_the_runtime_wrote_it() {
    use capita_core::totals::Totals;
    use frame_support::storage::unhashed::get_raw;
    use serde_json::json;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold("0x".to_string(), |mut out, b| {
            out.push_str(&format!("{b:02x}"));
            out
        })
    }
    let mut made = json!({});
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        // Every sum its own number: a mix-up shows.
        let sums = Totals {
            accounts_opened: 1_234,
            issued: 5_000_000_019,
            purchased: 2,
            demurrage: 3,
            closed: 4,
            paid: 70_000,
            lent: 6,
            repaid: 7,
        };
        pallet_capita::PublicTotals::<Runtime>::put(sums);
        pallet_capita::AgeCounts::<Runtime>::insert(300u16, 70_001u32);
        // What was sold between members on one day.
        pallet_capita::SalesOn::<Runtime>::insert(20_000u32, capita_core::types::Amount::from_cents(4_200_017));
        let sales = pallet_capita::SalesOn::<Runtime>::hashed_key_for(20_000u32);
        // What the market's sales were paid for, by the way they came.
        pallet_capita_market::PaidBy::<Runtime>::put([12_000u64, 34, 560]);
        let paid = pallet_capita_market::PaidBy::<Runtime>::hashed_key();
        // The same for the ratings in the chat (ADR 0173).
        let mut ratings = capita_ratings::Sums::default();
        let mut view = json!({});
        for (n, (name, row)) in (1u32..).zip(
            ["unverified", "verified", "before", "after"]
                .into_iter()
                .zip(&mut ratings.rows),
        ) {
            row.raters = n;
            row.read = u64::from(n) * 1_000_003;
            for (kind, rated) in (1u64..).zip(&mut row.rated) {
                *rated = u64::from(n) * 1_000 + kind;
            }
            view[name] = json!({ "raters": row.raters, "read": row.read, "rated": row.rated });
        }
        pallet_capita_ratings::Months::<Runtime>::insert(690, ratings);
        let month = pallet_capita_ratings::Months::<Runtime>::hashed_key_for(690);
        let totals = pallet_capita::PublicTotals::<Runtime>::hashed_key();
        let of_age = pallet_capita::AgeCounts::<Runtime>::hashed_key_for(300u16);
        made = json!({
            "note": "Written by runtime/src/tests.rs (the_app_reads_the_statistics_as_the_runtime_wrote_it). Do not edit.",
            "totals": {
                "key": hex(&totals),
                "bytes": hex(&get_raw(&totals).expect("stored")),
                "view": {
                    "accountsOpened": 1_234, "issuedCents": 5_000_000_019u64, "purchasedCents": 2,
                    "demurrageCents": 3, "closedCents": 4, "paidCents": 70_000, "lentCents": 6, "repaidCents": 7,
                },
            },
            "ofAge": { "age": 300, "key": hex(&of_age), "bytes": hex(&get_raw(&of_age).expect("stored")), "count": 70_001 },
            "salesOn": { "day": 20_000, "key": hex(&sales), "bytes": hex(&get_raw(&sales).expect("stored")), "cents": 4_200_017 },
            "paidBy": { "key": hex(&paid), "bytes": hex(&get_raw(&paid).expect("stored")), "view": [12_000, 34, 560] },
            "ratings": { "month": 690, "key": hex(&month), "bytes": hex(&get_raw(&month).expect("stored")), "view": view },
        });
    });
    let made = serde_json::to_string_pretty(&made).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/features/statistics/vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    let file = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        file == made,
        "app/features/statistics/vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_the_statistics"
    );
}

/// Reserved kudos (ADR 0048) as the app reads them: a giver's list and the
/// giver under a one-time key, as raw storage values of the test chain next
/// to what they mean. `app/tests/kudos.test.mjs` decodes the same bytes and
/// finds them at the same addresses.
///
/// Written by this test: `CAPITA_WRITE_VECTORS=1 cargo test -p
/// capita-runtime the_app_reads_reserved_kudos`. Without the variable the
/// test fails if the file is not what the runtime writes now.
#[test]
fn the_app_reads_reserved_kudos_as_the_runtime_wrote_it() {
    use capita_core::kudos::{claim_message, Reservation};
    use capita_core::types::Amount;
    use frame_support::storage::unhashed::get_raw;
    use serde_json::json;
    use sp_core::Pair as _;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold("0x".to_string(), |mut out, b| {
            out.push_str(&format!("{b:02x}"));
            out
        })
    }
    let giver = CoreId([0x61; 32]);
    let receiver = CoreId([0x72; 32]);
    let seeds = [[0x11u8; 32], [0x22u8; 32]];
    let pairs = seeds.map(|seed| sp_core::ed25519::Pair::from_seed(&seed));
    let mut made = json!({});
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        let open: Vec<Reservation> = pairs
            .iter()
            .zip([1_250u64, 99_999])
            .zip([T0 + 90 * 86_400, T0 + 91 * 86_400])
            .map(|((pair, cents), until)| Reservation {
                key: pair.public().0,
                amount: Amount::from_cents(cents),
                until: Timestamp::from_secs(until),
            })
            .collect();
        let bounded: frame_support::BoundedVec<_, _> = open.clone().try_into().unwrap();
        pallet_capita_kudos::Open::<Runtime>::insert(giver, bounded.clone());
        for r in &open {
            pallet_capita_kudos::Givers::<Runtime>::insert(r.key, giver);
        }
        crate::Kudos::do_try_state().unwrap();
        let list_key = pallet_capita_kudos::Open::<Runtime>::hashed_key_for(giver);
        assert_eq!(get_raw(&list_key), Some(bounded.encode()));
        let giver_key = pallet_capita_kudos::Givers::<Runtime>::hashed_key_for(open[0].key);
        let message = claim_message(&open[0].key, &receiver);
        made = json!({
            "note": "Written by runtime/src/tests.rs (the_app_reads_reserved_kudos_as_the_runtime_wrote_it). Do not edit.",
            "pallet": 28,
            "reserveForSecs": capita_rules::alpha::KUDOS_RESERVE_FOR.secs(),
            "giver": hex(&giver.0),
            "receiver": hex(&receiver.0),
            "open": {
                "key": hex(&list_key),
                "bytes": hex(&bounded.encode()),
                "view": open.iter().zip(seeds).map(|(r, seed)| json!({
                    "seed": hex(&seed),
                    "key": hex(&r.key),
                    "cents": r.amount.cents(),
                    "until": r.until.secs(),
                })).collect::<Vec<_>>(),
            },
            "giverOf": {
                "key": hex(&giver_key),
                "bytes": hex(&get_raw(&giver_key).unwrap()),
            },
            "claim": {
                "message": hex(&message),
                "signature": hex(&pairs[0].sign(&message).0),
            },
        });
    });

    let made = serde_json::to_string_pretty(&made).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/features/kudos/vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    let file = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        file == made,
        "app/features/kudos/vectors.json is not what the runtime writes now: \
         CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_reserved_kudos"
    );
}

/// What the checking service (`services/works`) reads and writes on the
/// chain, byte by byte; its own tests hold the same files. Written anew with
/// `CAPITA_WRITE_VECTORS=1`.
#[test]
fn the_checking_service_speaks_the_language_of_the_chain() {
    use capita_goods::case::{Check, Finding};
    use capita_goods::fingerprint::ContentHash;
    use pallet_capita_works::{Call, Cases, Work, Works};
    let check = Check {
        service: 3,
        case: 5,
        item: ContentHash([2; 32]),
        prints: [4; 32],
        finding: Finding::Alike(ContentHash([6; 32])),
    };
    let signature = [7; 64];
    let call = RuntimeCall::from(Call::found { check, signature });
    let found = bare_extrinsic(&call.encode()).unwrap();
    assert_eq!(
        UncheckedExtrinsic::decode(&mut &found[..])
            .unwrap()
            .function,
        call
    );
    for (file, bytes) in [
        ("case-5.key", Cases::<Runtime>::hashed_key_for(5)),
        ("work-2.key", Works::<Runtime>::hashed_key_for(check.item)),
        (
            "place-9-2.key",
            pallet_capita_works::Places::<Runtime>::hashed_key_for(CoreId([9; 32]), check.item),
        ),
        ("found.extrinsic", found),
    ] {
        let path = format!(
            "{}/../services/works/tests/{file}",
            env!("CARGO_MANIFEST_DIR")
        );
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
            std::fs::write(&path, format!("{hex}\n")).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), hex);
    }
    // the service reads a work as these four, in this order
    let work = Work {
        seller: core_id(Dave),
        registered: capita_core::types::Timestamp::from_secs(9),
        prints: [4; 32],
        stolen: true,
    };
    let fields = (work.seller, work.registered, work.prints, work.stolen);
    assert_eq!(work.encode(), fields.encode());
}

// ---------------------------------------------------- borders (task 2.69)

/// The authority reopens or closes an account whose move to a new key
/// waits. A freeze that ends must not open it to the old key – the thief's,
/// perhaps – and a closed account, on either side, ends the move.
#[test]
fn the_authority_never_opens_a_moving_account_to_its_old_key() {
    let status = |who: Sr25519Keyring| Capita::status_of(&core_id(who));
    let moving = |who| matches!(status(who), Some(AccountStatus::Moving { .. }));
    let set = |who: Sr25519Keyring, status| {
        assert_ok!(Capita::set_status(
            RuntimeOrigin::root(),
            who.to_account_id(),
            status
        ));
        #[cfg(feature = "try-runtime")]
        assert_ok!(Credential::do_try_state());
    };
    let world = |test: &dyn Fn()| {
        dev().execute_with(|| {
            charlie_is_verified();
            assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
            let again = Claim {
                subject_ref: SubjectRef(Charlie.public().0),
                ..claim(Dave, 2, 9, 730)
            };
            assert_ok!(run(Dave, 1, request_move(again)));
            assert!(moving(Charlie));
            test();
        });
    };
    world(&|| {
        set(Charlie, AccountStatus::Active);
        assert!(moving(Charlie));
        set(Charlie, AccountStatus::Frozen);
        assert_eq!(status(Charlie), Some(AccountStatus::Frozen));
        set(Charlie, AccountStatus::Active);
        assert!(moving(Charlie));
        assert!(Capita::transfer(
            RuntimeOrigin::signed(Charlie.to_account_id()),
            Bob.to_account_id(),
            capita_core::types::Amount::from_cents(1)
        )
        .is_err());
        // The old key objects, then the same.
        assert_ok!(Credential::stop_move(RuntimeOrigin::signed(
            Charlie.to_account_id()
        )));
        set(Charlie, AccountStatus::Frozen);
        set(Charlie, AccountStatus::HolderFrozen);
        assert_eq!(status(Charlie), Some(AccountStatus::Disputed));
    });
    world(&|| {
        set(Charlie, AccountStatus::Closed);
        assert_eq!(status(Charlie), Some(AccountStatus::Closed));
        assert_eq!(
            pallet_capita_credential::Moves::<Runtime>::iter().count(),
            0
        );
    });
    world(&|| {
        assert_ok!(Capita::close(RuntimeOrigin::signed(Dave.to_account_id())));
        #[cfg(feature = "try-runtime")]
        assert_ok!(Credential::do_try_state());
        assert_eq!(status(Charlie), Some(AccountStatus::Active));
        assert_eq!(
            pallet_capita_credential::Moves::<Runtime>::iter().count(),
            0
        );
    });
}

/// A vote belongs to a verified person, now: a closed account, one whose
/// verification ended and the old phone of a moved one leave the census.
#[test]
fn who_is_verified_no_longer_votes_no_longer() {
    use frame_support::traits::Hooks as _;
    use pallet_capita_ballot::LeafOf;
    let world = |end: &dyn Fn()| {
        dev().execute_with(|| {
            start_block(1, 0);
            let document = capita_rules::alpha::DOCUMENT_LEVEL;
            assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
            assert_ok!(run(
                Charlie,
                1,
                present(claim(Charlie, document, 1, 730), None)
            ));
            let join = pallet_capita_ballot::Call::register {
                commitment: capita_ballot::wire::Field32([1; 32]),
            };
            assert_ok!(run(Charlie, 2, join));
            assert_eq!(LeafOf::<Runtime>::iter().count(), 1);
            crate::Ballot::on_initialize(2);
            assert_eq!(LeafOf::<Runtime>::iter().count(), 1);
            end();
            crate::Ballot::on_initialize(3);
            assert_eq!(LeafOf::<Runtime>::iter().count(), 0);
        });
    };
    world(&|| {
        assert_ok!(Capita::set_status(
            RuntimeOrigin::root(),
            Charlie.to_account_id(),
            AccountStatus::Closed
        ));
    });
    world(&|| Credential::membership_ended(&Charlie.to_account_id()));
    // The claim ends by itself; nobody sends anything.
    world(&|| {
        let past = Capita::level_until(&Capita::id(Charlie.to_account_id())).unwrap();
        pallet_timestamp::Now::<Runtime>::put(past.secs() * 1_000);
    });
    world(&|| {
        assert_ok!(run(Dave, 0, pallet_capita::Call::open {}));
        let again = Claim {
            subject_ref: SubjectRef(Charlie.public().0),
            ..claim(Dave, capita_rules::alpha::DOCUMENT_LEVEL, 9, 730)
        };
        assert_ok!(run(Dave, 1, request_move(again)));
        assert_ok!(Credential::stop_move(RuntimeOrigin::signed(
            Charlie.to_account_id()
        )));
        assert_ok!(Credential::decide_move(
            RuntimeOrigin::root(),
            Charlie.to_account_id(),
            true
        ));
    });
}

/// A new document gives a person another identifier (`replaces`): their
/// place in the census goes with them, or they would vote twice.
#[test]
fn a_new_identifier_brings_no_second_vote() {
    use pallet_capita_ballot::LeafOf;
    dev().execute_with(|| {
        start_block(1, 0);
        let document = capita_rules::alpha::DOCUMENT_LEVEL;
        let join = |n| pallet_capita_ballot::Call::register {
            commitment: capita_ballot::wire::Field32([n; 32]),
        };
        assert_ok!(run(Charlie, 0, pallet_capita::Call::open {}));
        let first = claim(Charlie, document, 1, 730);
        assert_ok!(run(Charlie, 1, present(first.clone(), None)));
        assert_ok!(run(Charlie, 2, join(1)));
        let again = Claim {
            subject_ref: SubjectRef([7; 32]),
            replaces: Some(first.subject_ref),
            ..claim(Charlie, document, 2, 730)
        };
        assert_ok!(run(Charlie, 3, present(again, None)));
        // The time of the last joining goes with them too.
        let who = RuntimeOrigin::signed(Charlie.to_account_id());
        assert_eq!(
            RuntimeCall::Ballot(join(2))
                .dispatch(who)
                .map_err(|e| e.error),
            Err(pallet_capita_ballot::Error::<Runtime>::TooSoon.into())
        );
        let later = Capita::now().secs() + capita_rules::alpha::VOTING_JOIN_AGAIN.secs();
        pallet_timestamp::Now::<Runtime>::put(later * 1_000);
        Capita::catch_up_days();
        assert_ok!(run(Charlie, 4, join(2)));
        assert_eq!(LeafOf::<Runtime>::iter().count(), 1);
        // A shorter statement moves the next look forward.
        let short = Claim {
            subject_ref: SubjectRef([7; 32]),
            ..claim(Charlie, document, 3, 30)
        };
        assert_ok!(run(Charlie, 5, present(short, None)));
        let until = Capita::level_until(&Capita::id(Charlie.to_account_id())).unwrap();
        let next = pallet_capita_ballot::LookAgain::<Runtime>::iter_keys()
            .next()
            .unwrap();
        assert_eq!(u64::from_be_bytes(next.0), until.secs());
        let live = pallet_capita_ballot::Leaves::<Runtime>::get(0);
        assert_eq!(live.iter().filter(|leaf| leaf.removed.is_none()).count(), 1);
    });
}

/// A child's account on its way from one parent to the other: the parent who
/// asked for it cannot close the own account meanwhile, or the child's money
/// would arrive with nobody to lead it.
#[test]
fn a_parent_stays_while_the_account_of_a_child_is_on_its_way() {
    dev().execute_with(|| {
        start_block(1, 0);
        let document = capita_rules::alpha::DOCUMENT_LEVEL;
        let today = Date::of(Capita::now()).unwrap();
        let born = Date::new(today.year() - 5, today.month(), 1).unwrap();
        let add = |parent: Sr25519Keyring, serial, moving| {
            let family: [u8; 32] = parent.to_account_id().into();
            let kid = AccountId::from(pallet_capita_family::child_account(&family, &[1; 16]));
            let claim = Claim {
                subject: Capita::id(kid),
                subject_ref: SubjectRef([77; 32]),
                born: Some(born),
                ..claim(parent, 1, serial, 300)
            };
            let bytes = claim_bytes(&Credential::audience(), &claim);
            pallet_capita_family::Call::add_child {
                mark: [1; 16],
                signature: capita_credential::types::Signature::Ed25519(
                    issuer_key().sign(&bytes).0,
                ),
                claim,
                moving,
            }
        };
        for (who, serial) in [(Charlie, 1), (Dave, 2)] {
            assert_ok!(run(who, 0, pallet_capita::Call::open {}));
            assert_ok!(run(
                who,
                1,
                present(claim(who, document, serial, 730), None)
            ));
        }
        assert_ok!(run(Charlie, 2, add(Charlie, 3, false)));
        assert_ok!(run(Dave, 2, add(Dave, 4, true)));
        assert_eq!(
            pallet_capita_credential::MoveOf::<Runtime>::iter().count(),
            1
        );
        assert!(run(Dave, 3, pallet_capita::Call::close {}).is_err());
        assert_eq!(
            Capita::status_of(&Capita::id(Dave.to_account_id())),
            Some(AccountStatus::Active)
        );
    });
}

/// Whatever the holder of the old key does under a freeze by the authority:
/// the account does not end, and the holder's own lock is there again after
/// it – also if a move began and ended meanwhile.
#[test]
fn a_freeze_keeps_what_was_locked_and_what_is_in_it() {
    dev().execute_with(|| {
        start_block(1, 0);
        let document = capita_rules::alpha::DOCUMENT_LEVEL;
        let who = Charlie.to_account_id();
        let set = |status| {
            assert_ok!(Capita::set_status(
                RuntimeOrigin::root(),
                who.clone(),
                status
            ));
            Capita::status_of(&Capita::id(who.clone())).unwrap()
        };
        for (person, serial) in [(Charlie, 1), (Dave, 2)] {
            assert_ok!(run(person, 0, pallet_capita::Call::open {}));
            if person == Charlie {
                assert_ok!(run(
                    person,
                    1,
                    present(claim(person, document, serial, 730), None)
                ));
            }
        }
        assert_eq!(set(AccountStatus::Frozen), AccountStatus::Frozen);
        assert_eq!(
            Capita::close(RuntimeOrigin::signed(who.clone())),
            Err(pallet_capita::Error::<Runtime>::AccountNotActive.into())
        );
        assert_eq!(set(AccountStatus::Active), AccountStatus::Active);
        // Locked by the holder, frozen, reopened.
        assert_ok!(Capita::freeze_own(RuntimeOrigin::signed(who.clone())));
        assert_eq!(set(AccountStatus::Frozen), AccountStatus::Frozen);
        assert_eq!(set(AccountStatus::Active), AccountStatus::HolderFrozen);
        // The same with a move that begins before the freeze and ends in it.
        let again = Claim {
            subject_ref: SubjectRef(Charlie.public().0),
            ..claim(Dave, document, 9, 730)
        };
        assert_ok!(run(Dave, 1, request_move(again)));
        assert_eq!(set(AccountStatus::Frozen), AccountStatus::Frozen);
        assert_ok!(Credential::stop_move(RuntimeOrigin::signed(
            Dave.to_account_id()
        )));
        assert_eq!(set(AccountStatus::Active), AccountStatus::HolderFrozen);
        // The authority can still open it, knowingly.
        assert_eq!(set(AccountStatus::Active), AccountStatus::Active);
        // Revoking the own identity locks, also under a freeze.
        assert_eq!(set(AccountStatus::Frozen), AccountStatus::Frozen);
        Credential::identity_revoked(&who);
        assert_eq!(set(AccountStatus::Active), AccountStatus::HolderFrozen);
    });
}

/// The calls whose pallets say by hand what they cost claim at least what
/// was measured on this runtime (`src/costs.rs`, ADR 0082).
#[test]
fn what_was_estimated_by_hand_is_enough() {
    use crate::measured::{SubstrateWeight, WeightInfo as _};
    use crate::{Kudos, Market, Works};
    use frame_support::dispatch::GetDispatchInfo as _;
    use frame_support::weights::Weight;
    use pallet_capita::migrations::{Ends, Years};
    use pallet_capita::walk::Convert;
    use pallet_capita_writers::weights::WeightInfo as _;
    use pallet_grandpa::WeightInfo as _;
    type Measured = SubstrateWeight<Runtime>;
    type WritersCost = <Runtime as pallet_capita_writers::Config>::WeightInfo;

    dev().execute_with(|| {
        let claimed = |call: RuntimeCall| call.get_dispatch_info().call_weight;
        let child = |moving| {
            claimed(
                pallet_capita_family::Call::add_child {
                    mark: [0; 16],
                    claim: claim(Dave, 2, 1, 730),
                    signature: capita_credential::types::Signature::Ed25519([0; 64]),
                    moving,
                }
                .into(),
            )
        };
        let objection: RuntimeCall = pallet_capita_credential::Call::stop_move {}.into();
        let inner = claimed(objection.clone());
        let sale = || pallet_capita_deciders::Subject::Sale(0);
        let decides = |n: u8| -> RuntimeCall {
            use pallet_capita_deciders::Call;
            match n {
                0 => Call::open {
                    subject: sale(),
                    file: [0; 32],
                    others: Default::default(),
                },
                1 => Call::answer {
                    subject: sale(),
                    answer: None,
                },
                2 => Call::answer_sealed {
                    subject: sale(),
                    answer: capita_ballot::jury::SecretAnswer {
                        choices: vec![],
                        option_proofs: vec![],
                        sum_proof: capita_ballot::proofs::OneOfProof { parts: vec![] },
                    },
                },
                _ => Call::count {
                    subject: sale(),
                    partials: Default::default(),
                },
            }
            .into()
        };
        let carry: RuntimeCall = pallet_capita_keys::Call::carry {
            account: Dave.to_account_id(),
            key: DeviceKey::Card([2; 33]),
            call: Box::new(pallet_capita::Call::open {}.into()),
            nonce: 0,
            seen: 0,
            proof: Proof::Card([0; 64]),
        }
        .into();
        let offer = pallet_capita_works::Call::offer {
            item: capita_goods::fingerprint::ContentHash([0; 32]),
        };
        let offers = pallet_capita_works::Call::offer_many {
            items: (0..u8::try_from(pallet_capita_works::MOST_AT_ONCE).unwrap())
                .map(|n| capita_goods::fingerprint::ContentHash([n; 32]))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
        };
        // What a block hook claims for a full block.
        let block = |step: Weight, most: u32| {
            step.saturating_mul(most.into())
                .saturating_add(<Runtime as frame_system::Config>::DbWeight::get().reads(2))
        };
        let mut short = vec![];
        for (what, claimed, measured) in [
            ("market.buy", Market::buy_weight(), Measured::market_buy()),
            (
                "market.confirm",
                Market::step_weight(),
                Measured::market_confirm(),
            ),
            (
                "market.decide",
                Market::step_weight(),
                Measured::market_decide(),
            ),
            (
                "market, a block",
                block(
                    Market::step_weight(),
                    pallet_capita_market::SETTLED_PER_BLOCK,
                ),
                Measured::market_block(),
            ),
            (
                "market.buy, a package",
                Market::buy_weight(),
                Measured::market_buy_package(),
            ),
            (
                "market, a block of packages",
                block(
                    Market::step_weight(),
                    pallet_capita_market::SETTLED_PER_BLOCK,
                ),
                Measured::market_block_of_packages(),
            ),
            (
                "market.buy, a package of the 1-cent corner",
                Market::buy_weight(),
                Measured::corner_buy_package(),
            ),
            (
                "market.confirm, a package of the 1-cent corner",
                Market::step_weight(),
                Measured::corner_confirm_package(),
            ),
            (
                "works.enter",
                Works::places_weight(20),
                Measured::works_enter(),
            ),
            ("works.pack", Works::pack_weight(), Measured::works_pack()),
            (
                "works.offer",
                claimed(offer.into()),
                Measured::works_offer(),
            ),
            (
                "works.offer_many",
                claimed(offers.into()),
                Measured::works_offer().saturating_mul(pallet_capita_works::MOST_AT_ONCE.into()),
            ),
            (
                "works.found",
                Works::found_weight(),
                Measured::works_found(),
            ),
            (
                "works.decide",
                Works::step_weight(),
                Measured::works_decide(),
            ),
            (
                "works, a block",
                block(Works::step_weight(), pallet_capita_works::SETTLED_PER_BLOCK),
                Measured::works_block(),
            ),
            (
                "kudos.reserve",
                Kudos::reserve_weight(),
                Measured::kudos_reserve(),
            ),
            (
                "kudos.claim",
                Kudos::claim_weight(),
                Measured::kudos_claim(),
            ),
            (
                "family.addChild",
                child(false),
                Measured::family_add_child(),
            ),
            (
                "family.addChild, moving",
                child(true),
                Measured::family_ask_for_child(),
            ),
            (
                "holders.accept",
                claimed(
                    pallet_capita_holders::Call::accept {
                        circle_hash: [0; 32],
                    }
                    .into(),
                ),
                Measured::holders_accept(),
            ),
            (
                "holders.propose",
                claimed(
                    pallet_capita_holders::Call::propose {
                        call: Box::new(objection.clone()),
                    }
                    .into(),
                ),
                Measured::holders_propose(),
            ),
            (
                "holders.agree",
                claimed(
                    pallet_capita_holders::Call::agree {
                        plan: 0,
                        call_hash: [0; 32],
                    }
                    .into(),
                ),
                Measured::holders_agree(),
            ),
            (
                "family.actFor",
                claimed(
                    pallet_capita_family::Call::act_for {
                        child: Dave.to_account_id(),
                        call: Box::new(objection),
                    }
                    .into(),
                )
                .saturating_sub(inner),
                Measured::family_act_for(),
            ),
            // The way to the deciders (ADR 0196).
            (
                "deciders.open",
                claimed(decides(0)),
                Measured::deciders_open(),
            ),
            (
                "deciders.answer",
                claimed(decides(1)),
                Measured::deciders_answer(),
            ),
            (
                "deciders.answerSealed",
                claimed(decides(2)),
                Measured::deciders_answer_sealed(),
            ),
            (
                "deciders.count",
                claimed(decides(3)),
                Measured::deciders_count(),
            ),
            (
                // A change of shift has a block of its own (`pallet-session`).
                "deciders, the lots of a shift, and the writers'",
                <Runtime as frame_system::Config>::BlockWeights::get().max_block,
                Measured::deciders_lots().saturating_add(WritersCost::plan(1_000, 1_000)),
            ),
            (
                "works.report",
                Works::step_weight(),
                Measured::works_report(),
            ),
            (
                "works.object",
                Works::step_weight(),
                Measured::works_object(),
            ),
            (
                "works.decide, a report",
                Works::step_weight(),
                Measured::works_decide_report(),
            ),
            // Cards and people without a document (ADR 0195).
            ("keys.carry", claimed(carry), Measured::keys_carry()),
            (
                "family.vouch",
                claimed(
                    pallet_capita_family::Call::vouch {
                        who: Dave.to_account_id(),
                    }
                    .into(),
                ),
                Measured::family_vouch(),
            ),
            (
                "family.bar",
                claimed(
                    pallet_capita_family::Call::bar {
                        who: Dave.to_account_id(),
                        barred: true,
                    }
                    .into(),
                ),
                Measured::family_bar(),
            ),
            // What a writer's misbehaviour costs (ADR 0171).
            (
                "writers.reportBlock",
                WritersCost::report_block_equivocation(),
                Measured::writers_two_blocks(),
            ),
            (
                "grandpa.reportEquivocation",
                <Runtime as pallet_grandpa::Config>::WeightInfo::report_equivocation(32, 0),
                Measured::writers_two_votes(),
            ),
            (
                "writers, a punishment",
                WritersCost::punish(),
                Measured::writers_punish(),
            ),
            (
                "writers.noteFinality",
                WritersCost::note_finality(),
                Measured::writers_note_finality(),
            ),
            // Records an update converts step by step (ADR 0170).
            (
                "update, an account",
                <Years<Runtime> as Convert>::cost(),
                Measured::update_account(),
            ),
            (
                "update, a member who goes",
                <Ends<Runtime> as Convert>::cost(),
                Measured::update_member(),
            ),
            (
                "update, a member",
                <Ends<Runtime> as Convert>::cost(),
                Measured::update_member_end(),
            ),
            // What `scripts/scale-weights.py --versions` adds for somebody
            // who slept through 15 more versions of the rules.
            (
                "15 versions of the rules",
                <Runtime as frame_system::Config>::DbWeight::get()
                    .reads(15)
                    .saturating_add(Weight::from_parts(320_000_000, 0)),
                Measured::rules_16_versions().saturating_sub(Measured::rules_1_version()),
            ),
        ] {
            println!(
                "{what:24} claims {:>6} µs, takes {:>6} µs",
                claimed.ref_time() / 1_000_000,
                measured.ref_time() / 1_000_000
            );
            if !claimed.all_gte(measured.set_proof_size(0)) {
                short.push(what);
            }
        }
        assert!(short.is_empty(), "claim less than they take: {short:?}");
    });
}

/// Brings a transaction of `capita-holder` in, as a node would.
fn from_the_tool(bytes: &[u8]) -> sp_runtime::DispatchResult {
    let it = UncheckedExtrinsic::decode(&mut &*bytes).expect("the chain can read it");
    assert_eq!(it.encode(), bytes, "no bytes left over or changed");
    Executive::apply_extrinsic(it).expect("the chain lets it in")
}

/// Five people take over from the sudo key and let a new program in, with
/// the transactions of their own tool, byte for byte (rule 43, ADR 0101).
#[test]
fn the_holders_tool_speaks_the_language_of_the_chain() {
    use capita_holder::chain as tool;
    let seeds: Vec<[u8; 32]> = (1..=5).map(|n| [n; 32]).collect();
    let account = |seed: &[u8; 32]| capita_signers::unhex::<32>(&capita_signers::public(seed));
    let people: Vec<[u8; 32]> = seeds.iter().map(|s| account(s).unwrap()).collect();
    let bound = || tool::Bound {
        genesis: System::block_hash(0).into(),
        recent: (0, System::block_hash(0).into()),
        spec_version: crate::VERSION.spec_version,
        transaction_version: crate::VERSION.transaction_version,
    };
    let send = |who: usize, nonce: u32, call: &[u8]| {
        from_the_tool(&tool::transaction(&seeds[who], nonce, call, &bound()))
    };
    let stored = |key: Vec<u8>| sp_io::storage::get(&key).map(|b| b.to_vec());
    let program = b"\0asm the next one".to_vec();
    let upgrade = tool::authorize_upgrade(&tool::program_hash(&program));

    dev().execute_with(|| {
        start_block(1, 0);
        // strangers: not even let in
        let stranger = tool::transaction(
            &seeds[0],
            0,
            &tool::holders_call(tool::ACCEPT, &[0; 32]),
            &bound(),
        );
        let stranger = UncheckedExtrinsic::decode(&mut &*stranger).unwrap();
        assert_eq!(
            Executive::apply_extrinsic(stranger),
            Err(not_let_in(pallet_capita_quota::NOT_FOR_NEW_KEYS))
        );
        sudo(
            0,
            pallet_capita_holders::Call::appoint {
                people: people.iter().map(|p| AccountId::from(*p)).collect(),
                needed: 3,
            },
        );
        let (appointed, _) = <(tool::Circle, Vec<[u8; 32]>)>::decode(
            &mut &*stored(tool::place("Appointed")).unwrap(),
        )
        .unwrap();
        // the duty opens its own calls, and no others
        let remark = [&[0u8, 0][..], &b"flood".to_vec().encode()].concat();
        let flood = tool::transaction(&seeds[0], 0, &remark, &bound());
        assert_eq!(
            Executive::apply_extrinsic(UncheckedExtrinsic::decode(&mut &*flood).unwrap()),
            Err(not_let_in(pallet_capita_quota::NOT_FOR_NEW_KEYS))
        );
        // what was let in before is not the word of the circle
        sudo(
            1,
            frame_system::Call::authorize_upgrade {
                code_hash: Default::default(),
            },
        );
        for who in 0..5 {
            assert!(System::authorized_upgrade().is_some());
            assert_ok!(send(who, 0, &tool::accept(&appointed)));
        }
        assert!(System::authorized_upgrade().is_none());
        let circle = tool::Circle::decode(&mut &*stored(tool::place("Holders")).unwrap()).unwrap();
        assert_eq!((circle.people.clone(), circle.needed), (people.clone(), 3));
        assert!(stored(tool::place("Appointed")).is_none());
        // the sudo key goes for good
        sudo(2, pallet_capita_holders::Call::hand_over {});
        assert!(!pallet_sudo::Key::<Runtime>::exists());

        // no plan brings the sudo key back
        let back = RuntimeCall::Sudo(pallet_sudo::Call::remove_key {}).encode();
        assert_eq!(
            send(4, 1, &tool::holders_call(tool::PROPOSE, &back)),
            Err(pallet_capita_holders::Error::<Runtime>::Never.into())
        );
        assert_ok!(send(0, 1, &tool::holders_call(tool::PROPOSE, &upgrade)));
        let read = || tool::Plan::decode(&mut &*stored(tool::plan_place(0)).unwrap()).unwrap();
        let plan = read();
        assert_eq!((plan.by, &plan.call), (people[0], &upgrade));
        assert!(tool::in_words(&plan.call).starts_with("a NEW PROGRAM"));
        assert_ok!(send(1, 1, &tool::agree(0, &plan.call)));
        assert_ok!(send(2, 1, &tool::agree(0, &plan.call)));
        let zero = 0u32.to_le_bytes();
        assert_ok!(send(2, 2, &tool::holders_call(tool::TAKE_BACK, &zero)));
        assert_eq!(read().enough_since, None);
        assert_ok!(send(3, 1, &tool::agree(0, &plan.call)));
        assert_eq!(read().agreed, [people[0], people[1], people[3]]);
        let plan_now = read();
        let run = tool::holders_call(tool::RUN, &[&zero[..], &plan.call].concat());
        // too early: only the number of the transaction is used up
        assert_eq!(
            send(4, 2, &run),
            Err(pallet_capita_holders::Error::<Runtime>::TooEarly.into())
        );
        assert_eq!(read(), plan_now);
        assert!(System::authorized_upgrade().is_none());
        end_block();

        // the notice has passed
        start_block(2, crate::configs::HoldersNotice::get() + 6);
        assert_ok!(send(4, 3, &run));
        let let_in = System::authorized_upgrade().expect("the new program is let in");
        assert_eq!(let_in.code_hash().0, tool::program_hash(&program));
        // anybody brings it, without a key; another one is refused
        let valid = |program: &[u8]| {
            Executive::validate_transaction(
                sp_runtime::transaction_validity::TransactionSource::External,
                UncheckedExtrinsic::decode(&mut &*tool::bring_program(program)).unwrap(),
                System::parent_hash(),
            )
            .is_ok()
        };
        assert!(valid(&program));
        assert!(!valid(b"\0asm another one"));
        end_block();
    });
}

/// The newest version of the programs: what the holders' tool sends and what
/// the hosting kit asks for are what the chain has (ADR 0172).
#[test]
fn the_newest_version_is_where_the_tools_look_for_it() {
    use capita_signers::release::{Newest, NEWEST_PLACE};
    use pallet_capita_versions::{Call, Current};
    let key = |n: u8| capita_signers::sign_bytes(&[n; 32], b"");
    let mut signatures = vec![key(1), key(2)];
    signatures.sort_unstable();
    let bytes = capita_holder::chain::name_version(300, &[5; 32], &signatures);
    let read = UncheckedExtrinsic::decode(&mut &bytes[..]).expect("the chain can read it");
    assert_eq!(read.encode(), bytes);
    assert_eq!(
        read.function,
        RuntimeCall::Versions(Call::announce {
            number: 300,
            list: [5; 32],
            signatures: signatures.try_into().unwrap(),
        })
    );
    dev().execute_with(|| {
        start_block(1, 0);
        // The rules name nobody yet.
        assert!(capita_rules::alpha::RELEASE_SIGNERS.is_empty());
        assert!(Executive::apply_extrinsic(read).is_err());
        let place = Current::<Runtime>::hashed_key();
        assert_eq!(format!("0x{}", capita_signers::hex(&place)), NEWEST_PLACE);
        Current::<Runtime>::put(pallet_capita_versions::Newest {
            number: 300,
            list: [5; 32],
            since: 7,
        });
        let answer = sp_io::storage::get(&place).unwrap();
        assert_eq!(
            Newest::read(&format!("0x{}", capita_signers::hex(&answer))),
            Some(Newest {
                number: 300,
                list: [5; 32],
                since: 7,
            })
        );
    });
}

/// What root may do hangs on one key until the holders have it. Whoever adds
/// a power of root also writes it into the list of powers (rule 43).
#[test]
fn every_power_of_root_is_on_the_list() {
    let configs = include_str!("configs.rs");
    let list = include_str!("../../docs/powers.md");
    let mut pallet = "";
    let mut found = 0;
    for line in configs.lines() {
        if let Some(rest) = line.strip_prefix("impl ") {
            pallet = rest.split("::Config").next().unwrap_or_default();
        }
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix("type ")
            .filter(|l| l.contains("EnsureRoot"))
            .and_then(|l| l.split(' ').next())
        {
            found += 1;
            let entry = format!("| `{pallet}` | `{name}` |");
            assert!(
                list.contains(&entry),
                "docs/powers.md does not name {entry}"
            );
        }
    }
    assert!(found > 10, "the search finds the powers");
}
