// Capita Money – capita-issuer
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

//! The identity service, from a checked person to a claim the chain
//! accepts: new persons, the same person again, a lost key, a new secret, a
//! new name, namesakes, age, tickets – and the same through its interface,
//! with a Challenger service played by the test.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeSet;
use std::io::{BufReader, Write};
use std::net::TcpStream;

use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use capita_core::attributes::VerificationLevel;
use capita_core::types::{Duration, Timestamp};
use capita_credential::check::{check_claim, person_id, Crypto};
use capita_credential::types::{
    Audience, Issuer, IssuerId, IssuerStatus, PublicKey, Realm, Signature, SubjectRef,
};
use capita_http::{Lane, Refused, Request as Asked, Response, Rule, Server, Service as Serves};
use capita_issuer::checks::{full_name, Challenger, ChallengerConfig, Stated};
use capita_issuer::config::Config;
use capita_issuer::http::App;
use capita_issuer::issue::{
    child_account, Action, Issued, Payment, Person, Refusal, Request, Rules, Service, Settings,
    VIA_PARENT,
};
use capita_issuer::namesake::{FileNamesakes, Namesakes, Verdict};
use capita_issuer::store::{FileStore, MemoryStore, Store};
use capita_issuer::{hex, unhex_n};
use capita_person_key::canonical::{Basis, Date, Name};
use capita_person_key::LocalKey;
use capita_rulefile::RuleSet;
use serde_json::{json, Value};

const NOW: u64 = 1_794_614_400; // 2026-11-14
const YEAR: u64 = 365 * 86_400;
const AUDIENCE: Audience = Audience([7; 32]);

/// The first second of a day.
fn day(text: &str) -> u64 {
    let date = Date::parse(text).unwrap();
    let date = capita_core::types::Date::new(date.year(), date.month(), date.day()).unwrap();
    u64::from(date.day_number().unwrap()) * 86_400
}

/// The host side: what a chain does with a signature and a hash.
struct Host;

impl Crypto for Host {
    fn verify(key: &PublicKey, message: &[u8], signature: &Signature) -> bool {
        match (key, signature) {
            (PublicKey::Ed25519(key), Signature::Ed25519(signature)) => {
                ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| {
                    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(signature))
                        .is_ok()
                })
            }
            _ => false,
        }
    }

    fn hash(data: &[u8]) -> [u8; 32] {
        Blake2b::<U32>::digest(data).into()
    }
}

fn rules(basis: Basis) -> Rules {
    Rules {
        basis,
        minimum_age: 0,
        validity: YEAR,
        claim_min: 0,
        renew_window: 0,
        sessions_per_day: 0,
        level: 1,
        face_dedup: false,
        child_level: 1,
        own_check_from_age: 14,
        parent_check_until_age: 18,
        vouching: false,
    }
}

fn settings(basis: Basis) -> Settings {
    Settings {
        audience: AUDIENCE,
        issuer: IssuerId(0),
        rules: rules(basis),
        payment: Payment::Off,
        allow_name_change: true,
    }
}

fn service(settings: Settings) -> Service<LocalKey, MemoryStore> {
    let key = LocalKey::from_secret(&[1; 32]).unwrap();
    Service::new(settings, key, vec![], &[2; 32], MemoryStore::default())
}

fn person(family: &str, given: &str, born: &str) -> Person {
    Person::NameBirthdate {
        name: Name {
            family: family.into(),
            given: given.into(),
        },
        born: Date::parse(born).unwrap(),
        place_of_birth: None,
    }
}

fn born_in(family: &str, given: &str, born: &str, place: &str) -> Person {
    match person(family, given, born) {
        Person::NameBirthdate { name, born, .. } => Person::NameBirthdate {
            name,
            born,
            place_of_birth: Some(place.into()),
        },
        other => other,
    }
}

fn request(account: u8, person: Person) -> Request {
    Request {
        check: None,
        account: [account; 32],
        person,
        proof: "test".into(),
        former: None,
        ticket: None,
        helper: None,
        face: None,
        before: None,
        child: false,
    }
}

/// The same from somebody who says they had an account before.
fn had_one(account: u8, person: Person) -> Request {
    Request {
        before: Some(true),
        ..request(account, person)
    }
}

/// The same from somebody who says they never had one.
fn had_none(account: u8, person: Person) -> Request {
    Request {
        before: Some(false),
        ..request(account, person)
    }
}

/// The entry the chain lists for the service, and the check it runs.
fn accepted(public_key: [u8; 32], issued: &Issued, now: u64) -> bool {
    let issuer = Issuer {
        did: b"did:web:id.example.org".to_vec(),
        keys: vec![PublicKey::Ed25519(public_key)],
        realm: Realm(1),
        max_level: VerificationLevel(1),
        residence: false,
        attributes: vec![],
        max_validity: Some(Duration::from_secs(YEAR)),
        status: IssuerStatus::Active,
    };
    check_claim::<Host>(
        &issued.claim,
        &Signature::Ed25519(issued.signature),
        IssuerId(0),
        &issuer,
        &AUDIENCE,
        Timestamp::from_secs(now),
    )
    .is_ok()
}

#[test]
fn a_checked_person_gets_a_claim_the_chain_accepts_and_the_service_forgets() {
    let mut service = service(settings(Basis::NameBirthdate));
    let zoe = person("Müller", "Zoë Anna", "1990-07-04");
    let issued = service.issue(request(1, zoe.clone()), NOW).unwrap();
    assert_eq!(issued.action, Action::Present);
    assert_eq!(issued.claim.subject.0, [1; 32]);
    assert_eq!(issued.claim.level, VerificationLevel(1));
    assert_eq!(issued.claim.replaces, None);
    assert_eq!(
        issued.claim.expires_at,
        Some(Timestamp::from_secs(day("2027-07-06")))
    );
    // the date of birth is stated: the ledger issues money by age
    assert_eq!(
        issued.claim.born,
        Some(capita_core::types::Date::new(1990, 7, 4).unwrap())
    );
    assert!(accepted(service.public_key(), &issued, NOW + 60));
    // also on a chain whose clock runs a little late
    assert!(accepted(service.public_key(), &issued, NOW - 240));
    // signed for this chain and no other
    assert!(!{
        let mut elsewhere = issued.clone();
        elsewhere.claim.subject.0 = [9; 32];
        accepted(service.public_key(), &elsewhere, NOW + 60)
    });
    // what is kept: key, account, number, day, kind of proof – no name
    let record = service.store().by_account(&hex(&[1; 32])).unwrap();
    assert_eq!(record.person, hex(&issued.claim.subject_ref.0));
    assert_eq!((record.issued_at, record.proof.as_str()), (NOW, "test"));
    let kept = serde_json::to_string(&record).unwrap().to_lowercase();
    for word in ["müller", "muller", "muler", "zo", "1990", "0704"] {
        assert!(!kept.contains(word), "{word} in {kept}");
    }
    // the same person a year later, spelled as another document spells
    // them: the same key, a new number
    let again = service
        .issue(
            request(1, person("MUELLER", "ZOE", "1990-07-04")),
            NOW + YEAR,
        )
        .unwrap();
    assert_eq!(again.action, Action::Present);
    assert_eq!(again.claim.subject_ref, issued.claim.subject_ref);
    assert_ne!(again.claim.serial, issued.claim.serial);
    // somebody else: another key
    let other = service
        .issue(request(2, person("Müller", "Zoë", "1990-07-05")), NOW)
        .unwrap();
    assert_ne!(other.claim.subject_ref, issued.claim.subject_ref);
    assert_eq!(service.store().count, 3);
}

#[test]
fn a_person_with_a_new_key_is_told_to_move_the_account() {
    let mut service = service(settings(Basis::NameBirthdate));
    let zoe = || person("Müller", "Zoë", "1990-07-04");
    let first = service.issue(request(1, zoe()), NOW).unwrap();
    // the key of account 1 is lost; verified again for account 2
    // the service asks first: it may be a namesake
    assert_eq!(
        service.issue(request(2, zoe()), NOW + 86_400),
        Err(Refusal::AskBefore)
    );
    let second = service.issue(had_one(2, zoe()), NOW + 86_400).unwrap();
    assert_eq!(second.action, Action::Move { from: [1; 32] });
    assert_eq!(second.claim.subject.0, [2; 32]);
    assert_eq!(second.claim.subject_ref, first.claim.subject_ref);
    assert!(accepted(service.public_key(), &second, NOW + 86_400));
    // from now on account 2 is the account of the person
    let third = service.issue(request(2, zoe()), NOW + YEAR).unwrap();
    assert_eq!(third.action, Action::Present);
    // an account of one person is never verified for another
    assert_eq!(
        service.issue(request(2, person("Kim", "Min", "1980-01-01")), NOW + YEAR),
        Err(Refusal::AccountOfAnotherPerson)
    );
}

#[test]
fn a_new_secret_or_a_new_name_keeps_the_account() {
    // The secret of the person keys was replaced: [1; 32] is the old one.
    let mut old = service(settings(Basis::NameBirthdate));
    let zoe = || person("Müller", "Zoë", "1990-07-04");
    let before = old.issue(request(1, zoe()), NOW).unwrap();
    let mut store = MemoryStore::default();
    store
        .record(old.store().by_account(&hex(&[1; 32])).unwrap())
        .unwrap();
    let mut service = Service::new(
        settings(Basis::NameBirthdate),
        LocalKey::from_secret(&[5; 32]).unwrap(),
        vec![LocalKey::from_secret(&[1; 32]).unwrap()],
        &[2; 32],
        store,
    );
    let after = service.issue(request(1, zoe()), NOW + YEAR).unwrap();
    assert_eq!(after.action, Action::Present);
    assert_ne!(after.claim.subject_ref, before.claim.subject_ref);
    assert_eq!(after.claim.replaces, Some(before.claim.subject_ref));
    // on the chain the two keys are one person from now on
    assert_ne!(
        person_id::<Host>(Realm(1), &after.claim.subject_ref),
        person_id::<Host>(Realm(1), &before.claim.subject_ref)
    );
    // next year it is said again: whether this claim ever reached the chain,
    // the service does not learn
    let later = service.issue(request(1, zoe()), NOW + 2 * YEAR).unwrap();
    assert_eq!(
        (later.claim.subject_ref, later.claim.replaces),
        (after.claim.subject_ref, Some(before.claim.subject_ref))
    );
    // verified under the old secret, key lost, back under the new one:
    // a move, and the claim names the key the old account is bound to
    let kim = || person("Kim", "Min", "1980-01-01");
    let mut old = self::service(settings(Basis::NameBirthdate));
    let kim_before = old.issue(request(3, kim()), NOW).unwrap();
    let mut store = MemoryStore::default();
    store
        .record(old.store().by_account(&hex(&[3; 32])).unwrap())
        .unwrap();
    let mut service = Service::new(
        settings(Basis::NameBirthdate),
        LocalKey::from_secret(&[5; 32]).unwrap(),
        vec![LocalKey::from_secret(&[1; 32]).unwrap()],
        &[2; 32],
        store,
    );
    let moved = service.issue(had_one(4, kim()), NOW + YEAR).unwrap();
    assert_eq!(moved.action, Action::Move { from: [3; 32] });
    assert_eq!(moved.claim.replaces, Some(kim_before.claim.subject_ref));

    // A new name: the person states the former one.
    let mut service = self::service(settings(Basis::NameBirthdate));
    let maiden = service.issue(request(1, zoe()), NOW).unwrap();
    let married = || person("Schmidt", "Zoë", "1990-07-04");
    let mut ask = request(1, married());
    ask.former = Some(zoe());
    let renamed = service.issue(ask, NOW + YEAR).unwrap();
    assert_eq!(renamed.action, Action::Present);
    assert_eq!(renamed.claim.replaces, Some(maiden.claim.subject_ref));
    // a former name that is not what this account is bound to, another
    // birthday, or a service that does not take former names: refused
    let mut wrong = request(1, person("Meier", "Zoë", "1990-07-04"));
    wrong.former = Some(person("Huber", "Zoë", "1990-07-04"));
    assert_eq!(
        service.issue(wrong, NOW + YEAR),
        Err(Refusal::FormerDataUnknown)
    );
    let mut other_day = request(1, person("Meier", "Zoë", "1991-07-04"));
    other_day.former = Some(married());
    assert_eq!(
        service.issue(other_day, NOW + YEAR),
        Err(Refusal::FormerDataUnknown)
    );
    let mut strict = self::service(Settings {
        allow_name_change: false,
        ..settings(Basis::NameBirthdate)
    });
    strict.issue(request(1, zoe()), NOW).unwrap();
    let mut ask = request(1, married());
    ask.former = Some(zoe());
    assert_eq!(
        strict.issue(ask, NOW + YEAR),
        Err(Refusal::FormerDataUnknown)
    );
    // without stating the former name the account is somebody else's
    assert_eq!(
        strict.issue(request(1, married()), NOW + YEAR),
        Err(Refusal::AccountOfAnotherPerson)
    );
}

#[test]
fn namesakes_born_the_same_day_are_two_people_if_a_further_fact_differs() {
    let mut service = service(settings(Basis::NameBirthdate));
    let seoul = || born_in("Kim", "Min", "1990-07-04", "Seoul");
    let busan = || born_in("Kim", "Min", "1990-07-04", "Busan");
    let first = service.issue(request(1, seoul()), NOW).unwrap();
    let second = service.issue(request(2, busan()), NOW).unwrap();
    assert_eq!(second.action, Action::Present);
    assert_ne!(second.claim.subject_ref, first.claim.subject_ref);
    // each of them is found again
    let again = service.issue(request(2, busan()), NOW + YEAR).unwrap();
    assert_eq!(
        (again.action, again.claim.subject_ref),
        (Action::Present, second.claim.subject_ref)
    );
    let again = service.issue(request(1, seoul()), NOW + YEAR).unwrap();
    assert_eq!(
        (again.action, again.claim.subject_ref),
        (Action::Present, first.claim.subject_ref)
    );
    // without the further fact the data fit both: a person decides
    assert!(matches!(
        service.issue(had_one(3, person("Kim", "Min", "1990-07-04")), NOW),
        Err(Refusal::HeldNamesake { .. })
    ));
    // the service tells four apart, not more
    for (account, place) in [(4, "Daegu"), (5, "Incheon")] {
        service
            .issue(
                request(account, born_in("Kim", "Min", "1990-07-04", place)),
                NOW,
            )
            .unwrap();
    }
    assert_eq!(
        service.issue(
            request(6, born_in("Kim", "Min", "1990-07-04", "Ulsan")),
            NOW
        ),
        Err(Refusal::TooManyNamesakes)
    );
}

#[test]
fn a_namesake_never_takes_a_strangers_account() {
    let mut service = service(settings(Basis::NameBirthdate));
    let kim = || person("Kim", "Min", "1990-07-04");
    let (one, two, three) = (hex(&[1; 32]), hex(&[2; 32]), hex(&[3; 32]));
    let first = service.issue(request(1, kim()), NOW).unwrap();
    // another Min Kim, born the same day: held, nothing issued
    let held = Err(Refusal::HeldNamesake {
        contact: "the association".into(),
    });
    assert_eq!(service.issue(had_none(2, kim()), NOW), held);
    assert_eq!(service.issue(had_none(2, kim()), NOW + 9), held);
    assert_eq!(service.store().count, 1);
    let cases = service.namesakes().open_cases().unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(
        (&cases[0].account, &cases[0].others),
        (&two, &vec![one.clone()])
    );
    assert_eq!(service.namesake_cases_of(&kim()).unwrap(), cases);
    let other = person("Lee", "Min", "1990-07-04");
    assert!(service.namesake_cases_of(&other).unwrap().is_empty());
    // the board: two people – an account of their own, and their own key
    assert!(service.namesakes_mut().decide(&two, None, NOW).unwrap());
    assert!(!service.namesakes_mut().decide(&two, None, NOW).unwrap());
    let second = service.issue(request(2, kim()), NOW).unwrap();
    assert_eq!(second.action, Action::Present);
    assert_ne!(second.claim.subject_ref, first.claim.subject_ref);
    // each is found again by the account, without a question
    for (account, key) in [(1, first.claim.subject_ref), (2, second.claim.subject_ref)] {
        let again = service.issue(request(account, kim()), NOW + YEAR).unwrap();
        assert_eq!(
            (again.action, again.claim.subject_ref),
            (Action::Present, key)
        );
    }
    // one of the two loses the phone: "yes" is not enough, it could be
    // either account; the board says which
    assert!(matches!(
        service.issue(had_one(3, kim()), NOW + YEAR),
        Err(Refusal::HeldNamesake { .. })
    ));
    let stranger = hex(&[9; 32]);
    assert!(!service
        .namesakes_mut()
        .decide(&three, Some(&stranger), NOW)
        .unwrap());
    assert!(service
        .namesakes_mut()
        .decide(&three, Some(&two), NOW)
        .unwrap());
    let moved = service.issue(request(3, kim()), NOW + YEAR).unwrap();
    assert_eq!(moved.action, Action::Move { from: [2; 32] });
    assert_eq!(moved.claim.subject_ref, second.claim.subject_ref);
}

#[test]
fn the_list_of_namesakes_is_shared_by_service_and_board() {
    let dir = std::env::temp_dir().join(format!("capita-namesakes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("namesakes.jsonl");
    let (mut service, mut board) = (FileNamesakes::new(&path), FileNamesakes::new(&path));
    assert!(board.open_cases().unwrap().is_empty());
    let others = ["b".to_owned(), "c".to_owned()];
    service.hold("a", &others, 5).unwrap();
    service.hold("a", &others, 6).unwrap();
    assert_eq!(board.open_cases().unwrap().len(), 1);
    assert_eq!(board.open_cases().unwrap()[0].opened, 5);
    assert_eq!(service.verdict("a", "b").unwrap(), None);
    assert!(board.decide("a", Some("b"), 7).unwrap());
    assert_eq!(service.verdict("a", "b").unwrap(), Some(Verdict::Same));
    assert_eq!(service.verdict("a", "c").unwrap(), Some(Verdict::Different));
    assert_eq!(service.verdict("b", "a").unwrap(), None);
    assert!(service.open_cases().unwrap().is_empty());
    // a line nobody wrote is an error, never "no verdict"
    std::fs::write(&path, "nonsense\n").unwrap();
    assert!(service.verdict("a", "b").is_err() && service.hold("a", &others, 8).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_claim_runs_to_the_day_after_a_birthday_three_months_away() {
    const DAY: u64 = 86_400;
    let end = |born: &str, on: &str| {
        let mut rules = rules(Basis::NameBirthdate);
        rules.claim_min = 90 * DAY;
        rules.own_check_from_age = 0;
        let mut service = service(Settings {
            rules,
            ..settings(Basis::NameBirthdate)
        });
        let now = day(on) + 5 * 3_600;
        let issued = service.issue(request(1, person("A", "B", born)), now);
        issued.unwrap().claim.expires_at.unwrap().secs()
    };
    // to the end of the day after the birthday
    assert_eq!(end("1990-07-04", "2027-01-15"), day("2027-07-06"));
    // exactly 90 days away counts, 89 do not
    assert_eq!(end("1990-07-04", "2027-04-05"), day("2027-07-06"));
    assert_eq!(end("1990-07-04", "2027-04-06"), day("2028-07-06"));
    // over the turn of the year, on the day itself, and a newborn
    assert_eq!(end("1990-02-01", "2027-12-01"), day("2029-02-03"));
    assert_eq!(end("1990-07-04", "2027-07-04"), day("2028-07-06"));
    assert_eq!(end("2027-07-01", "2027-07-04"), day("2028-07-03"));
    // 29 February is 1 March in other years
    assert_eq!(end("2000-02-29", "2027-06-01"), day("2028-03-02"));
    assert_eq!(end("2000-02-29", "2026-06-01"), day("2027-03-03"));
    // never longer than the chain allows
    let set = RuleSet::from_toml(include_str!("../../../rules/alpha.toml")).unwrap();
    let longest = set.longest_claim().secs();
    for start in (0..800).step_by(7) {
        let mut rules = rules(Basis::NameBirthdate);
        rules.claim_min = set.identity.claim_min.value.0.secs();
        let mut service = service(Settings {
            rules,
            ..settings(Basis::NameBirthdate)
        });
        let now = day("2027-01-01") + start * DAY;
        let issued = service
            .issue(request(1, person("A", "B", "2000-02-29")), now)
            .unwrap();
        let holds = issued.claim.expires_at.unwrap().secs() - now;
        assert!(holds >= 90 * DAY && holds <= longest, "{start}: {holds}");
    }
}

#[test]
fn rules_from_the_rules_file_decide_basis_and_age() {
    // the rules file of this repository
    let set =
        capita_rulefile::RuleSet::from_toml(include_str!("../../../rules/alpha.toml")).unwrap();
    let from_file = Rules::from_set(&set, None).unwrap();
    assert_eq!(
        from_file.validity,
        set.identity.membership_period.value.0.secs()
    );
    assert!(Rules::from_set(&set, Some(0)).is_err() && Rules::from_set(&set, Some(200)).is_err());

    // another basis than the check established
    let mut by_address = service(settings(Basis::NameAddress));
    assert_eq!(
        by_address.issue(request(1, person("Müller", "Zoë", "1990-07-04")), NOW),
        Err(Refusal::WrongBasis)
    );
    let at = |street: &str| Person::NameAddress {
        name: full_name("Zoë Anna Müller"),
        country: "DE".into(),
        postcode: "79106".into(),
        street: street.into(),
    };
    let first = by_address
        .issue(request(1, at("Fendrichstraße 12")), NOW)
        .unwrap();
    let again = by_address
        .issue(request(1, at("Fendrichstr. 12")), NOW + YEAR)
        .unwrap();
    assert_eq!(again.claim.subject_ref, first.claim.subject_ref);
    // … which is where this basis ends: after a move the person is new
    let moved = by_address
        .issue(request(2, at("Hauptstraße 1")), NOW + YEAR)
        .unwrap();
    assert_eq!(moved.action, Action::Present);

    // a minimum age
    let mut adults = service(Settings {
        rules: Rules {
            minimum_age: 18,
            ..rules(Basis::NameBirthdate)
        },
        ..settings(Basis::NameBirthdate)
    });
    assert_eq!(
        adults.issue(request(1, person("Kim", "Min", "2008-11-15")), NOW),
        Err(Refusal::TooYoung)
    );
    assert!(adults
        .issue(request(1, person("Kim", "Min", "2008-11-14")), NOW)
        .is_ok());
    let mut by_document = service(Settings {
        rules: Rules {
            minimum_age: 18,
            ..rules(Basis::Document)
        },
        ..settings(Basis::Document)
    });
    let passport = |born| Person::Document {
        state: "DEU".into(),
        kind: "P".into(),
        number: "C01X00T47".into(),
        born,
    };
    assert_eq!(
        by_document.issue(request(1, passport(None)), NOW),
        Err(Refusal::AgeUnknown)
    );
    assert!(by_document
        .issue(
            request(1, passport(Some(Date::parse("1990-07-04").unwrap()))),
            NOW
        )
        .is_ok());
    // nothing to make a key from
    assert!(matches!(
        service(settings(Basis::NameBirthdate))
            .issue(request(1, person("李", "Zoë", "1990-07-04")), NOW),
        Err(Refusal::Data(_))
    ));
}

#[test]
fn a_ticket_pays_one_verification() {
    let tickets: BTreeSet<String> = ["T-1", "T-2"].into_iter().map(String::from).collect();
    let mut service = service(Settings {
        payment: Payment::Tickets {
            codes: tickets,
            doors: vec![],
        },
        ..settings(Basis::NameBirthdate)
    });
    let with = |account, ticket: Option<&str>| Request {
        ticket: ticket.map(String::from),
        ..request(account, person("Kim", "Min", "1980-01-01"))
    };
    assert_eq!(service.issue(with(1, None), NOW), Err(Refusal::NotPaid));
    assert_eq!(
        service.issue(with(1, Some("T-9")), NOW),
        Err(Refusal::NotPaid)
    );
    assert_eq!(service.store().count, 0);
    assert!(service.issue(with(1, Some("T-1")), NOW).is_ok());
    assert_eq!(
        service.issue(with(1, Some("T-1")), NOW + YEAR),
        Err(Refusal::NotPaid)
    );
    assert!(service.issue(with(1, Some("T-2")), NOW + YEAR).is_ok());
}

#[test]
fn a_ticket_of_a_euro_door_pays_one_verification() {
    use capita_door::encoding::{ticket_bytes, ticket_text};
    use capita_door::types::{Audience as Host, DoorId, DoorSignature, Ticket, TicketSerial};
    use ed25519_dalek::Signer as _;
    let door = ed25519_dalek::SigningKey::from_bytes(b"capita-money development door!!!");
    let ticket = |serial: u8, key: &ed25519_dalek::SigningKey, host: [u8; 32]| {
        let t = Ticket {
            door: DoorId(0),
            serial: TicketSerial([serial; 16]),
        };
        let s = DoorSignature(key.sign(&ticket_bytes(&Host(host), &t)).to_bytes());
        ticket_text(&t, &s)
    };
    let mut service = service(Settings {
        payment: Payment::Tickets {
            codes: BTreeSet::new(),
            doors: vec![(DoorId(0), door.verifying_key().to_bytes())],
        },
        ..settings(Basis::NameBirthdate)
    });
    let with = |account, ticket: &str| Request {
        ticket: Some(ticket.to_owned()),
        ..request(account, person("Kim", "Min", "1980-01-01"))
    };
    let good = ticket(1, &door, AUDIENCE.0);
    // for another chain, or signed by another key: no payment
    let other_chain = ticket(2, &door, [8; 32]);
    assert_eq!(
        service.issue(with(1, &other_chain), NOW),
        Err(Refusal::NotPaid)
    );
    let stranger = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
    assert_eq!(
        service.issue(with(1, &ticket(3, &stranger, AUDIENCE.0)), NOW),
        Err(Refusal::NotPaid)
    );
    // once, in whatever letters
    assert!(service.issue(with(1, &good.to_uppercase()), NOW).is_ok());
    assert_eq!(
        service.issue(with(1, &good), NOW + YEAR),
        Err(Refusal::NotPaid)
    );
    assert!(service
        .issue(with(1, &ticket(4, &door, AUDIENCE.0)), NOW + YEAR)
        .is_ok());
    // one check at the front desk (ADR 0056) judged twice, because the power
    // failed in between: paid once, and told the same thing
    let checked = |account, serial, check: &str, before| Request {
        check: Some(check.into()),
        before: Some(before),
        ..with(account, &ticket(serial, &door, AUDIENCE.0))
    };
    let first = service
        .issue(checked(2, 5, "aa", true), NOW + YEAR)
        .unwrap();
    assert!(matches!(first.action, Action::Move { from } if from == [1; 32]));
    let again = service
        .issue(checked(2, 5, "aa", true), NOW + YEAR)
        .unwrap();
    assert_eq!(again.action, first.action);
    assert_eq!(again.claim.subject_ref, first.claim.subject_ref);
    // another check does not come free
    assert_eq!(
        service.issue(checked(2, 5, "bb", true), NOW + YEAR),
        Err(Refusal::NotPaid)
    );
}

#[test]
fn a_revocation_is_signed_for_the_chain() {
    let service = service(settings(Basis::NameBirthdate));
    let (revocation, signature) = service.revoke([9; 16]);
    let issuer = Issuer {
        did: b"did:web:id.example.org".to_vec(),
        keys: vec![PublicKey::Ed25519(service.public_key())],
        realm: Realm(1),
        max_level: VerificationLevel(1),
        residence: false,
        attributes: vec![],
        max_validity: None,
        status: IssuerStatus::Active,
    };
    assert!(capita_credential::check::check_revocation::<Host>(
        &revocation,
        &Signature::Ed25519(signature),
        IssuerId(0),
        &issuer,
        &AUDIENCE
    )
    .is_ok());
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("capita-issuer-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_configured_service_remembers_across_restarts() {
    let dir = temp("config");
    let write = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).unwrap();
        dir.join(name)
    };
    write("seed.hex", &hex(&[2; 32]));
    write("secret.hex", &format!("0x{}\n", hex(&[1; 32])));
    write("tickets.txt", "# sponsored\nT-1\n\nT-2\n");
    let rules = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let config = write(
        "issuer.toml",
        &format!(
            "listen = \"127.0.0.1:0\"\nrules = {rules:?}\nstore = {store:?}\n\
             [host]\naudience = \"0x{audience}\"\nissuer = 0\n\
             [keys]\nsigning_seed_file = {seed:?}\nperson_key_secret_file = {secret:?}\n\
             [policy]\nlevel = 1\n[checks]\ntest = true\n\
             [payment]\ntickets_file = {tickets:?}\n",
            store = dir.join("store.jsonl"),
            audience = hex(&AUDIENCE.0),
            seed = dir.join("seed.hex"),
            secret = dir.join("secret.hex"),
            tickets = dir.join("tickets.txt"),
        ),
    );
    let config = Config::load(&config).unwrap();
    assert!(config.checks.test && config.checks.challenger.is_none());
    let mut service = config.service().unwrap();
    // the same keys as the service of the other tests
    assert_eq!(
        service.public_key(),
        self::service(settings(Basis::NameBirthdate)).public_key()
    );
    let ask = |account, ticket: &str| Request {
        ticket: Some(ticket.into()),
        ..request(account, person("Kim", "Min", "1980-01-01"))
    };
    let first = service.issue(ask(1, "T-1"), NOW).unwrap();
    drop(service);
    // restarted: the person and the used ticket are known
    let mut service = config.service().unwrap();
    let used = Request {
        before: Some(true),
        ..ask(2, "T-1")
    };
    assert_eq!(service.issue(used, NOW), Err(Refusal::NotPaid));
    // the question costs no ticket
    assert_eq!(service.issue(ask(2, "T-2"), NOW), Err(Refusal::AskBefore));
    let yes = Request {
        before: Some(true),
        ..ask(2, "T-2")
    };
    let second = service.issue(yes, NOW).unwrap();
    assert_eq!(second.action, Action::Move { from: [1; 32] });
    assert_eq!(second.claim.subject_ref, first.claim.subject_ref);
    let lines = std::fs::read_to_string(dir.join("store.jsonl")).unwrap();
    assert_eq!(lines.lines().count(), 2);
    assert!(!lines.to_lowercase().contains("kim"));
    // a store that is not what the service wrote is refused, not ignored
    std::fs::write(dir.join("store.jsonl"), "{\"person\": 1}\n").unwrap();
    assert!(FileStore::open(&dir.join("store.jsonl")).is_err());
    // the example configuration of the repository is one
    let example: Config = toml_example();
    assert!(!example.checks.test);
    let _ = std::fs::remove_dir_all(&dir);
}

fn toml_example() -> Config {
    let dir = temp("example");
    let path = dir.join("issuer.toml");
    std::fs::write(&path, include_str!("../issuer.example.toml")).unwrap();
    let config = Config::load(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    config
}

fn stated(family: &str, given: &str, born: &str) -> Value {
    json!({ "family_name": family, "given_names": given, "birth_date": born })
}

#[test]
fn the_interface_answers_with_the_call_for_the_chain() {
    let app = App::new(service(settings(Basis::NameBirthdate)), true, None);
    let (status, info) = app.handle("GET", "/v1/info", b"", NOW);
    assert_eq!(status, 200);
    assert_eq!(info["basis"], "name-birthdate");
    assert_eq!(info["checks"], json!(["test"]));
    assert_eq!(info["audience"], format!("0x{}", hex(&AUDIENCE.0)));
    assert_eq!(
        (&info["chat"], &info["works"]),
        (&Value::Null, &Value::Null)
    );
    let named = App::new(service(settings(Basis::NameBirthdate)), true, None)
        .with_works(Some("https://works.example.org".into()));
    assert_eq!(named.info().1["works"], "https://works.example.org");
    let post = |body: Value| app.handle("POST", "/v1/test-check", body.to_string().as_bytes(), NOW);

    let account = format!("0x{}", hex(&[1; 32]));
    let (status, call) =
        post(json!({ "account": account, "person": stated("Müller", "Zoë", "1990-07-04") }));
    assert_eq!(status, 200, "{call}");
    assert_eq!(call["call"], "credential.present");
    assert_eq!(call["from"], Value::Null);
    assert_eq!(call["claim"]["subject"], account);
    assert_eq!(call["claim"]["level"], 1);
    assert_eq!(call["claim"]["expiresAt"], day("2027-07-06"));
    assert_eq!(
        unhex_n::<64>(call["signature"].as_str().unwrap()).map(|_| ()),
        Some(())
    );
    // of the person the answer holds the date of birth, and no name
    assert_eq!(call["claim"]["born"], "1990-07-04");
    assert!(!call.to_string().to_lowercase().contains("ller"));
    // a lost key: asked first, then a move
    let new_account = format!("0x{}", hex(&[2; 32]));
    let ask = || {
        post(json!({ "account": new_account, "person": stated("MUELLER", "ZOE", "1990-07-04") }))
    };
    let answer = |question: &Value, before: bool, now: u64| {
        let body = json!({ "question": question, "before": before }).to_string();
        app.handle("POST", "/v1/before", body.as_bytes(), now)
    };
    let (status, asked) = ask();
    assert_eq!((status, asked["error"].as_str()), (409, Some("ask-before")));
    assert!(!asked.to_string().contains(&hex(&[1; 32])), "{asked}");
    // "no": a person looks first; the question is answered once
    let (status, held) = answer(&asked["question"], false, NOW);
    assert_eq!(
        (status, held["error"].as_str()),
        (409, Some("held-namesake"))
    );
    assert_eq!(answer(&asked["question"], true, NOW).0, 410);
    // too late: checked again
    let (_, asked) = ask();
    assert_eq!(answer(&asked["question"], true, NOW + 15 * 60).0, 410);
    let (_, asked) = ask();
    let (_, moved) = answer(&asked["question"], true, NOW + 60);
    assert_eq!(moved["call"], "credential.requestMove");
    assert_eq!(moved["from"], account);
    assert_eq!(moved["claim"]["subjectRef"], call["claim"]["subjectRef"]);
    // refusals say why, in a word for programs and a sentence
    let (status, no) =
        post(json!({ "account": new_account, "person": stated("Kim", "Min", "1980-01-01") }));
    assert_eq!(
        (status, no["error"].as_str()),
        (422, Some("account-of-another-person"))
    );
    let (status, no) =
        post(json!({ "account": "0x01", "person": stated("Kim", "Min", "1980-01-01") }));
    assert_eq!((status, no["error"].as_str()), (400, Some("request")));
    let (status, no) = post(json!({ "account": account, "person": { "family_name": "Kim" } }));
    assert_eq!(
        (status, no["message"].as_str()),
        (400, Some("birth_date is needed"))
    );
    let (status, _) = post(json!({ "account": account }));
    assert_eq!(status, 400);
    assert_eq!(app.handle("GET", "/v1/nothing", b"", NOW).0, 404);
    assert_eq!(
        app.handle("POST", "/v1/challenger/start", b"{}", NOW).0,
        404
    );
    // a service without the test check has none
    let real = App::new(service(settings(Basis::NameBirthdate)), false, None);
    let body =
        json!({ "account": account, "person": stated("Kim", "Min", "1980-01-01") }).to_string();
    assert_eq!(
        real.handle("POST", "/v1/test-check", body.as_bytes(), NOW)
            .0,
        404
    );
    assert_eq!(
        real.handle("GET", "/v1/info", b"", NOW).1["checks"],
        json!([])
    );
    let _ = Stated::person;
}

/// The Challenger service behind `play_challenger`.
struct Played {
    address: Value,
    seen: std::sync::mpsc::Sender<String>,
}

impl Serves for Played {
    fn rule(_method: &str, _target: &str) -> Rule {
        Rule {
            body_limit: 64 * 1024,
            lane: Lane::Own,
        }
    }

    fn refusal(why: Refused) -> Response {
        Response::new(why.status(), "")
    }

    fn answer(&self, request: Asked) -> Response {
        let auth = request.header("authorization").unwrap_or_default();
        let body = String::from_utf8_lossy(&request.body);
        let _ = self.seen.send(format!(
            "{} {} [{auth}] {body}",
            request.method, request.target
        ));
        let answer = match request.target.as_str() {
            "/setup/7" => json!({ "nonce": "N 1" }),
            "/token" => {
                json!({ "access_token": "TOKEN", "token_type": "Bearer", "expires_in": 3600 })
            }
            "/info" => {
                json!({ "id": 1, "address": self.address, "address_type": "postal", "expires": { "t_s": 1 } })
            }
            _ => json!({}),
        };
        Response::json(200, &answer)
    }
}

/// A Challenger service, played by the test: one person who proves the
/// postal address given.
fn play_challenger(address: Value) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let server = Server::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let played = Played { address, seen: tx };
    std::thread::spawn(move || server.serve(&played));
    let handle = std::thread::spawn(move || rx.iter().take(3).collect());
    (url, handle)
}

#[test]
fn a_letter_with_a_code_through_challenger() {
    let (url, challenger) = play_challenger(json!({
        "CONTACT_NAME": "Zoë Anna Müller",
        "ADDRESS_COUNTRY": "DE",
        "ADDRESS_ZIPCODE": "79106",
        "ADDRESS_STREET": "Fendrichstraße 12"
    }));
    let config: ChallengerConfig = serde_json::from_value(json!({
        "url": url,
        "client_id": "7",
        "client_secret_file": "unused",
        "redirect_uri": "https://id.example.org/v1/challenger/callback"
    }))
    .unwrap();
    let client = Challenger::new(config, "SECRET".into());
    let app = App::new(service(settings(Basis::NameAddress)), false, Some(client));
    let account = format!("0x{}", hex(&[1; 32]));
    let body = json!({ "account": account }).to_string();

    // the app asks; the person is sent to Challenger
    let (status, start) = app.handle("POST", "/v1/challenger/start", body.as_bytes(), NOW);
    assert_eq!(status, 200, "{start}");
    let link = start["url"].as_str().unwrap();
    let (address, query) = link.split_once('?').unwrap();
    assert_eq!(address, format!("{url}/authorize/N%201"));
    assert!(query.contains("response_type=code&client_id=7"));
    assert!(
        query.contains("redirect_uri=https%3A%2F%2Fid.example.org%2Fv1%2Fchallenger%2Fcallback")
    );
    let state = query.split_once("state=").unwrap().1;

    // a callback nobody asked for, or without its parts
    assert_eq!(
        app.handle(
            "GET",
            "/v1/challenger/callback?code=C&state=other",
            b"",
            NOW
        )
        .0,
        410
    );
    assert_eq!(
        app.handle("GET", "/v1/challenger/callback?code=C", b"", NOW)
            .0,
        400
    );
    // the person typed the code of the letter and comes back
    let back = format!("/v1/challenger/callback?code=C%2B1&state={state}");
    let (status, call) = app.handle("GET", &back, b"", NOW + 600);
    assert_eq!(status, 200, "{call}");
    assert_eq!(call["call"], "credential.present");
    assert_eq!(call["claim"]["subject"], account);
    // once
    assert_eq!(app.handle("GET", &back, b"", NOW + 700).0, 410);

    let seen = challenger.join().unwrap();
    assert_eq!(seen[0], "POST /setup/7 [Bearer SECRET] {}");
    assert!(seen[1].starts_with("POST /token [] "), "{}", seen[1]);
    for part in [
        "grant_type=authorization_code",
        "code=C%2B1",
        "client_id=7",
        "client_secret=SECRET",
    ] {
        assert!(seen[1].contains(part), "{part} in {}", seen[1]);
    }
    assert_eq!(seen[2], "GET /info [Bearer TOKEN] ");
    let _ = SubjectRef([0; 32]);
}

/// A child's check by a parent, for child `mark` of the family of `n`.
fn child_request(n: u8, mark: u8, person: Person, before: Option<bool>) -> Request {
    Request {
        account: child_account(&[n; 32], &[mark; 16]),
        proof: VIA_PARENT.into(),
        before,
        child: true,
        ..request(0, person)
    }
}

#[test]
fn the_account_of_a_child_is_the_one_the_chain_computes() {
    // The same value as in `pallets/family/src/tests.rs`.
    assert_eq!(
        hex(&child_account(&[7; 32], &[1; 16])),
        "6bdfc57407e8dbd69a7ab2c6b95861a5abcc7fd1ea30873107156ae58c8c8d7d"
    );
}

#[test]
fn a_child_is_checked_by_a_parent_until_it_is_old_enough_for_its_own_check() {
    let mut settings = settings(Basis::NameBirthdate);
    settings.rules.level = 2;
    let mut service = service(settings);
    let at = |text: &str| day(text) + 3_600;
    let mia = || person("Kim", "Mia", "2013-01-16");
    // Younger than fourteen: not by herself.
    assert_eq!(
        service.issue(request(1, mia()), at("2027-01-15")),
        Err(Refusal::NeedsParent)
    );
    let claim = service
        .issue(child_request(5, 0, mia(), None), at("2026-06-01"))
        .unwrap()
        .claim;
    assert_eq!(claim.level, VerificationLevel(1));
    // The parent renews it past fourteen, never past eighteen.
    let claim = service
        .issue(child_request(5, 0, mia(), None), at("2030-12-01"))
        .unwrap()
        .claim;
    assert_eq!(
        claim.expires_at,
        Some(Timestamp::from_secs(day("2031-01-16")))
    );
    assert_eq!(
        service.issue(child_request(5, 0, mia(), None), at("2031-01-16")),
        Err(Refusal::NeedsOwnCheck)
    );
    // A second parent cannot start with somebody old enough.
    assert_eq!(
        service.issue(child_request(6, 0, mia(), Some(true)), at("2028-01-16")),
        Err(Refusal::NeedsOwnCheck)
    );
    // Her own check takes the account along; the parent has no part in it.
    let own = service.issue(had_one(1, mia()), at("2028-01-16")).unwrap();
    assert_eq!(own.claim.level, VerificationLevel(2));
    assert_eq!(
        own.action,
        Action::Move {
            from: child_account(&[5; 32], &[0; 16])
        }
    );
    assert_eq!(
        service.issue(child_request(5, 0, mia(), Some(true)), at("2028-02-01")),
        Err(Refusal::NeedsOwnCheck)
    );
    // An adult is nobody's child, not even with a document a parent holds.
    assert_eq!(
        service.issue(
            child_request(5, 1, person("Kim", "Jo", "1990-01-01"), None),
            NOW
        ),
        Err(Refusal::NeedsOwnCheck)
    );
}

#[test]
fn the_other_parent_asks_for_the_account_of_the_child() {
    let mut service = service(settings(Basis::NameBirthdate));
    let mia = || person("Kim", "Mia", "2020-01-16");
    service
        .issue(child_request(5, 0, mia(), None), NOW)
        .unwrap();
    assert_eq!(
        service.issue(child_request(6, 0, mia(), None), NOW),
        Err(Refusal::AskBefore)
    );
    // The chain gives the first parent time to object, then the board
    // decides.
    assert_eq!(
        service
            .issue(child_request(6, 0, mia(), Some(true)), NOW)
            .unwrap()
            .action,
        Action::Move {
            from: child_account(&[5; 32], &[0; 16])
        }
    );
}

#[test]
fn a_child_verified_on_a_phone_of_its_own_before_comes_to_a_parent() {
    let mut service = service(settings(Basis::NameBirthdate));
    // Born 2013-01-16: fourteen and on their own in 2027, by a clock that
    // then stood wrong – or, as here, by a service without the age rule.
    let mia = || person("Kim", "Mia", "2013-01-16");
    let at = |text: &str| day(text) + 3_600;
    service.issue(request(1, mia()), at("2027-02-01")).unwrap();
    let asked = service
        .issue(child_request(5, 0, mia(), Some(true)), at("2026-06-01"))
        .unwrap();
    // asked for, not taken: the key it has can object
    assert_eq!(
        asked.action,
        Action::Move {
            from: request(1, mia()).account
        }
    );
}

#[test]
fn a_check_on_a_helpers_phone_is_remembered_with_the_helper() {
    let mut service = service(settings(Basis::NameBirthdate));
    let helper = hex(&[9; 32]);
    service
        .issue(
            Request {
                proof: "via-helper".into(),
                helper: Some(helper.clone()),
                ..request(1, person("Kim", "Min", "1980-01-01"))
            },
            NOW,
        )
        .unwrap();
    service
        .issue(request(2, person("Lee", "Ann", "1985-02-03")), NOW)
        .unwrap();
    let helped = service.store().by_account(&hex(&[1; 32])).unwrap();
    assert_eq!(
        (helped.proof.as_str(), helped.helper),
        ("via-helper", Some(helper))
    );
    assert_eq!(
        service.store().by_account(&hex(&[2; 32])).unwrap().helper,
        None
    );
}

#[test]
fn two_devices_hand_words_over_through_a_box() {
    let app = App::new(service(settings(Basis::NameBirthdate)), true, None);
    assert_eq!(app.handle("GET", "/v1/info", b"", NOW).1["handover"], true);
    let post = |path: &str, body: Value, now: u64| {
        app.handle("POST", path, body.to_string().as_bytes(), now)
    };
    let name = "0x00112233445566778899aabbccddeeff";
    let (status, empty) = post(
        "/v1/relay/take",
        json!({ "box": name, "slot": "claim" }),
        NOW,
    );
    assert_eq!((status, &empty["data"]), (200, &Value::Null));
    let word = json!({ "call": "credential.present" }).to_string();
    let (status, _) = post(
        "/v1/relay/put",
        json!({ "box": name, "slot": "claim", "data": word }),
        NOW,
    );
    assert_eq!(status, 200);
    let (_, got) = post(
        "/v1/relay/take",
        json!({ "box": name, "slot": "claim" }),
        NOW + 1,
    );
    assert_eq!(got["data"], word);
    // taken words are gone
    let (_, again) = post(
        "/v1/relay/take",
        json!({ "box": name, "slot": "claim" }),
        NOW + 2,
    );
    assert_eq!(again["data"], Value::Null);
    // wrong names and missing words say why
    let (status, no) = post(
        "/v1/relay/put",
        json!({ "box": "0x01", "slot": "claim", "data": "" }),
        NOW,
    );
    assert_eq!((status, no["error"].as_str()), (400, Some("request")));
    let (status, _) = post(
        "/v1/relay/put",
        json!({ "box": name, "slot": "claim" }),
        NOW,
    );
    assert_eq!(status, 400);
}

/// The person key's secret shared among five holders on this machine
/// (ADR 0038): the configured service computes the same person keys as
/// with the secret in its own file.
#[test]
fn the_person_key_shared_among_holders_is_the_same_as_the_local_one() {
    use capita_issuer::config::PersonKey;
    use capita_keyshare::dkg::Opened;
    use capita_keyshare::{open, resolve, share_of, Deal, Gate, HolderSecret, KeyRecord, Session};
    use capita_keyshare_service::http::Node;
    use capita_person_key::KeyService;
    use std::sync::Arc;

    let dir = temp("shared");
    let alpha = [1u8; 32];
    let client_seed = [0x42u8; 32];
    let client_key = ed25519_dalek::SigningKey::from_bytes(&client_seed)
        .verifying_key()
        .to_bytes();
    // five holders, listening
    let seeds: Vec<[u8; 32]> = (1..=5u8).map(|i| [i; 32]).collect();
    let mut nodes = Vec::new();
    let mut holders = Vec::new();
    for (seed, i) in seeds.iter().zip(1u16..) {
        let server = Server::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let me = HolderSecret::from_seed(seed);
        holders.push(me.public(i, &url));
        let node = Arc::new(Node::new(me, url, false));
        let n = node.clone();
        std::thread::spawn(move || server.serve(&*n));
        nodes.push(node);
    }
    // the alpha secret handed on to them, 3 of 5 (without a board: the
    // functions of capita-keyshare directly)
    let mover = HolderSecret::from_seed(&[0x77; 32]);
    let scalar = capita_keyshare::eval::scalar_of_local_secret(&alpha).unwrap();
    let (whole, whole_share) = KeyRecord::whole(&scalar, &mover, "x");
    let session = Session {
        id: [3; 32],
        threshold: 3,
        holders,
        from: Some(whole),
    };
    let mut rng = rand_core::OsRng;
    let deals = vec![Deal::hand_on(&session, &mover, &whole_share, &mut rng).unwrap()];
    for (seed, i) in seeds.iter().zip(1u16..) {
        let me = HolderSecret::from_seed(seed);
        let opened = open(&session, &deals[0], &me, i, &mut rng).unwrap();
        assert!(matches!(opened, Some(Opened::Value(_))));
    }
    let resolution = resolve(&session, &deals, &[]).unwrap();
    let mut record = resolution.record.clone();
    let mut shares = Vec::new();
    for (seed, i) in seeds.iter().zip(1u16..) {
        let me = HolderSecret::from_seed(seed);
        shares.push(share_of(&session, &resolution, &deals, &me, i).unwrap());
        let signature = record.confirm(&me);
        record.add_confirmation(i, signature).unwrap();
    }
    for (node, share) in nodes.iter().zip(shares) {
        let mut clients = std::collections::BTreeMap::new();
        clients.insert(client_key, "identity service".to_owned());
        node.put_key(share, record.clone(), Gate::new(clients, 100, 300))
            .unwrap();
    }
    // the identity service's files
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    write("seed.hex", &hex(&[2; 32]));
    write("secret.hex", &hex(&alpha));
    write("record.json", &serde_json::to_string(&record).unwrap());
    let client_file = dir.join("client.seed");
    capita_keyshare_service::config::write_secret(&client_file, &hex(&client_seed)).unwrap();
    let rules = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let config = |keys: &str, store: &str| {
        let text = format!(
            "listen = \"127.0.0.1:0\"\nrules = {rules:?}\nstore = {store:?}\n\
             [host]\naudience = \"0x{audience}\"\nissuer = 0\n\
             [keys]\nsigning_seed_file = {seed:?}\n{keys}\n\
             [policy]\nlevel = 1\n[checks]\ntest = true\n",
            store = dir.join(store),
            audience = hex(&AUDIENCE.0),
            seed = dir.join("seed.hex"),
        );
        Config::load(&write("issuer.toml", &text)).unwrap()
    };
    let local = config(
        &format!("person_key_secret_file = {:?}", dir.join("secret.hex")),
        "local.jsonl",
    )
    .service()
    .unwrap();
    let shared_keys = format!(
        "[keys.shared]\nrecord_file = {:?}\nclient_seed_file = {client_file:?}\n",
        dir.join("record.json")
    );
    let shared = config(&shared_keys, "shared.jsonl").service().unwrap();
    assert!(matches!(shared.person_key_service(), PersonKey::Shared(_)));
    assert!(shared.person_key_service().describe().contains("3 of 5"));
    for p in [
        person("Kim", "Min", "1980-01-01"),
        person("Anna", "Berg", "1974-08-12"),
    ] {
        assert_eq!(
            shared.person_key_of(&p).unwrap(),
            local.person_key_of(&p).unwrap(),
            "same person key"
        );
    }
    assert_eq!(
        shared.person_key_service().evaluate(b"x").unwrap(),
        local.person_key_service().evaluate(b"x").unwrap()
    );
    // both, or neither, is refused
    let both = format!(
        "person_key_secret_file = {:?}\n{shared_keys}",
        dir.join("secret.hex")
    );
    let refused = |keys: &str| config(keys, "x.jsonl").service().err().unwrap();
    assert!(refused(&both).contains("not both"));
    assert!(refused("").contains("is needed"));
    // a record changed after the holders confirmed it does not stand
    let mut small = record.clone();
    small.holders.truncate(4);
    write("small.json", &serde_json::to_string(&small).unwrap());
    let small_keys = format!(
        "[keys.shared]\nrecord_file = {:?}\nclient_seed_file = {client_file:?}\n",
        dir.join("small.json")
    );
    assert!(refused(&small_keys).contains("small.json"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Task A.10: callers who announce a document check – up to 16 MiB – and
/// never send it do not keep the service from answering.
#[test]
fn silent_callers_do_not_stop_the_issuer() {
    let app = App::new(service(settings(Basis::NameBirthdate)), true, None);
    let server = Server::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let call = |request: &str| {
        let mut caller = TcpStream::connect(address).unwrap();
        caller
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        caller.write_all(request.as_bytes()).unwrap();
        caller
    };
    std::thread::scope(|scope| {
        scope.spawn(|| server.serve(&app).unwrap());
        let silent: Vec<TcpStream> = (0..32)
            .map(|n| {
                let path = ["/v1/document/finish", "/v1/relay/put"][n % 2];
                call(&format!(
                    "POST {path} HTTP/1.1\r\nHost: issuer\r\nContent-Length: 16000\r\n\r\n"
                ))
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let info = call("GET /v1/info HTTP/1.1\r\nHost: issuer\r\nConnection: close\r\n\r\n");
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut BufReader::new(info), &mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(
            answer.contains("access-control-allow-origin: *"),
            "{answer}"
        );
        // a refusal of the server can be read by the app as well
        let long =
            call("POST /v1/relay/put HTTP/1.1\r\nHost: issuer\r\nContent-Length: 20000\r\n\r\n");
        let mut answer = String::new();
        let _ = std::io::Read::read_to_string(&mut BufReader::new(long), &mut answer);
        assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
        assert!(
            answer.contains("access-control-allow-origin: *"),
            "{answer}"
        );
        drop(silent);
        server.stop();
    });
}
