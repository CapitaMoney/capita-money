// SPDX-License-Identifier: AGPL-3.0-only
//! The backup check (ADR 0059) against a made-up Didit: its addresses,
//! fields and words are those of docs.didit.me, read on 2026-12-22. Nothing
//! here speaks to the real one.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use capita_credential::types::{Audience, IssuerId};
use capita_http::{Lane, Refused, Request, Response, Rule, Server, Service as Serves};
use capita_issuer::didit::{
    person, start_challenge, Didit, DiditConfig, Entries, No, State, KEEP_SECS, OPEN_SECS,
};
use capita_issuer::hex;
use capita_issuer::http::App;
use capita_issuer::issue::{Payment, Person, Rules, Service, Settings};
use capita_issuer::store::MemoryStore;
use capita_keys::encoding::account_of;
use capita_keys::types::DeviceKey;
use capita_person_key::canonical::{name_birthdate, Date, Name};
use capita_person_key::LocalKey;
use capita_rulefile::RuleSet;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};

const NOW: u64 = 1_798_000_000; // December 2026
const DAY: u64 = 86_400;
const FLOW: &str = "11111111-2222-3333-4444-555555555555";

/// Sessions by number: what they were opened with, and how they stand.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State_>>);
#[derive(Default)]
struct State_ {
    sessions: BTreeMap<String, Value>,
    opened: Vec<Value>,
    deleted: Vec<String>,
    down: bool,
}

impl Serves for Fake {
    fn rule(_: &str, _: &str) -> Rule {
        Rule {
            body_limit: 64 * 1024,
            lane: Lane::Own,
        }
    }
    fn refusal(why: Refused) -> Response {
        Response::new(why.status(), "")
    }
    fn answer(&self, request: Request) -> Response {
        let mut state = self.0.lock().unwrap();
        if state.down {
            return Response::new(503, "");
        }
        if request.header("x-api-key") != Some("test-key") {
            return Response::new(401, "");
        }
        let target = request.target.clone();
        let path: Vec<&str> = target.trim_matches('/').split('/').collect();
        match (request.method.as_str(), path.as_slice()) {
            ("POST", ["v3", "session"]) => {
                let asked: Value = serde_json::from_slice(&request.body).unwrap();
                let id = format!("4c5c7f3a-{}", state.opened.len());
                state.opened.push(asked.clone());
                state.sessions.insert(
                    id.clone(),
                    json!({
                        "session_id": id, "session_kind": "user", "status": "Not Started",
                        "workflow_id": asked["workflow_id"], "vendor_data": asked["vendor_data"],
                    }),
                );
                Response::json(
                    201,
                    &json!({ "session_id": id, "session_kind": "user", "session_token": "t",
                             "url": format!("https://verify.example/{id}"), "status": "Not Started" }),
                )
            }
            ("GET", ["v3", "session", id, "decision"]) => match state.sessions.get(*id) {
                Some(session) => Response::json(200, session),
                None => Response::new(404, ""),
            },
            ("DELETE", ["v3", "session", id, "delete"]) => {
                state.deleted.push((*id).to_owned());
                match state.sessions.remove(*id) {
                    Some(_) => Response::json(200, &json!({ "session_id": id })),
                    None => Response::new(404, ""),
                }
            }
            _ => Response::new(405, ""),
        }
    }
}

impl Fake {
    /// The person does the check; it ends like this.
    fn ends(&self, status: &str, parts: &Value) {
        let mut state = self.0.lock().unwrap();
        let last = state.sessions.values_mut().next_back().unwrap();
        last["status"] = json!(status);
        for (key, value) in parts.as_object().unwrap() {
            last[key] = value.clone();
        }
    }
    fn deleted(&self) -> usize {
        self.0.lock().unwrap().deleted.len()
    }
}

/// An approved check as the documentation shows it.
fn approved() -> Value {
    json!({
        "id_verifications": [{
            "status": "Approved", "verification_method": "document",
            "document_type": "Identity Card", "document_number": "AB1234567",
            "date_of_birth": "1990-05-12", "expiration_date": "2032-05-11",
            "issuing_state": "ESP", "nationality": "ESP",
            "first_name": "María", "last_name": "García López", "full_name": "María García López",
            "portrait_image": "https://media.example/p.jpg", "warnings": [],
        }],
        "liveness_checks": [{ "status": "Approved", "method": "PASSIVE", "score": 92.41, "warnings": [] }],
        "face_matches": [{ "status": "Approved", "score": 97.83, "warnings": [] }],
    })
}

type TestApp = App<LocalKey, MemoryStore>;

fn store(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("capita-didit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn app(name: &str, monthly: usize) -> (TestApp, Fake, PathBuf) {
    let server = Server::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let fake = Fake::default();
    let serving = fake.clone();
    std::thread::spawn(move || server.serve(&serving));
    let set =
        RuleSet::from_toml(&std::fs::read_to_string("../../rules/alpha.toml").unwrap()).unwrap();
    let settings = Settings {
        audience: Audience([7; 32]),
        issuer: IssuerId(0),
        rules: Rules::from_set(&set, None).unwrap(),
        payment: Payment::Off,
        allow_name_change: true,
    };
    let key = LocalKey::from_secret(&[1; 32]).unwrap();
    let service = Service::new(settings, key, vec![], &[2; 32], MemoryStore::default());
    let path = store(name);
    let config = DiditConfig {
        url,
        api_key_file: PathBuf::new(),
        workflow_id: FLOW.into(),
        callback: None,
        sites: vec![],
        monthly_checks: monthly,
        store: path.clone(),
    };
    let didit = Didit::new(
        config,
        "test-key".into(),
        set.verification.didit_per_year.value,
        Entries::open(&path, NOW).unwrap(),
    );
    (App::new(service, false, None).with_didit(didit), fake, path)
}

/// Everybody has a key of their own; the account is made of it.
fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}
fn device(n: u8) -> DeviceKey {
    DeviceKey::Ed25519(key(n).verifying_key().to_bytes())
}
fn account(n: u8) -> String {
    hex(&account_of(&device(n)))
}
/// The word of `by` that `whom` wants a check.
fn signed(by: u8, whom: u8, at: u64) -> Value {
    let challenge = start_challenge(&[7; 32], &account_of(&device(whom)), at);
    json!({
        "key": hex(&device(by).to_bytes()), "at": at,
        "signature": hex(&key(by).sign(&challenge).to_bytes()),
    })
}
fn post(app: &TestApp, step: &str, body: &Value, now: u64) -> (u16, Value) {
    app.handle(
        "POST",
        &format!("/v1/didit/{step}"),
        body.to_string().as_bytes(),
        now,
    )
}
fn start(app: &TestApp, n: u8, now: u64) -> (u16, Value) {
    let body =
        json!({ "ask": { "account": account(n) }, "why": "no-chip", "signed": signed(n, n, now) });
    post(app, "start", &body, now)
}
fn result(app: &TestApp, n: u8, check: &Value, now: u64) -> (u16, Value) {
    let body = json!({ "ask": { "account": account(n) }, "check": check, "before": false });
    post(app, "result", &body, now)
}

#[test]
fn a_claim_by_way_of_didit() {
    let (app, fake, path) = app("claim", 30);
    let (status, opened) = start(&app, 1, NOW);
    assert_eq!(status, 200, "{opened}");
    assert_eq!(opened["url"], "https://verify.example/4c5c7f3a-0");
    // Didit learns a random name, not the account
    let asked = fake.0.lock().unwrap().opened[0].clone();
    assert_eq!(asked["workflow_id"], FLOW);
    assert_eq!(asked["vendor_data"], opened["check"]);
    assert!(!asked.to_string().contains(&account(1)));
    let check = &opened["check"];
    assert_eq!(result(&app, 1, check, NOW + 10).0, 202);
    // nobody else asks about it
    assert_eq!(result(&app, 2, check, NOW + 20).0, 404);
    fake.ends("Approved", &approved());
    let (status, claim) = result(&app, 1, check, NOW + 30);
    assert_eq!(status, 200, "{claim}");
    assert_eq!(claim["call"], "credential.present");
    assert_eq!(claim["claim"]["born"], "1990-05-12");
    assert_eq!(claim["claim"]["level"], 2);
    // a lost answer is asked for again; asked too soon, it waits
    assert_eq!(result(&app, 1, check, NOW + 31).0, 202);
    let (status, again) = result(&app, 1, check, NOW + 40);
    assert_eq!(
        (status, &again["claim"]["subjectRef"]),
        (200, &claim["claim"]["subjectRef"])
    );
    // the phone has it: gone at Didit; no name in the file
    assert_eq!(fake.deleted(), 0);
    let done = json!({ "ask": { "account": account(1) }, "check": check });
    assert_eq!(post(&app, "done", &done, NOW + 50).0, 200);
    assert_eq!(fake.deleted(), 1);
    assert_eq!(result(&app, 1, check, NOW + 60).0, 410);
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(!kept.contains("Garc") && !kept.contains("1990"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_same_person_as_from_a_passport() {
    let mut decision = approved();
    let Person::NameBirthdate { name, born, .. } = person(&decision, NOW).unwrap() else {
        panic!("name and birthday");
    };
    let chip = Name::from_mrz("GARCIA<LOPEZ<<MARIA<CARMEN");
    assert_eq!(
        name_birthdate(&name, born),
        name_birthdate(&chip, Date::parse("1990-05-12").unwrap())
    );
    let mut with = |part: &str, field: &str, value: Value| {
        decision = approved();
        decision[part][0][field] = value;
        person(&decision, NOW)
    };
    let id = "id_verifications";
    assert_eq!(
        with(id, "expiration_date", json!("2020-01-01")),
        Err(No::Expired)
    );
    assert!(with(id, "expiration_date", Value::Null).is_ok());
    let mut endless = approved();
    endless[id][0]["document_type"] = json!("Passport");
    assert!(person(&endless, NOW).is_ok());
    endless[id][0]["expiration_date"] = Value::Null;
    assert!(matches!(person(&endless, NOW), Err(No::Board(_))));
    for (part, field, value) in [
        (id, "document_type", json!("Health Insurance Card")),
        (id, "status", json!("In Review")),
        (id, "first_name", Value::Null),
        // one letter in another script would silently make another person
        (id, "last_name", json!("Гarcía")),
        (id, "first_name", json!("Je\u{301}ro\u{302}me")),
        (id, "date_of_birth", json!("2090-01-01")),
        ("liveness_checks", "status", json!("Declined")),
        ("face_matches", "status", json!("Not Finished")),
    ] {
        assert!(
            matches!(with(part, field, value.clone()), Err(No::Board(_))),
            "{part} {field} {value}"
        );
    }
    // a workflow without liveness, or one that looks somebody up
    assert!(matches!(
        with(id, "verification_method", json!("id_lookup")),
        Err(No::Later(_))
    ));
    let mut decision = approved();
    decision["liveness_checks"] = Value::Null;
    assert!(matches!(person(&decision, NOW), Err(No::Later(_))));
}

#[test]
fn an_answer_about_something_else_counts_for_nothing() {
    let (app, fake, path) = app("else", 30);
    let (_, opened) = start(&app, 1, NOW);
    for (at, field) in ["vendor_data", "workflow_id", "session_id"]
        .iter()
        .enumerate()
    {
        let right = fake.0.lock().unwrap().sessions["4c5c7f3a-0"][*field].clone();
        let mut parts = approved();
        parts[*field] = json!("another");
        fake.ends("Approved", &parts);
        let now = NOW + 10 * u64::try_from(at).unwrap();
        assert_eq!(result(&app, 1, &opened["check"], now).0, 502);
        fake.ends("Approved", &json!({ *field: right }));
    }
    assert_eq!(result(&app, 1, &opened["check"], NOW + 90).0, 200);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn twice_a_year_and_then_a_person() {
    let (app, fake, path) = app("year", 30);
    for n in 0..2 {
        let now = NOW + n * 100;
        let (_, opened) = start(&app, 1, now);
        fake.ends("Declined", &json!({}));
        // one at a time: asked again, it is the same check
        assert_eq!(start(&app, 1, now + 1).1, opened);
        assert_eq!(result(&app, 1, &opened["check"], now + 10).0, 422);
    }
    assert_eq!(fake.deleted(), 2, "nothing left to fetch");
    let (status, no) = start(&app, 1, NOW + 300);
    assert_eq!((status, no["error"].as_str()), (409, Some("board")));
    // after a restart as well; a year later again
    assert!(
        Entries::open(&path, NOW + 300).is_err(),
        "one service at a time"
    );
    assert_eq!(start(&app, 1, NOW + 366 * DAY).0, 200);
    // given up counts for nobody
    for n in 0..4 {
        let now = NOW + 1_000 + n * 100;
        let (status, opened) = start(&app, 2, now);
        assert_eq!(status, 200);
        fake.ends("Abandoned", &json!({}));
        assert_eq!(result(&app, 2, &opened["check"], now + 10).0, 410);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_bill_has_a_cap() {
    let (app, fake, path) = app("cap", 2);
    assert_eq!(start(&app, 1, NOW).0, 200);
    fake.0.lock().unwrap().down = true;
    // an opening that failed costs nothing
    assert_eq!(start(&app, 2, NOW).0, 502);
    fake.0.lock().unwrap().down = false;
    assert_eq!(start(&app, 2, NOW).0, 200);
    let (status, no) = start(&app, 3, NOW);
    assert_eq!((status, no["error"].as_str()), (503, Some("didit-full")));
    // both walk away: their places are free again after the hourly round
    app.didit().unwrap().sweep(NOW + OPEN_SECS + KEEP_SECS + 1);
    assert_eq!(fake.deleted(), 2);
    assert_eq!(start(&app, 3, NOW + 2 * DAY).0, 200);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn what_nobody_fetches_is_deleted_at_didit() {
    let (app, fake, path) = app("sweep", 30);
    let didit = app.didit().unwrap();
    let state = || didit.with_entries(|e| e.iter().next().unwrap().state);
    start(&app, 1, NOW);
    fake.ends("In Review", &json!({}));
    didit.sweep(NOW + OPEN_SECS + 1);
    assert_eq!((state(), fake.deleted()), (State::Review, 0));
    fake.ends("Approved", &approved());
    let later = NOW + 3 * DAY;
    didit.sweep(later);
    assert_eq!((state(), fake.deleted()), (State::Used, 0));
    // Didit cannot be reached: tried again the next hour
    fake.0.lock().unwrap().down = true;
    didit.sweep(later + KEEP_SECS + 1);
    fake.0.lock().unwrap().down = false;
    assert_eq!(fake.deleted(), 0);
    didit.sweep(later + KEEP_SECS + 3_600);
    didit.sweep(later + KEEP_SECS + 7_200);
    assert_eq!(fake.deleted(), 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn only_for_the_person_themselves_and_only_as_asked() {
    let (app, _, path) = app("ask", 30);
    let ask = json!({ "account": account(1) });
    for (step, body) in [
        ("start", json!({ "ask": ask })),
        ("start", json!({ "ask": ask, "why": "no-nfc" })),
        (
            "start",
            json!({ "ask": ask, "why": "faster", "signed": signed(1, 1, NOW) }),
        ),
        (
            "start",
            json!({ "ask": { "account": account(1), "helper": account(2) }, "why": "no-nfc", "signed": signed(1, 1, NOW) }),
        ),
        // the question comes before, not after
        ("result", json!({ "ask": ask, "check": "aa" })),
        ("done", json!({ "ask": ask })),
    ] {
        assert_eq!(post(&app, step, &body, NOW).0, 400, "{step} {body}");
    }
    let (_, info) = app.info();
    assert!(info["checks"].as_array().unwrap().contains(&json!("didit")));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn nobody_opens_checks_in_the_name_of_somebody_else() {
    let (app, fake, path) = app("name", 30);
    for signed in [
        signed(2, 1, NOW),       // a stranger's key
        signed(1, 1, NOW - 301), // an old word
        signed(1, 2, NOW),       // for another account
        json!({ "key": "00", "at": NOW, "signature": "" }),
    ] {
        let body = json!({ "ask": { "account": account(1) }, "why": "no-nfc", "signed": signed });
        assert_eq!(post(&app, "start", &body, NOW).0, 403, "{signed}");
    }
    assert!(fake.0.lock().unwrap().opened.is_empty());
    std::fs::remove_file(path).unwrap();
}

/// A link can be sent to somebody else, who does the check in good faith:
/// it must not move their account to the sender (ADR 0059).
#[test]
fn a_check_at_didit_alone_moves_no_account() {
    let (app, fake, path) = app("move", 30);
    for (n, status) in [(1, 200), (2, 409)] {
        let (_, opened) = start(&app, n, NOW);
        fake.ends("Approved", &approved());
        let body =
            json!({ "ask": { "account": account(n) }, "check": opened["check"], "before": true });
        let (got, answer) = post(&app, "result", &body, NOW + 10);
        assert_eq!(got, status, "{answer}");
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_used_check_stays_used_and_a_restart_forgets_nothing() {
    let (app, fake, path) = app("used", 30);
    let (_, opened) = start(&app, 1, NOW);
    fake.ends("Approved", &approved());
    assert_eq!(result(&app, 1, &opened["check"], NOW + 10).0, 200);
    // deleted at Didit by somebody at its console
    fake.0.lock().unwrap().sessions.clear();
    assert_eq!(result(&app, 1, &opened["check"], NOW + 20).0, 410);
    let state = |entries: &Entries| entries.iter().next().unwrap().state;
    assert_eq!(app.didit().unwrap().with_entries(state), State::Used);
    drop(app);
    // stopped between asking Didit and its answer
    let text = std::fs::read_to_string(&path).unwrap();
    let first = text.lines().next().unwrap();
    assert!(first.contains("\"open\"") && first.contains("null"));
    std::fs::write(
        &path,
        format!(
            "{text}{}\n{{\"half",
            first.replace("\"check\":\"", "\"check\":\"ff")
        ),
    )
    .unwrap();
    let entries = Entries::open(&path, NOW).unwrap();
    let states: Vec<State> = entries.iter().map(|e| e.state).collect();
    assert!(states.contains(&State::Used) && states.contains(&State::Unused));
    std::fs::remove_file(path).unwrap();
}
