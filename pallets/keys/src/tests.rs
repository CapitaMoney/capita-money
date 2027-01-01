// Capita Money – pallet-capita-keys
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

use capita_keys::encoding::{account_of, carry_challenge};
use capita_keys::types::{DeviceKey, Proof};
use codec::{Decode, Encode};
use frame_support::pallet_prelude::{
    DispatchResult, InvalidTransaction, TransactionSource, ValidateUnsigned,
};
use frame_support::{assert_noop, assert_ok};
use p256::ecdsa::signature::Signer;
use sp_core::Pair;
use sp_runtime::traits::Dispatchable;
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{Acting, CardSpent, Error, Event, HomeClaim, KeyOwner, Keys as KeyList, Nonce};

fn keys_of(account: &AccountId32) -> Vec<DeviceKey> {
    KeyList::<Test>::get(account).into_inner()
}

fn validate(call: &RuntimeCall) -> Result<(), InvalidTransaction> {
    let RuntimeCall::Keys(inner) = call else {
        panic!("a call of the keys pallet");
    };
    <Keys as ValidateUnsigned>::validate_unsigned(TransactionSource::External, inner)
        .map(|_| ())
        .map_err(|e| match e {
            sp_runtime::transaction_validity::TransactionValidityError::Invalid(i) => i,
            other => panic!("unexpected {other:?}"),
        })
}

#[test]
fn a_first_key_opens_the_account_derived_from_it() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_eq!(account, AccountId32::from(account_of(&ed_key(1))));
        assert_eq!(keys_of(&account), vec![ed_key(1)]);
        assert_eq!(KeyOwner::<Test>::get(ed_key(1)), Some(account.clone()));
        assert_eq!(Nonce::<Test>::get(&account), 1);
        assert_eq!(last_result(), Some(Ok(())));
        System::assert_has_event(
            Event::Opened {
                account,
                key: ed_key(1),
            }
            .into(),
        );
    });
}

#[test]
fn a_key_opens_once() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let call = remark(0);
        let proof = sign_ed(1, &account, 0, &call);
        assert_noop!(
            Keys::open(RuntimeOrigin::none(), ed_key(1), Box::new(call), proof),
            Error::<Test>::KeyTaken
        );
    });
}

#[test]
fn an_action_runs_once() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let call = remark(7);
        let proof = sign_ed(1, &account, 1, &call);
        let action = RuntimeCall::Keys(crate::Call::act {
            account: account.clone(),
            key: ed_key(1),
            call: Box::new(call),
            nonce: 1,
            proof,
        });
        assert_eq!(validate(&action), Ok(()));
        assert_ok!(action.clone().dispatch(RuntimeOrigin::none()));
        assert_eq!(Nonce::<Test>::get(&account), 2);
        assert_eq!(validate(&action), Err(InvalidTransaction::Stale));
        assert!(action.dispatch(RuntimeOrigin::none()).is_err());

        let later = remark(8);
        let proof = sign_ed(1, &account, 5, &later);
        let early = RuntimeCall::Keys(crate::Call::act {
            account,
            key: ed_key(1),
            call: Box::new(later),
            nonce: 5,
            proof,
        });
        assert_eq!(validate(&early), Err(InvalidTransaction::Future));
    });
}

#[test]
fn only_a_listed_key_with_its_own_signature_acts() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let call = remark(1);
        let proof = sign_ed(2, &account, 1, &call);
        assert_noop!(
            Keys::act(
                RuntimeOrigin::none(),
                account.clone(),
                ed_key(2),
                Box::new(call.clone()),
                1,
                proof.clone()
            ),
            Error::<Test>::UnknownKey
        );
        assert_noop!(
            Keys::act(
                RuntimeOrigin::none(),
                account,
                ed_key(1),
                Box::new(call),
                1,
                proof
            ),
            Error::<Test>::BadProof
        );
    });
}

#[test]
fn a_failing_call_spends_the_nonce() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let call = RuntimeCall::Keys(crate::Call::claim_home {});
        assert_ok!(act_ed(1, &account, call));
        assert_eq!(last_result(), Some(Err(Error::<Test>::AlreadyHome.into())));
        assert_eq!(Nonce::<Test>::get(&account), 2);
    });
}

#[test]
fn an_action_cannot_contain_an_action() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let inner = remark(1);
        let proof = sign_ed(1, &account, 2, &inner);
        let nested = RuntimeCall::Keys(crate::Call::act {
            account: account.clone(),
            key: ed_key(1),
            call: Box::new(inner),
            nonce: 2,
            proof,
        });
        assert_noop!(act_ed(1, &account, nested), Error::<Test>::NestedCall);
    });
}

#[test]
fn up_to_three_devices_each_proving_its_key() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_ok!(act_ed(1, &account, add_ed(2, &account)));
        assert_eq!(last_result(), Some(Ok(())));
        assert_ok!(act_ed(2, &account, add_ed(3, &account)));
        assert_eq!(last_result(), Some(Ok(())));
        assert_eq!(keys_of(&account), vec![ed_key(1), ed_key(2), ed_key(3)]);
        assert_ok!(act_ed(1, &account, add_ed(4, &account)));
        assert_eq!(last_result(), Some(Err(Error::<Test>::TooManyKeys.into())));

        // a possession proof by another key than the one linked
        let raw: [u8; 32] = account.clone().into();
        let c = capita_keys::encoding::add_challenge(&Keys::audience(), &raw, &ed_key(5));
        let wrong = RuntimeCall::Keys(crate::Call::add_key {
            key: ed_key(5),
            possession: Proof::Ed25519(ed(6).sign(&c).0),
        });
        assert_ok!(act_ed(1, &account, wrong));
        assert_eq!(last_result(), Some(Err(Error::<Test>::BadProof.into())));
    });
}

#[test]
fn a_key_acts_for_one_account() {
    new_test_ext().execute_with(|| {
        let a = open_ed(1);
        let _b = open_ed(2);
        assert_ok!(act_ed(1, &a, add_ed(2, &a)));
        assert_eq!(last_result(), Some(Err(Error::<Test>::KeyTaken.into())));
    });
}

#[test]
fn key_changes_go_through_an_action() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let RuntimeCall::Keys(crate::Call::add_key { key, possession }) = add_ed(2, &account)
        else {
            panic!("add_key");
        };
        assert_noop!(
            Keys::add_key(RuntimeOrigin::signed(account), key, possession),
            Error::<Test>::NotByKey
        );
    });
}

#[test]
fn the_home_key_removes_others_a_linked_key_only_itself() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_ok!(act_ed(1, &account, add_ed(2, &account)));
        assert_ok!(act_ed(1, &account, add_ed(3, &account)));
        let remove = |k: u8| RuntimeCall::Keys(crate::Call::remove_key { key: ed_key(k) });

        assert_ok!(act_ed(2, &account, remove(1)));
        assert_eq!(last_result(), Some(Err(Error::<Test>::NotHome.into())));
        assert_ok!(act_ed(2, &account, remove(3)));
        assert_eq!(last_result(), Some(Err(Error::<Test>::NotHome.into())));

        assert_ok!(act_ed(3, &account, remove(3)));
        assert_eq!(last_result(), Some(Ok(())));
        assert_eq!(KeyOwner::<Test>::get(ed_key(3)), None);

        assert_ok!(act_ed(1, &account, remove(2)));
        assert_eq!(last_result(), Some(Ok(())));
        assert_eq!(keys_of(&account), vec![ed_key(1)]);

        assert_ok!(act_ed(1, &account, remove(1)));
        assert_eq!(last_result(), Some(Err(Error::<Test>::LastKey.into())));
    });
}

#[test]
fn a_linked_key_becomes_home_after_the_delay() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_ok!(act_ed(1, &account, add_ed(2, &account)));
        let claim = RuntimeCall::Keys(crate::Call::claim_home {});
        let take = RuntimeCall::Keys(crate::Call::take_home {});

        assert_ok!(act_ed(2, &account, claim));
        assert_eq!(last_result(), Some(Ok(())));
        assert!(HomeClaim::<Test>::get(&account).is_some());

        advance(WEEK - 1);
        assert_ok!(act_ed(2, &account, take.clone()));
        assert_eq!(last_result(), Some(Err(Error::<Test>::TooEarly.into())));

        advance(1);
        assert_ok!(act_ed(2, &account, take));
        assert_eq!(last_result(), Some(Ok(())));
        assert_eq!(keys_of(&account), vec![ed_key(2), ed_key(1)]);
        assert!(HomeClaim::<Test>::get(&account).is_none());
    });
}

#[test]
fn the_home_key_acting_withdraws_a_claim() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_ok!(act_ed(1, &account, add_ed(2, &account)));
        assert_ok!(act_ed(
            2,
            &account,
            RuntimeCall::Keys(crate::Call::claim_home {})
        ));
        assert_ok!(act_ed(
            1,
            &account,
            RuntimeCall::Keys(crate::Call::refuse_home {})
        ));
        assert_eq!(last_result(), Some(Ok(())));
        System::assert_has_event(
            Event::HomeRefused {
                account: account.clone(),
            }
            .into(),
        );
        advance(WEEK);
        assert_ok!(act_ed(
            2,
            &account,
            RuntimeCall::Keys(crate::Call::take_home {})
        ));
        assert_eq!(last_result(), Some(Err(Error::<Test>::NoClaim.into())));
        assert_eq!(keys_of(&account), vec![ed_key(1), ed_key(2)]);
    });
}

#[test]
fn a_passkey_opens_and_acts() {
    new_test_ext().execute_with(|| {
        let p = phone(3);
        let key = passkey(&p);
        let account = AccountId32::from(account_of(&key));
        let first = remark(0);
        let proof = assertion(&p, &challenge(&account, 0, &first), ORIGIN);
        assert_ok!(Keys::open(
            RuntimeOrigin::none(),
            key,
            Box::new(first),
            proof
        ));
        assert_eq!(keys_of(&account), vec![key]);

        let call = remark(1);
        let phished = assertion(&p, &challenge(&account, 1, &call), "https://evil.example");
        assert_noop!(
            Keys::act(
                RuntimeOrigin::none(),
                account.clone(),
                key,
                Box::new(call.clone()),
                1,
                phished
            ),
            Error::<Test>::BadProof
        );
        let proof = assertion(&p, &challenge(&account, 1, &call), ORIGIN);
        assert_ok!(Keys::act(
            RuntimeOrigin::none(),
            account,
            key,
            Box::new(call),
            1,
            proof
        ));
        assert_eq!(last_result(), Some(Ok(())));
    });
}

#[test]
fn the_list_of_sites_is_kept_by_root() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert!(Keys::set_policy(RuntimeOrigin::signed(account), vec![], vec![]).is_err());
        assert_ok!(Keys::set_policy(
            RuntimeOrigin::root(),
            vec![b"localhost".to_vec()],
            vec![b"http://localhost:8787".to_vec()]
        ));
        assert_noop!(
            Keys::set_policy(RuntimeOrigin::root(), vec![vec![0u8]; 5], vec![]),
            Error::<Test>::PolicyTooLong
        );
    });
}

// ------------------------------------------------- the app's own bytes

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../crates/capita-keys/tests/vectors.json"
    ))
    .unwrap()
}

fn app_call(v: &serde_json::Value, kind: &str, name: &str) -> RuntimeCall {
    let bytes = hex(v[kind][name].as_str().unwrap());
    RuntimeCall::decode(&mut bytes.as_slice()).unwrap()
}

#[test]
fn the_test_chain_has_the_audience_of_the_vectors() {
    new_test_ext().execute_with(|| {
        assert_eq!(
            hex(vectors()["audience"].as_str().unwrap()),
            Keys::audience().0.to_vec()
        );
    });
}

#[test]
fn transactions_the_app_made_run() {
    new_test_ext().execute_with(|| {
        let v = vectors();
        for kind in ["ed25519", "passkey", "hardware"] {
            for name in ["open_call", "act_call"] {
                let call = app_call(&v, kind, name);
                assert_eq!(validate(&call), Ok(()), "{kind} {name}");
                assert_ok!(call.dispatch(RuntimeOrigin::none()));
                assert_eq!(last_result(), Some(Ok(())), "{kind} {name}");
            }
            let account = AccountId32::new(
                hex(v[kind]["account"].as_str().unwrap())
                    .try_into()
                    .unwrap(),
            );
            assert_eq!(Nonce::<Test>::get(&account), 2, "{kind}");
        }
        let add = app_call(&v, "ed25519", "add_act_call");
        assert_eq!(validate(&add), Ok(()));
        assert_ok!(add.dispatch(RuntimeOrigin::none()));
        assert_eq!(last_result(), Some(Ok(())));
        let added = DeviceKey::Ed25519(
            hex(v["ed25519"]["add_public"].as_str().unwrap())
                .try_into()
                .unwrap(),
        );
        let account = AccountId32::new(
            hex(v["ed25519"]["account"].as_str().unwrap())
                .try_into()
                .unwrap(),
        );
        assert_eq!(KeyOwner::<Test>::get(added), Some(account));
    });
}

#[test]
fn a_phone_hardware_key_links_a_laptop_passkey() {
    new_test_ext().execute_with(|| {
        let v = vectors();
        for name in ["open_call", "act_call", "add_act_call"] {
            let call = app_call(&v, "hardware", name);
            assert_eq!(validate(&call), Ok(()), "{name}");
            assert_ok!(call.dispatch(RuntimeOrigin::none()));
            assert_eq!(last_result(), Some(Ok(())), "{name}");
        }
        let account = AccountId32::new(
            hex(v["hardware"]["account"].as_str().unwrap())
                .try_into()
                .unwrap(),
        );
        let phone = DeviceKey::Hardware(
            hex(v["hardware"]["public"].as_str().unwrap())
                .try_into()
                .unwrap(),
        );
        let laptop = DeviceKey::Passkey(
            hex(v["hardware"]["add_passkey"].as_str().unwrap())
                .try_into()
                .unwrap(),
        );
        // The phone's key came first: it is the home key, the laptop linked.
        assert_eq!(keys_of(&account), vec![phone, laptop]);
        assert_eq!(KeyOwner::<Test>::get(laptop), Some(account.clone()));
        assert_eq!(Nonce::<Test>::get(&account), 3);
    });
}

// ------------------------------------------------------------------- gate

fn validity(call: &RuntimeCall) -> sp_runtime::transaction_validity::TransactionValidity {
    let RuntimeCall::Keys(inner) = call else {
        panic!("a call of the keys pallet");
    };
    <Keys as ValidateUnsigned>::validate_unsigned(TransactionSource::External, inner)
}

fn pre_dispatch(call: &RuntimeCall) -> Result<(), InvalidTransaction> {
    let RuntimeCall::Keys(inner) = call else {
        panic!("a call of the keys pallet");
    };
    <Keys as ValidateUnsigned>::pre_dispatch(inner).map_err(|e| match e {
        sp_runtime::transaction_validity::TransactionValidityError::Invalid(i) => i,
        other => panic!("unexpected {other:?}"),
    })
}

fn act_call(n: u8, account: &AccountId32, call: RuntimeCall) -> RuntimeCall {
    let nonce = Nonce::<Test>::get(account);
    let proof = sign_ed(n, account, nonce, &call);
    RuntimeCall::Keys(crate::Call::act {
        account: account.clone(),
        key: ed_key(n),
        call: Box::new(call),
        nonce,
        proof,
    })
}

fn open_call(n: u8, call: RuntimeCall) -> RuntimeCall {
    let key = ed_key(n);
    let account = AccountId32::from(account_of(&key));
    let proof = sign_ed(n, &account, 0, &call);
    RuntimeCall::Keys(crate::Call::open {
        key,
        call: Box::new(call),
        proof,
    })
}

#[test]
fn every_action_that_runs_is_counted_once_also_one_that_fails() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        assert_eq!(spent(), vec![(account.clone(), remark(0))]);

        assert_ok!(act_ed(1, &account, remark(7)));
        // a call that fails inside: the action ran, it counts
        let fails = RuntimeCall::System(frame_system::Call::set_heap_pages { pages: 1 });
        assert_ok!(act_ed(1, &account, fails.clone()));
        assert!(last_result().unwrap().is_err());
        assert_eq!(
            spent(),
            vec![
                (account.clone(), remark(0)),
                (account.clone(), remark(7)),
                (account.clone(), fails),
            ]
        );
        assert_eq!(Nonce::<Test>::get(&account), 3);
    });
}

#[test]
fn the_gate_gives_an_action_its_place_in_the_pool() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let call = act_call(1, &account, remark(1));
        assert_eq!(validity(&call).unwrap().priority, PRIORITY);
        assert_eq!(
            validity(&open_call(2, remark(0))).unwrap().priority,
            PRIORITY
        );
        // asking changes nothing
        assert_eq!(spent().len(), 1);
    });
}

#[test]
fn what_the_gate_refuses_neither_enters_the_pool_nor_runs() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let refused = InvalidTransaction::Custom(32);
        shut(Some(refused));

        let call = act_call(1, &account, remark(1));
        assert_eq!(validate(&call), Err(refused));
        assert_eq!(pre_dispatch(&call), Err(refused));
        assert_noop!(
            call.dispatch(RuntimeOrigin::none()),
            Error::<Test>::NotLetIn
        );
        // not run: the nonce is not spent, nothing counted
        assert_eq!(Nonce::<Test>::get(&account), 1);
        assert_eq!(spent().len(), 1);

        let opening = open_call(2, remark(0));
        assert_eq!(validate(&opening), Err(refused));
        assert_noop!(
            opening.dispatch(RuntimeOrigin::none()),
            Error::<Test>::NotLetIn
        );
        assert_eq!(KeyOwner::<Test>::get(ed_key(2)), None);

        // open again: the same action runs
        shut(None);
        let call = act_call(1, &account, remark(1));
        assert_eq!(validate(&call), Ok(()));
        assert_ok!(call.dispatch(RuntimeOrigin::none()));
        assert_eq!(Nonce::<Test>::get(&account), 2);
    });
}

#[test]
fn a_full_block_keeps_an_action_in_the_pool() {
    new_test_ext().execute_with(|| {
        let account = open_ed(1);
        let full = InvalidTransaction::ExhaustsResources;
        BLOCK_FULL.with(|s| *s.borrow_mut() = Some(full));

        let call = act_call(1, &account, remark(1));
        // the pool takes it, the block does not
        assert_eq!(validate(&call), Ok(()));
        assert_eq!(pre_dispatch(&call), Err(full));

        BLOCK_FULL.with(|s| *s.borrow_mut() = None);
        assert_eq!(pre_dispatch(&call), Ok(()));
    });
}

// ------------------------------------------------------------------ cards

fn card_key(n: u8) -> DeviceKey {
    let DeviceKey::Passkey(point) = passkey(&phone(n)) else {
        panic!("a point");
    };
    DeviceKey::Card(point)
}

/// What card `n` signs for the phone of `carrier`.
fn card_call(n: u8, carrier: &AccountId32, nonce: u32, call: RuntimeCall) -> RuntimeCall {
    card_call_seen(n, carrier, nonce, 0, call)
}

/// The same, signed when `seen` was the last block.
fn card_call_seen(
    n: u8,
    carrier: &AccountId32,
    nonce: u32,
    seen: u32,
    call: RuntimeCall,
) -> RuntimeCall {
    let key = card_key(n);
    let raw = account_of(&key);
    let challenge = carry_challenge(
        &Keys::audience(),
        &raw,
        &carrier.clone().into(),
        nonce,
        System::block_hash(u64::from(seen)).as_fixed_bytes(),
        &sp_io::hashing::blake2_256(&call.encode()),
    );
    let signature: p256::ecdsa::Signature = phone(n).sign(&challenge);
    RuntimeCall::Keys(crate::Call::carry {
        account: raw.into(),
        key,
        call: Box::new(call),
        nonce,
        seen,
        proof: Proof::Card(signature.to_bytes().into()),
    })
}

fn send(who: &AccountId32, call: RuntimeCall) -> DispatchResult {
    call.dispatch(RuntimeOrigin::signed(who.clone()))
        .map(|_| ())
        .map_err(|e| e.error)
}

#[test]
fn a_card_opens_its_account_and_acts_through_a_phone() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        let card = AccountId32::from(account_of(&card_key(9)));
        // Inside the phone's own action, as the app sends it.
        assert_ok!(act_ed(1, &helper, card_call(9, &helper, 0, remark(3))));
        assert_eq!(last_result(), Some(Ok(())));
        assert_eq!(keys_of(&card), vec![card_key(9)]);
        assert_eq!(Nonce::<Test>::get(&card), 1);
        assert_eq!(CardSpent::<Test>::get(&card), (11, 300));
        System::assert_has_event(
            Event::Carried {
                account: card.clone(),
                carrier: helper.clone(),
                nonce: 0,
            }
            .into(),
        );
        // Both answer at the gate: the card's person and the phone's.
        let who: Vec<_> = spent().into_iter().map(|(who, _)| who).collect();
        assert_eq!(who, vec![helper.clone(), helper.clone(), card.clone()]);
        assert!(Acting::<Test>::get().is_none());
        // Once: the same action again is refused.
        assert_noop!(
            send(&helper, card_call(9, &helper, 0, remark(3))),
            Error::<Test>::BadNonce
        );
        assert_ok!(send(&helper, card_call(9, &helper, 1, remark(1))));
        assert_eq!(Nonce::<Test>::get(&card), 2);
    });
}

#[test]
fn a_card_never_acts_without_the_phone_it_signed_for() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        let other = open_ed(2);
        let signed = card_call(9, &helper, 0, remark(1));
        // Somebody who is no carrier, with the same signature.
        assert_noop!(send(&other, signed), Error::<Test>::NotACarrier);
        // A carrier, with what was signed for somebody else.
        assert_noop!(
            send(&helper, card_call(9, &other, 0, remark(1))),
            Error::<Test>::BadProof
        );
        // By itself, or as a second key of a phone's account: never.
        let key = card_key(9);
        let account = AccountId32::from(account_of(&key));
        let call = remark(1);
        let signature: p256::ecdsa::Signature = phone(9).sign(&challenge(&account, 0, &call));
        let proof = Proof::Card(signature.to_bytes().into());
        assert_noop!(
            Keys::open(
                RuntimeOrigin::none(),
                key,
                Box::new(call.clone()),
                proof.clone()
            ),
            Error::<Test>::OnCard
        );
        assert_ok!(send(&helper, card_call(9, &helper, 0, remark(0))));
        let signature: p256::ecdsa::Signature = phone(9).sign(&challenge(&account, 1, &call));
        assert_noop!(
            Keys::act(
                RuntimeOrigin::none(),
                account.clone(),
                key,
                Box::new(call),
                1,
                Proof::Card(signature.to_bytes().into())
            ),
            Error::<Test>::OnCard
        );
        assert_ok!(act_ed(
            1,
            &helper,
            RuntimeCall::Keys(crate::Call::add_key {
                key: card_key(8),
                possession: proof,
            })
        ));
        assert_eq!(last_result(), Some(Err(Error::<Test>::OnCard.into())));
    });
}

#[test]
fn a_phone_cannot_use_its_own_kind_of_key_as_a_card() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        let victim = open_ed(2);
        let call = remark(1);
        assert_noop!(
            Keys::carry(
                RuntimeOrigin::signed(helper.clone()),
                victim.clone(),
                ed_key(2),
                Box::new(call.clone()),
                1,
                0,
                sign_ed(2, &victim, 1, &call)
            ),
            Error::<Test>::UnknownKey
        );
        // A card for an account that is not its own, open or not.
        for account in [victim, AccountId32::new([5; 32])] {
            let RuntimeCall::Keys(crate::Call::carry { key, proof, .. }) =
                card_call(9, &helper, 0, call.clone())
            else {
                panic!("a carried call");
            };
            assert_noop!(
                Keys::carry(
                    RuntimeOrigin::signed(helper.clone()),
                    account,
                    key,
                    Box::new(call.clone()),
                    0,
                    0,
                    proof
                ),
                Error::<Test>::UnknownKey
            );
        }
    });
}

#[test]
fn a_dishonest_phone_gets_no_more_than_the_limit_of_a_day() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        let card = AccountId32::from(account_of(&card_key(9)));
        assert_ok!(send(&helper, card_call(9, &helper, 0, remark(15))));
        assert_noop!(
            send(&helper, card_call(9, &helper, 1, remark(6))),
            Error::<Test>::CardDayLimit
        );
        assert_ok!(send(&helper, card_call(9, &helper, 1, remark(5))));
        assert_eq!(CardSpent::<Test>::get(&card), (11, 2_000));
        // What moves no money goes on.
        assert_ok!(send(&helper, card_call(9, &helper, 2, remark(0))));
        // The next day begins at zero; a payment that failed does not count.
        advance(86_400);
        let fails = RuntimeCall::System(frame_system::Call::set_heap_pages { pages: 1 });
        assert_ok!(send(&helper, card_call(9, &helper, 3, fails)));
        assert!(matches!(last_result(), Some(Err(_))));
        assert_ok!(send(&helper, card_call(9, &helper, 4, remark(20))));
        assert_eq!(CardSpent::<Test>::get(&card), (12, 2_000));
    });
}

#[test]
fn what_a_card_signed_counts_for_the_next_blocks_only() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        // Made ready for a day to come, or with a block nobody has seen.
        System::set_block_number(200);
        for seen in [0, 99, 150, 200, 201, u32::MAX] {
            let call = card_call_seen(9, &helper, 0, seen, remark(1));
            assert_noop!(send(&helper, call), Error::<Test>::SignedTooEarly);
        }
        let seen = sp_core::H256::repeat_byte(3);
        for block in [99, 100, 199] {
            frame_system::BlockHash::<Test>::insert(block, seen);
        }
        let call = card_call_seen(9, &helper, 0, 99, remark(1));
        assert_noop!(send(&helper, call), Error::<Test>::SignedTooEarly);
        let call = card_call_seen(9, &helper, 0, 100, remark(1));
        // The number of another block beside the signature: no.
        let RuntimeCall::Keys(crate::Call::carry {
            account,
            key,
            call: inner,
            nonce,
            proof,
            ..
        }) = call.clone()
        else {
            panic!("a carried call");
        };
        frame_system::BlockHash::<Test>::insert(150, sp_core::H256::repeat_byte(4));
        assert_noop!(
            Keys::carry(
                RuntimeOrigin::signed(helper.clone()),
                account,
                key,
                inner,
                nonce,
                150,
                proof
            ),
            Error::<Test>::BadProof
        );
        assert_ok!(send(&helper, call));
        assert_ok!(send(&helper, card_call_seen(9, &helper, 1, 199, remark(1))));
    });
}

#[test]
fn cards_off_or_a_call_not_for_cards() {
    new_test_ext().execute_with(|| {
        let helper = open_ed(1);
        let no = RuntimeCall::Keys(crate::Call::claim_home {});
        assert_noop!(
            send(&helper, card_call(9, &helper, 0, no)),
            Error::<Test>::NotForCards
        );
        // A card inside a card's action.
        let inner = card_call(8, &helper, 0, remark(1));
        assert_noop!(
            send(&helper, card_call(9, &helper, 0, inner)),
            Error::<Test>::NestedCall
        );
        // What the gate refuses does not run.
        shut(Some(InvalidTransaction::Custom(1)));
        assert_noop!(
            send(&helper, card_call(9, &helper, 0, remark(1))),
            Error::<Test>::NotLetIn
        );
        shut(None);
        CARDS.with(|c| *c.borrow_mut() = false);
        assert_noop!(
            send(&helper, card_call(9, &helper, 0, remark(1))),
            Error::<Test>::CardsOff
        );
    });
}

#[test]
fn the_app_signs_the_same_for_a_card() {
    new_test_ext().execute_with(|| {
        // The vectors name the phone of the "hardware" part as carrier.
        let v = vectors();
        let call = app_call(&v, "card", "carry_call");
        let carrier: [u8; 32] = hex(v["card"]["carrier"].as_str().unwrap())
            .try_into()
            .unwrap();
        let carrier = AccountId32::new(carrier);
        // Read as meant; the test rules let only key 1 carry.
        assert_noop!(send(&carrier, call), Error::<Test>::NotACarrier);
    });
}
