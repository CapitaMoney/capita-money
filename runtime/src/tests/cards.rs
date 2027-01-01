// Capita Money – runtime of the test chain
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! People without a phone and people without a document on the real chain
//! (task 2.9, ADR 0195): a card with a PIN that a helper's phone carries,
//! and a helper and two others who stand for somebody.

use super::market::{act, cents_of, joins};
use super::*;
use crate::configs::{CardOn, VouchingOn};
use capita_core::types::Amount;
use capita_keys::encoding::carry_challenge;
use p256::ecdsa::signature::Signer;
use pallet_capita_family::Error as FamilyError;
use pallet_capita_keys::Error as KeysError;
use sp_runtime::traits::Dispatchable;

const HELPER: u8 = 41;
const MEMBER: u8 = 42;
const OTHER: u8 = 43;

fn chip(n: u8) -> p256::ecdsa::SigningKey {
    p256::ecdsa::SigningKey::from_slice(&[n; 32]).unwrap()
}

/// The key on card `n` and the account it opens.
fn card(n: u8) -> (DeviceKey, AccountId) {
    let point = chip(n).verifying_key().to_encoded_point(true);
    let key = DeviceKey::Card(point.as_bytes().try_into().unwrap());
    (key, AccountId::from(account_of(&key)))
}

/// Card `n` signs `call` for the phone of `carrier`, whose person sends it.
fn carried(carrier: u8, n: u8, call: impl Into<RuntimeCall>) -> sp_runtime::DispatchResult {
    let call = signed(carrier, n, 0, call);
    send_signed(carrier, n, call)
}

/// What card `n` signs now for its `ahead`-th action from here.
fn signed(
    carrier: u8,
    n: u8,
    ahead: u32,
    call: impl Into<RuntimeCall>,
) -> pallet_capita_keys::Call<Runtime> {
    let call = call.into();
    let (key, account) = card(n);
    let nonce = pallet_capita_keys::Nonce::<Runtime>::get(&account) + ahead;
    let seen = System::block_number() - 1;
    let challenge = carry_challenge(
        &Keys::audience(),
        &account.clone().into(),
        &device(carrier).2.into(),
        nonce,
        System::block_hash(seen).as_fixed_bytes(),
        &sp_io::hashing::blake2_256(&call.encode()),
    );
    let signature: p256::ecdsa::Signature = chip(n).sign(&challenge);
    pallet_capita_keys::Call::carry {
        account,
        key,
        call: Box::new(call),
        nonce,
        seen,
        proof: Proof::Card(signature.to_bytes().into()),
    }
}

fn send_signed(
    carrier: u8,
    n: u8,
    call: pallet_capita_keys::Call<Runtime>,
) -> sp_runtime::DispatchResult {
    let (_, account) = card(n);
    act(carrier, call)?;
    let last = System::events()
        .into_iter()
        .rev()
        .find_map(|e| match e.event {
            crate::RuntimeEvent::Keys(pallet_capita_keys::Event::Acted {
                account: who,
                result,
                ..
            }) if who == account => Some(result),
            _ => None,
        });
    last.expect("the event of the card's action")
}

fn root(call: impl Into<RuntimeCall>) {
    assert_ok!(call.into().dispatch(RuntimeOrigin::root()));
}

fn accredit(n: u8) {
    let (who, accredited) = (device(n).2, true);
    root(pallet_capita_family::Call::accredit { who, accredited });
}

/// A claim about the person behind `who`, without a document.
fn weak(who: &AccountId, serial: u8) -> Claim {
    Claim {
        subject: Capita::id(who.clone()),
        subject_ref: SubjectRef([serial; 32]),
        born: Date::new(1960, 1, 1).ok(),
        ..claim(Charlie, 1, serial, 300)
    }
}

fn vouch(who: &AccountId) -> pallet_capita_family::Call<Runtime> {
    pallet_capita_family::Call::vouch { who: who.clone() }
}

fn cents(who: &AccountId) -> i64 {
    pallet_capita::Balances::<Runtime>::get(Capita::id(who.clone())).cents()
}

fn pay(to: &AccountId, cents: u64) -> pallet_capita::Call<Runtime> {
    pallet_capita::Call::transfer {
        to: to.clone(),
        amount: Amount::from_cents(cents),
    }
}

#[test]
fn a_card_does_nothing_in_the_alpha() {
    new_ext(sp_genesis_builder::LOCAL_TESTNET_RUNTIME_PRESET).execute_with(|| {
        start_block(1, 0);
        joins(HELPER);
        accredit(HELPER);
        assert!(!CardOn::get() && !VouchingOn::get());
        assert_eq!(
            carried(HELPER, 7, pallet_capita::Call::open {}),
            Err(KeysError::<Runtime>::CardsOff.into())
        );
        assert_eq!(
            act(HELPER, vouch(&card(7).1)),
            Err(FamilyError::<Runtime>::VouchingOff.into())
        );
    });
}

#[test]
fn a_person_with_a_card_joins_and_pays_through_a_helpers_phone() {
    dev().execute_with(|| {
        start_block(1, 0);
        CardOn::set(&true);
        joins(HELPER);
        joins(MEMBER);
        let (_, holder) = card(7);
        // A member's phone carries no card; a helper's does.
        assert_eq!(
            carried(MEMBER, 7, pallet_capita::Call::open {}),
            Err(KeysError::<Runtime>::NotACarrier.into())
        );
        accredit(HELPER);
        assert_ok!(carried(HELPER, 7, pallet_capita::Call::open {}));
        // The holder showed a passport to the helper's phone.
        let passport = Claim {
            level: VerificationLevel(capita_rules::alpha::DOCUMENT_LEVEL),
            ..weak(&holder, 7)
        };
        assert_ok!(carried(HELPER, 7, present(passport, None)));
        root(pallet_capita::Call::purchase {
            account: holder.clone(),
            amount: Amount::from_cents(5_000),
        });
        let (had, shop) = (cents(&holder), cents_of(MEMBER));
        let limit = capita_rules::dev_fast::CARD_DAILY_LIMIT_CENTS;
        assert_ok!(carried(HELPER, 7, pay(&device(MEMBER).2, limit)));
        assert_eq!(cents_of(MEMBER), shop + i64::try_from(limit).unwrap());
        assert_eq!(cents(&holder), had - i64::try_from(limit).unwrap());
        assert_eq!(
            carried(HELPER, 7, pay(&device(MEMBER).2, 1)),
            Err(KeysError::<Runtime>::CardDayLimit.into())
        );
        // No vote, no second key, no sale: what a stolen PIN could do for
        // good is not done through the phone of somebody else.
        let remark: RuntimeCall = frame_system::Call::remark { remark: vec![] }.into();
        let close: RuntimeCall = pallet_capita::Call::close {}.into();
        for call in [remark, close] {
            assert_eq!(
                carried(HELPER, 7, call),
                Err(KeysError::<Runtime>::NotForCards.into())
            );
        }
        // The role ends: so does carrying.
        root(pallet_capita_family::Call::accredit {
            who: device(HELPER).2,
            accredited: false,
        });
        assert_eq!(
            carried(HELPER, 7, pallet_capita::Call::claim {}),
            Err(KeysError::<Runtime>::NotACarrier.into())
        );
    });
}

/// A phone that knows the PIN cannot have the card sign for other days.
#[test]
fn what_a_card_signs_counts_for_minutes() {
    dev().execute_with(|| {
        start_block(1, 0);
        CardOn::set(&true);
        joins(HELPER);
        joins(MEMBER);
        accredit(HELPER);
        let holder = card(7).1;
        assert_ok!(carried(HELPER, 7, pallet_capita::Call::open {}));
        let passport = Claim {
            level: VerificationLevel(capita_rules::alpha::DOCUMENT_LEVEL),
            ..weak(&holder, 7)
        };
        assert_ok!(carried(HELPER, 7, present(passport, None)));
        root(pallet_capita::Call::purchase {
            account: holder,
            amount: Amount::from_cents(5_000),
        });
        let to = device(MEMBER).2;
        let [now, later] = [0, 1].map(|ahead| signed(HELPER, 7, ahead, pay(&to, 100)));
        assert_ok!(send_signed(HELPER, 7, now));
        end_block();
        let late = 1 + crate::configs::CardSignedFor::get();
        System::set_block_number(late - 1);
        start_block(late, DAY);
        let had = cents_of(MEMBER);
        assert_eq!(
            send_signed(HELPER, 7, later),
            Err(KeysError::<Runtime>::SignedTooEarly.into())
        );
        assert_eq!(cents_of(MEMBER), had);
        assert_ok!(carried(HELPER, 7, pay(&to, 100)));
    });
}

#[test]
fn a_person_without_a_document_joins_when_others_stand_for_them() {
    dev().execute_with(|| {
        start_block(1, 0);
        CardOn::set(&true);
        VouchingOn::set(&true);
        for n in [HELPER, MEMBER, OTHER] {
            joins(n);
        }
        accredit(HELPER);
        let (_, holder) = card(7);
        assert_ok!(carried(HELPER, 7, pallet_capita::Call::open {}));
        for n in [HELPER, MEMBER] {
            assert_ok!(act(n, vouch(&holder)));
        }
        assert_eq!(
            act(MEMBER, vouch(&holder)),
            Err(FamilyError::<Runtime>::AlreadyVouched.into())
        );
        assert_eq!(
            carried(HELPER, 7, present(weak(&holder, 7), None)),
            Err(pallet_capita_credential::Error::<Runtime>::NotVouched.into())
        );
        assert_ok!(act(OTHER, vouch(&holder)));
        assert_ok!(carried(HELPER, 7, present(weak(&holder, 7), None)));
        assert_eq!(crate::family::level(&holder), 1);
        // The next check asks nobody again; another person key is refused,
        // and so is being a year older all at once.
        let older = Claim {
            serial: Serial([10; 16]),
            born: Date::new(1959, 1, 1).ok(),
            ..weak(&holder, 7)
        };
        assert_eq!(
            carried(HELPER, 7, present(older, None)),
            Err(pallet_capita_credential::Error::<Runtime>::NotVouched.into())
        );
        assert!(carried(HELPER, 7, present(weak(&holder, 8), None)).is_err());
        let next = Claim {
            serial: Serial([9; 16]),
            ..weak(&holder, 7)
        };
        assert_ok!(carried(HELPER, 7, present(next, None)));
    });
}

/// Card 7 holds the account of a person others stand for; card 8 has an
/// account and asks for it, with a claim that names no document.
fn a_new_card_is_asked_for() -> (AccountId, AccountId) {
    start_block(1, 0);
    CardOn::set(&true);
    VouchingOn::set(&true);
    for n in [HELPER, MEMBER, OTHER] {
        joins(n);
    }
    accredit(HELPER);
    let (old, new) = (card(7).1, card(8).1);
    assert_ok!(carried(HELPER, 7, pallet_capita::Call::open {}));
    for n in [HELPER, MEMBER, OTHER] {
        assert_ok!(act(n, vouch(&old)));
    }
    assert_ok!(carried(HELPER, 7, present(weak(&old, 7), None)));
    end_block();

    start_block(2, DAY);
    assert_ok!(carried(HELPER, 8, pallet_capita::Call::open {}));
    let again = Claim {
        serial: Serial([9; 16]),
        ..weak(&new, 7)
    };
    // Others stand for the person with the new card again.
    for n in [HELPER, MEMBER, OTHER] {
        assert_ok!(act(n, vouch(&new)));
    }
    let bytes = claim_bytes(&Credential::audience(), &again);
    let signature = capita_credential::types::Signature::Ed25519(issuer_key().sign(&bytes).0);
    let ask = pallet_capita_credential::Call::request_move {
        claim: again,
        signature,
        name: None,
    };
    assert_ok!(carried(HELPER, 8, ask));
    end_block();
    (old, new)
}

#[test]
fn a_vouched_person_moves_to_a_new_card() {
    dev().execute_with(|| {
        let (old, new) = a_new_card_is_asked_for();
        start_block(3, 60 * DAY);
        let take = pallet_capita_credential::Call::complete_move { from: old.clone() };
        assert_ok!(carried(HELPER, 8, take));
        assert_eq!(crate::family::level(&new), 1);
        assert!(pallet_capita_family::Vouched::<Runtime>::contains_key(&new));
        assert!(!pallet_capita_family::Vouched::<Runtime>::contains_key(
            &old
        ));
    });
}

/// A document answers a move somebody asked for without one.
#[test]
fn a_document_ends_the_move_asked_for_without_one() {
    dev().execute_with(|| {
        let (old, new) = a_new_card_is_asked_for();
        start_block(3, 2 * DAY);
        let document = VerificationLevel(capita_rules::alpha::DOCUMENT_LEVEL);
        let passport = Claim {
            serial: Serial([10; 16]),
            level: document,
            ..weak(&old, 7)
        };
        assert_ok!(carried(HELPER, 7, present(passport, None)));
        assert!(!pallet_capita_credential::Moves::<Runtime>::contains_key(
            &old
        ));
        assert!(!pallet_capita_credential::MoveOf::<Runtime>::contains_key(
            &new
        ));
        assert_eq!(crate::family::level(&old), document.0);
        end_block();
    });
}

/// `app/features/helper/chain.js` reads these bytes, written here.
#[test]
fn the_app_reads_cards_and_words_as_the_runtime_wrote_them() {
    use pallet_capita_family::{FamilyOf, Helpers, Vouched, Words};
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let mut made = serde_json::Value::Null;
    dev().execute_with(|| {
        start_block(1, 0);
        VouchingOn::set(&true);
        for n in [HELPER, MEMBER] {
            joins(n);
        }
        accredit(HELPER);
        let (who, helper, member) = (card(7).1, device(HELPER).2, device(MEMBER).2);
        for n in [HELPER, MEMBER] {
            assert_ok!(act(n, vouch(&who)));
        }
        let (day, paid) = (20_819_u32, 1_250_u64);
        pallet_capita_keys::CardSpent::<Runtime>::insert(&who, (day, paid));
        let words = Words::<Runtime>::get(&who);
        let (realm, subject) = (capita_credential::types::Realm(0x0102_0304), SubjectRef([0x33; 32]));
        let service = capita_credential::types::Issuer {
            realm,
            ..crate::genesis_config_presets::dev_issuer()
        };
        let read = |key: Vec<u8>| {
            let value = sp_io::storage::get(&key).unwrap();
            serde_json::json!({ "key": hex(&key), "value": hex(&value) })
        };
        made = serde_json::json!({
            "note": "Written by runtime/src/tests/cards.rs (the_app_reads_cards_and_words). Do not edit.",
            "who": hex(who.as_ref()),
            "helper": hex(helper.as_ref()),
            "member": hex(member.as_ref()),
            "family": read(FamilyOf::<Runtime>::hashed_key_for(&helper)),
            "helpers": read(Helpers::<Runtime>::hashed_key_for(&helper)),
            "until": Helpers::<Runtime>::get(&helper).unwrap(),
            "words": read(Words::<Runtime>::hashed_key_for(&who)),
            "said": words.iter().map(|w| serde_json::json!({
                "by": hex(w.by.as_ref()), "at": w.at, "helper": w.helper,
            })).collect::<Vec<_>>(),
            "barred": hex(&pallet_capita_family::Barred::<Runtime>::hashed_key_for(&member)),
            "vouched": hex(&Vouched::<Runtime>::hashed_key_for(&who)),
            "cardSpent": read(pallet_capita_keys::CardSpent::<Runtime>::hashed_key_for(&who)),
            "spent": { "day": day, "cents": paid },
            "vouch": hex(&RuntimeCall::from(vouch(&who)).encode()),
            // How the ledger numbers a person, and where it says whose account it is.
            "service": { "realm": realm.0, "value": hex(&service.encode()) },
            "person": {
                "subjectRef": hex(&subject.0),
                "key": hex(&pallet_capita::PersonAccount::<Runtime>::hashed_key_for(
                    capita_credential::check::person_id::<pallet_capita_credential::HostCrypto>(realm, &subject),
                )),
            },
        });
    });
    let made = serde_json::to_string_pretty(&made).unwrap() + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../app/tests/card-vectors.json"
    );
    if std::env::var_os("CAPITA_WRITE_VECTORS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    assert!(
        std::fs::read_to_string(path).is_ok_and(|kept| kept == made),
        "app/tests/card-vectors.json is not what the runtime writes now: CAPITA_WRITE_VECTORS=1 cargo test -p capita-runtime the_app_reads_cards"
    );
}
