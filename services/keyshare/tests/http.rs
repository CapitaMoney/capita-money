// Capita Money – capita-keyshare-service tests: five holders on this
// machine, a ceremony over HTTP, an identity service asking them, the
// configuration and the secret files.
// SPDX-License-Identifier: AGPL-3.0-only

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use capita_http::Server;
use capita_keyshare::{Ask, Gate, HolderSecret, KeyRecord, KeyShare, Session, ThresholdKey};
use capita_keyshare_service::board::Plan;
use capita_keyshare_service::ceremony::{run, Link, Part, SystemClock};
use capita_keyshare_service::client::{HttpBoard, HttpHolders};
use capita_keyshare_service::config::{self, Config};
use capita_keyshare_service::http::Node;
use capita_keyshare_service::{hex, now};
use capita_person_key::{KeyService, LocalKey};

fn ignore(_: &capita_keyshare::BadAnswer) {}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "capita-keyshare-{name}-{}-{}",
        std::process::id(),
        now()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Running {
    node: Arc<Node>,
    url: String,
}

fn start(me: HolderSecret, board: bool) -> Running {
    let server = Server::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let node = Arc::new(Node::new(me, url.clone(), board));
    let n = node.clone();
    std::thread::spawn(move || server.serve(&*n));
    Running { node, url }
}

fn holder_seed(i: u16) -> [u8; 32] {
    let mut s = [0x33u8; 32];
    s[0] = u8::try_from(i).unwrap();
    s
}

fn client_key(seed: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes()
}

fn gate(clients: &[[u8; 32]], per_day: u32) -> Gate {
    Gate::new(
        clients
            .iter()
            .map(|c| (*c, "identity service".to_owned()))
            .collect(),
        per_day,
        300,
    )
}

#[test]
fn five_holders_take_the_alpha_secret_over_and_answer_an_identity_service() {
    let alpha = [0x5au8; 32];
    let running: Vec<Running> = (1..=5u16)
        .map(|i| start(HolderSecret::from_seed(&holder_seed(i)), i == 1))
        .collect();
    let holders: Vec<_> = running
        .iter()
        .zip(1u16..)
        .map(|(r, i)| HolderSecret::from_seed(&holder_seed(i)).public(i, &r.url))
        .collect();
    let mover = HolderSecret::from_seed(&[0x77; 32]);
    let scalar = capita_keyshare::eval::scalar_of_local_secret(&alpha).unwrap();
    let (whole, whole_share) = KeyRecord::whole(&scalar, &mover, "http://identity");
    let t0 = now();
    let plan = Plan {
        session: Session {
            id: [8; 32],
            threshold: 3,
            holders,
            from: Some(whole),
        },
        board: running[0].url.clone(),
        deal_by: t0 + 60,
        complain_by: t0 + 120,
        confirm_by: t0 + 180,
    };
    let mut parties: Vec<(HolderSecret, Option<KeyShare>, bool)> = (1..=5u16)
        .map(|i| (HolderSecret::from_seed(&holder_seed(i)), None, i == 1))
        .collect();
    parties.push((mover, Some(whole_share), false));
    let done: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = parties
            .iter()
            .map(|(me, old, open_board)| {
                let plan = &plan;
                scope.spawn(move || {
                    let log = |line: &str| eprintln!("party: {line}");
                    let part = Part {
                        plan,
                        me,
                        old: old.as_ref(),
                        open_board: *open_board,
                        log: &log,
                    };
                    let board = HttpBoard::new(&plan.board, Duration::from_secs(5));
                    let clock = SystemClock {
                        poll: Duration::from_millis(20),
                    };
                    run(&part, &board, &clock)
                })
            })
            .collect();
        runs.into_iter()
            .map(|r| r.join().unwrap().unwrap())
            .collect()
    });
    let record = done[0].record.clone();
    assert!(done.iter().all(|d| d.record == record));
    assert_eq!(record.active().len(), 5);

    // the holders take their shares; the identity service is on their lists
    let client = [0x42u8; 32];
    let stranger = [0x43u8; 32];
    for (d, r) in done.into_iter().zip(&running) {
        let share = d.share.unwrap();
        r.node
            .put_key(share, record.clone(), gate(&[client_key(&client)], 50))
            .unwrap();
    }
    let info = ureq::get(&format!("{}/v1/info", running[2].url))
        .call()
        .unwrap()
        .into_json::<serde_json::Value>()
        .unwrap();
    assert_eq!(info["ready"], true);
    assert_eq!(info["index"], 3);
    assert_eq!(info["keyId"], hex(&record.key_id()));

    let key = ThresholdKey::new(
        record.clone(),
        &client,
        HttpHolders::new(Duration::from_secs(5)),
        ignore,
    )
    .unwrap();
    let local = LocalKey::from_secret(&alpha).unwrap();
    for input in [&b"anna 1974-08-12"[..], b"bert 1960-01-01"] {
        assert_eq!(key.evaluate(input).unwrap(), local.evaluate(input).unwrap());
    }

    // two holders drop this client: three still answer, same keys
    for r in &running[3..] {
        r.node.replace_gate(gate(&[], 50)).unwrap();
    }
    assert_eq!(
        key.evaluate(b"anna 1974-08-12").unwrap(),
        local.evaluate(b"anna 1974-08-12").unwrap()
    );
    // a third drops it: not enough
    running[2].node.replace_gate(gate(&[], 50)).unwrap();
    assert!(key.evaluate(b"anna 1974-08-12").is_err());

    // a stranger is refused, a replay too, and so is a client over its quota
    let mut rng = rand_core::OsRng;
    let point = record.key; // any point will do
    let mut ask_at = |seed: &[u8; 32], n: usize, time: u64| {
        Ask::new(
            &ed25519_dalek::SigningKey::from_bytes(seed),
            record.key_id(),
            time,
            vec![point; n],
            &mut rng,
        )
    };
    let post =
        |ask: &Ask| match ureq::post(&format!("{}/v1/evaluate", running[0].url)).send_json(ask) {
            Ok(r) => r.status(),
            Err(ureq::Error::Status(s, _)) => s,
            Err(e) => panic!("{e}"),
        };
    assert_eq!(post(&ask_at(&stranger, 1, now())), 403);
    let a = ask_at(&client, 16, now());
    assert_eq!(post(&a), 200);
    assert_eq!(post(&a), 409, "replayed");
    assert_eq!(post(&ask_at(&client, 1, now() - 3600)), 409, "stale");
    assert_eq!(
        post(&ask_at(&client, 17, now())),
        400,
        "more than 16 inputs"
    );
    let mut changed = ask_at(&client, 1, now());
    changed.time -= 1;
    assert_eq!(post(&changed), 403, "the signature covers the time");
    // used at holder 1: 4 evaluations above + 16 = 20 of 50; 16 more fit,
    // the next 16 not
    assert_eq!(post(&ask_at(&client, 16, now())), 200);
    assert_eq!(post(&ask_at(&client, 16, now())), 429);
}

/// Callers who announce a body and never send it hold no thread of a holder
/// (task A.10).
#[test]
fn silent_callers_do_not_stop_a_holder() {
    let running = start(HolderSecret::from_seed(&holder_seed(1)), false);
    let address = running.url.trim_start_matches("http://");
    let call = |request: &str| {
        let mut caller = TcpStream::connect(address).unwrap();
        caller
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        caller.write_all(request.as_bytes()).unwrap();
        caller
    };
    let silent: Vec<TcpStream> = (0..16)
        .map(|_| {
            call("POST /v1/evaluate HTTP/1.1\r\nHost: holder\r\nContent-Length: 200000\r\n\r\n")
        })
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let info = call("GET /v1/info HTTP/1.1\r\nHost: holder\r\n\r\n");
    let mut line = String::new();
    BufReader::new(&info).read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), "HTTP/1.1 200 OK");
    drop(silent);
}

/// However many parties connect at once, and while they all live on, each is
/// answered (task A.9).
#[test]
fn parties_connecting_at_once_are_all_answered() {
    let running = start(HolderSecret::from_seed(&holder_seed(1)), true);
    let mut alive = Vec::new();
    for round in 0..25 {
        let parties: Vec<HttpBoard> = (0..8)
            .map(|_| HttpBoard::new(&running.url, Duration::from_secs(5)))
            .collect();
        let together = Barrier::new(parties.len());
        std::thread::scope(|scope| {
            for party in &parties {
                scope.spawn(|| {
                    together.wait();
                    let seen = party.view(&[0; 32]);
                    assert!(matches!(seen, Ok(None)), "round {round}: {seen:?}");
                });
            }
        });
        alive.extend(parties);
    }
}

#[test]
fn the_configuration_loads_a_holder_and_refuses_open_secrets() {
    let dir = temp("config");
    let seed_file = dir.join("holder.seed");
    config::write_secret(&seed_file, &format!("{}\n", hex(&holder_seed(1)))).unwrap();
    assert!(
        config::write_secret(&seed_file, "00").is_err(),
        "never over an existing secret"
    );
    let rules = concat!(env!("CARGO_MANIFEST_DIR"), "/../../rules/alpha.toml");
    let write = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    };
    let toml = format!(
        "listen = \"127.0.0.1:0\"\nurl = \"http://h1\"\nrules = {rules:?}\nseed_file = {:?}\nboard = true\n",
        seed_file
    );
    let node = Config::load(&write("a.toml", &toml))
        .unwrap()
        .node()
        .unwrap();
    let (status, info) = node.handle("GET", "/v1/info", &[]);
    assert_eq!(status, 200);
    assert_eq!(info["ready"], false);
    assert_eq!(info["board"], true);
    assert_eq!(node.handle("POST", "/v1/evaluate", b"{}").0, 503);
    assert_eq!(node.handle("GET", "/v1/nothing", &[]).0, 404);

    // a key of 1 of 1 does not fit the rules (3 of 5)
    let alpha = capita_keyshare::eval::scalar_of_local_secret(&[1u8; 32]).unwrap();
    let (whole, share) = KeyRecord::whole(&alpha, &HolderSecret::from_seed(&holder_seed(1)), "x");
    let record_file = write("record.json", &serde_json::to_string(&whole).unwrap());
    let share_file = dir.join("holder.share");
    config::write_share(&share_file, &share).unwrap();
    let toml2 = format!("{toml}share_file = {share_file:?}\nrecord_file = {record_file:?}\n");
    let err = Config::load(&write("b.toml", &toml2))
        .unwrap()
        .node()
        .err()
        .unwrap();
    assert!(err.contains("the rules say 3 of 5"), "{err}");
    let toml3 = format!("{toml}share_file = {share_file:?}\n");
    let err = Config::load(&write("c.toml", &toml3))
        .unwrap()
        .node()
        .err()
        .unwrap();
    assert!(err.contains("go together"), "{err}");

    // a session hands a key on only as the rules ask: 3 of 5, never 1 of 1
    // or 2 of 3 (every party checks before dealing)
    let set = Config::load(&write("a2.toml", &toml))
        .unwrap()
        .rule_set()
        .unwrap();
    let cards = |n: u16| -> Vec<capita_keyshare::Holder> {
        (1..=n)
            .map(|i| HolderSecret::from_seed(&holder_seed(i)).public(i, "x"))
            .collect()
    };
    let session = |t: u16, n: u16| Session {
        id: [7; 32],
        threshold: t,
        holders: cards(n),
        from: Some(whole.clone()),
    };
    config::session_fits_rules(&session(3, 5), &set).unwrap();
    for (t, n) in [(1, 1), (2, 3), (2, 5), (3, 4)] {
        let err = config::session_fits_rules(&session(t, n), &set).unwrap_err();
        assert!(err.contains("the rules say 3 of 5"), "{err}");
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&seed_file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = Config::load(&write("d.toml", &toml))
            .unwrap()
            .node()
            .err()
            .unwrap();
        assert!(err.contains("readable by others"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
