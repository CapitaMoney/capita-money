// SPDX-License-Identifier: AGPL-3.0-only
//! The verified chat end to end, with test data only: Capita-key login,
//! one account per person, end-to-end encryption, rights, posts, quota.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::chain::{ChainView, MemoryChain, Trusted};
use capita_chat::check::Identity;
use capita_chat::group::{ChatDevice, ChatGroup, Incoming};
use capita_chat::message::{Body, ChatMessage};
use capita_chat::name::NameCard;
use capita_chat::post::{Post, SignedPost};
use capita_chat::quota::{Limits, Quota};
use capita_chat::reach::{Hop, Reach, SignedReach};
use capita_chat::rights::{may_chat, may_post, may_receive, Writer};
use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat::{ChatError, Context, Denied};
use capita_keys::encoding::account_of;
use capita_keys::types::{AccountBytes, Audience, DeviceKey, Proof};
use ed25519_dalek::{Signer as _, SigningKey};

const TODAY: u32 = 20_500;
const DAYS: u32 = 30;
const AUDIENCE: Audience = Audience([7; 32]);

fn ctx<'a>(chain: &'a MemoryChain, trusted: &'a Trusted, today: u32) -> Context<'a, MemoryChain> {
    Context {
        chain,
        audience: AUDIENCE,
        trusted,
        today,
        cert_days: DAYS,
    }
}

fn cert(
    key: &SigningKey,
    account: AccountBytes,
    chat_key: [u8; 32],
    kind: Kind,
    from: u32,
    until: u32,
) -> SignedCert {
    let cert = ChatCert {
        account,
        signer: DeviceKey::Ed25519(key.verifying_key().to_bytes()),
        chat_key,
        kind,
        from_day: from,
        until_day: until,
    };
    let proof = Proof::Ed25519(key.sign(&cert.challenge(&AUDIENCE)).to_bytes());
    SignedCert { cert, proof }
}

struct Member {
    key: SigningKey,
    account: AccountBytes,
    device: ChatDevice,
}

struct World {
    chain: MemoryChain,
    issuer: SigningKey,
    trusted: Trusted,
}

impl World {
    fn new() -> Self {
        let issuer = SigningKey::from_bytes(&[200; 32]);
        let trusted = Trusted {
            issuers: vec![issuer.verifying_key().to_bytes()],
            ..Trusted::default()
        };
        Self {
            chain: MemoryChain::new(),
            issuer,
            trusted,
        }
    }

    /// Opens an account; `person` = verified as that person.
    fn member(&mut self, seed: u8, person: Option<u8>, name: &str) -> Member {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let device_key = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        let account = account_of(&device_key);
        self.chain.open(account, device_key);
        if let Some(p) = person {
            self.chain.verify(&account, [p; 32]);
        }
        let mut device = ChatDevice::new().unwrap();
        let signed = cert(
            &key,
            account,
            device.chat_key().unwrap(),
            Kind::Person,
            TODAY,
            TODAY + DAYS - 1,
        );
        let card = person.map(|_| NameCard::sign(&self.issuer, account, name, TODAY).unwrap());
        let chosen = person
            .is_none()
            .then(|| device.sign_name(&account, name).unwrap());
        device.set_identity(Identity {
            cert: signed,
            name: card,
            chosen,
        });
        Member {
            key,
            account,
            device,
        }
    }

    fn ctx(&self) -> Context<'_, MemoryChain> {
        ctx(&self.chain, &self.trusted, TODAY)
    }
}

/// Alice starts a chat with Bob; Bob joins.
fn pair(w: &World, alice: &Member, bob: &Member) -> (ChatGroup, ChatGroup) {
    let c = w.ctx();
    let (a, welcome) = alice
        .device
        .create_pair(&c, &bob.device.key_package().unwrap())
        .unwrap();
    let (b, _) = bob.device.join_pair(&c, &welcome, |_, _| true).unwrap();
    (a, b)
}

/// `to` reads what `from` sent.
fn read(
    group: &mut ChatGroup,
    to: &Member,
    c: &Context<'_, MemoryChain>,
    from: &Member,
    wire: &[u8],
) -> Result<Incoming, ChatError> {
    group.take(&to.device, c, wire, |_| from.device.identity().cloned())
}

fn text(m: &Incoming) -> &ChatMessage {
    match &m.message {
        Body::Text(m) => m,
        other => panic!("no text: {other:?}"),
    }
}

#[test]
fn two_verified_members_chat_end_to_end_with_comments() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let (mut a, mut b) = pair(&w, &alice, &bob);
    assert_eq!(a.members(), vec![alice.account, bob.account]);
    assert_eq!(b.members(), a.members());

    let c = w.ctx();
    let out = a
        .send(&alice.device, &c, &ChatMessage::new("Hello Max"))
        .unwrap();
    assert!(
        !out.wire.windows(9).any(|x| x == b"Hello Max"),
        "the text travels encrypted"
    );
    let m = read(&mut b, &bob, &c, &alice, &out.wire).unwrap();
    assert_eq!(text(&m).text, "Hello Max");
    assert_eq!(m.from.account, alice.account);
    assert_eq!(m.from.shown(), (Some("Erika Mustermann"), true));
    assert_eq!(m.id, out.id);

    // A comment under Alice's message.
    let reply = b
        .send(&bob.device, &c, &ChatMessage::comment(m.id, "Hello Erika"))
        .unwrap();
    let r = read(&mut a, &alice, &c, &bob, &reply.wire).unwrap();
    assert_eq!(text(&r).parent, Some(out.id));
    assert_eq!(r.from.name.as_deref(), Some("Max Mustermann"));
}

#[test]
fn an_unverified_member_chats_under_a_name_of_their_own() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let carol = w.member(3, None, "Carol  ✓");
    let (_, mut a) = pair(&w, &carol, &alice);
    let c = w.ctx();
    let id = a.id();
    let mut of_carol = carol.device.chat(&id).unwrap().unwrap();
    let out = of_carol
        .send(&carol.device, &c, &ChatMessage::new("hello"))
        .unwrap();
    assert_eq!(alice.device.account_of(&out.wire), Some(carol.account));
    let m = read(&mut a, &alice, &c, &carol, &out.wire).unwrap();
    // The name is said to be self-chosen, and holds no tick of its own.
    assert_eq!(m.from.shown(), (Some("Carol"), false));
    let who = may_chat(&w.chain, &carol.account, TODAY).unwrap();
    assert_eq!((who.verified, who.counted), (false, carol.account));

    // Somebody on the way who changes the name breaks the signature.
    let mut other = carol.device.identity().unwrap().clone();
    other.chosen.as_mut().unwrap().name = "Erika Mustermann".into();
    let key = carol.device.chat_key().unwrap();
    assert_eq!(c.identity(&other, &key), Err(ChatError::BadNameCard));
    // Nor does a changed app get a tick through: signed, but no name.
    for bad in [
        "Carol ✓",
        "Carol \u{2714}\u{FE0F}",
        " Carol",
        "",
        "\u{202E}loraC",
    ] {
        assert!(carol
            .device
            .sign_name(&carol.account, bad)
            .map_or(true, |n| n.name != bad));
    }
}

#[test]
fn a_second_account_of_the_same_person_never_writes() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    // Same person, younger account (rule 21: the younger is the double).
    let again = w.member(9, Some(1), "Erika Mustermann");
    let c = w.ctx();
    let mut a = alice.device.create_group(&c).unwrap();
    let mut add = |w: &World| {
        a.add(
            &alice.device,
            &w.ctx(),
            &again.device.key_package().unwrap(),
        )
        .unwrap_err()
    };
    assert_eq!(add(&w), ChatError::Denied(Denied::SecondAccount));
    let post = Post {
        forum: [1; 32],
        parent: None,
        day: TODAY,
        text: "new start".into(),
    };
    assert_eq!(
        SignedPost::write(&again.device, &c, post).unwrap_err(),
        ChatError::Denied(Denied::SecondAccount)
    );
}

#[test]
fn a_ban_takes_effect_at_once_in_every_app() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let (mut a, mut b) = pair(&w, &alice, &bob);

    // Bob's app still has the chain of before the ban; Alice's has the new one.
    let before = w.chain.clone();
    w.chain
        .update(&bob.account, |i| i.social_ban_until = Some(TODAY + 31));
    let out = b
        .send(
            &bob.device,
            &ctx(&before, &w.trusted, TODAY),
            &ChatMessage::new("tip"),
        )
        .unwrap();
    assert_eq!(
        read(&mut a, &alice, &w.ctx(), &bob, &out.wire).unwrap_err(),
        ChatError::Denied(Denied::SocialBan { until: TODAY + 31 })
    );
    // A current app does not even send.
    assert_eq!(
        b.send(&bob.device, &w.ctx(), &ChatMessage::new("tip"))
            .unwrap_err(),
        ChatError::Denied(Denied::SocialBan { until: TODAY + 31 })
    );
}

#[test]
fn a_posting_ban_ends_on_its_day() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    w.chain
        .update(&alice.account, |i| i.posting_ban_until = Some(TODAY + 3));
    let post = |day| Post {
        forum: [1; 32],
        parent: None,
        day,
        text: "back".into(),
    };
    assert_eq!(
        SignedPost::write(&alice.device, &w.ctx(), post(TODAY)).unwrap_err(),
        ChatError::Denied(Denied::PostingBan { until: TODAY + 3 })
    );
    let later = ctx(&w.chain, &w.trusted, TODAY + 3);
    assert!(SignedPost::write(&alice.device, &later, post(TODAY + 3)).is_ok());
}

#[test]
fn an_inactive_account_does_not_write() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    w.chain.update(&alice.account, |i| i.active = false);
    assert_eq!(
        alice.device.create_group(&w.ctx()).err(),
        Some(ChatError::Denied(Denied::Inactive))
    );
}

#[test]
fn certificates_that_do_not_hold_are_refused() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let c = w.ctx();
    let mut a = alice.device.create_group(&c).unwrap();

    let try_add = |a: &mut ChatGroup,
                   signed: SignedCert,
                   name: Option<NameCard>,
                   device: Option<ChatDevice>| {
        let mut d = device.unwrap_or_else(|| ChatDevice::new().unwrap());
        d.set_identity(Identity {
            cert: signed,
            name,
            chosen: None,
        });
        a.add(&alice.device, &c, &d.key_package().unwrap())
            .unwrap_err()
    };
    let fresh = || ChatDevice::new().unwrap();

    // Signed by a key that is not Bob's.
    let d = fresh();
    let mut forged = cert(
        &alice.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + 1,
    );
    forged.cert.signer = DeviceKey::Ed25519(bob.key.verifying_key().to_bytes());
    assert_eq!(
        try_add(&mut a, forged, None, Some(d)),
        ChatError::BadSignature
    );

    // Signed by a key that is not on Bob's account.
    let d = fresh();
    let stranger = SigningKey::from_bytes(&[77; 32]);
    let other = cert(
        &stranger,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + 1,
    );
    assert_eq!(
        try_add(&mut a, other, None, Some(d)),
        ChatError::KeyNotOnAccount
    );

    // Expired, and longer than the rules allow.
    let d = fresh();
    let old = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY - 40,
        TODAY - 11,
    );
    assert_eq!(try_add(&mut a, old, None, Some(d)), ChatError::Expired);
    let d = fresh();
    let long = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + DAYS,
    );
    assert_eq!(try_add(&mut a, long, None, Some(d)), ChatError::Expired);

    // A bot certificate (2discuss AG: no bots).
    let d = fresh();
    let bot = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Other(1),
        TODAY,
        TODAY + 1,
    );
    assert_eq!(
        try_add(&mut a, bot, None, Some(d)),
        ChatError::KindNotAllowed
    );

    // Bob's certificate on another device: its chat key is not the leaf's.
    let copied = bob.device.identity().unwrap().cert.clone();
    assert_eq!(try_add(&mut a, copied, None, None), ChatError::KeyMismatch);

    // A name card from a service that is not trusted: the name is missing.
    let d = fresh();
    let ok = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + 1,
    );
    let fake = NameCard::sign(
        &SigningKey::from_bytes(&[66; 32]),
        bob.account,
        "Someone Else",
        TODAY,
    )
    .unwrap();
    let nameless = Identity {
        cert: ok,
        name: Some(fake),
        chosen: None,
    };
    let checked = w.ctx().identity(&nameless, &d.chat_key().unwrap()).unwrap();
    assert_eq!((checked.account, checked.name), (bob.account, None));

    // One that says it is from the trusted service, but is not signed by it.
    let d = fresh();
    let ok = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + 1,
    );
    let mut forged = nameless.name.unwrap();
    forged.issuer = w.trusted.issuers[0];
    assert_eq!(
        try_add(&mut a, ok, Some(forged), Some(d)),
        ChatError::BadNameCard
    );

    // A name card of another account.
    let d = fresh();
    let ok = cert(
        &bob.key,
        bob.account,
        d.chat_key().unwrap(),
        Kind::Person,
        TODAY,
        TODAY + 1,
    );
    let alices = alice.device.identity().unwrap().name.clone();
    assert_eq!(try_add(&mut a, ok, alices, Some(d)), ChatError::BadNameCard);
}

#[test]
fn forum_posts_are_signed_readable_by_all_and_commented() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let carol = w.member(3, None, "Carol");
    let c = w.ctx();
    let forum = [5; 32];
    let post = SignedPost::write(
        &alice.device,
        &c,
        Post {
            forum,
            parent: None,
            day: TODAY,
            text: "Who sells a bike in Freiburg?".into(),
        },
    )
    .unwrap();
    let bytes = post.to_bytes().unwrap();
    let read = SignedPost::from_bytes(&bytes).unwrap();
    assert_eq!(read, post);
    let writer = read.verify(&c).unwrap();
    assert_eq!(writer.account, alice.account);
    assert_eq!(writer.name.as_deref(), Some("Erika Mustermann"));

    // Changed text: the signature no longer holds.
    let mut changed = read.clone();
    changed.post.text = "Who buys a bike?".into();
    assert_eq!(changed.verify(&c).unwrap_err(), ChatError::BadSignature);

    // Bob comments; Carol (unverified) may read but not write.
    let comment = SignedPost::write(
        &bob.device,
        &c,
        Post {
            forum,
            parent: Some(post.id().unwrap()),
            day: TODAY,
            text: "I do".into(),
        },
    )
    .unwrap();
    assert_eq!(comment.verify(&c).unwrap().account, bob.account);
    assert_eq!(comment.post.parent, Some(post.id().unwrap()));
    assert_eq!(
        SignedPost::write(
            &carol.device,
            &c,
            Post {
                forum,
                parent: None,
                day: TODAY,
                text: "me too".into()
            }
        )
        .unwrap_err(),
        ChatError::Denied(Denied::NotVerified)
    );
    assert!(w.chain.account(&carol.account).is_some());
}

#[test]
fn the_quota_counts_per_person_and_day() {
    let limits = Limits {
        messages_per_day: 2,
        unverified_messages_per_day: 1,
        posts_per_day: 1,
    };
    let who = |n: u8, verified| Writer {
        counted: [n; 32],
        verified,
        minor: false,
    };
    let full = Err(ChatError::QuotaReached);
    let mut q = Quota::new();
    let p = who(1, true);
    assert!(q.message(&limits, &p, TODAY).is_ok());
    assert!(q.message(&limits, &p, TODAY).is_ok());
    assert_eq!(q.message(&limits, &p, TODAY), full);
    assert!(q.post(&limits, &p.counted, TODAY).is_ok());
    assert_eq!(q.post(&limits, &p.counted, TODAY), full);
    // Unverified: fewer.
    let u = who(2, false);
    assert!(q.message(&limits, &u, TODAY).is_ok());
    assert_eq!(q.message(&limits, &u, TODAY), full);
    assert!(q.message(&limits, &p, TODAY + 1).is_ok());
}

#[test]
fn the_limits_come_from_the_rules_file() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml");
    let set = capita_rulefile::RuleSet::from_toml(&std::fs::read_to_string(path).unwrap()).unwrap();
    let limits = Limits {
        messages_per_day: set.chat.messages_per_day.value,
        unverified_messages_per_day: set.chat.unverified_messages_per_day.value,
        posts_per_day: set.chat.posts_per_day.value,
    };
    assert_eq!(limits.messages_per_day, 500);
    assert_eq!(limits.unverified_messages_per_day, 30);
    assert_eq!(limits.posts_per_day, 20);
    assert_eq!(set.chat.cert_days.value, DAYS);
    // The mailbox values (ADR 0039): a longest message fits into a letter,
    // a letter into a box.
    let item = usize::try_from(set.chat.mailbox_item_bytes.value).unwrap();
    assert!(item > capita_chat::message::MAX_TEXT * 4);
    assert!(set.chat.mailbox_box_bytes.value >= set.chat.mailbox_item_bytes.value);
    assert_eq!(set.chat.mailbox_keep_days.value, 14);
    assert_eq!(set.chat.forum_keep_days.value, 30);
}

#[test]
fn identities_survive_their_bytes() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let id = alice.device.identity().unwrap();
    assert_eq!(&Identity::from_bytes(&id.to_bytes().unwrap()).unwrap(), id);
    let mut bytes = id.to_bytes().unwrap();
    bytes.push(0);
    assert!(Identity::from_bytes(&bytes).is_err());
    assert!(Identity::from_bytes(&bytes[..10]).is_err());
}

// ------------------------------------------------------------ reach cards

fn reach(w: &World, member: &Member, net: u8, from: u32, until: u32) -> SignedReach {
    let _ = w;
    member
        .device
        .sign_reach(Reach {
            device: Hop {
                key: [net; 32],
                relays: vec!["https://relay.example.org".into()],
                direct: vec!["192.0.2.7:7843".into(), "[2001:db8::7]:7843".into()],
            },
            box_key: BoxKey::from_seed([net; 32]).unwrap().public(),
            mailbox: Some(Hop {
                key: [77; 32],
                relays: vec!["http://10.0.0.2:3340".into()],
                direct: vec![],
            }),
            from_day: from,
            until_day: until,
        })
        .unwrap()
}

#[test]
fn a_reach_card_binds_network_and_box_key_to_the_chat_key() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let card = reach(&w, &alice, 5, TODAY, TODAY + 6);
    let key = alice.device.chat_key().unwrap();
    card.verify(&key, TODAY, DAYS).unwrap();
    let again = SignedReach::from_bytes(&card.to_bytes().unwrap()).unwrap();
    assert_eq!(again, card);
    again.verify(&key, TODAY + 6, DAYS).unwrap();

    // Another member's chat key: not hers.
    assert_eq!(
        card.verify(&bob.device.chat_key().unwrap(), TODAY, DAYS),
        Err(ChatError::KeyMismatch)
    );
    // Out of its days, or longer than a certificate.
    assert_eq!(card.verify(&key, TODAY + 7, DAYS), Err(ChatError::Expired));
    assert_eq!(card.verify(&key, TODAY - 1, DAYS), Err(ChatError::Expired));
    let long = reach(&w, &alice, 5, TODAY, TODAY + DAYS);
    assert_eq!(long.verify(&key, TODAY, DAYS), Err(ChatError::Expired));
    // A changed network key breaks the signature.
    let mut forged = card.clone();
    forged.reach.device.key = [6; 32];
    assert_eq!(
        forged.verify(&key, TODAY, DAYS),
        Err(ChatError::BadSignature)
    );
    // A card Bob signs with Alice's chat key named in it does not hold.
    let mut stolen = reach(&w, &bob, 5, TODAY, TODAY + 6);
    stolen.chat_key = key;
    assert_eq!(
        stolen.verify(&key, TODAY, DAYS),
        Err(ChatError::BadSignature)
    );
}

#[test]
fn reach_cards_refuse_addresses_that_are_none() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bad = |hop: Hop| {
        alice
            .device
            .sign_reach(Reach {
                device: hop,
                box_key: [1; 32],
                mailbox: None,
                from_day: TODAY,
                until_day: TODAY,
            })
            .err()
    };
    let malformed = |what| Some(ChatError::Malformed(what));
    assert_eq!(
        bad(Hop {
            key: [1; 32],
            relays: vec!["ftp://x".into()],
            direct: vec![]
        }),
        malformed("relay url")
    );
    assert_eq!(
        bad(Hop {
            key: [1; 32],
            relays: vec![],
            direct: vec!["somewhere".into()]
        }),
        malformed("direct address")
    );
    assert_eq!(
        bad(Hop {
            key: [1; 32],
            relays: vec!["https://a b".into()],
            direct: vec![]
        }),
        malformed("relay url")
    );
    assert_eq!(
        bad(Hop {
            key: [1; 32],
            relays: vec!["https://r".into(); 5],
            direct: vec![]
        }),
        malformed("too many addresses")
    );
    // Cut short anywhere: refused, never a panic.
    let card = reach(&w, &alice, 5, TODAY, TODAY).to_bytes().unwrap();
    for n in 0..card.len() {
        assert!(SignedReach::from_bytes(&card[..n]).is_err());
    }
}

// -------------------------------------------------------- sealed letters

#[test]
fn a_sealed_letter_opens_only_with_its_box_key() {
    let bob_box = BoxKey::generate().unwrap();
    let carol_box = BoxKey::generate().unwrap();
    let letter = Letter::new(LetterKind::Welcome, b"welcome bytes".to_vec());
    let sealed = letter.seal(&bob_box.public()).unwrap();
    assert!(
        !sealed.windows(7).any(|x| x == b"welcome"),
        "nothing readable"
    );
    assert_eq!(
        sealed.len() % 256,
        1 + 32 + 4 + 16,
        "padded: version, kem, length, tag"
    );
    assert_eq!(bob_box.open(&sealed).unwrap(), letter);
    assert_eq!(carol_box.open(&sealed), Err(ChatError::Unreadable));
    // Two seals of the same letter look different (fresh KEM output).
    assert_ne!(letter.seal(&bob_box.public()).unwrap(), sealed);
    // Any changed byte: refused.
    for i in [1, 20, 40, sealed.len() - 1] {
        let mut bad = sealed.clone();
        bad[i] ^= 1;
        assert!(bob_box.open(&bad).is_err(), "byte {i}");
    }
    // Cut short: refused.
    assert!(bob_box.open(&sealed[..sealed.len() - 1]).is_err());
    // The same seed gives the same key (the device keeps the seed).
    let again = BoxKey::from_seed(*bob_box.seed()).unwrap();
    assert_eq!(again.public(), bob_box.public());
    assert_eq!(again.open(&sealed).unwrap(), letter);
}

#[test]
fn padding_hides_the_length_in_steps() {
    let key = BoxKey::generate().unwrap();
    let size = |n: usize| {
        Letter::new(LetterKind::Mls, vec![7; n])
            .seal(&key.public())
            .unwrap()
            .len()
    };
    assert_eq!(size(1), size(200));
    assert!(size(300) > size(200));
    let big = Letter::new(LetterKind::Other(99), vec![1; 100_000]);
    let opened = key.open(&big.seal(&key.public()).unwrap()).unwrap();
    assert_eq!(opened.kind, LetterKind::Other(99));
    assert_eq!(opened.body.len(), 100_000);
}

#[test]
fn the_letter_id_of_a_chat_message_is_its_message_id() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let bob = w.member(2, Some(2), "Max Mustermann");
    let (mut a, mut b) = pair(&w, &alice, &bob);
    let c = w.ctx();
    let out = a
        .send(&alice.device, &c, &ChatMessage::new("through the mailbox"))
        .unwrap();
    let letter = Letter::new(LetterKind::Mls, out.wire.clone());
    assert_eq!(letter.id(), out.id);
    let bob_box = BoxKey::generate().unwrap();
    let opened = bob_box
        .open(&letter.seal(&bob_box.public()).unwrap())
        .unwrap();
    let m = read(&mut b, &bob, &c, &alice, &opened.body).unwrap();
    assert_eq!(m.id, letter.id());
    assert_ne!(
        Letter::new(LetterKind::Welcome, out.wire.clone()).id(),
        letter.id(),
        "other kinds have their own ids"
    );
}

#[test]
fn a_posting_ban_still_receives_a_social_ban_does_not() {
    let mut w = World::new();
    let alice = w.member(1, Some(1), "Erika Mustermann");
    let carol = w.member(3, None, "Carol");
    w.chain
        .update(&alice.account, |i| i.posting_ban_until = Some(TODAY + 30));
    assert!(may_post(&w.chain, &alice.account, TODAY).is_err());
    assert_eq!(
        may_receive(&w.chain, &alice.account, TODAY).map(|r| r.counted),
        Ok([1; 32])
    );
    w.chain
        .update(&alice.account, |i| i.social_ban_until = Some(TODAY + 30));
    assert_eq!(
        may_receive(&w.chain, &alice.account, TODAY),
        Err(Denied::SocialBan { until: TODAY + 30 })
    );
    assert!(may_receive(&w.chain, &carol.account, TODAY).is_ok());
}

#[test]
fn a_device_from_a_seed_keeps_its_chat_key_and_its_signatures_hold() {
    use capita_chat::seal::BoxKey;
    let one = ChatDevice::from_seed(&[9; 32]).unwrap();
    let two = ChatDevice::from_seed(&[9; 32]).unwrap();
    assert_eq!(one.chat_key().unwrap(), two.chat_key().unwrap());
    assert_ne!(
        one.chat_key().unwrap(),
        ChatDevice::from_seed(&[8; 32]).unwrap().chat_key().unwrap()
    );
    let reach = Reach {
        device: Hop::key([1; 32]),
        box_key: BoxKey::from_seed([2; 32]).unwrap().public(),
        mailbox: None,
        from_day: TODAY,
        until_day: TODAY + 1,
    };
    let signed = one.sign_reach(reach).unwrap();
    signed
        .verify(&two.chat_key().unwrap(), TODAY, DAYS)
        .unwrap();
}
