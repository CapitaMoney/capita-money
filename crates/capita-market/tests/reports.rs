// SPDX-License-Identifier: AGPL-3.0-only
//! Reports on their way to the board (ADR 0161, 0196), and age marks.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    missing_docs
)]

mod common;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use capita_chat_net::live::{entry, value};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::Transport as _;
use capita_core::account::AccountStatus;
use capita_keys::types::{DeviceKey, Proof};
use capita_market::age::AgeRules;
use capita_market::banned::Reason;
use capita_market::catalog::{Keep as _, MemoryKeep};
use capita_market::door::Door;
use capita_market::net::{Asking, Host, MarketError};
use capita_market::offer::Offer;
use capita_market::phone::{Draft, Phone, Reached};
use capita_market::report::{
    in_line, Cause, Content, Name, Report, ReportRules, Sent, Slip, Subject, QUOTE_CHARS,
    TITLE_CHARS,
};
use capita_market::{Account, Fault};
use codec::Encode as _;
use common::*;
use ed25519_dalek::{Signer as _, SigningKey};

type P = Phone<MemoryTransport, MemoryKeep>;
const DAY: u64 = 86_400;
const JUNK: Cause = Cause::Banned(Reason::Junk);

fn offer_seen(offer: u8) -> Subject {
    Subject::Offer {
        seller: account(200),
        id: [offer; 32],
        seen: [offer; 32],
    }
}
fn message(text: &str) -> Subject {
    Subject::Message {
        phone: [3; 32],
        account: [0; 32],
        id: [4; 32],
        text: text.into(),
    }
}
fn room(title: &str) -> Subject {
    Subject::Room {
        id: [5; 32],
        title: title.into(),
    }
}
fn content(about: Subject, cause: Cause, words: &str) -> Content {
    Content {
        salt: [1; 32],
        about,
        cause,
        words: words.into(),
    }
}

#[test]
fn a_report_says_what_was_written() {
    let person = Subject::Person {
        account: account(2),
        phone: [8; 32],
    };
    for about in [offer_seen(1), person, room("Garden"), message("hello")] {
        for cause in Cause::all() {
            let one = content(about.clone(), cause, "look at page 3\nplease");
            one.check(&rules().reports).unwrap();
            let bytes = one.to_bytes().unwrap();
            assert_eq!(Content::from_bytes(&bytes).unwrap(), one);
            for n in 0..bytes.len() {
                assert!(Content::from_bytes(&bytes[..n]).is_err());
            }
            assert!(Content::from_bytes(&[&bytes[..], &[0]].concat()).is_err());
        }
    }
    let long = "w".repeat(rules().reports.chars + 1);
    for (about, words, field) in [
        (room(&"t".repeat(TITLE_CHARS + 1)), "", "title"),
        (message(&"m".repeat(QUOTE_CHARS + 1)), "", "text"),
        (message("\u{202e}"), "", "text"),
        (offer_seen(1), &*long, "words"),
        (offer_seen(1), "a\u{2066}b", "words"),
    ] {
        let bad = content(about, Cause::Other, words);
        assert_eq!(bad.check(&rules().reports), Err(Fault::Field(field)));
    }
    assert_eq!(Content::clean(" a\u{202e}b\r\nc\u{7} ", 100), "a b\nc");
    assert_eq!(Content::clean("xxxx", 2), "xx");
}

#[test]
fn no_bytes_break_the_reader() {
    let mut x: u32 = 7;
    for n in 0..4_000 {
        let bytes: Vec<u8> = (0..n % 300)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                x.to_le_bytes()[3]
            })
            .collect();
        let bytes = [&[3][..], &bytes].concat();
        let _ = (Content::from_bytes(&bytes), Slip::from_bytes(&bytes));
        let _ = (Sent::from_bytes(&bytes), Draft::from_bytes(&bytes));
    }
}

/// Urgent first, if a verified person says so; then what most verified
/// people reported; then the oldest. One voice a person, and none about
/// oneself.
#[test]
fn the_line_is_fair() {
    let of = |by: u8, about: Subject, cause, at, verified| Report {
        slip: Slip {
            at,
            by: account(by),
            signer: DeviceKey::Ed25519([0; 32]),
            hand: [0; 32],
            digest: [by ^ u8::try_from(at % 251).unwrap(); 32],
            proof: None,
        },
        content: content(about, cause, ""),
        verified,
    };
    let all = vec![
        of(1, offer_seen(1), JUNK, 10, true),
        of(2, offer_seen(2), JUNK, 20, true),
        of(3, offer_seen(2), JUNK, 21, true),
        of(3, offer_seen(2), Cause::Other, 22, true),
        of(4, offer_seen(3), Cause::Child, 30, false),
        of(5, offer_seen(3), JUNK, 31, false),
        of(6, offer_seen(4), Cause::Child, 40, true),
        of(200, offer_seen(5), Cause::Child, 50, true),
    ];
    let line = in_line(all);
    let order: Vec<u8> = line
        .iter()
        .map(|(name, _)| match name {
            Name::Offer(_, id) => id[0],
            _ => 0,
        })
        .collect();
    assert_eq!(order, [4, 2, 1, 3]);
    let second = &line[1].1;
    assert_eq!((second.reports.len(), second.since()), (2, 20));
    assert_eq!(second.reports[&account(3)].content.cause, Cause::Other);
}

// --------------------------------------------------------------- the way

struct World {
    net: MemoryNet,
    chain: Arc<Chain>,
    host: Arc<Host<MemoryKeep>>,
    held: Arc<MemoryKeep>,
    hop: capita_chat::reach::Hop,
}

struct One {
    member: Member,
    phone: P,
}

impl World {
    /// A host, a board of two with desks, and somebody on it without one.
    async fn new() -> (Self, One, One) {
        let (net, chain) = (MemoryNet::new(), Chain::new());
        let held = Arc::new(MemoryKeep::default());
        let host = Host::new(held.clone(), rules(), AUDIENCE, chain.ledger(), 100);
        let host = Arc::new(host);
        let t = net.transport([100; 32]);
        tokio::spawn(capita_market::net::serve(t.clone(), host.clone()));
        let hop = t.hop();
        let w = Self {
            net,
            chain,
            host,
            held,
            hop,
        };
        let (dora, emil) = (w.one(11, true), w.one(12, true));
        w.desk(&dora).await;
        w.desk(&emil).await;
        w.board(&[11, 12, 13]);
        (w, dora, emil)
    }
    fn one(&self, seed: u8, verified: bool) -> One {
        let member = self.chain.member(seed, verified);
        let (t, at) = (self.net.transport([seed; 32]), vec![self.hop.clone()]);
        let keep = Arc::new(MemoryKeep::default());
        let phone = Phone::new(t, at, keep, rules(), AUDIENCE, self.chain.ledger());
        One { member, phone }
    }
    async fn desk(&self, one: &One) {
        let (desk, _) = one.phone.hearing_desk(&one.member.account).await.unwrap();
        let at = entry("Deciders", "Desks", &one.member.account);
        self.chain.put(at, desk.encode());
    }
    fn board(&self, seeds: &[u8]) {
        let board: Vec<Account> = seeds.iter().map(|n| account(*n)).collect();
        self.chain.put(value("Deciders", "Board"), board.encode());
    }
    fn later(&self, secs: u64) {
        self.chain.now.fetch_add(secs, Ordering::SeqCst);
    }
    fn letters(&self) -> usize {
        let names = self.held.names();
        names.iter().filter(|n| n.starts_with("j-")).count()
    }
}

impl One {
    fn draft(&self, about: Subject, words: &str) -> Draft {
        let (me, signer) = (&self.member.account, self.member.device());
        let mut draft = self
            .phone
            .write_report(me, about, JUNK, words, signer)
            .unwrap();
        let challenge = draft.slip(&AUDIENCE).challenge(&AUDIENCE).unwrap();
        draft.proof = Some(self.member.sign(&challenge));
        draft
    }
    async fn reads(&self) -> Vec<String> {
        let all = self.phone.reports(&self.member.account).await.unwrap();
        let reports = all.into_iter().flat_map(|(_, c)| c.reports.into_values());
        reports.map(|r| r.content.words).collect()
    }
}

fn refused(e: MarketError) -> String {
    match e {
        MarketError::Refused { code, .. } => code,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn a_report_reaches_the_board_and_nobody_else() {
    let (w, dora, emil) = World::new().await;
    let (ada, other) = (w.one(1, true), w.one(2, true));
    let draft = ada.draft(offer_seen(1), "It is mine");
    let kept = Draft::from_bytes(&draft.encode()).unwrap();
    assert_eq!(kept, draft);
    let got = ada.phone.tell_report(&draft).await.unwrap();
    let want = Reached {
        board: 3,
        no_desk: 1,
        reached: 2,
    };
    assert_eq!(got, want);
    for one in [&dora, &emil] {
        assert_eq!(one.reads().await, ["It is mine"]);
    }
    assert!(other.reads().await.is_empty());
    // Whoever asks the host learns neither what is said nor who says it.
    let t = w.net.transport([50; 32]);
    let asked = Asking::from(&t, &w.hop).await.unwrap();
    let all = asked.reports(&account(11), 10).await.unwrap();
    assert_eq!(all.len(), 1);
    let has = |what: &[u8]| all[0].1.windows(what.len()).any(|w| w == what);
    assert!(!has(&account(1)) && !has(&account(200)) && !has(b"It is mine"));
    asked.close();
    // Twice is once.
    ada.phone.tell_report(&draft).await.unwrap();
    assert_eq!(w.letters(), 2);

    // Somebody new on the board gets it without another signature, and who
    // left reads nothing new.
    let fred = w.one(14, true);
    w.desk(&fred).await;
    w.board(&[12, 14]);
    let got = ada.phone.tell_report(&kept).await.unwrap();
    assert_eq!((got.board, got.reached), (2, 2));
    assert_eq!(fred.reads().await, ["It is mine"]);
    w.host.tend().await;
    assert_eq!(w.letters(), 2);
    assert!(dora.reads().await.is_empty());

    // A host that starts anew has them still; after their days they go.
    let again = Host::new(w.held.clone(), rules(), AUDIENCE, w.chain.ledger(), 100);
    w.later(rules().reports.days * DAY - 10);
    again.tend().await;
    assert_eq!(w.letters(), 2);
    w.later(20);
    again.tend().await;
    assert_eq!(w.letters(), 0);
    assert!(emil.reads().await.is_empty());
    let late = ada.phone.tell_report(&draft).await;
    assert_eq!(late, Err(MarketError::Fault(Fault::Expired)));
}

#[tokio::test]
async fn false_reports_are_refused() {
    let (w, dora, emil) = World::new().await;
    let (ada, guest) = (w.one(1, true), w.one(2, false));
    let good = ada.draft(offer_seen(1), "x");
    let t = w.net.transport([50; 32]);
    let host = Asking::from(&t, &w.hop).await.unwrap();
    let desk = dora
        .phone
        .hearing_desk(&dora.member.account)
        .await
        .unwrap()
        .0;
    let put = |slip: Slip, hand: [u8; 32], to: Account, box_key: [u8; 32]| {
        let sent = Sent::write(&slip, b"inside", &hand, (to, box_key), &AUDIENCE);
        let bytes = sent.unwrap().to_bytes().unwrap();
        let host = &host;
        async move { host.put_report(&bytes).await.map_err(refused) }
    };
    let hand = SigningKey::from_bytes(&[6; 32]);
    // Signed by Ada, with this hand.
    let signed = |at: u64| {
        let mut slip = Slip {
            at,
            by: account(1),
            signer: ada.member.device(),
            hand: hand.verifying_key().to_bytes(),
            digest: [7; 32],
            proof: None,
        };
        let challenge = slip.challenge(&AUDIENCE).unwrap();
        slip.proof = Some(ada.member.sign(&challenge));
        slip
    };
    let (to, key) = (dora.member.account, desk.box_key);
    let bad = |code: &str| Err(code.to_owned());
    // another hand than the slip names
    assert_eq!(
        put(signed(NOW), [5; 32], to, key).await,
        bad("signature")
    );
    // somebody who decides nothing; a desk that is not theirs
    assert_eq!(
        put(signed(NOW), [6; 32], account(1), key).await,
        bad("gone")
    );
    assert_eq!(
        put(signed(NOW), [6; 32], to, [9; 32]).await,
        bad("outdated")
    );
    // not signed by the account
    let mut false_slip = signed(NOW);
    false_slip.by = account(2);
    assert_eq!(
        put(false_slip, [6; 32], to, key).await,
        bad("key")
    );
    let mut false_slip = signed(NOW);
    false_slip.digest = [8; 32];
    assert_eq!(
        put(false_slip, [6; 32], to, key).await,
        bad("signature")
    );
    let mut false_slip = signed(NOW);
    false_slip.proof = Some(Proof::Ed25519(hand.sign(b"no").to_bytes()));
    assert_eq!(
        put(false_slip, [6; 32], to, key).await,
        bad("signature")
    );
    // too old, or from tomorrow
    let old = signed(NOW - 91 * DAY);
    assert_eq!(put(old, [6; 32], to, key).await, bad("expired"));
    assert_eq!(
        put(signed(NOW + DAY), [6; 32], to, key).await,
        bad("expired")
    );
    assert_eq!(w.letters(), 0);
    // What the slip does not name is thrown away by the reader.
    assert_eq!(put(signed(NOW), [6; 32], to, key).await, Ok(()));
    assert!(dora.reads().await.is_empty());

    // So many a day, counted by the host.
    for n in 1..rules().reports.per_day {
        let n = u8::try_from(n).unwrap();
        ada.phone
            .tell_report(&ada.draft(offer_seen(n), "x"))
            .await
            .unwrap();
    }
    let more = ada.phone.tell_report(&good).await.unwrap_err();
    assert_eq!(refused(more), "too-much");
    w.later(DAY);
    let next = ada.draft(offer_seen(9), "next");
    ada.phone.tell_report(&next).await.unwrap();

    // The key of a locked account says nothing; nobody has to have an ID.
    w.chain.status(&account(1), AccountStatus::HolderFrozen);
    w.later(DAY);
    let locked = ada.draft(offer_seen(8), "x");
    let no = ada.phone.tell_report(&locked).await.unwrap_err();
    assert_eq!(refused(no), "key");
    guest
        .phone
        .tell_report(&guest.draft(room("Cellar"), "guest"))
        .await
        .unwrap();
    // What a locked account said before counts as that of somebody unknown.
    let all = emil.phone.reports(&emil.member.account).await.unwrap();
    assert!(all
        .iter()
        .all(|(_, c)| c.reports.values().all(|r| !r.verified)));
    assert!(emil.reads().await.contains(&"guest".to_owned()));
}

/// People without an ID never keep a verified person's reports away.
#[tokio::test]
async fn a_crowd_without_an_id_fills_half() {
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let mut few = rules();
    few.reports.waiting = 4;
    let held = Arc::new(MemoryKeep::default());
    let host = Arc::new(Host::new(held, few, AUDIENCE, chain.ledger(), 100));
    let t = net.transport([100; 32]);
    tokio::spawn(capita_market::net::serve(t.clone(), host));
    let w = World {
        net,
        hop: t.hop(),
        host: Arc::new(Host::new(
            Arc::new(MemoryKeep::default()),
            rules(),
            AUDIENCE,
            chain.ledger(),
            1,
        )),
        held: Arc::new(MemoryKeep::default()),
        chain,
    };
    let dora = w.one(11, true);
    w.desk(&dora).await;
    w.board(&[11]);
    let mut came = Vec::new();
    for n in 1..=7 {
        let one = w.one(n, n > 3);
        let told = one.phone.tell_report(&one.draft(offer_seen(n), "x")).await;
        came.push(told.map(|r| r.reached).map_err(refused));
    }
    let full = || Err("full".to_owned());
    assert_eq!(came, [Ok(1), Ok(1), full(), Ok(1), Ok(1), full(), full()]);
}

#[tokio::test]
async fn the_app_reports_and_reads_as_text() {
    let (w, dora, _) = World::new().await;
    let ada = w.chain.member(1, true);
    let door = |seed: u8| {
        let (t, at) = (w.net.transport([seed; 32]), vec![w.hop.clone()]);
        let keep = Arc::new(MemoryKeep::default());
        Door::new(t, at, keep, rules(), AUDIENCE, w.chain.ledger())
    };
    let hex = |b: &[u8]| capita_chat_net::content::hex(b);
    let app = door(1);
    let text = serde_json::json!({
        "about": { "kind": "offer", "seller": hex(&account(200)), "id": hex(&[1; 32]), "title": "Song", "then": "market" },
        "cause": "copies", "words": " my song ",
    });
    let (me, signer) = (hex(&ada.account), hex(&ada.device().encode()));
    let written = app.write_report(&me, &text.to_string(), &signer).unwrap();
    let written: serde_json::Value = serde_json::from_str(&written).unwrap();
    let challenge = capita_chat_net::content::unhex::<32>(written["challenge"].as_str().unwrap());
    let proof = hex(&ada.sign(&challenge.unwrap()).encode());
    let told = app
        .tell_report(written["draft"].as_str().unwrap(), &proof)
        .await;
    let told: serde_json::Value = serde_json::from_str(&told.unwrap()).unwrap();
    assert_eq!(
        told,
        serde_json::json!({ "board": 3, "noDesk": 1, "reached": 2 })
    );
    let all = dora.phone.reports(&dora.member.account).await.unwrap();
    assert_eq!(all.len(), 1);
    let report = all[0].1.reports.values().next().unwrap();
    assert_eq!(report.content.words, "my song");
    assert!(report.verified);
    assert!(app.write_report(&me, "{}", &signer).is_err());
    assert!(app.tell_report("00", &proof).await.is_err());
    assert_eq!(app.reports(&me).await.unwrap(), "[]");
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
