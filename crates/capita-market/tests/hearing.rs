// SPDX-License-Identifier: AGPL-3.0-only
//! The words of both sides reach those who decide, and nobody else (ADR
//! 0196).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::live::{entry, value};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::{Public, Transport as _};
use capita_market::catalog::{Keep as _, MemoryKeep};
use capita_market::chain::Case;
use capita_market::door::Door;
use capita_market::hearing::{hash, Desk, DeskKeys, Hearing, Passed, Subject, Words, WORDS_CHARS};
use capita_market::net::{Asking, Host, MarketError};
use capita_market::phone::{Heard, Phone};
use capita_market::{Account, Fault};
use codec::Encode as _;
use common::*;

type P = Phone<MemoryTransport, MemoryKeep>;
const SALE: Subject = Subject::Sale(7);

struct One {
    me: Account,
    phone: P,
    keep: Arc<MemoryKeep>,
}

struct World {
    net: MemoryNet,
    chain: Arc<Chain>,
    host: Arc<Host<MemoryKeep>>,
    held: Arc<MemoryKeep>,
    hop: Hop,
}

fn case(seats: u8, votes: &[Account]) -> Case {
    Case {
        opened: 1,
        places: 2000,
        file: [0; 32],
        parties: vec![account(1), account(2)],
        answers: 3,
        seats,
        round: 0,
        votes: votes.iter().map(|who| (*who, None)).collect(),
        free_since: 1,
        due: 9,
        last: 99,
        by: None,
    }
}

impl World {
    fn new() -> Self {
        let (net, chain) = (MemoryNet::new(), Chain::new());
        let held = Arc::new(MemoryKeep::default());
        let host = Host::new(held.clone(), rules(), AUDIENCE, chain.ledger(), 100);
        let host = Arc::new(host);
        let t = net.transport([100; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), host.clone()));
        let hop = t.hop();
        Self {
            net,
            chain,
            host,
            held,
            hop,
        }
    }

    /// Somebody with a phone; `desk`: it is named on the ledger.
    async fn one(&self, seed: u8, desk: bool) -> One {
        let me = self.chain.member(seed, true).account;
        let keep = Arc::new(MemoryKeep::default());
        let (t, at) = (self.net.transport([seed; 32]), vec![self.hop.clone()]);
        let phone = Phone::new(t, at, keep.clone(), rules(), AUDIENCE, self.chain.ledger());
        let one = One { me, phone, keep };
        if desk {
            self.desk(&one).await;
        }
        one
    }

    async fn desk(&self, one: &One) {
        let (desk, there) = one.phone.hearing_desk(&one.me).await.unwrap();
        assert!(!there);
        let at = entry("Deciders", "Desks", &one.me);
        self.chain.put(at, desk.encode());
        assert!(one.phone.hearing_desk(&one.me).await.unwrap().1);
    }

    fn open(&self, seats: u8, votes: &[Account], said: &[(Account, [u8; 32])]) {
        let key = SALE.encode();
        let put = |item, value| self.chain.put(entry("Deciders", item, &key), value);
        put("Cases", case(seats, votes).encode());
        put("Said", said.to_vec().encode());
    }

    fn close(&self) {
        let key = SALE.encode();
        for item in ["Cases", "Said"] {
            self.chain.remove(&entry("Deciders", item, &key));
        }
    }

    fn later(&self, secs: u64) {
        self.chain.now.fetch_add(secs, Ordering::SeqCst);
    }
}

impl One {
    async fn look(&self) -> Option<Heard> {
        self.phone.hearing(&self.me, &SALE).await.unwrap()
    }
    async fn texts(&self) -> Vec<String> {
        let heard = self.look().await.unwrap();
        heard.words.into_iter().map(|(_, w)| w.text).collect()
    }
    fn kept(&self) -> usize {
        let names = self.keep.names();
        names.iter().filter(|n| n.starts_with("z-")).count()
    }
}

#[tokio::test]
async fn both_sides_reach_those_drawn_and_nobody_else() {
    let w = World::new();
    let (buyer, seller) = (w.one(1, true).await, w.one(2, true).await);
    let (ann, bob) = (w.one(11, true).await, w.one(12, true).await);
    let curious = w.one(13, true).await;
    let mut offer = bike(3);
    offer.text = "Like new".into();
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "  It is rusty ", Some(offer.clone()));
    let b = b.await.unwrap();
    let s = seller
        .phone
        .write_words(&seller.me, &SALE, "It was not", None);
    let s = s.await.unwrap();
    w.open(5, &[ann.me, bob.me], &[(buyer.me, b), (seller.me, s)]);

    let heard = buyer.look().await.unwrap();
    assert_eq!((heard.reached, heard.no_desk), (2, 0));
    assert!(heard.hearing.jury);
    seller.look().await.unwrap();
    assert_eq!(ann.texts().await, ["It is rusty", "It was not"]);
    let heard = bob.look().await.unwrap();
    assert_eq!(heard.words[0].1.about.as_ref(), Some(&offer));
    assert_eq!(heard.words[0].1.by, buyer.me);

    // The other side reads nothing but its own, nor does anybody else.
    assert_eq!(buyer.texts().await, ["It is rusty"]);
    assert!(curious.look().await.unwrap().words.is_empty());
    // What the host has does not show a word of it.
    let to = Asking::from(&w.net.transport([50; 32]), &w.hop)
        .await
        .unwrap();
    let passed = to.passed(&SALE, &ann.me).await.unwrap();
    // the writers', and what Bob hands on
    assert!(passed.len() >= 2);
    for p in &passed {
        let bytes = p.to_bytes().unwrap();
        assert!(!bytes.windows(5).any(|w| w == b"rusty"));
        let other = DeskKeys::of(&[1; 32]).unwrap();
        let hearing = heard.hearing.clone();
        assert!(p.open(&other, &hearing, &AUDIENCE).is_err());
    }

    // Decided: hosts and phones forget it.
    w.close();
    w.host.tend().await;
    assert!(w.held.names().iter().all(|n| !n.starts_with("c-")));
    for one in [&buyer, &seller, &ann, &bob] {
        assert!(one.look().await.is_none());
        assert!(one.kept() > 0);
    }
    w.later(86_401);
    for one in [&buyer, &seller, &ann, &bob] {
        assert!(one.look().await.is_none());
        assert_eq!(one.kept(), 0);
    }
}

#[tokio::test]
async fn a_seat_filled_anew_gets_the_words_from_the_others() {
    let w = World::new();
    let buyer = w.one(1, true).await;
    let (ann, bob) = (w.one(11, true).await, w.one(12, true).await);
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "It is rusty", None);
    let said = [(buyer.me, b.await.unwrap())];
    w.open(5, &[ann.me, bob.me], &said);
    buyer.look().await.unwrap();
    assert_eq!(ann.texts().await.len(), 1);
    assert_eq!(bob.texts().await.len(), 1);

    let bob_words = bob.look().await.unwrap().words[0].1.to_bytes().unwrap();
    let seed = bob
        .keep
        .get(&format!("h-{}", capita_chat_net::content::hex(&bob.me)));
    let bob_keys = DeskKeys::of(&seed.unwrap().try_into().unwrap()).unwrap();
    let ann_desk = ann.phone.hearing_desk(&ann.me).await.unwrap().0;

    // Bob said nothing for a week: Cleo is drawn, and has no desk yet. The
    // buyer's phone is off from here on.
    let cleo = w.one(13, false).await;
    w.open(5, &[ann.me, cleo.me], &said);
    assert_eq!(ann.look().await.unwrap().no_desk, 1);
    assert!(cleo.texts().await.is_empty());
    w.desk(&cleo).await;
    assert!(cleo.texts().await.is_empty());
    assert_eq!(ann.look().await.unwrap().no_desk, 0);
    assert_eq!(cleo.texts().await, ["It is rusty"]);

    // Bob no longer decides: his phone forgets, his letters count for
    // nothing, and the host drops what was for him.
    assert!(bob.look().await.unwrap().words.is_empty());
    assert_eq!(bob.kept(), 0);
    w.host.tend().await;
    let to = Asking::from(&w.net.transport([50; 32]), &w.hop)
        .await
        .unwrap();
    let of_bob = Passed::write(
        &bob_words,
        SALE,
        (bob.me, &bob_keys),
        (ann.me, ann_desk.box_key),
        &AUDIENCE,
    );
    let refused = to.put_passed(&of_bob.unwrap().to_bytes().unwrap()).await;
    assert!(
        matches!(refused, Err(MarketError::Refused { code, .. }) if code == Fault::KeyNotOnAccount.code())
    );
    assert!(to.passed(&SALE, &bob.me).await.unwrap().is_empty());
    assert!(!to.passed(&SALE, &cleo.me).await.unwrap().is_empty());

    // No jury came together: the board, but for a member who is party to it.
    let (dora, emil) = (w.one(14, true).await, w.one(2, true).await);
    w.chain
        .put(value("Deciders", "Board"), vec![dora.me, emil.me].encode());
    w.open(0, &[], &said);
    buyer.look().await.unwrap();
    assert_eq!(dora.texts().await, ["It is rusty"]);
    assert!(emil.texts().await.is_empty());
    assert!(ann.texts().await.is_empty());
}

#[tokio::test]
async fn a_new_phone_of_who_decides_gets_the_words_again() {
    let w = World::new();
    let buyer = w.one(1, true).await;
    let ann = w.one(11, true).await;
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "It is rusty", None);
    w.open(5, &[ann.me], &[(buyer.me, b.await.unwrap())]);
    buyer.look().await.unwrap();
    assert_eq!(ann.texts().await.len(), 1);
    // The old phone is lost; the desk on the ledger is the new one's.
    let new = w.one(11, true).await;
    assert!(new.texts().await.is_empty());
    buyer.look().await.unwrap();
    assert_eq!(new.texts().await.len(), 1);
}

#[tokio::test]
async fn hosts_take_words_only_from_whom_they_come_and_for_whom_they_are() {
    let w = World::new();
    let buyer = w.one(1, true).await;
    let (ann, curious) = (w.one(11, true).await, w.one(13, true).await);
    let words = Words {
        salt: [5; 32],
        by: buyer.me,
        at: NOW,
        text: "It is rusty".into(),
        about: None,
    };
    let bytes = words.to_bytes().unwrap();
    let mark = hash(&bytes, &AUDIENCE);
    w.open(5, &[ann.me], &[(buyer.me, mark)]);
    let keys = |n: u8| DeskKeys::of(&[n; 32]).unwrap();
    let name = |who: &One, n| {
        let at = entry("Deciders", "Desks", &who.me);
        w.chain.put(at, keys(n).public().encode());
    };
    name(&buyer, 1);
    name(&ann, 2);
    name(&curious, 3);
    let to = Asking::from(&w.net.transport([50; 32]), &w.hop)
        .await
        .unwrap();
    let write = |bytes: &[u8], subject, (from, k): (&One, u8), (who, b): (&One, u8)| {
        let desk: Desk = keys(b).public();
        Passed::write(
            bytes,
            subject,
            (from.me, &keys(k)),
            (who.me, desk.box_key),
            &AUDIENCE,
        )
        .unwrap()
    };
    let put = |p: Passed| {
        let to = &to;
        async move {
            match to.put_passed(&p.to_bytes().unwrap()).await {
                Ok(()) => "ok".to_owned(),
                Err(MarketError::Refused { code, .. }) => code,
                Err(e) => panic!("{e}"),
            }
        }
    };
    let good = || write(&bytes, SALE, (&buyer, 1), (&ann, 2));
    // somebody else, or for somebody else
    let fault = |f: Fault| f.code().to_owned();
    let not = fault(Fault::KeyNotOnAccount);
    assert_eq!(
        put(write(&bytes, SALE, (&curious, 3), (&ann, 2))).await,
        not
    );
    assert_eq!(
        put(write(&bytes, SALE, (&buyer, 1), (&curious, 3))).await,
        not
    );
    // words nobody wrote on the ledger
    assert_eq!(
        put(write(b"other", SALE, (&buyer, 1), (&ann, 2))).await,
        not
    );
    // a case there is not
    let none = write(&bytes, Subject::Sale(8), (&buyer, 1), (&ann, 2));
    assert_eq!(put(none).await, fault(Fault::Gone));
    // signed by another desk, or changed on its way
    let false_key = write(&bytes, SALE, (&buyer, 3), (&ann, 2));
    assert_eq!(put(false_key).await, fault(Fault::BadSignature));
    let mut changed = good();
    changed.sealed[9] ^= 1;
    assert_eq!(put(changed).await, fault(Fault::BadSignature));
    // sealed to a desk that is not the one on the ledger
    let old = write(&bytes, SALE, (&buyer, 1), (&ann, 9));
    assert_eq!(put(old).await, fault(Fault::Outdated));
    assert!(to.passed(&SALE, &ann.me).await.unwrap().is_empty());
    assert_eq!(put(good()).await, "ok");

    // A host that lies about the letters deceives nobody.
    let p = good();
    let said = |by: &One| Hearing {
        said: vec![(by.me, mark)],
        ..Hearing::default()
    };
    assert!(p.open(&keys(2), &said(&buyer), &AUDIENCE).is_ok());
    assert!(p.open(&keys(2), &said(&curious), &AUDIENCE).is_err());
    let mut other = write(b"other", SALE, (&buyer, 1), (&ann, 2));
    other.words = mark;
    assert!(other.open(&keys(2), &said(&buyer), &AUDIENCE).is_err());
    assert_eq!(Passed::from_bytes(&p.to_bytes().unwrap()), Ok(p));
    // After a new start it still has them.
    let again = Host::new(w.held.clone(), rules(), AUDIENCE, w.chain.ledger(), 100);
    w.close();
    again.tend().await;
    assert!(w.held.names().iter().all(|n| !n.starts_with("c-")));
}

#[tokio::test]
async fn nobody_silences_the_other_side_by_copying() {
    let w = World::new();
    let (buyer, seller) = (w.one(1, true).await, w.one(2, true).await);
    let (ann, mean) = (w.one(11, true).await, w.one(10, true).await);
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "It is rusty", None);
    let b = b.await.unwrap();
    // The seller puts the hash of the buyer there first, as their own; and a
    // member drawn has copied the desk of another.
    let desk = ann.phone.hearing_desk(&ann.me).await.unwrap().0;
    let at = entry("Deciders", "Desks", &mean.me);
    w.chain.put(at, desk.encode());
    let said = [(seller.me, b), (buyer.me, b)];
    w.open(5, &[mean.me, ann.me], &said);
    assert_eq!(buyer.look().await.unwrap().reached, 2);
    assert_eq!(ann.texts().await, ["It is rusty"]);
    let heard = ann.look().await.unwrap();
    assert_eq!(heard.words[0].1.by, buyer.me);
}

#[tokio::test]
async fn words_outlive_a_node_that_lags_behind() {
    let w = World::new();
    let (buyer, ann) = (w.one(1, true).await, w.one(11, true).await);
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "It is rusty", None);
    let said = [(buyer.me, b.await.unwrap())];
    // Written and not on the ledger yet: the phone knows what it is for.
    assert_eq!(buyer.phone.hearings(), [SALE]);
    assert!(buyer.look().await.is_none());
    w.later(2 * 86_400);
    assert!(buyer.look().await.is_none());
    assert_eq!(buyer.kept(), 1);
    w.open(5, &[], &said);
    buyer.look().await.unwrap();
    // gone for a moment, then there again
    w.close();
    assert!(buyer.look().await.is_none());
    w.later(3600);
    w.open(5, &[ann.me], &said);
    assert_eq!(buyer.look().await.unwrap().reached, 1);
    w.later(2 * 86_400);
    assert_eq!(buyer.texts().await, ["It is rusty"]);
    assert_eq!(ann.texts().await, ["It is rusty"]);
    // The same quarrel anew, with other words: the old ones go.
    w.open(5, &[ann.me], &[]);
    buyer.look().await.unwrap();
    w.later(86_401);
    buyer.look().await.unwrap();
    assert_eq!(buyer.kept(), 0);
}

#[tokio::test]
async fn who_decides_again_gets_the_words_again() {
    let w = World::new();
    let buyer = w.one(1, true).await;
    let (ann, bob) = (w.one(11, true).await, w.one(12, true).await);
    let b = buyer
        .phone
        .write_words(&buyer.me, &SALE, "It is rusty", None);
    let said = [(buyer.me, b.await.unwrap())];
    w.open(5, &[bob.me], &said);
    buyer.look().await.unwrap();
    // somebody else meanwhile, and the host tidies
    w.open(5, &[ann.me], &said);
    buyer.look().await.unwrap();
    w.host.tend().await;
    w.open(5, &[bob.me], &said);
    buyer.look().await.unwrap();
    assert_eq!(bob.texts().await, ["It is rusty"]);
    // A host that lost everything gets it again in time.
    let lost: Vec<String> = w.held.names().into_iter().collect();
    for name in lost.iter().filter(|n| n.starts_with("c-")) {
        w.held.remove(name);
    }
    let new = w.one(12, true).await;
    let at = entry("Deciders", "Desks", &new.me);
    w.chain.put(
        at,
        bob.phone.hearing_desk(&bob.me).await.unwrap().0.encode(),
    );
    for name in bob.keep.names() {
        if name.starts_with("z-") {
            bob.keep.remove(&name);
        }
    }
    buyer.look().await.unwrap();
    assert!(bob.texts().await.is_empty());
    w.later(7 * 3600);
    buyer.look().await.unwrap();
    assert_eq!(bob.texts().await, ["It is rusty"]);
}

#[tokio::test]
async fn a_host_that_is_silent_holds_up_nobody() {
    let w = World::new();
    let (buyer, ann) = (w.one(1, true).await, w.one(11, true).await);
    // It takes the connection and never answers.
    let mute = w.net.transport([101; 32]);
    let hop = mute.hop();
    tokio::spawn(async move {
        let mut all = Vec::new();
        while let Some(conn) = mute.incoming_public(Public::Market).await {
            all.push(conn);
        }
    });
    let phone = Phone::new(
        w.net.transport([71; 32]),
        vec![hop, w.hop.clone()],
        buyer.keep.clone(),
        rules(),
        AUDIENCE,
        w.chain.ledger(),
    );
    let b = phone.write_words(&buyer.me, &SALE, "It is rusty", None);
    let others = [ann.me, w.one(12, true).await.me, w.one(13, true).await.me];
    w.open(5, &others, &[(buyer.me, b.await.unwrap())]);
    tokio::time::pause();
    let since = tokio::time::Instant::now();
    let heard = phone.hearing(&buyer.me, &SALE).await.unwrap().unwrap();
    assert_eq!(heard.reached, 3);
    // once its time, not once for each letter
    assert!(since.elapsed().as_secs() < 130);
    tokio::time::resume();
    assert_eq!(ann.texts().await, ["It is rusty"]);
}

#[test]
fn words_that_are_none_are_refused() {
    let words = |text: &str| Words {
        salt: [5; 32],
        by: [1; 32],
        at: NOW,
        text: text.into(),
        about: None,
    };
    for bad in [
        "",
        "  ",
        "a\u{202e}b",
        "a\u{7}b",
        &"x".repeat(WORDS_CHARS + 1),
    ] {
        assert!(words(bad).to_bytes().is_err(), "{bad}");
    }
    // nor may the offer beside them turn the writing round
    let mut offer = bike(3);
    offer.title = "a\u{202e}b".into();
    let about = Some(offer);
    assert!(Words {
        about,
        ..words("It is rusty")
    }
    .to_bytes()
    .is_err());
    let most = words(&"\u{1f600}".repeat(WORDS_CHARS));
    let bytes = most.to_bytes().unwrap();
    assert_eq!(Words::from_bytes(&bytes), Ok(most));
    for cut in [0, 1, 40, bytes.len() - 1] {
        assert!(Words::from_bytes(&bytes[..cut]).is_err());
    }
    assert!(Words::from_bytes(&[bytes, vec![0]].concat()).is_err());
}

#[tokio::test]
async fn the_app_speaks_of_cases_in_json() {
    let w = World::new();
    let (buyer, ann) = (w.one(1, true).await, w.one(11, true).await);
    let door = |one: &One, n: u8| {
        let (t, at) = (w.net.transport([n; 32]), vec![w.hop.clone()]);
        let ledger = w.chain.ledger();
        Door::new(t, at, one.keep.clone(), rules(), AUDIENCE, ledger)
    };
    let hex = capita_chat_net::content::hex;
    let (b, a) = (door(&buyer, 61), door(&ann, 62));
    let me = hex(&buyer.me);
    let mark = b
        .write_words(
            &me,
            r#"{"case":{"kind":"sale","id":7},"text":"It is rusty"}"#,
        )
        .await
        .unwrap();
    let raw: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&mark[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    w.open(5, &[ann.me], &[(buyer.me, raw.try_into().unwrap())]);
    let subject = r#"{"kind":"sale","id":7}"#;
    let seen: serde_json::Value =
        serde_json::from_str(&b.hearing(&me, subject).await.unwrap()).unwrap();
    assert_eq!(seen["party"], true);
    assert_eq!(seen["decides"], false);
    assert_eq!(seen["reached"], 1);
    let read = a.hearing(&hex(&ann.me), subject).await.unwrap();
    let read: serde_json::Value = serde_json::from_str(&read).unwrap();
    assert_eq!(read["decides"], true);
    assert_eq!(read["said"][0]["words"]["text"], "It is rusty");
    assert_eq!(a.hearings(), r#"[{"id":7,"kind":"sale"}]"#);
    let desk: serde_json::Value =
        serde_json::from_str(&a.hearing_desk(&hex(&ann.me)).await.unwrap()).unwrap();
    assert_eq!(desk["there"], true);
    w.close();
    assert_eq!(b.hearing(&me, subject).await.unwrap(), "null");
    assert!(b.hearing(&me, r#"{"kind":"else","id":7}"#).await.is_err());
}
