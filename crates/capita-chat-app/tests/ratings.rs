// SPDX-License-Identifier: AGPL-3.0-only
//! Ratings between phones (task 2.73, ADR 0173): who may rate what, that
//! nobody hears of it, and what goes into the report. Invented test data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

mod phones;

use std::sync::atomic::Ordering;

use capita_chat::Denied;
use capita_chat_app::chat::Refused;
use phones::{until, Net, Phone};

const DAY: u64 = 86_400;
const MONTH: u64 = 30 * DAY;

/// What a phone has kept, without the letters of the others.
fn kept(p: &Phone) -> usize {
    let entries = p.disk.entries.lock().unwrap();
    entries.keys().filter(|k| k.starts_with(b"b/k/m/")).count()
}

#[tokio::test]
async fn a_rating_stays_on_the_phone_and_the_report_has_no_names() {
    let n = Net::new().await;
    let me = n.phone(1).await;
    let (good, bad) = (n.phone(2).await, n.unverified(3).await);
    n.befriend(&me, &good).await;
    // Who is not verified asks with an invitation.
    n.befriend(&bad, &me).await;
    let one = good.say(&me, "I can help you").await;
    let two = bad.say(&me, "You idiot").await;
    until(|| async { me.texts().len() == 2 }).await;
    assert_eq!(kept(&me), 2);

    // The first report is about the first whole month the phone sees.
    assert_eq!(me.app.ratings_due().await.unwrap(), None);
    me.app.rate(&one, Some(0)).await.unwrap();
    me.app.rate(&two, Some(0)).await.unwrap();
    me.app.rate(&two, Some(1)).await.unwrap();
    let mut rated = me.app.rated().await;
    rated.sort_by_key(|(id, _)| *id != one);
    assert_eq!(rated, [(one, Some(0)), (two, Some(1))]);
    // The writers' phones know nothing, and nothing is on its way to them.
    for p in [&good, &bad] {
        p.app.tick().await.unwrap();
        assert_eq!(p.texts().len(), 1);
        assert_eq!(kept(p), 0);
    }
    assert!(!me
        .disk
        .entries
        .lock()
        .unwrap()
        .keys()
        .any(|k| k.starts_with(b"b/o/")));

    // One's own words, and what is not there
    let mine = me.say(&good, "Thank you").await;
    assert_eq!(me.app.rate(&mine, Some(0)).await, Err(Refused::Unknown));
    assert_eq!(me.app.rate(&one, Some(2)).await, Err(Refused::Unknown));

    // After a restart, a month later: two rows of one writer each say too
    // much about them, so nothing is handed in.
    me.app.go_offline().await;
    let me = Phone {
        app: n.open(&me.disk).await,
        ..me
    };
    assert_eq!(me.app.rated().await.len(), 2);
    n.w.now.fetch_add(MONTH, Ordering::SeqCst);
    assert_eq!(me.app.ratings_due().await.unwrap(), None);
    assert!(me.app.rated().await.is_empty());
}

#[tokio::test]
async fn only_verified_people_rate() {
    let n = Net::new().await;
    let (me, other) = (n.unverified(1).await, n.phone(2).await);
    n.befriend(&me, &other).await;
    let id = other.say(&me, "Welcome").await;
    until(|| async { me.texts().len() == 1 }).await;
    assert_eq!(
        me.app.rate(&id, Some(0)).await,
        Err(Refused::Me(Denied::NotVerified))
    );
    // Once verified they can, also what came before.
    n.verified(&me, true);
    n.w.now.fetch_add(3600, Ordering::SeqCst);
    until(|| async { me.app.rate(&id, Some(0)).await.is_ok() }).await;
}

#[tokio::test]
async fn enough_writers_make_a_report_that_is_handed_in_once() {
    let n = Net::new().await;
    let me = n.phone(1).await;
    me.app.ratings_due().await.unwrap();
    for seed in [2, 3] {
        let p = n.phone(seed).await;
        n.befriend(&me, &p).await;
        for text in ["one", "two"] {
            p.say(&me, text).await;
        }
    }
    until(|| async { me.texts().len() == 4 }).await;
    let ids: Vec<_> = me.app.rated().await.into_iter().map(|(id, _)| id).collect();
    for id in &ids[..3] {
        me.app.rate(id, Some(0)).await.unwrap();
    }
    assert_eq!(me.app.rate(&ids[3], Some(0)).await, Err(Refused::Enough));

    // Somewhere in the month after the report is due.
    let now = n.w.now.load(Ordering::SeqCst);
    let next = (now / MONTH + 1) * MONTH;
    n.w.now.store(next + 2 * DAY, Ordering::SeqCst);
    let early = me.app.ratings_due().await.unwrap();
    // Not at the moment the phone comes back, but some minutes later.
    n.w.now.store(next + MONTH - 700, Ordering::SeqCst);
    let mut waited = 0;
    let due = loop {
        if let Some(due) = me.app.ratings_due().await.unwrap() {
            break due;
        }
        waited += 1;
        assert!(waited <= 10);
        n.w.now.fetch_add(60, Ordering::SeqCst);
    };
    assert!(early.is_none_or(|early| early == due));
    assert_eq!(u64::from(due.month), now / MONTH);
    assert_eq!(due.report.rows[1].read, 4);
    assert_eq!(due.report.rows[1].rated[0], 3);
    assert_eq!(due.report.rows[0].read, 0);
    // Until it is handed in it stays, then it is gone.
    assert_eq!(me.app.ratings_due().await.unwrap(), Some(due));
    me.app.ratings_handed_in(due.month).await.unwrap();
    assert_eq!(me.app.ratings_due().await.unwrap(), None);
}
