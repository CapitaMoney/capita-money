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

//! `capita-issuer` – the identity service of Capita Money.
//!
//! ```text
//! capita-issuer <configuration file>                 run the service
//! capita-issuer <configuration file> key             print the public key and the did:key of the service
//! capita-issuer <configuration file> revoke 0x<serial>
//!                                                    sign the revocation of a claim
//!
//! capita-issuer <configuration file> desk            print the two public keys of the front desk's configuration (ADR 0056)
//! capita-issuer <configuration file> trust-list <file.ml>
//!                                                    put a newly fetched master list in place (monthly job, ADR 0051)
//!
//! Namesakes (ADR 0051), for the Verein board:
//! capita-issuer <configuration file> namesakes       the verifications held because name and birthday fit another account
//! capita-issuer <configuration file> namesake-of <family name> <given names> <YYYY-MM-DD>
//!                                                    the held verifications of the person a document names
//! capita-issuer <configuration file> namesake 0x<account> different | same 0x<other account>
//!                                                    the board's verdict after the video call
//!
//! Face dedup (rule 33, ADR 0030), for the Verein board:
//! capita-issuer <configuration file> cases           the verifications held, oldest first
//! capita-issuer <configuration file> case-of <family name> <given names> <YYYY-MM-DD>
//!                                                    the held case of the person a document names
//! capita-issuer <configuration file> case-of 0x<account>
//!                                                    the held case of somebody without a document (ADR 0195)
//! capita-issuer <configuration file> decide <case> same [0x<account>]|different
//!                                                    the board's verdict after the video call; of several matches, which one
//! capita-issuer <configuration file> forget 0x<account>
//!                                                    forget the face print of a closed account
//! ```
//!
//! The board's commands may run while the service runs: the face store
//! takes a lock for every reading and every change.

use std::path::Path;
use std::process::ExitCode;

use capita_credential::did::did_key;
use capita_credential::types::PublicKey;
use capita_issuer::checks::Challenger;
use capita_issuer::config::Config;
use capita_issuer::dedup::Verdict;
use capita_issuer::desk::{Desk, QueueRules};
use capita_issuer::didit::Didit;
use capita_issuer::http::{now, serve, App};
use capita_issuer::issue::Person;
use capita_issuer::namesake::Case;
use capita_issuer::state_id::StateId;
use capita_issuer::store::Store;
use capita_issuer::{hex, unhex_n};
use capita_person_key::canonical::{Date, Name};

const USAGE: &str = "usage: capita-issuer <configuration file> [key | desk | revoke 0x<serial> | trust-list <file.ml> | namesakes | namesake-of <family name> <given names> <YYYY-MM-DD> | namesake 0x<account> different|same [0x<other account>] | cases | case-of <family name> <given names> <YYYY-MM-DD> | case-of 0x<account> | decide <case> same [0x<account>]|different | forget 0x<account>]";

/// A day as `YYYY-MM-DD`.
fn day(secs: u64) -> String {
    Date::from_days_since_epoch(secs / 86_400).map_or_else(
        || "?".into(),
        |d| format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()),
    )
}

/// The person a document names, from the words of a command.
fn person(family: String, given: Option<String>, born: Option<String>) -> Result<Person, String> {
    let (Some(given), Some(born)) = (given, born) else {
        return Err(USAGE.into());
    };
    Ok(Person::NameBirthdate {
        name: Name { family, given },
        born: Date::parse(&born).map_err(|e| format!("date of birth: {e}"))?,
        place_of_birth: None,
    })
}

/// An account from the words of a command, as the lists keep it.
fn account(text: Option<&str>) -> Result<String, String> {
    text.and_then(unhex_n::<32>)
        .map(|account| hex(&account))
        .ok_or_else(|| "account: 32 bytes in hexadecimal".into())
}

fn print_namesake(case: &Case) {
    println!(
        "account 0x{}  held since {}",
        case.account,
        day(case.opened)
    );
    for other in &case.others {
        println!("  same name and birthday: account 0x{other}");
    }
}

/// The front desk of the configuration, if there is one.
fn desk(config: &Config) -> Result<Option<Desk>, String> {
    let Some(settings) = &config.desk else {
        return Ok(None);
    };
    let set = config.rule_set()?;
    if set.ondevice.policy.value != capita_rulefile::FacePolicy::Phone {
        return Err(
            "[desk] takes checks without pictures: ondevice.policy = phone is needed".into(),
        );
    }
    let rules = QueueRules::from_set(&set);
    Desk::open_desk(settings, rules, capita_issuer::http::now()).map(Some)
}

const NO_DEDUP: &str =
    "this service has no face store: [checks.document.dedup] of the configuration";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let config = Config::load(Path::new(&path))?;
    let mut service = config.service()?;
    match (args.next().as_deref(), args.next()) {
        (None, _) => {
            let challenger = config
                .checks
                .challenger
                .clone()
                .map(|settings| {
                    let secret = std::fs::read_to_string(&settings.client_secret_file)
                        .map_err(|e| format!("{}: {e}", settings.client_secret_file.display()))?;
                    Ok::<_, String>(Challenger::new(settings, secret.trim().to_owned()))
                })
                .transpose()?;
            eprintln!(
                "capita-issuer: person key {}",
                service.person_key_service().describe()
            );
            if config.checks.test {
                eprintln!(
                    "capita-issuer: the TEST CHECK is on – this service verifies nobody. Test chains only."
                );
            }
            match (service.settings().rules.face_dedup, service.dedup().is_some()) {
                (true, _) => eprintln!(
                    "capita-issuer: face dedup ON – the sealed face print of every chip photo is kept (rule 33, ADR 0030)"
                ),
                (false, true) => eprintln!(
                    "capita-issuer: face dedup off by the rules (identity.face_dedup): its store is not used"
                ),
                (false, false) => {}
            }
            let service_dedup = service.settings().rules.face_dedup;
            let mut app = App::new(service, config.checks.test, challenger)
                .with_chat(config.chat.clone())
                .with_works(config.works.clone());
            if let Some(document) = &config.checks.document {
                let set = config.rule_set()?;
                let rules = capita_issuer::ondevice::FaceRules::from_set(&set);
                let most = set.verification.trust_list_max_age.value.0.secs();
                let age = capita_issuer::trust::age(&document.trust, std::time::SystemTime::now())?
                    .as_secs();
                if most > 0 && age > most {
                    eprintln!(
                        "capita-issuer: WARNING: the list of country signing certificates is {} days old; is the monthly job running (services/issuer/deploy)?",
                        age / 86_400
                    );
                }
                let check = capita_issuer::document::DocumentCheck::load(document, rules)?;
                eprintln!(
                    "capita-issuer: document check on – {} country signing certificates; face check {} (ondevice.policy); spot checks: {}",
                    check.countries(),
                    match check.rules().policy {
                        capita_issuer::ondevice::Policy::Phone => "on the phone – no photo comes here",
                        capita_issuer::ondevice::Policy::Server => "here (fallback, ADR 0017)",
                    },
                    check.spot_check()
                );
                app = app.with_document(check);
            }
            if let Some(settings) = &config.checks.didit {
                if service_dedup {
                    return Err("[checks.didit] brings no face print: not together with identity.face_dedup (ADR 0059)".into());
                }
                let set = config.rule_set()?;
                let per_year = set.verification.didit_per_year.value;
                app = app.with_didit(Didit::load(settings, per_year, now())?);
                eprintln!(
                    "capita-issuer: backup check at Didit on – at most {} checks in 30 days",
                    settings.monthly_checks
                );
            }
            if let Some(ids) =
                StateId::load(config.checks.wallet.as_ref(), config.checks.eid.as_ref())?
            {
                if service_dedup {
                    return Err("[checks.wallet], [checks.eid] bring no face print: not together with identity.face_dedup (ADR 0103)".into());
                }
                if !config.rule_set()?.verification.state_id.value {
                    return Err("[checks.wallet], [checks.eid]: the rules have not switched this on (verification.state_id)".into());
                }
                eprintln!(
                    "capita-issuer: check by state identity on – {}",
                    ids.ways().join(", ")
                );
                app = app.with_state_id(ids);
            }
            if let Some(vouched) = &config.checks.vouched {
                let set = config.rule_set()?;
                let on_the_phone = set.ondevice.policy.value == capita_rulefile::FacePolicy::Phone;
                if !(set.vouching.on.value && service_dedup) {
                    return Err("[checks.vouched]: the rules have not switched this on (vouching.on, identity.face_dedup; ADR 0195)".into());
                }
                if config.checks.document.is_none() || !on_the_phone {
                    return Err("[checks.vouched] needs [checks.document] and ondevice.policy = phone (ADR 0195)".into());
                }
                app = app.with_helpers(capita_issuer::vouched::Helpers::load(vouched)?);
                eprintln!(
                    "capita-issuer: people without a document on – {} helpers",
                    vouched.helpers.len()
                );
            }
            if let Some(email) = config.email()? {
                eprintln!("capita-issuer: e-mail step on – PLAYED: no mail is sent, the app gets the code. Test chains only.");
                app = app.with_email(email);
            }
            let run = || match desk(&config)? {
                None => serve(&app, &config.listen),
                Some(_) if config.checks.document.is_none() => {
                    Err("[desk] takes document checks: [checks.document] is needed".into())
                }
                Some(desk) => {
                    eprintln!("capita-issuer: front desk on");
                    std::thread::scope(|threads| {
                        threads.spawn(|| {
                            // Ends only with an error: the process ends too,
                            // not only this half of it.
                            if let Err(why) = serve(&app, &config.listen) {
                                eprintln!("capita-issuer: {why}");
                                std::process::exit(1);
                            }
                        });
                        desk.run(&app)
                    })
                }
            };
            if app.didit().is_none() {
                return run();
            }
            std::thread::scope(|threads| {
                threads.spawn(|| loop {
                    if let Some(didit) = app.didit() {
                        // A fault in one round must not end all later ones.
                        let round = std::panic::AssertUnwindSafe(|| didit.sweep(now()));
                        if std::panic::catch_unwind(round).is_err() {
                            eprintln!("capita-issuer: the hourly round at Didit failed");
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_secs(3_600));
                });
                // The hourly round never ends: the process does.
                let ended = run();
                if let Err(why) = &ended {
                    eprintln!("capita-issuer: {why}");
                    std::process::exit(1);
                }
                std::process::exit(0)
            })
        }
        (Some("key"), _) => {
            let key = service.public_key();
            let did = did_key(&PublicKey::Ed25519(key));
            println!("public key (Ed25519)  0x{}", hex(&key));
            println!("did                   {}", String::from_utf8_lossy(&did));
            Ok(())
        }
        (Some("desk"), _) => {
            let desk = desk(&config)?.ok_or("[desk] is not configured")?;
            println!("caller  {}", hex(&desk.caller_key()));
            println!("seal    {}", hex(desk.seal_key()));
            Ok(())
        }
        (Some("revoke"), Some(serial)) => {
            let serial = unhex_n::<16>(&serial).ok_or("serial: 16 bytes in hexadecimal")?;
            let (revocation, signature) = service.revoke(serial);
            println!("credential.revoke     (sent by anybody)");
            println!("  revocation.issuer   {}", revocation.issuer.0);
            println!("  revocation.serial   0x{}", hex(&revocation.serial.0));
            println!("  signature           Ed25519 0x{}", hex(&signature));
            Ok(())
        }
        (Some("trust-list"), Some(new)) => {
            let document = config
                .checks
                .document
                .as_ref()
                .ok_or("[checks.document] is not configured")?;
            let done = capita_issuer::trust::replace(&document.trust, Path::new(&new))?;
            println!(
                "{}: {} country signing certificates (before: {}); in use from the next start of the service",
                document.trust.display(),
                done.now,
                done.before
            );
            Ok(())
        }
        (Some("namesakes"), _) => {
            let cases = service.namesakes().open_cases()?;
            if cases.is_empty() {
                println!("no namesake is held");
            }
            cases.iter().for_each(print_namesake);
            Ok(())
        }
        (Some("namesake-of"), Some(family)) => {
            let person = person(family, args.next(), args.next())?;
            let cases = service
                .namesake_cases_of(&person)
                .map_err(|e| e.to_string())?;
            if cases.is_empty() {
                println!("no verification of this person is held as a namesake");
            }
            cases.iter().for_each(print_namesake);
            Ok(())
        }
        (Some("namesake"), Some(held)) => {
            let held = account(Some(&held))?;
            let same_as = match (args.next().as_deref(), args.next()) {
                (Some("different"), None) => None,
                (Some("same"), Some(other)) => Some(account(Some(&other))?),
                _ => return Err(USAGE.into()),
            };
            let found = service.namesakes_mut().decide(
                &held,
                same_as.as_deref(),
                capita_issuer::http::now(),
            )?;
            println!(
                "{}",
                match (found, same_as.is_some()) {
                    (false, _) => "no such case is open",
                    (true, true) =>
                        "one person: verified again, the account moves to the new key (7 days, ADR 0028)",
                    (true, false) =>
                        "two people: verified again, this person gets an account of their own",
                }
            );
            Ok(())
        }
        (Some("cases"), _) => {
            let dedup = service.dedup().ok_or(NO_DEDUP)?;
            let cases = dedup.store().cases()?;
            if cases.is_empty() {
                println!("no verification is held");
            }
            for case in cases {
                let strongest = case
                    .matches
                    .iter()
                    .map(|m| m.likeness)
                    .fold(f32::NEG_INFINITY, f32::max);
                println!(
                    "case {}  held since {}  {} match(es), strongest likeness {strongest:.3}",
                    case.id,
                    day(case.opened),
                    case.matches.len(),
                );
            }
            Ok(())
        }
        (Some("case-of"), Some(first)) => {
            let key = match unhex_n::<32>(&first) {
                // Whoever moved to this account keeps the key of the first one.
                Some(account) => match service.store().by_account(&hex(&account)) {
                    Some(record) => Ok(record.person),
                    None => service.vouched_key(&account).map(|key| hex(&key)),
                },
                None => service
                    .person_key_of(&person(first, args.next(), args.next())?)
                    .map(|key| hex(&key)),
            };
            let key = key.map_err(|e| e.to_string())?;
            let dedup = service.dedup().ok_or(NO_DEDUP)?;
            match dedup.store().cases()?.into_iter().find(|c| c.person == key) {
                Some(case) => {
                    println!(
                        "case {}  held since {}  {} match(es)",
                        case.id,
                        day(case.opened),
                        case.matches.len()
                    );
                    for found in case.matches {
                        println!(
                            "  likeness {:.3}  account {}",
                            found.likeness,
                            service
                                .store()
                                .by_person(&found.person)
                                .map_or_else(|| "?".into(), |r| format!("0x{}", r.account))
                        );
                    }
                }
                None => println!("no verification of this person is held"),
            }
            Ok(())
        }
        (Some("decide"), Some(case)) => {
            let verdict = args
                .next()
                .as_deref()
                .and_then(Verdict::from_word)
                .ok_or(USAGE)?;
            let one = match args.next() {
                Some(text) => Some(
                    service
                        .store()
                        .by_account(&account(Some(&text))?)
                        .ok_or("no claim was issued for this account")?
                        .person,
                ),
                None => None,
            };
            let dedup = service.dedup_mut().ok_or(NO_DEDUP)?;
            match dedup.store_mut().decide(
                &case,
                verdict,
                one.as_deref(),
                capita_issuer::http::now(),
            )? {
                Some(_) => println!(
                    "case {case}: {} – {}",
                    verdict.as_str(),
                    match verdict {
                        Verdict::Same => "a second account is refused; who lost the first one says so at the next verification, and it moves (rule 21)",
                        Verdict::Different => "the person may verify again now; this pair is not held again",
                    }
                ),
                None => println!("no open case {case}"),
            }
            Ok(())
        }
        (Some("forget"), Some(account)) => {
            let account = unhex_n::<32>(&account).ok_or("account: 32 bytes in hexadecimal")?;
            let person = service
                .store()
                .by_account(&hex(&account))
                .ok_or("no claim was issued for this account")?
                .person;
            let dedup = service.dedup_mut().ok_or(NO_DEDUP)?;
            if dedup.store_mut().forget(&person)? {
                println!("face print forgotten");
            } else {
                println!("no face print was kept for this account");
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("capita-issuer: {problem}");
            ExitCode::FAILURE
        }
    }
}
