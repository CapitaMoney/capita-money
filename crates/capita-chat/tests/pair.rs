// SPDX-License-Identifier: AGPL-3.0-only
//! Chats of two that live over restarts, renewals and letters out of
//! order. Test data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::{MemoryChain, Trusted};
use capita_chat::check::Identity;
use capita_chat::group::{ChatDevice, ChatGroup};
use capita_chat::message::{Body, CallSignal, CallStep, ChatMessage};
use capita_chat::name::NameCard;
use capita_chat::{ChatError, Context, Denied};
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};

const TODAY: u32 = 20_500;
const DAYS: u32 = 30;
const AUDIENCE: Audience = Audience([7; 32]);

struct World {
    chain: MemoryChain,
    trusted: Trusted,
}

struct Member {
    seed: u8,
    account: AccountBytes,
    device: ChatDevice,
}

impl World {
    fn new() -> Self {
        Self {
            chain: MemoryChain::new(),
            trusted: Trusted {
                issuers: vec![SigningKey::from_bytes(&[200; 32])
                    .verifying_key()
                    .to_bytes()],
                ..Trusted::default()
            },
        }
    }

    fn ctx(&self, today: u32) -> Context<'_, MemoryChain> {
        Context {
            chain: &self.chain,
            audience: AUDIENCE,
            trusted: &self.trusted,
            today,
            cert_days: DAYS,
        }
    }

    fn member(&mut self, seed: u8) -> Member {
        let key = DeviceKey::Ed25519(
            SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
        );
        let account = account_of(&key);
        self.chain.open(account, key);
        self.chain.verify(&account, [seed; 32]);
        let mut m = Member {
            seed,
            account,
            device: ChatDevice::from_seed(&[seed + 100; 32]).unwrap(),
        };
        m.device.set_identity(identity(&m, TODAY));
        m
    }
}

fn identity(m: &Member, from_day: u32) -> Identity {
    let key = SigningKey::from_bytes(&[m.seed; 32]);
    let cert = ChatCert {
        account: m.account,
        signer: DeviceKey::Ed25519(key.verifying_key().to_bytes()),
        chat_key: m.device.chat_key().unwrap(),
        kind: Kind::Person,
        from_day,
        until_day: from_day + DAYS - 1,
    };
    let proof = Proof::Ed25519(key.sign(&cert.challenge(&AUDIENCE)).to_bytes());
    let name = NameCard::sign(
        &SigningKey::from_bytes(&[200; 32]),
        m.account,
        &format!("Member {}", m.seed),
        from_day,
    )
    .unwrap();
    Identity {
        cert: SignedCert { cert, proof },
        name: Some(name),
        chosen: None,
    }
}

/// The newest identity somebody showed.
fn shows(identity: &Identity) -> impl Fn(&[u8; 32]) -> Option<Identity> + '_ {
    move |_| Some(identity.clone())
}

/// Bob asked Alice: Alice starts the chat with his key package.
fn pair(w: &World, alice: &Member, bob: &Member) -> (ChatGroup, ChatGroup) {
    let c = w.ctx(TODAY);
    let kp = bob.device.key_package().unwrap();
    assert_eq!(alice.device.account_in(&kp).unwrap(), bob.account);
    let owner = alice.device.owner_of(&c, &kp).unwrap();
    assert_eq!(owner.checked.account, bob.account);
    assert_eq!(owner.checked.name.as_deref(), Some("Member 2"));
    let (a, welcome) = alice.device.create_pair(&c, &kp).unwrap();
    let key = alice.device.chat_key().unwrap();
    let (b, partner) = bob
        .device
        .join_pair(&c, &welcome, |account, k| {
            *account == alice.account && *k == key
        })
        .unwrap();
    assert_eq!(partner.checked.account, alice.account);
    assert_eq!(a.id(), b.id());
    (a, b)
}

fn restarted(m: &Member) -> Member {
    let device = ChatDevice::from_seed(&[m.seed + 100; 32]).unwrap();
    device.put_back(m.device.kept());
    let mut new = Member {
        seed: m.seed,
        account: m.account,
        device,
    };
    new.device.set_identity(identity(m, TODAY));
    new
}

#[test]
fn a_chat_of_two_goes_on_after_both_phones_restarted() {
    let mut w = World::new();
    let (alice, bob) = (w.member(1), w.member(2));
    let (mut a, b) = pair(&w, &alice, &bob);
    let c = w.ctx(TODAY);
    let first = a.send(&alice.device, &c, &ChatMessage::new("one")).unwrap();
    let id = b.id();
    drop((a, b));
    let (alice, bob) = (restarted(&alice), restarted(&bob));
    let mut b = bob.device.chat(&id).unwrap().unwrap();
    let from_alice = identity(&alice, TODAY);
    let got = b
        .take(&bob.device, &c, &first.wire, shows(&from_alice))
        .unwrap();
    assert_eq!(text(&got.message), "one");
    assert_eq!(got.from.name.as_deref(), Some("Member 1"));
    // The sender's keys went on too: a new message is a new key.
    let mut a = alice.device.chat(&id).unwrap().unwrap();
    let second = a.send(&alice.device, &c, &ChatMessage::new("two")).unwrap();
    assert_ne!(first.wire, second.wire);
    // The state of the reading side was kept with the first message read:
    // reading it again after a restart fails, the second reads.
    let bob = restarted(&bob);
    let mut b = bob.device.chat(&id).unwrap().unwrap();
    assert!(b
        .take(&bob.device, &c, &first.wire, shows(&from_alice))
        .is_err());
    assert_eq!(
        text(
            &b.take(&bob.device, &c, &second.wire, shows(&from_alice))
                .unwrap()
                .message
        ),
        "two"
    );
    // Forgotten: nothing is left to read with.
    b.forget(&bob.device).unwrap();
    assert!(bob.device.chat(&id).unwrap().is_none());
}

#[test]
fn letters_that_overtake_each_other_or_are_lost_do_not_break_a_chat() {
    let mut w = World::new();
    let (alice, bob) = (w.member(1), w.member(2));
    let (mut a, mut b) = pair(&w, &alice, &bob);
    let c = w.ctx(TODAY);
    let from = identity(&alice, TODAY);
    let sent: Vec<Vec<u8>> = (0..300)
        .map(|i| {
            a.send(&alice.device, &c, &ChatMessage::new(&format!("{i}")))
                .unwrap()
                .wire
        })
        .collect();
    let mut text = |i: usize| {
        b.take(&bob.device, &c, &sent[i], shows(&from))
            .map(|m| text(&m.message).to_owned())
    };
    assert_eq!(text(5).unwrap(), "5");
    assert_eq!(text(3).unwrap(), "3");
    assert_eq!(text(4).unwrap(), "4");
    // 200 letters never came.
    assert_eq!(text(299).unwrap(), "299");
    assert_eq!(text(298).unwrap(), "298");
}

#[test]
fn a_step_that_did_not_count_can_be_undone() {
    let mut w = World::new();
    let (alice, bob) = (w.member(1), w.member(2));
    let (mut a, b) = pair(&w, &alice, &bob);
    let sent = {
        let c = w.ctx(TODAY);
        a.send(&alice.device, &c, &ChatMessage::new("hello"))
            .unwrap()
    };
    let from = identity(&alice, TODAY);
    let before = bob.device.kept();
    let id = b.id();
    drop(b);
    // The chain says no just now.
    w.chain.update(&alice.account, |i| i.active = false);
    let mut b = bob.device.chat(&id).unwrap().unwrap();
    assert_eq!(
        b.take(&bob.device, &w.ctx(TODAY), &sent.wire, shows(&from)),
        Err(ChatError::Denied(Denied::Inactive))
    );
    bob.device.put_back(before);
    w.chain.update(&alice.account, |i| i.active = true);
    let mut b = bob.device.chat(&id).unwrap().unwrap();
    assert!(b
        .take(&bob.device, &w.ctx(TODAY), &sent.wire, shows(&from))
        .is_ok());
}

#[test]
fn a_renewed_certificate_carries_the_chat_on_an_old_one_does_not() {
    let mut w = World::new();
    let (mut alice, bob) = (w.member(1), w.member(2));
    let carol = w.member(3);
    let (mut a, mut b) = pair(&w, &alice, &bob);
    let old = identity(&alice, TODAY);
    let later = TODAY + 2 * DAYS;
    let c = w.ctx(later);
    // Alice's own certificate has run out: she cannot write.
    assert_eq!(
        a.send(&alice.device, &c, &ChatMessage::new("x")),
        Err(ChatError::Expired)
    );
    let new = identity(&alice, later);
    alice.device.set_identity(new.clone());
    let sent = |a: &mut ChatGroup| {
        a.send(&alice.device, &c, &ChatMessage::new("x"))
            .unwrap()
            .wire
    };
    let wire = sent(&mut a);
    assert_eq!(
        b.take(&bob.device, &c, &wire, shows(&old)),
        Err(ChatError::Expired)
    );
    let wire = sent(&mut a);
    assert!(b.take(&bob.device, &c, &wire, shows(&new)).is_ok());
    // Another member's identity never speaks for this chat.
    let wire = sent(&mut a);
    assert_eq!(
        b.take(&bob.device, &c, &wire, shows(&identity(&carol, later))),
        Err(ChatError::KeyMismatch)
    );
}

#[test]
fn a_chat_of_two_stays_one_of_two() {
    let mut w = World::new();
    let (alice, bob, carol) = (w.member(1), w.member(2), w.member(3));
    let c = w.ctx(TODAY);
    // A third reader slipped in: Bob does not take the commit.
    let (mut a, mut b) = pair(&w, &alice, &bob);
    let added = a
        .add(&alice.device, &c, &carol.device.key_package().unwrap())
        .unwrap();
    let from = identity(&alice, TODAY);
    assert_eq!(
        b.take(&bob.device, &c, &added.commit, shows(&from)),
        Err(ChatError::Malformed("no message"))
    );
    assert_eq!(b.members().len(), 2);
    // A welcome into a chat of three is no welcome into one of two.
    let mut three = alice.device.create_group(&c).unwrap();
    three
        .add(&alice.device, &c, &carol.device.key_package().unwrap())
        .unwrap();
    let into_three = three
        .add(&alice.device, &c, &bob.device.key_package().unwrap())
        .unwrap();
    assert_eq!(
        bob.device
            .join_pair(&c, &into_three.welcome, |_, _| true)
            .err(),
        Some(ChatError::Malformed("not a chat of two"))
    );
    // Nor is one from somebody Bob did not ask.
    let (_, welcome) = carol
        .device
        .create_pair(&c, &bob.device.key_package().unwrap())
        .unwrap();
    assert_eq!(
        bob.device
            .join_pair(&c, &welcome, |account, _| *account == alice.account)
            .err(),
        Some(ChatError::Malformed("a welcome nobody asked for"))
    );
}

/// What stands in a letter.
fn text(body: &Body) -> &str {
    match body {
        Body::Text(m) => &m.text,
        _ => panic!("no text"),
    }
}

#[test]
fn a_step_of_a_call_goes_through_the_chat_and_nothing_else_reads_as_one() {
    let mut w = World::new();
    let (alice, bob) = (w.member(1), w.member(2));
    let (mut a, mut b) = pair(&w, &alice, &bob);
    let c = w.ctx(TODAY);
    for step in [
        CallStep::Ring("v=0".into()),
        CallStep::Answer([7; 32], "v=0".into()),
        CallStep::End([7; 32]),
    ] {
        let body = Body::Call(CallSignal { at: 5, step });
        let sent = a.send_body(&alice.device, &c, &body).unwrap();
        let got = b
            .take(&bob.device, &c, &sent.wire, shows(&identity(&alice, TODAY)))
            .unwrap();
        assert_eq!(got.message, body);
        // Every byte string is one thing or none.
        let bytes = body.to_bytes().unwrap();
        for n in 0..bytes.len() {
            assert!(Body::from_bytes(&bytes[..n]).is_err());
        }
        assert!(Body::from_bytes(&[&bytes[..], &[0]].concat()).is_err());
        // A forum, or a chat of an older app, takes no call for a text.
        assert!(ChatMessage::from_bytes(&bytes).is_err());
    }
    for step in [
        CallStep::Ring(String::new()),
        CallStep::Answer([7; 32], "x".repeat(33 * 1024)),
    ] {
        let body = Body::Call(CallSignal { at: 5, step });
        assert!(a.send_body(&alice.device, &c, &body).is_err());
    }
}
