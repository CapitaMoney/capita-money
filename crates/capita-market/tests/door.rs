// SPDX-License-Identifier: AGPL-3.0-only
//! The market as the app talks to it: text in, text out.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    missing_docs
)]

mod common;

use std::sync::Arc;

use capita_chat::reach::Hop;
use capita_chat_net::content::hex;
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_core::escrow::{Blame, Delivery, Purchase, Stage};
use capita_core::types::{AccountId, Amount, Timestamp};
use capita_market::catalog::MemoryKeep;
use capita_market::door::{categories, hosts, labels, rules as read_rules, Door};
use capita_market::net::{serve, Host};
use codec::Encode as _;
use common::*;
use serde_json::{json, Value};
use sha2::Digest as _;

/// The rules as the app has them (`features/market/rules.js`), open.
fn text_of_rules() -> String {
    let set = capita_rulefile::RuleSet::read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml"),
    )
    .unwrap();
    let o = &set.market.offers;
    let c = &set.market.corner;
    json!({
        "open": true, "days": o.days.value, "most": o.most.value,
        "titleChars": o.title_chars.value, "textChars": o.text_chars.value,
        "photos": o.photos.value, "photoBytes": o.photo_bytes.value,
        "sellerBytes": o.seller_bytes.value, "fileBytes": o.file_bytes.value,
        "sampleBytes": o.sample_bytes.value, "sellerFileBytes": o.seller_file_bytes.value,
        "changesPerDay": o.changes_per_day.value,
        "guards": [hex(&guard().verifying_key().to_bytes())],
        "bannedWords": o.banned_words.value, "countries": o.countries.value, "effortFee": 300, "ages": [0, 6, 12, 16, 18],
        "reports": { "chars": 1000, "perDay": 5, "waiting": 10000, "days": 90 },
        "corner": {
            "withoutId": c.without_id.value, "places": c.places.value, "most": c.most.value,
            "step": 1, "sellerFileBytes": c.seller_file_bytes.value, "showIdWithinDays": 60,
        },
        "keepEndedDays": 30,
        "tickets": { "longestMinutes": 1_440, "offWithinDays": 14 },
        "earningsHoldDays": 14,
        "chainFreshSecs": 60, "chainStaleSecs": 600,
    })
    .to_string()
}

fn read(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn code<R: core::fmt::Debug>(r: Result<R, capita_market::door::Problem>) -> (String, String) {
    let p = r.unwrap_err();
    (p.code, p.about)
}

#[tokio::test]
async fn sell_find_order_and_answer_in_text() {
    let (rules_, fresh, stale) = read_rules(&text_of_rules()).unwrap();
    assert_eq!((&rules_, fresh, stale), (&rules(), 60, 600));
    assert!(read_rules("{}").is_err());
    let host_key = [101u8; 32];
    let place = json!([{ "key": hex(&host_key), "relays": [] }]).to_string();
    assert!(hosts("[{}]").is_err());

    let (net, chain) = (MemoryNet::new(), Chain::new());
    let t = net.transport(host_key);
    let keep = Arc::new(MemoryKeep::default());
    let host = Host::new(keep, rules_.clone(), AUDIENCE, chain.ledger(), 10);
    tokio::spawn(serve(t, Arc::new(host)));
    let door = |key: u8| -> Door<MemoryTransport, MemoryKeep> {
        let at = vec![Hop::key(host_key)];
        let keep = Arc::new(MemoryKeep::default());
        let t = net.transport([key; 32]);
        Door::new(t, at, keep, rules_.clone(), AUDIENCE, chain.ledger())
    };
    let _ = hosts(&place);
    let (seller, buyer) = (chain.member(1, true), chain.member(2, true));
    let (sells, buys) = (door(1), door(2));
    let me = hex(&seller.account);
    let mut bike = json!({
        "id": "01".repeat(32), "kind": "thing", "category": 26, "title": "Fahrrad",
        "text": "Kein Gutschein", "lang": "de", "price": 10_000, "country": "DE",
        "place": "Freiburg", "pickUp": true, "declared": true,
        "post": [{ "to": "DE", "cash": 500, "currency": "EUR" }],
        "photos": [{ "sha256": hex(&photo_of(&photo(1)).sha256), "bytes": photo(1).len() }],
    });
    let doubt = read(&sells.look_over(&bike.to_string()).unwrap().unwrap());
    assert_eq!(doubt, json!({ "reason": "money", "words": "gutschein" }));
    bike["title"] = "Gutschein".into();
    let r = code(sells.look_over(&bike.to_string()));
    assert_eq!(r, ("banned".into(), "money/gutschein".into()));
    bike["title"] = "Fahrrad".into();
    assert_eq!((sells.live_in("DE"), sells.live_in("")), (Ok(()), Ok(())));
    assert_eq!(
        code(sells.live_in("Germany")),
        ("field".into(), "home".into())
    );
    bike["country"] = "Germany".into();
    let r = code(sells.look_over(&bike.to_string()));
    assert_eq!(r, ("field".into(), "country".into()));
    bike["country"] = "DE".into();
    bike["colour"] = "red".into();
    assert_eq!(code(sells.look_over(&bike.to_string())).0, "app");
    bike.as_object_mut().unwrap().remove("colour");

    let change = json!({ "put": [bike] }).to_string();
    let signer = seller.device().encode();
    let challenge = sells.draft(&me, &signer, &change).await.unwrap();
    let proof = seller.sign(&challenge).encode();
    let done = sells.publish(&proof, &[photo(1)]).await.unwrap();
    assert_eq!(
        read(&done),
        json!([{ "host": hex(&host_key), "changed": null }])
    );
    assert_eq!(code(sells.publish(&proof, &[]).await).0, "app");
    let own = read(&sells.own(&me).unwrap());
    assert_eq!(
        (&own[0]["removed"], &own[0]["offer"]["title"]),
        (&Value::Null, &json!("Fahrrad"))
    );
    assert_eq!(sells.until(&me).unwrap(), Some(TODAY + 59));

    assert_eq!(read(&buys.sync().await)[0]["changed"], 1);
    let got = read(&buys.find(r#"{"words":"fahr","tiers":20000}"#).unwrap());
    assert_eq!(
        (&got["total"], &got["tiers"]),
        (&json!(1), &json!([[10_000, 1]]))
    );
    let one = &got["found"][0];
    assert_eq!(
        (&one["way"], &one["offer"]["since"]),
        (&Value::Null, &json!(TODAY))
    );
    let seen = &one["offer"]["photos"][0]["sha256"];
    assert_eq!(buys.photo(seen.as_str().unwrap()).await.unwrap(), photo(1));
    assert_eq!(buys.find(r#"{"sort":"x"}"#).unwrap_err().code, "app");
    let hash = one["hash"].as_str().unwrap();
    assert_eq!(buys.cost(&me, hash, "shipping", None, None), Ok(10_300));
    assert_eq!(code(buys.cost(&me, hash, "digital", None, None)).0, "field");

    let mut order = json!({
        "buyer": hex(&buyer.account), "seller": me, "hash": hash, "delivery": "shipping", "country": "FR",
        "address": "Weg 1", "note": "danke",
    });
    // Not sent to France.
    let r = code(buys.order(&order.to_string()).await);
    assert_eq!(r, ("field".into(), "country".into()));
    order["country"] = "DE".into();
    let pay = read(&buys.order(&order.to_string()).await.unwrap());
    assert_eq!(
        (&pay["amount"], &pay["item"]),
        (&json!(10_300), &json!("01".repeat(32)))
    );
    let id = pay["order"].as_str().unwrap();
    assert_eq!(code(buys.stands(id).await).0, "not-bought");
    let raw: [u8; 32] = (0..32)
        .map(|i| u8::from_str_radix(&id[2 * i..2 * i + 2], 16).unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    chain.buy(
        3,
        &Purchase {
            buyer: AccountId(buyer.account),
            seller: AccountId(seller.account),
            item: [1; 32],
            order: raw,
            amount: Amount::from_cents(10_300),
            delivery: Delivery::Shipping,
            stage: Stage::Waiting,
            blame: Blame::None,
            bought: Timestamp::from_secs(NOW),
            due: Timestamp::from_secs(NOW),
        },
    );
    let stands = read(&buys.stands(id).await.unwrap());
    assert_eq!(
        (&stands["number"], &stands["stage"]),
        (&json!(3), &json!("waiting"))
    );
    assert!(read(&buys.deliver(id).await.unwrap())[0]["code"].is_null());
    let got = read(&sells.ordered(&me, id).await.unwrap());
    assert_eq!(
        (&got["fits"], &got["address"]),
        (&json!(true), &json!("Weg 1"))
    );
    assert_eq!(got["offer"]["title"], "Fahrrad");
    sells.answer(&me, id, "sent", "RR 1").await.unwrap();
    let answers = read(&buys.answers(id).await.unwrap());
    assert_eq!(
        answers,
        json!([{ "about": "sent", "at": NOW, "text": "RR 1" }])
    );
    assert_eq!(read(&buys.bought())[0]["offer"]["title"], "Fahrrad");
    buys.forget(id).unwrap();
    assert_eq!(read(&buys.bought()), json!([]));

    // Ended.
    let end = json!({ "end": ["01".repeat(32)] }).to_string();
    let challenge = sells.draft(&me, &signer, &end).await.unwrap();
    let proof = seller.sign(&challenge).encode();
    sells.publish(&proof, &[]).await.unwrap();
    buys.sync().await;
    assert_eq!(read(&buys.find("{}").unwrap())["total"], 0);
    assert_eq!(
        read(&categories())[0],
        json!({ "code": 1, "name": "music", "kind": "work" })
    );
}

/// What the upload tool of the app calls (ADR 0151).
#[tokio::test]
async fn a_work_is_locked_given_and_its_key_sent_in_text() {
    let (rules_, ..) = read_rules(&text_of_rules()).unwrap();
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let t = net.transport([1; 32]);
    let (seller, buyer) = (chain.member(1, true), chain.member(2, true));
    let at = vec![Hop::key([101; 32])];
    let keep = Arc::new(MemoryKeep::default());
    let sells = Door::new(t, at, keep, rules_, AUDIENCE, chain.ledger());
    let names = read(&labels());
    assert_eq!(names[0], json!({ "code": 1, "name": "snippet" }));
    let me = hex(&seller.account);
    let work = b"Es war einmal ein Lied.".to_vec();
    let item: [u8; 32] = sha2::Sha256::digest(&work).into();
    let id = hex(&item);
    assert!(!sells.has_keys(&me, &id).unwrap());
    assert_eq!(code(sells.has_keys(&me, "ab")).0, "app");
    assert_eq!(code(sells.lock("xyz", &work, None)).0, "app");
    assert_eq!(code(sells.lock(&id, b"other", None)).0, "malformed");
    assert_eq!(
        code(sells.lock(&id, &work, Some(&work))),
        ("field".into(), "sample".into())
    );
    assert_eq!(code(sells.give(&id, &work, None).await).0, "gone");
    let files = read(&sells.lock(&id, &work, Some(b"Es war")).unwrap());
    // Nothing on sale yet: nothing to send.
    assert!(!sells.has_keys(&me, &id).unwrap());
    // As the app puts it into an offer.
    let mut offer = json!({
        "id": id, "kind": "work", "category": 1, "title": "Ein Lied", "lang": "de",
        "price": 500, "declared": true, "label": 1,
        "work": files["work"], "sample": files["sample"],
    });
    assert_eq!(sells.look_over(&offer.to_string()).unwrap(), None);
    offer["label"] = 99.into();
    assert_eq!(
        code(sells.look_over(&offer.to_string())),
        ("field".into(), "label".into())
    );
    // No host is there: said per host, nothing is lost.
    let hosts = read(&sells.give(&id, &work, Some(b"Es war")).await.unwrap());
    assert_eq!(hosts[0]["code"], "net", "{hosts}");
    let order = hex(&[7; 32]);
    let no = code(sells.send_key(&me, &order).await);
    assert_eq!(no.0, "not-bought", "{no:?} {}", buyer.account[0]);
    assert_eq!(code(sells.send_key("x", &order).await).0, "app");
    assert_eq!(code(sells.can_send(&me, &order).await).0, "not-bought");
    // A package as the app writes it.
    offer["label"] = 1.into();
    offer["id"] = hex(&[8; 32]).into();
    offer["parts"] = json!([id, hex(&[9; 32])]);
    assert_eq!(
        code(sells.look_over(&offer.to_string())),
        ("field".into(), "parts".into()),
        "no file of its own"
    );
    offer["work"] = Value::Null;
    offer["sample"] = Value::Null;
    assert_eq!(sells.look_over(&offer.to_string()).unwrap(), None);
}

/// What the app calls for listening tickets (ADR 0154).
/// The host here has no files: the wait for them is not waited for.
#[tokio::test(start_paused = true)]
async fn a_ticket_in_text() {
    let (rules_, ..) = read_rules(&text_of_rules()).unwrap();
    let (net, chain) = (MemoryNet::new(), Chain::new());
    let host_key = [101u8; 32];
    let keep = Arc::new(MemoryKeep::default());
    let host = Host::new(keep, rules_.clone(), AUDIENCE, chain.ledger(), 10);
    tokio::spawn(serve(net.transport(host_key), Arc::new(host)));
    let seller = chain.member(1, true);
    let at = vec![Hop::key(host_key)];
    let keep = Arc::new(MemoryKeep::default());
    let t = net.transport([1; 32]);
    let sells = Door::new(t, at, keep, rules_, AUDIENCE, chain.ledger());
    let (me, signer) = (hex(&seller.account), seller.device().encode());
    let (work, copy) = (b"Ein Lied".to_vec(), b"Lied".to_vec());
    let name = |b: &[u8]| -> [u8; 32] { sha2::Sha256::digest(b).into() };
    let id = hex(&name(&work));
    chain.register_at(name(&work), seller.account, NOW - 20 * 86_400);
    let files = read(&sells.lock(&id, &work, None).unwrap());
    let heard = read(&sells.lock(&hex(&name(&copy)), &copy, None).unwrap());
    let song = json!({
        "id": id, "kind": "work", "category": 1, "title": "Ein Lied", "lang": "de",
        "price": 50, "declared": true, "work": files["work"], "listen": heard["work"],
    });
    let ticket = json!({
        "id": "05".repeat(32), "kind": "work", "category": 1, "title": "Eine Stunde",
        "lang": "de", "price": 10, "declared": true, "ticket": 60,
    });
    assert_eq!(sells.look_over(&ticket.to_string()).unwrap(), None);
    let draft = |put: Vec<&Value>| json!({ "put": put }).to_string();
    let alone = sells.draft(&me, &signer, &draft(vec![&ticket])).await;
    assert_eq!(code(alone), ("ticket".into(), "nothing".into()));
    assert_eq!(code(sells.give_rings(&me).await).0, "gone");
    let both = draft(vec![&ticket, &song]);
    let challenge = sells.draft(&me, &signer, &both).await.unwrap();
    let proof = seller.sign(&challenge).encode();
    sells.publish(&proof, &[]).await.unwrap();
    // This host keeps no files: said per host.
    let hosts = read(&sells.give_rings(&me).await.unwrap());
    assert!(hosts[0]["code"].is_string(), "{hosts}");
    assert!(sells.has_keys(&me, &"05".repeat(32)).unwrap());
    let got = read(&sells.find(r#"{"tickets":true}"#).unwrap());
    let found = &got["found"][0];
    assert_eq!(
        (&got["total"], &found["offer"]["ticket"]),
        (&json!(1), &json!(60))
    );
    assert!(found["offer"]["work"]["id"].is_string(), "the ring");
    let hash = found["hash"].as_str().unwrap();
    assert_eq!(sells.cost(&me, hash, "digital", None, None), Ok(10));
    let order = "07".repeat(32);
    let unknown = sells.cost(&me, hash, "digital", None, Some(&order));
    assert_eq!(code(unknown).0, "gone");
    assert_eq!(code(sells.listening(&order).await).0, "gone");
    assert_eq!(code(sells.hear(&order, &id, 0, 1).await).0, "gone");
    assert_eq!(code(sells.own_file(&"06".repeat(32)).await).0, "gone");
}
