// SPDX-License-Identifier: AGPL-3.0-only
//! What strangers send, broken in every way a dice finds (task 2.69,
//! `tools/hostile`): nothing here may crash or hang, and what is signed
//! or named by its hash has one form only.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, missing_docs)]

use capita_hostile::{feed, rounds};

use capita_chat::cert::{ChatCert, Kind, SignedCert};
use capita_chat::check::Identity;
use capita_chat::message::{Body, CallSignal, CallStep, ChatMessage, RoomStep};
use capita_chat::name::{ChosenName, NameCard};
use capita_chat::post::{Post, SignedPost};
use capita_chat::reach::{Hop, Reach, SignedReach};
use capita_chat::request::{Door, SignedRequest};
use capita_chat::room::{Room, RoomKind};
use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_chat::ChatError;
use capita_keys::types::{DeviceKey, Proof};
use ed25519_dalek::SigningKey;

fn hop() -> Hop {
    Hop {
        key: [3; 32],
        relays: vec!["https://relay.example/".into(), "http://b".into()],
        direct: vec!["192.0.2.1:4433".into(), "[2001:db8::1]:1".into()],
    }
}

fn reach() -> SignedReach {
    SignedReach {
        reach: Reach {
            device: hop(),
            box_key: [4; 32],
            mailbox: Some(hop()),
            from_day: 20_000,
            until_day: 20_029,
        },
        chat_key: [5; 32],
        signature: [6; 64],
    }
}

fn identity(signer: DeviceKey, proof: Proof, name: bool) -> Identity {
    let card = NameCard::sign(&SigningKey::from_bytes(&[9; 32]), [1; 32], "Zoë Ä", 20_000);
    Identity {
        cert: SignedCert {
            cert: ChatCert {
                account: [1; 32],
                signer,
                chat_key: [2; 32],
                kind: Kind::Person,
                from_day: 20_000,
                until_day: 20_029,
            },
            proof,
        },
        name: name.then(|| card.unwrap()),
        chosen: (!name).then(|| ChosenName {
            name: "Zoë".into(),
            signature: [1; 64],
        }),
    }
}

fn people() -> Vec<Identity> {
    vec![
        identity(DeviceKey::Ed25519([7; 32]), Proof::Ed25519([8; 64]), true),
        identity(
            DeviceKey::Hardware([2; 33]),
            Proof::Hardware([8; 64]),
            false,
        ),
    ]
}

/// Whatever is read is written the same: two texts of bytes for one thing
/// would be two ids, or a signature under another's words.
fn one_form<T>(
    name: &str,
    good: &[T],
    write: impl Fn(&T) -> Result<Vec<u8>, ChatError>,
    read: impl Fn(&[u8]) -> Result<T, ChatError>,
) {
    let good: Vec<_> = good.iter().map(|g| write(g).unwrap()).collect();
    for bytes in &good {
        assert!(read(bytes).is_ok(), "{name}: the example is no good");
    }
    feed(name, &good, rounds(30_000), |bytes| {
        if let Ok(thing) = read(bytes) {
            assert_eq!(write(&thing).unwrap(), bytes, "{name}: another form");
        }
    });
}

#[test]
fn letters_cards_and_posts() {
    one_form("hop", &[hop()], Hop::to_bytes, Hop::from_bytes);
    one_form(
        "reach",
        &[reach()],
        SignedReach::to_bytes,
        SignedReach::from_bytes,
    );
    one_form(
        "identity",
        &people(),
        Identity::to_bytes,
        Identity::from_bytes,
    );
    let cards: Vec<_> = people().into_iter().filter_map(|p| p.name).collect();
    one_form("name", &cards, NameCard::to_bytes, NameCard::from_bytes);
    let texts = [None, Some([1; 32])].map(|parent| ChatMessage {
        parent,
        text: "Grüße, 你好".into(),
    });
    one_form(
        "text",
        &texts,
        ChatMessage::to_bytes,
        ChatMessage::from_bytes,
    );
    let steps = [
        CallStep::Ring("v=0 offer".into()),
        CallStep::Answer([1; 32], "v=0 answer".into()),
        CallStep::End([1; 32]),
    ];
    let mut bodies = steps
        .map(|step| Body::Call(CallSignal { at: 1, step }))
        .to_vec();
    bodies.extend(texts.map(Body::Text));
    bodies.extend([RoomStep::Leave, RoomStep::End].map(Body::Room));
    one_form("body", &bodies, Body::to_bytes, Body::from_bytes);
    let posts: Vec<_> = people()
        .into_iter()
        .map(|identity| SignedPost {
            post: Post {
                forum: [1; 32],
                parent: Some([2; 32]),
                day: 20_000,
                text: "a post".into(),
            },
            identity,
            signature: [3; 64],
        })
        .collect();
    one_form("post", &posts, SignedPost::to_bytes, SignedPost::from_bytes);
    let requests = [
        Door::Phone(None),
        Door::Phone(Some([7; 16])),
        Door::Room([8; 32]),
    ]
    .map(|door| SignedRequest {
        reach: reach(),
        key_package: vec![1; 300],
        answer: true,
        door,
        signature: [2; 64],
    });
    one_form(
        "request",
        &requests,
        SignedRequest::to_bytes,
        SignedRequest::from_bytes,
    );
    let room = Room {
        kind: RoomKind::Verified,
        opener: [1; 32],
        account: [2; 32],
        salt: [3; 16],
        title: "Gärtner im Süden".into(),
    };
    one_form("room", &[room], Room::to_bytes, Room::from_bytes);
}

#[test]
fn sealed_letters() {
    let key = BoxKey::from_seed([1; 32]).unwrap();
    let letter = Letter::new(LetterKind::Mls, vec![7; 700]);
    let sealed = letter.seal(&key.public()).unwrap();
    assert_eq!(key.open(&sealed).unwrap(), letter);
    feed(
        "seal",
        std::slice::from_ref(&sealed),
        rounds(3_000),
        |bytes| {
            assert!(bytes == sealed || key.open(bytes).is_err());
        },
    );
}
