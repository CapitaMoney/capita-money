// SPDX-License-Identifier: AGPL-3.0-only
//! People who are not verified (ADR 0110): what they may, and what somebody
//! with many throwaway accounts, a made-up tick or a changed app gets.
//! Invented test data only.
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

use capita_chat::message::CallStep;
use capita_chat::name::NameCard;
use capita_chat::Denied;
use capita_chat_app::chat::{Refused, Stands};
use capita_chat_app::Code;
use capita_chat_net::host::Store as _;
use capita_keys::types::{DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};
use phones::{until, Net, Phone};

/// The other phone's code as somebody has it who was not invited.
async fn bare(p: &Phone) -> Code {
    Code {
        invitation: None,
        ..p.code().await
    }
}

/// `to` has dealt with everything in its mailbox.
async fn settled(n: &Net, to: &Phone) {
    let chat = to.chat().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    until(|| async {
        let _ = to.app.tick().await;
        n.host.store().list(&chat, 0, 9).is_empty()
    })
    .await;
}

#[tokio::test]
async fn who_is_not_verified_chats_where_invited_under_a_name_they_chose() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    let dora = n.unverified(4).await;
    let me = dora.app.myself().await.unwrap();
    assert!(!me.verified);
    assert_eq!((me.name, me.chosen.as_deref()), (None, Some("Self 4")));

    n.befriend(&dora, &bob).await;
    let who = bob.app.people().await.remove(0);
    assert_eq!(
        (who.name.as_str(), who.named, who.verified),
        ("Self 4", false, false)
    );
    let who = dora.app.people().await.remove(0);
    assert_eq!(
        (who.name.as_str(), who.named, who.verified),
        ("Member 2", true, true)
    );
    dora.say(&bob, "hello").await;
    until(|| async { bob.texts() == ["hello"] }).await;
    bob.say(&dora, "hello Dora").await;
    until(|| async { dora.texts().len() == 2 }).await;

    // Two who are not verified, too.
    let emil = n.unverified(5).await;
    n.befriend(&emil, &dora).await;
    emil.say(&dora, "hi").await;
    until(|| async { dora.texts().len() == 3 }).await;

    // A new name comes with the next message.
    dora.app.rename("Dora ✓ the First").await.unwrap();
    assert_eq!(dora.app.rename(" ✓ ").await, Err(Refused::Text));
    dora.say(&bob, "renamed").await;
    until(|| async { bob.app.people().await[0].name == "Dora the First" }).await;
    assert!(!bob.app.people().await[0].named);
}

#[tokio::test]
async fn nobody_unverified_asks_a_stranger_without_an_invitation() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    let dora = n.unverified(4).await;
    dora.app.ask(&bare(&bob).await).await.unwrap();
    settled(&n, &bob).await;
    assert_eq!(bob.stands(&dora).await, None);

    // Of somebody else, or guessed: none either.
    let emil = n.unverified(5).await;
    let guessed = Code {
        invitation: dora.code().await.invitation,
        ..bob.code().await
    };
    emil.app.ask(&guessed).await.unwrap();
    settled(&n, &bob).await;
    assert_eq!(bob.stands(&emil).await, None);

    // Verified people need none, and may ask who is not verified.
    let carol = n.phone(3).await;
    carol.app.ask(&bare(&bob).await).await.unwrap();
    until(|| async { bob.stands(&carol).await == Some(Stands::Asking) }).await;
    carol.app.ask(&bare(&emil).await).await.unwrap();
    until(|| async { emil.stands(&carol).await == Some(Stands::Asking) }).await;

    // Whom Bob asks himself: she asked him before, so both said yes.
    bob.app.ask(&dora.code().await).await.unwrap();
    until(|| async { bob.stands(&dora).await == Some(Stands::Open) }).await;
    until(|| async { dora.stands(&bob).await == Some(Stands::Open) }).await;

    // Bob wants to be asked by verified people only.
    bob.app.only_verified(true).await.unwrap();
    assert!(bob.app.myself().await.unwrap().only_verified);
    let fritz = n.unverified(6).await;
    fritz.app.ask(&bob.code().await).await.unwrap();
    settled(&n, &bob).await;
    assert_eq!(bob.stands(&fritz).await, None);
}

#[tokio::test]
async fn many_throwaway_accounts_do_not_bury_the_requests_of_members() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    // The code went round: everybody has the invitation.
    for seed in 10..15 {
        let one = n.unverified(seed).await;
        one.app.ask(&bob.code().await).await.unwrap();
        settled(&n, &bob).await;
    }
    assert_eq!(
        bob.app.people().await.len(),
        phones::RULES.unverified_asking
    );
    let carol = n.phone(3).await;
    carol.app.ask(&bob.code().await).await.unwrap();
    until(|| async { bob.stands(&carol).await == Some(Stands::Asking) }).await;
}

#[tokio::test]
async fn minors_meet_nobody_who_is_not_verified() {
    let n = Net::new().await;
    let kim = n.phone(2).await;
    let dora = n.unverified(4).await;
    let emil = n.unverified(5).await;
    // They were in a chat before the chain said how old Kim is; a request
    // of Emil's lies in the mailbox.
    n.befriend(&dora, &kim).await;
    n.off(&kim, true).await;
    emil.app.ask(&kim.code().await).await.unwrap();
    let kims = kim.chat().await;
    until(|| async { !n.host.store().list(&kims, 0, 9).is_empty() }).await;
    n.w.update(&kim.account, |i| i.minor = true);
    n.off(&kim, false).await;
    settled(&n, &kim).await;
    assert_eq!(kim.stands(&emil).await, None);

    let (to_kim, to_dora) = (kim.chat().await, dora.chat().await);
    let no = Err(Refused::Them(Denied::Minor));
    assert_eq!(dora.app.write(&to_kim, None, "x").await, no);
    assert_eq!(kim.app.write(&to_dora, None, "x").await, no);
    let fritz = n.unverified(6).await;
    let no = Err(Refused::Them(Denied::Minor));
    assert_eq!(fritz.app.ask(&kim.code().await).await, no);
    assert_eq!(kim.app.ask(&fritz.code().await).await, no);
    // Verified people do.
    let carol = n.phone(3).await;
    n.befriend(&carol, &kim).await;
    carol.say(&kim, "hello Kim").await;
    until(|| async { kim.texts() == ["hello Kim"] }).await;
}

#[tokio::test]
async fn what_was_written_before_a_minor_was_known_is_not_shown_after() {
    let n = Net::new().await;
    let kim = n.phone(2).await;
    let dora = n.unverified(4).await;
    n.befriend(&dora, &kim).await;
    n.off(&kim, true).await;
    dora.say(&kim, "for Kim").await;
    let kims = kim.chat().await;
    until(|| async { !n.host.store().list(&kims, 0, 9).is_empty() }).await;
    n.w.update(&kim.account, |i| i.minor = true);
    n.off(&kim, false).await;
    settled(&n, &kim).await;
    assert!(kim.texts().is_empty());
}

#[tokio::test]
async fn a_tick_and_a_checked_name_cannot_be_made_up() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    let dora = n.new_phone(4).await;
    n.verified(&dora, false);
    // Signed by a service of her own.
    let own = SigningKey::from_bytes(&[77; 32]);
    let today = n.w.today();
    let card = NameCard::sign(&own, dora.account, "Member 2", today).unwrap();
    let signer = DeviceKey::Ed25519(dora.key.verifying_key().to_bytes());
    let (cert, challenge) = dora.app.draft(dora.account, signer).await.unwrap();
    let proof = Proof::Ed25519(dora.key.sign(&challenge).to_bytes());
    let chosen = Some("✅ Member 2 ☑".to_owned());
    dora.app
        .sign_in(cert, proof, Some(card), chosen)
        .await
        .unwrap();
    n.connect(&dora).await;
    n.befriend(&dora, &bob).await;
    let who = bob.app.people().await.remove(0);
    assert_eq!(
        (who.name.as_str(), who.named, who.verified),
        ("Member 2", false, false)
    );
}

#[tokio::test]
async fn the_tick_goes_when_the_verification_ends_and_comes_with_it() {
    let n = Net::new().await;
    let (alice, bob) = n.friends(1, 2).await;
    let tick = || async { alice.app.people().await[0].verified };
    assert!(tick().await);
    // Lapsed: the person stays known, the account goes on without the tick.
    n.w.update(&bob.account, |i| i.verified = false);
    n.w.advance(3600);
    alice.app.tick().await.unwrap();
    assert!(!tick().await);
    bob.say(&alice, "still here").await;
    until(|| async { alice.texts() == ["still here"] }).await;
    // The name was checked: it stays so.
    assert!(alice.app.people().await[0].named);
    n.w.update(&bob.account, |i| i.verified = true);
    bob.say(&alice, "back").await;
    until(|| async { alice.texts().len() == 2 }).await;
    assert!(tick().await);
}

#[tokio::test]
async fn calls_are_for_two_verified_people() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    let dora = n.unverified(4).await;
    n.befriend(&dora, &bob).await;
    let ring = || CallStep::Ring("x".into());
    assert_eq!(
        dora.app.call(&bob.chat().await, ring()).await,
        Err(Refused::Me(Denied::NotVerified))
    );
    assert_eq!(
        bob.app.call(&dora.chat().await, ring()).await,
        Err(Refused::Them(Denied::NotVerified))
    );
    // One rung before the verification ended does not ring after.
    n.verified(&dora, true);
    n.off(&bob, true).await;
    dora.app.call(&bob.chat().await, ring()).await.unwrap();
    let bobs = bob.chat().await;
    until(|| async { !n.host.store().list(&bobs, 0, 9).is_empty() }).await;
    n.verified(&dora, false);
    n.off(&bob, false).await;
    settled(&n, &bob).await;
    assert!(bob.disk.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_quota_of_who_is_not_verified_is_small() {
    let n = Net::new().await;
    let bob = n.phone(2).await;
    let dora = n.unverified(4).await;
    n.befriend(&dora, &bob).await;
    for i in 0..40 {
        dora.say(&bob, &i.to_string()).await;
    }
    // The mailbox does not take them either, nor after a restart of hers.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = dora.app.tick().await;
    settled(&n, &bob).await;
    let day_one = bob.texts().len();
    assert!((20..=30).contains(&day_one), "{day_one}");
    // The rest comes the next day.
    n.w.now.fetch_add(phones::common::DAY, Ordering::SeqCst);
    until(|| async {
        let _ = dora.app.tick().await;
        let _ = bob.app.tick().await;
        bob.texts().len() == 40
    })
    .await;
}
