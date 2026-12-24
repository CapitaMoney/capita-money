// SPDX-License-Identifier: AGPL-3.0-only
//! Rooms on several phones (ADR 0110): in, out, off, restarted, and an
//! opener who does not play fair. Invented test data only.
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
use std::time::Duration;

use capita_chat::room::RoomKind;
use capita_chat::Denied;
use capita_chat_app::book::{Book, InRoom};
use capita_chat_app::chat::{Refused, Status};
use capita_chat_app::rooms::RoomView;
use capita_chat_app::RoomCode;
use capita_chat_net::host::Store as _;
use phones::{until, Net, Phone};

async fn view(p: &Phone, id: &[u8; 32]) -> Option<RoomView> {
    p.app.rooms().await.into_iter().find(|r| r.id == *id)
}

async fn code(p: &Phone, id: &[u8; 32]) -> RoomCode {
    let code = view(p, id).await.unwrap().code.unwrap();
    RoomCode::parse(&code.text()).unwrap()
}

async fn state(p: &Phone, id: &[u8; 32]) -> Option<InRoom> {
    view(p, id).await.map(|r| r.state)
}

async fn guests(p: &Phone, id: &[u8; 32]) -> usize {
    view(p, id).await.unwrap().guests.len()
}

async fn asks(opener: &Phone, id: &[u8; 32], who: &Phone) -> bool {
    let asking = view(opener, id).await.unwrap().asking;
    asking.iter().any(|g| g.account == who.account)
}

/// `who` asks with the code `shown` shows, the opener says yes.
async fn come_in(opener: &Phone, shown: &Phone, who: &Phone, id: &[u8; 32]) {
    assert_eq!(who.app.ask_room(&code(shown, id).await).await.unwrap(), *id);
    until(|| async { asks(opener, id, who).await }).await;
    opener.app.let_in(id, &who.chat().await).await.unwrap();
    until(|| async { state(who, id).await == Some(InRoom::Open) }).await;
}

/// Looks into the mailboxes until it is so.
async fn both(a: &Phone, b: &Phone) {
    for p in [a, b, a, b] {
        let _ = p.app.tick().await;
    }
}

/// A room of three: opener, second, third.
async fn three(n: &Net, kind: RoomKind, p: [&Phone; 3]) -> [u8; 32] {
    let id = p[0].app.open_room(kind, "Garden").await.unwrap();
    come_in(p[0], p[0], p[1], &id).await;
    // Anybody inside can show the code.
    come_in(p[0], p[1], p[2], &id).await;
    until(|| async { guests(p[1], &id).await == 2 }).await;
    assert_eq!(guests(p[2], &id).await, 2);
    let _ = n;
    id
}

#[tokio::test]
async fn a_room_for_all_says_who_writes_and_who_is_verified() {
    let n = Net::new().await;
    let (alice, bob, dora) = (n.phone(1).await, n.phone(2).await, n.unverified(4).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &dora]).await;
    let sent = dora.app.write(&id, None, "hello all").await.unwrap();
    until(|| async { alice.texts() == ["hello all"] && bob.texts() == ["hello all"] }).await;
    until(|| async { dora.status(&sent) == Status::Left }).await;
    let from = bob.disk.messages.lock().unwrap()[0].from.clone().unwrap();
    assert_eq!(from.phone, dora.chat().await);
    assert_eq!(
        (from.name.as_str(), from.named, from.verified),
        ("Self 4", false, false)
    );
    bob.app.write(&id, Some(sent), "hello Dora").await.unwrap();
    until(|| async { dora.texts().len() == 2 && alice.texts().len() == 2 }).await;
    let m = dora.disk.messages.lock().unwrap()[1].clone();
    let from = m.from.unwrap();
    assert_eq!(
        (from.name.as_str(), from.named, from.verified),
        ("Member 2", true, true)
    );
    assert_eq!((m.chat, m.parent), (id, Some(sent)));
    // Nobody became a contact by it.
    assert!(bob.app.people().await.is_empty());
}

#[tokio::test]
async fn a_room_is_only_for_whom_it_says() {
    let n = Net::new().await;
    let (alice, bob) = (n.phone(1).await, n.phone(2).await);
    let (dora, emil) = (n.unverified(4).await, n.unverified(5).await);
    // Opened only by somebody who belongs there.
    assert_eq!(
        dora.app.open_room(RoomKind::Verified, "x").await,
        Err(Refused::Me(Denied::NotVerified))
    );
    assert_eq!(
        alice.app.open_room(RoomKind::Unverified, "x").await,
        Err(Refused::Me(Denied::Verified))
    );
    assert_eq!(
        alice.app.open_room(RoomKind::All, " ✓ ").await,
        Err(Refused::Text)
    );

    let members = alice
        .app
        .open_room(RoomKind::Verified, "Members")
        .await
        .unwrap();
    let others = dora
        .app
        .open_room(RoomKind::Unverified, "Others")
        .await
        .unwrap();
    assert_eq!(
        dora.app.ask_room(&code(&alice, &members).await).await,
        Err(Refused::Me(Denied::NotVerified))
    );
    assert_eq!(
        bob.app.ask_room(&code(&dora, &others).await).await,
        Err(Refused::Me(Denied::Verified))
    );
    // A code that says otherwise is the code of no room.
    let mut other = code(&alice, &members).await;
    other.room.kind = RoomKind::All;
    dora.app.ask_room(&other).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice.app.tick().await.unwrap();
    assert!(view(&alice, &members).await.unwrap().asking.is_empty());

    come_in(&alice, &alice, &bob, &members).await;
    come_in(&dora, &dora, &emil, &others).await;
    emil.app.write(&others, None, "here we are").await.unwrap();
    until(|| async { dora.texts() == ["here we are"] }).await;
}

#[tokio::test]
async fn who_does_not_belong_any_more_reads_nothing_new() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::Verified, [&alice, &bob, &carol]).await;
    // Carol's verification ends while the opener's phone is off (or its app
    // is changed and keeps her in).
    n.off(&alice, true).await;
    n.verified(&carol, false);
    assert_eq!(bob.app.write(&id, None, "x").await, Err(Refused::Stranger));
    assert_eq!(
        carol.app.write(&id, None, "x").await,
        Err(Refused::Me(Denied::NotVerified))
    );
    // The opener's phone takes her out by itself.
    n.off(&alice, false).await;
    n.w.advance(3600);
    alice.app.tick().await.unwrap();
    until(|| async {
        both(&bob, &carol).await;
        state(&carol, &id).await == Some(InRoom::Over) && guests(&bob, &id).await == 1
    })
    .await;
    bob.app.write(&id, None, "only us").await.unwrap();
    until(|| async { alice.texts() == ["only us"] }).await;
    assert!(carol.texts().is_empty());
}

#[tokio::test]
async fn minors_are_in_rooms_of_verified_people_only() {
    let n = Net::new().await;
    let (alice, kim) = (n.phone(1).await, n.phone(2).await);
    n.w.update(&kim.account, |i| i.minor = true);
    let all = alice.app.open_room(RoomKind::All, "All").await.unwrap();
    let no = Refused::Me(Denied::Minor);
    assert_eq!(
        kim.app.ask_room(&code(&alice, &all).await).await,
        Err(no.clone())
    );
    assert_eq!(kim.app.open_room(RoomKind::All, "x").await, Err(no));
    let id = alice.app.open_room(RoomKind::Verified, "Us").await.unwrap();
    come_in(&alice, &alice, &kim, &id).await;
    kim.app.write(&id, None, "hi").await.unwrap();
    until(|| async { alice.texts() == ["hi"] }).await;
}

#[tokio::test]
async fn a_phone_that_was_off_follows_every_change() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    n.off(&bob, true).await;
    let dora = n.unverified(4).await;
    carol.app.write(&id, None, "before").await.unwrap();
    come_in(&alice, &alice, &dora, &id).await;
    until(|| async { guests(&carol, &id).await == 3 }).await;
    dora.app.write(&id, None, "I am new").await.unwrap();
    until(|| async { carol.texts().len() == 2 }).await;
    alice.app.shut_out(&id, &carol.chat().await).await.unwrap();
    until(|| async { state(&carol, &id).await == Some(InRoom::Over) }).await;
    until(|| async { guests(&dora, &id).await == 2 }).await;
    dora.app.write(&id, None, "without Carol").await.unwrap();
    let bobs = bob.chat().await;
    // Three messages and two changes, besides the cards.
    until(|| async { n.host.store().list(&bobs, 0, 50).len() >= 5 }).await;
    n.off(&bob, false).await;
    until(|| async {
        let _ = bob.app.tick().await;
        bob.texts().len() == 3
    })
    .await;
    let mut texts = bob.texts();
    texts.sort();
    assert_eq!(texts, ["I am new", "before", "without Carol"]);
    assert_eq!(guests(&bob, &id).await, 2);
    assert_eq!(carol.texts().len(), 2);
    // Who was put out does not get in again.
    assert_eq!(carol.app.write(&id, None, "x").await, Err(Refused::Over));
    carol.app.ask_room(&code(&alice, &id).await).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice.app.tick().await.unwrap();
    assert!(!asks(&alice, &id, &carol).await);
}

#[tokio::test]
async fn rooms_survive_a_restart_leaving_and_their_end() {
    let n = Net::new().await;
    let (mut alice, mut bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    for p in [&mut alice, &mut bob] {
        p.app = n.open(&p.disk.clone()).await;
        n.connect(p).await;
    }
    assert_eq!(guests(&bob, &id).await, 2);
    bob.app.write(&id, None, "back again").await.unwrap();
    until(|| async { alice.texts() == ["back again"] && carol.texts().len() == 1 }).await;

    carol.app.leave_room(&id).await.unwrap();
    assert_eq!(state(&carol, &id).await, None);
    assert!(carol.texts().is_empty());
    // A phone that was restarted may find it in its mailbox.
    until(|| async {
        both(&alice, &bob).await;
        guests(&alice, &id).await == 1 && guests(&bob, &id).await == 1
    })
    .await;
    // She may come back.
    come_in(&alice, &alice, &carol, &id).await;

    alice.app.leave_room(&id).await.unwrap();
    assert_eq!(state(&alice, &id).await, None);
    until(|| async {
        both(&bob, &carol).await;
        state(&bob, &id).await == Some(InRoom::Over)
    })
    .await;
    assert_eq!(bob.texts(), ["back again"]);
    assert_eq!(bob.app.write(&id, None, "x").await, Err(Refused::Over));
    bob.app.leave_room(&id).await.unwrap();
    assert!(bob.app.rooms().await.is_empty());
    assert!(bob.texts().is_empty());
}

#[tokio::test]
async fn a_room_has_an_end_and_its_door_too() {
    let n = Net::new().await;
    let alice = n.phone(1).await;
    let id = alice.app.open_room(RoomKind::All, "Full").await.unwrap();
    for seed in 10..14 {
        let p = n.unverified(seed).await;
        come_in(&alice, &alice, &p, &id).await;
    }
    let late = n.phone(2).await;
    late.app.ask_room(&code(&alice, &id).await).await.unwrap();
    until(|| async { asks(&alice, &id, &late).await }).await;
    let chat = late.chat().await;
    assert_eq!(alice.app.let_in(&id, &chat).await, Err(Refused::Full));
    // Two throwaway accounts wait at the door, not three.
    for seed in 20..24 {
        let p = n.unverified(seed).await;
        p.app.ask_room(&code(&alice, &id).await).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _ = alice.app.tick().await;
    }
    let asking = view(&alice, &id).await.unwrap().asking;
    assert_eq!(asking.iter().filter(|g| !g.verified).count(), 2);
    assert_eq!(asking.len(), 3);
}

#[tokio::test]
async fn only_the_opener_lets_in_and_puts_out() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    let carols = carol.chat().await;
    assert_eq!(bob.app.shut_out(&id, &carols).await, Err(Refused::Unknown));
    assert_eq!(bob.app.let_in(&id, &carols).await, Err(Refused::Unknown));
    // A code that names Bob's phone as the opener is another room.
    let mut wrong = code(&alice, &id).await;
    wrong.room.opener = bob.chat().await;
    wrong.room.account = bob.account;
    let dora = n.unverified(4).await;
    let _ = dora.app.ask_room(&wrong).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = bob.app.tick().await;
    assert!(view(&bob, &id).await.unwrap().asking.is_empty());
    assert_eq!(guests(&bob, &id).await, 2);
}

/// Review of task 2.72: an opener who hands on a forged identity of somebody
/// silences them on no phone.
#[tokio::test]
async fn a_forged_card_silences_nobody() {
    let n = Net::new().await;
    let (mut mallory, bob, alice) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = mallory
        .app
        .open_room(RoomKind::All, "Garden")
        .await
        .unwrap();
    come_in(&mallory, &mallory, &bob, &id).await;
    // Bob's own card, but another certificate, for ever and signed by nobody.
    let bobs = bob.chat().await;
    {
        let mut kept = mallory.disk.entries.lock().unwrap();
        let mut book = Book::read(&kept).unwrap().unwrap();
        let shown = book.mates.get_mut(&bobs).unwrap().identity.as_mut();
        let cert = &mut shown.unwrap().cert;
        cert.cert.until_day = u32::MAX;
        cert.proof = capita_keys::types::Proof::Ed25519([1; 64]);
        kept.extend(book.entries().unwrap());
    }
    mallory.app = n.open(&mallory.disk.clone()).await;
    n.connect(&mallory).await;
    come_in(&mallory, &mallory, &alice, &id).await;

    let seen = view(&alice, &id).await.unwrap().guests;
    let seen = seen.iter().find(|g| g.phone == bobs).unwrap();
    assert_eq!((seen.name.as_str(), seen.verified), ("Member 2", true));
    until(|| async { guests(&bob, &id).await == 2 }).await;
    bob.app.write(&id, None, "still here").await.unwrap();
    until(|| async { alice.texts() == ["still here"] }).await;
}

/// Review of task 2.72: what the two do in their own chat does not lose a
/// change of the room.
#[tokio::test]
async fn a_change_is_not_lost_with_the_letters_of_a_chat_of_two() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    n.befriend(&alice, &carol).await;
    // Neither Carol nor any mailbox can be reached.
    n.off(&carol, true).await;
    n.net.set_online(&[99; 32], false);
    alice.app.shut_out(&id, &bob.chat().await).await.unwrap();
    alice.app.forget(&carol.chat().await).await.unwrap();
    n.net.set_online(&[99; 32], true);
    n.off(&carol, false).await;
    until(|| async {
        both(&alice, &carol).await;
        guests(&carol, &id).await == 1
    })
    .await;
}

/// Review of task 2.72: an opener who may not write for a while does not
/// lose the changes; everybody hears of them once they may again.
#[tokio::test]
async fn a_change_refused_for_now_comes_later() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    n.w.update(&alice.account, |i| i.active = false);
    alice.app.shut_out(&id, &bob.chat().await).await.unwrap();
    for _ in 0..3 {
        alice.app.flush().await;
    }
    assert_eq!(guests(&carol, &id).await, 2);
    n.w.update(&alice.account, |i| i.active = true);
    until(|| async {
        both(&alice, &carol).await;
        guests(&carol, &id).await == 1
    })
    .await;
}

/// Review of task 2.72: whoever turns out to be a minor is shown nothing of
/// unverified people any more, though it was sent before.
#[tokio::test]
async fn a_minor_reads_nothing_more_in_a_room_for_all() {
    let n = Net::new().await;
    let (alice, dora, kim) = (
        n.phone(1).await,
        n.unverified(4).await,
        n.unverified(5).await,
    );
    let id = three(&n, RoomKind::All, [&alice, &dora, &kim]).await;
    let kims = kim.chat().await;
    n.off(&kim, true).await;
    dora.app.write(&id, None, "psst").await.unwrap();
    until(|| async { n.host.store().box_bytes(&kims) > 0 }).await;
    n.verified(&kim, true);
    n.w.update(&kim.account, |i| i.minor = true);
    n.off(&kim, false).await;
    until(|| async {
        let _ = kim.app.tick().await;
        n.host.store().box_bytes(&kims) == 0
    })
    .await;
    assert!(kim.texts().is_empty());
}

/// Review of task 2.72: a chain that cannot be asked empties no room.
#[tokio::test]
async fn not_knowing_takes_nobody_out() {
    let n = Net::new().await;
    let (alice, bob, carol) = (n.phone(1).await, n.phone(2).await, n.phone(3).await);
    let id = three(&n, RoomKind::All, [&alice, &bob, &carol]).await;
    n.w.chain.2.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        n.w.now.fetch_add(3700, Ordering::SeqCst);
        let _ = alice.app.tick().await;
    }
    assert!(alice.app.write(&id, None, "x").await.is_err());
    n.w.chain.2.store(false, Ordering::SeqCst);
    assert_eq!(guests(&alice, &id).await, 2);
    alice.app.write(&id, None, "all here").await.unwrap();
    until(|| async { bob.texts() == ["all here"] && carol.texts() == ["all here"] }).await;
}
