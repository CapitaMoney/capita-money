// SPDX-License-Identifier: AGPL-3.0-only
//! Reports, and the line in which they wait.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

mod common;

use capita_chat::chain::Trusted;
use capita_keys::types::{Audience, DeviceKey, Proof};
use capita_market::age::AgeRules;
use capita_market::banned::Reason;
use capita_market::notice::Notice;
use capita_market::offer::Offer;
use capita_market::report::{
    deciders, Cause, Line, Name, Report, ReportRules, Standing, Subject, QUOTE_CHARS, TITLE_CHARS,
};
use capita_market::Fault;
use common::{guard, rules, song, AUDIENCE, NOW};
use ed25519_dalek::{Signer as _, SigningKey};

const RULES: ReportRules = ReportRules {
    chars: 100,
    per_day: 3,
    waiting: 3,
};
const VERIFIED: Standing = Standing {
    key_holds: true,
    verified: true,
};
const GUEST: Standing = Standing {
    key_holds: true,
    verified: false,
};

fn person(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

/// Signs, with the key that `signer` is then.
fn sign(mut r: Report, key: &SigningKey) -> Report {
    r.signer = DeviceKey::Ed25519(key.verifying_key().to_bytes());
    let challenge = r.challenge(&AUDIENCE).unwrap();
    r.proof = Some(Proof::Ed25519(key.sign(&challenge).to_bytes()));
    r
}

fn about(by: u8, subject: Subject, cause: Cause, at: u64) -> Report {
    let key = person(by);
    let unsigned = Report {
        about: subject,
        cause,
        words: "look at page 3\nplease".into(),
        at,
        by: key.verifying_key().to_bytes(),
        signer: DeviceKey::Ed25519([0; 32]),
        proof: None,
    };
    sign(unsigned, &key)
}

fn offer_seen(offer: u8, seen: u8) -> Subject {
    Subject::Offer {
        seller: [200; 32],
        id: [offer; 32],
        seen: [seen; 32],
    }
}

fn report(by: u8, offer: u8, cause: Cause, at: u64) -> Report {
    about(by, offer_seen(offer, offer), cause, at)
}

fn offer_of(name: &Name) -> u8 {
    match name {
        Name::Offer(_, id) => id[0],
        _ => 0,
    }
}

fn nowhere() -> Trusted {
    Trusted::default()
}

const JUNK: Cause = Cause::Banned(Reason::Junk);

fn notice(offer: u8, removed: bool, at: u64) -> Notice {
    let about = ([200; 32], [offer; 32]);
    Notice::sign(&guard(), &AUDIENCE, about, removed, Reason::Junk, at)
}

#[test]
fn a_report_holds_only_as_signed() {
    let good = report(1, 1, Cause::Child, NOW);
    let bytes = good.to_bytes().unwrap();
    assert_eq!(Report::from_bytes(&bytes).unwrap(), good);
    good.verify(&RULES, &AUDIENCE, &nowhere(), NOW).unwrap();
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        if let Ok(bad) = Report::from_bytes(&bad) {
            assert!(
                bad.verify(&RULES, &AUDIENCE, &nowhere(), NOW).is_err(),
                "byte {at}"
            );
        }
    }
    let other = Audience([1; 32]);
    assert_eq!(
        good.verify(&RULES, &other, &nowhere(), NOW),
        Err(Fault::BadSignature)
    );
    assert_eq!(
        good.verify(&RULES, &AUDIENCE, &nowhere(), NOW + 90_000),
        Err(Fault::Expired)
    );
    assert_eq!(
        good.verify(&RULES, &AUDIENCE, &nowhere(), NOW - 90_000),
        Err(Fault::Expired)
    );
    let words = |text: &str| {
        let mut r = good.clone();
        r.words = text.into();
        sign(r, &person(1))
    };
    for text in ["x".repeat(101), "a\u{202e}b".into(), "\u{1b}[2J".into()] {
        assert_eq!(
            words(&text).verify(&RULES, &AUDIENCE, &nowhere(), NOW),
            Err(Fault::Field("words"))
        );
    }
    for cause in Cause::all() {
        assert_eq!(Cause::named(cause.name()), Some(cause));
        let r = report(1, 1, cause, NOW);
        assert_eq!(
            Report::from_bytes(&r.to_bytes().unwrap()).unwrap().cause,
            cause
        );
    }
}

#[test]
fn the_line_is_fair() {
    let mut line = Line::default();
    let take = |line: &mut Line, r: Report, s| line.take(r, s, &RULES, &AUDIENCE, &nowhere(), NOW);
    // a crowd without verified people is one old case, not a pressing one
    for by in 10..40 {
        assert_eq!(
            take(&mut line, report(by, 1, Cause::Child, NOW - 9), GUEST),
            Ok(true)
        );
    }
    take(&mut line, report(1, 2, JUNK, NOW - 5), VERIFIED).unwrap();
    take(&mut line, report(2, 3, Cause::Child, NOW - 1), VERIFIED).unwrap();
    let order: Vec<u8> = line
        .waiting()
        .iter()
        .map(|(name, _)| offer_of(name))
        .collect();
    assert_eq!(order, [3, 2, 1]);
    // the line is full; one of a verified person gets in
    assert_eq!(
        take(&mut line, report(3, 4, Cause::Child, NOW), GUEST),
        Err(Fault::Full)
    );
    assert_eq!(take(&mut line, report(3, 4, JUNK, NOW), VERIFIED), Ok(true));
    assert!(line.waiting().iter().all(|(name, _)| offer_of(name) != 1));
    // everybody in it is there for a reason; what presses goes before the
    // last one that does not
    assert_eq!(
        take(&mut line, report(4, 5, JUNK, NOW), VERIFIED),
        Err(Fault::Full)
    );
    for (by, about) in [(4, 5), (5, 6)] {
        let child = report(by, about, Cause::Child, NOW);
        assert_eq!(take(&mut line, child, VERIFIED), Ok(true));
    }
    let child = report(6, 7, Cause::Child, NOW);
    assert_eq!(take(&mut line, child, VERIFIED), Err(Fault::Full));

    // one person: once an offer, so many a day; the same one again is free
    let mut line = Line::default();
    for _ in 0..5 {
        take(&mut line, report(1, 1, JUNK, NOW), VERIFIED).unwrap();
    }
    take(&mut line, report(1, 1, Cause::Age, NOW + 1), VERIFIED).unwrap();
    assert_eq!(line.waiting()[0].1.reports.len(), 1);
    take(&mut line, report(1, 2, JUNK, NOW), VERIFIED).unwrap();
    assert_eq!(
        take(&mut line, report(1, 3, JUNK, NOW), VERIFIED),
        Err(Fault::TooMuch)
    );
    let tomorrow = NOW + 86_400;
    assert!(line
        .take(
            report(1, 3, JUNK, tomorrow),
            VERIFIED,
            &RULES,
            &AUDIENCE,
            &nowhere(),
            tomorrow
        )
        .is_ok());

    // a stranger's key, and the own shop
    let nobody = Standing {
        key_holds: false,
        verified: true,
    };
    assert_eq!(
        take(&mut line, report(5, 1, JUNK, NOW), nobody),
        Err(Fault::KeyNotOnAccount)
    );
    let own = Subject::Offer {
        seller: person(6).verifying_key().to_bytes(),
        id: [1; 32],
        seen: [1; 32],
    };
    let own = about(6, own, JUNK, NOW);
    assert_eq!(take(&mut line, own, VERIFIED), Err(Fault::Field("own")));
}

#[test]
fn only_those_who_decide_end_a_case() {
    let market = rules();
    let nobody = deciders("none", &market).unwrap();
    let guards = deciders("guards", &market).unwrap();
    assert!(deciders("everybody", &market).is_none());
    let mut line = Line::default();
    let first = report(1, 1, JUNK, NOW - 10);
    line.take(first, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW - 10)
        .unwrap();
    let second = report(2, 1, JUNK, NOW);
    line.take(second, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW)
        .unwrap();
    let end = |line: &mut Line, n: &Notice, who: &dyn capita_market::report::Deciders| {
        line.decide(n, [n.offer[0]; 32], who, &AUDIENCE, NOW)
    };
    let good = notice(1, true, NOW - 5);
    assert!(end(&mut line, &good, nobody.as_ref()).is_err());
    let mut forged = good;
    forged.guard = person(1).verifying_key().to_bytes();
    assert!(end(&mut line, &forged, guards.as_ref()).is_err());
    assert_eq!(
        end(&mut line, &notice(9, true, NOW), guards.as_ref()),
        Err(Fault::Gone)
    );
    assert_eq!(
        end(&mut line, &notice(1, true, NOW - 11), guards.as_ref()),
        Err(Fault::Outdated)
    );
    // what came after the decision still waits
    let looked_at = end(&mut line, &good, guards.as_ref()).unwrap();
    assert_eq!(looked_at.reports.len(), 1);
    assert_eq!(line.waiting()[0].1.reports.len(), 1);
    end(&mut line, &notice(1, false, NOW), guards.as_ref()).unwrap();
    assert!(line.waiting().is_empty());
    // the very same offer was looked at; a changed one was not
    let take = |line: &mut Line, r| line.take(r, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW);
    assert_eq!(take(&mut line, report(3, 1, JUNK, NOW)), Ok(false));
    let changed = about(3, offer_seen(1, 99), JUNK, NOW);
    assert_eq!(take(&mut line, changed), Ok(true));
}

#[test]
fn offers_carry_an_age_mark() {
    let set = capita_rulefile::RuleSet::read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml"),
    )
    .unwrap();
    let ages = AgeRules::read(&set);
    assert!(ages.unmarked_hidden && ages.unknown_is_minor);
    assert!(ReportRules::read(&set).per_day > 0);
    let marked = |age| Offer {
        age,
        ..song([1; 32])
    };
    for age in [None, Some(0), Some(12)] {
        let offer = marked(age);
        offer.check(&rules()).unwrap();
        assert_eq!(
            Offer::from_bytes(&offer.to_bytes().unwrap()).unwrap(),
            offer
        );
    }
    assert_eq!(marked(Some(13)).check(&rules()), Err(Fault::Field("age")));
    let all = [marked(None), marked(Some(0)), marked(Some(16))];
    assert_eq!(ages.shown(&all, Some(12)).count(), 1);
    assert_eq!(ages.shown(&all, Some(16)).count(), 2);
    assert_eq!(ages.shown(&all, Some(18)).count(), 3);
    assert_eq!(ages.shown(&all, None).count(), 1);
}

#[test]
fn no_report_breaks_the_reader() {
    let good = report(1, 1, Cause::Child, NOW).to_bytes().unwrap();
    capita_hostile::feed("report", &[good], capita_hostile::rounds(20_000), |bytes| {
        if let Ok(r) = Report::from_bytes(bytes) {
            let _ = r.verify(&RULES, &AUDIENCE, &nowhere(), NOW);
        }
    });
}

/// Whoever reports cannot say what was looked at, nor since when it waits;
/// and the line outlives a restart.
#[test]
fn the_line_believes_its_own_clock() {
    let market = rules();
    let guards = deciders("guards", &market).unwrap();
    let mut line = Line::default();
    // a report that names a version yet to come
    let ahead = about(1, offer_seen(1, 77), JUNK, NOW);
    line.take(ahead.clone(), VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW)
        .unwrap();
    line.decide(
        &notice(1, false, NOW),
        [1; 32],
        guards.as_ref(),
        &AUDIENCE,
        NOW,
    )
    .unwrap();
    let again = about(2, offer_seen(1, 77), JUNK, NOW + 5);
    assert_eq!(
        line.take(again, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW + 5),
        Ok(true)
    );

    // dated back: neither older in the line nor under an earlier decision
    let mut line = Line::default();
    for (by, at, came) in [(1, NOW - 50, NOW - 40), (2, NOW - 5_000, NOW)] {
        let dated = report(by, by, JUNK, at);
        line.take(dated, VERIFIED, &RULES, &AUDIENCE, &nowhere(), came)
            .unwrap();
    }
    let order: Vec<u8> = line
        .waiting()
        .iter()
        .map(|(name, _)| offer_of(name))
        .collect();
    assert_eq!(order, [1, 2]);
    assert_eq!(
        line.decide(
            &notice(2, true, NOW - 1),
            [2; 32],
            guards.as_ref(),
            &AUDIENCE,
            NOW
        ),
        Err(Fault::Outdated)
    );

    // days later, after a restart
    let mut restored = Line::default();
    for (_, case) in line.waiting() {
        for (by, r) in &case.reports {
            let verified = case.verified.contains(by);
            restored
                .restore(
                    r.clone(),
                    verified,
                    case.came[by],
                    &RULES,
                    &AUDIENCE,
                    &nowhere(),
                )
                .unwrap();
        }
    }
    assert_eq!(restored.waiting(), line.waiting());
    let mut forged = ahead;
    forged.cause = Cause::Child;
    assert_eq!(
        restored.restore(forged, true, NOW, &RULES, &AUDIENCE, &nowhere()),
        Err(Fault::BadSignature)
    );
}

/// People, rooms and messages wait in the same line; no notice about an offer
/// ends their cases.
#[test]
fn not_only_offers_are_reported() {
    let market = rules();
    let guards = deciders("guards", &market).unwrap();
    let mut line = Line::default();
    let room = |title: &str| Subject::Room {
        id: [3; 32],
        title: title.into(),
    };
    let message = |text: String| Subject::Message {
        phone: [4; 32],
        account: [0; 32],
        id: [5; 32],
        text,
    };
    let unknown = Subject::Person {
        account: [0; 32],
        phone: [6; 32],
    };
    for subject in [room("Garden"), message("you".into()), unknown.clone()] {
        let r = about(1, subject, Cause::Harm, NOW);
        assert_eq!(Report::from_bytes(&r.to_bytes().unwrap()).unwrap(), r);
        let taken = line.take(r, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW);
        assert_eq!(taken, Ok(true));
    }
    assert_eq!(unknown.name(), Name::Person([6; 32]));
    assert_eq!(line.waiting().len(), 3);
    // no notice ends these: they go once nothing came to them for long
    let mut later = line.clone();
    later.forget(NOW);
    assert_eq!(later.waiting().len(), 3);
    later.forget(NOW + 1);
    assert!(later.waiting().is_empty());
    assert_eq!(
        line.decide(
            &notice(3, true, NOW),
            [3; 32],
            guards.as_ref(),
            &AUDIENCE,
            NOW
        ),
        Err(Fault::Gone)
    );

    let myself = Subject::Person {
        account: person(2).verifying_key().to_bytes(),
        phone: [6; 32],
    };
    let own = about(2, myself, Cause::Other, NOW);
    assert_eq!(
        line.take(own, VERIFIED, &RULES, &AUDIENCE, &nowhere(), NOW),
        Err(Fault::Field("own"))
    );
    for (subject, field) in [
        (room(&"t".repeat(TITLE_CHARS + 1)), "title"),
        (message("m".repeat(QUOTE_CHARS + 1)), "text"),
        (message("\u{202e}".into()), "text"),
    ] {
        assert_eq!(
            about(1, subject, Cause::Other, NOW).verify(&RULES, &AUDIENCE, &nowhere(), NOW),
            Err(Fault::Field(field))
        );
    }
}

/// The app writes the same bytes (app/tests/report.test.mjs).
#[test]
fn the_app_writes_these_bytes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../app/tests/report-vectors.json");
    let vectors: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let bytes = |v: &serde_json::Value| -> Vec<u8> {
        let hex = v.as_str().unwrap();
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    };
    let array = |v: &serde_json::Value| <[u8; 32]>::try_from(bytes(v)).unwrap();
    let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
    let audience = Audience(array(&vectors[0]["audience"]));
    let vectors = vectors.as_array().unwrap();
    assert_eq!(vectors.len(), 4);
    for v in vectors {
        let a = &v["about"];
        let about = match a["kind"].as_str().unwrap() {
            "offer" => Subject::Offer {
                seller: array(&a["seller"]),
                id: array(&a["id"]),
                seen: array(&a["seen"]),
            },
            "person" => Subject::Person {
                account: array(&a["account"]),
                phone: array(&a["phone"]),
            },
            "room" => Subject::Room {
                id: array(&a["room"]),
                title: text(&a["title"]),
            },
            _ => Subject::Message {
                phone: array(&a["phone"]),
                account: array(&a["account"]),
                id: array(&a["id"]),
                text: text(&a["text"]),
            },
        };
        let r = Report {
            about,
            cause: Cause::named(v["cause"].as_str().unwrap()).unwrap(),
            words: text(&v["words"]),
            at: v["at"].as_u64().unwrap(),
            by: array(&v["by"]),
            signer: DeviceKey::Ed25519(array(&serde_json::Value::from(
                &v["signer"].as_str().unwrap()[2..],
            ))),
            proof: Some(Proof::Ed25519([0; 64])),
        };
        let note = r.to_bytes().unwrap();
        // what follows the signed part: the proof and its length
        assert_eq!(
            note[..note.len() - 67],
            bytes(&v["body"]),
            "{about:?}",
            about = r.about
        );
        assert_eq!(
            r.challenge(&audience).unwrap().to_vec(),
            bytes(&v["challenge"])
        );
        assert_eq!(Report::from_bytes(&note).unwrap(), r);
    }
}
