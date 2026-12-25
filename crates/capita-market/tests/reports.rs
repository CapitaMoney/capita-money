// SPDX-License-Identifier: AGPL-3.0-only
//! Reports, and the line in which they wait.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

mod common;

use capita_market::age::AgeRules;
use capita_market::banned::Reason;
use capita_market::notice::Notice;
use capita_market::offer::Offer;
use capita_market::report::{deciders, Cause, Line, Report, ReportRules, Standing};
use capita_market::Fault;
use common::{guard, rules, song, AUDIENCE, NOW};
use ed25519_dalek::SigningKey;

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

fn report(by: u8, offer: u8, cause: Cause, at: u64) -> Report {
    let key = person(by);
    Report {
        about: ([200; 32], [offer; 32]),
        seen: [offer; 32],
        cause,
        words: "look at page 3\nplease".into(),
        at,
        by: key.verifying_key().to_bytes(),
        key: [0; 32],
        signature: [0; 64],
    }
    .sign(&key, &AUDIENCE)
    .unwrap()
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
    good.verify(&RULES, &AUDIENCE, NOW).unwrap();
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        if let Ok(bad) = Report::from_bytes(&bad) {
            assert!(bad.verify(&RULES, &AUDIENCE, NOW).is_err(), "byte {at}");
        }
    }
    let other = capita_keys::types::Audience([1; 32]);
    assert_eq!(good.verify(&RULES, &other, NOW), Err(Fault::BadSignature));
    assert_eq!(
        good.verify(&RULES, &AUDIENCE, NOW + 90_000),
        Err(Fault::Expired)
    );
    assert_eq!(
        good.verify(&RULES, &AUDIENCE, NOW - 90_000),
        Err(Fault::Expired)
    );
    let words = |text: &str| {
        let mut r = good.clone();
        r.words = text.into();
        r.sign(&person(1), &AUDIENCE).unwrap()
    };
    for text in ["x".repeat(101), "a\u{202e}b".into(), "\u{1b}[2J".into()] {
        assert_eq!(
            words(&text).verify(&RULES, &AUDIENCE, NOW),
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
    let take = |line: &mut Line, r: Report, s| line.take(r, s, &RULES, &AUDIENCE, NOW);
    // a crowd without verified people is one old case, not a pressing one
    for by in 10..40 {
        assert_eq!(
            take(&mut line, report(by, 1, Cause::Child, NOW - 9), GUEST),
            Ok(true)
        );
    }
    take(&mut line, report(1, 2, JUNK, NOW - 5), VERIFIED).unwrap();
    take(&mut line, report(2, 3, Cause::Child, NOW - 1), VERIFIED).unwrap();
    let order: Vec<u8> = line.waiting().iter().map(|(name, _)| name.1[0]).collect();
    assert_eq!(order, [3, 2, 1]);
    // the line is full; one of a verified person gets in
    assert_eq!(
        take(&mut line, report(3, 4, Cause::Child, NOW), GUEST),
        Err(Fault::Full)
    );
    assert_eq!(take(&mut line, report(3, 4, JUNK, NOW), VERIFIED), Ok(true));
    assert!(line.waiting().iter().all(|(name, _)| name.1[0] != 1));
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
    let mut own = report(6, 1, JUNK, NOW);
    own.about.0 = own.by;
    let own = own.sign(&person(6), &AUDIENCE).unwrap();
    assert_eq!(
        take(&mut line, own, VERIFIED),
        Err(Fault::Field("own offer"))
    );
}

#[test]
fn only_those_who_decide_end_a_case() {
    let market = rules();
    let nobody = deciders("none", &market).unwrap();
    let guards = deciders("guards", &market).unwrap();
    assert!(deciders("everybody", &market).is_none());
    let mut line = Line::default();
    line.take(
        report(1, 1, JUNK, NOW - 10),
        VERIFIED,
        &RULES,
        &AUDIENCE,
        NOW - 10,
    )
    .unwrap();
    line.take(report(2, 1, JUNK, NOW), VERIFIED, &RULES, &AUDIENCE, NOW)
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
    let mut again = report(3, 1, JUNK, NOW);
    assert_eq!(
        line.take(again.clone(), VERIFIED, &RULES, &AUDIENCE, NOW),
        Ok(false)
    );
    again.seen = [99; 32];
    let again = again.sign(&person(3), &AUDIENCE).unwrap();
    assert_eq!(line.take(again, VERIFIED, &RULES, &AUDIENCE, NOW), Ok(true));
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
            let _ = r.verify(&RULES, &AUDIENCE, NOW);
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
    let mut ahead = report(1, 1, JUNK, NOW);
    ahead.seen = [77; 32];
    let ahead = ahead.sign(&person(1), &AUDIENCE).unwrap();
    line.take(ahead.clone(), VERIFIED, &RULES, &AUDIENCE, NOW)
        .unwrap();
    line.decide(
        &notice(1, false, NOW),
        [1; 32],
        guards.as_ref(),
        &AUDIENCE,
        NOW,
    )
    .unwrap();
    let mut again = report(2, 1, JUNK, NOW + 5);
    again.seen = [77; 32];
    let again = again.sign(&person(2), &AUDIENCE).unwrap();
    assert_eq!(
        line.take(again, VERIFIED, &RULES, &AUDIENCE, NOW + 5),
        Ok(true)
    );

    // dated back: neither older in the line nor under an earlier decision
    let mut line = Line::default();
    line.take(
        report(1, 1, JUNK, NOW - 50),
        VERIFIED,
        &RULES,
        &AUDIENCE,
        NOW - 40,
    )
    .unwrap();
    line.take(
        report(2, 2, JUNK, NOW - 5_000),
        VERIFIED,
        &RULES,
        &AUDIENCE,
        NOW,
    )
    .unwrap();
    let order: Vec<u8> = line.waiting().iter().map(|(name, _)| name.1[0]).collect();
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
                .restore(r.clone(), verified, case.came[by], &RULES, &AUDIENCE)
                .unwrap();
        }
    }
    assert_eq!(restored.waiting(), line.waiting());
    let mut forged = ahead;
    forged.cause = Cause::Child;
    assert_eq!(
        restored.restore(forged, true, NOW, &RULES, &AUDIENCE),
        Err(Fault::BadSignature)
    );
}
