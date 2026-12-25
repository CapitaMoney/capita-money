// SPDX-License-Identifier: AGPL-3.0-only
//! The checking service against a made-up ledger, and its reading process.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Mutex;
use std::time::{Duration as Wait, Instant};

use capita_core::types::{AccountId, Timestamp};
use capita_goods::case::{Case, Check, Finding, Stage};
use capita_goods::fingerprint::ContentHash;
use capita_prints::Unreadable;
use capita_safe::forbidden::{HashList, NoList};
use capita_works_service::chain::{case_key, place_key, transaction_hex, work_key, Entry, Ledger};
use capita_works_service::check::{Checker, Refusal, Settings};
use capita_works_service::hex;
use capita_works_service::reader::{Apart, Here, Read, Reader, Wanted};
use capita_works_service::store::Store;
use ed25519_dalek::{Signature, VerifyingKey};

const T0: u64 = 1_800_000_000;
const AUDIENCE: [u8; 32] = [8; 32];
const BOOK: &str = "The night the river came up to the doors of the mill nobody slept, \
    and the miller counted the sacks by the light of one lamp, twice, because counting \
    was the only thing left to do while the water made up its mind.";

/// A ledger in memory; `down`: no node answers.
#[derive(Default)]
struct Book {
    cases: Mutex<BTreeMap<u64, Case>>,
    works: Mutex<BTreeMap<ContentHash, Entry>>,
    brought: Mutex<Vec<String>>,
    down: Mutex<bool>,
}

impl Ledger for &Book {
    fn case(&self, number: u64) -> Result<Option<Case>, String> {
        if *self.down.lock().unwrap() {
            return Err("no node".into());
        }
        Ok(self.cases.lock().unwrap().get(&number).copied())
    }
    fn work(&self, item: &ContentHash) -> Result<Option<Entry>, String> {
        Ok(self.works.lock().unwrap().get(item).cloned())
    }
    fn place(&self, _: &AccountId, _: &ContentHash) -> Result<Option<u16>, String> {
        Ok(None)
    }
    fn bring(&self, transaction: &str) -> Result<(), String> {
        if *self.down.lock().unwrap() {
            return Err("no node".into());
        }
        self.brought.lock().unwrap().push(transaction.to_owned());
        Ok(())
    }
}

impl Book {
    fn offer(&self, seller: u8, file: &str) -> u64 {
        let mut cases = self.cases.lock().unwrap();
        let number = u64::try_from(cases.len()).unwrap();
        let case = Case {
            seller: AccountId([seller; 32]),
            item: capita_prints::hash(file.as_bytes()),
            offered: Timestamp::from_secs(T0 + number),
            stage: Stage::Checking,
            due: None,
        };
        cases.insert(number, case);
        number
    }
    /// The registry as the ledger writes it.
    fn register(&self, seller: u8, file: &str, stolen: bool) {
        let entry = Entry {
            seller: AccountId([seller; 32]),
            registered: Timestamp::from_secs(T0),
            prints: [0; 32],
            stolen,
        };
        let item = capita_prints::hash(file.as_bytes());
        self.works.lock().unwrap().insert(item, entry);
    }
}

fn now() -> Timestamp {
    Timestamp::from_secs(T0 + 100)
}
fn much_later() -> Timestamp {
    Timestamp::from_secs(T0 + 100_000)
}
fn checker(book: &Book, clock: fn() -> Timestamp, store: Store) -> Checker<&Book, Here> {
    let settings = Settings {
        audience: AUDIENCE,
        service: 3,
        rules: capita_rules::alpha::goods().unwrap(),
        forbidden: Box::new(NoList),
        outside: Vec::new(),
    };
    Checker::new(settings, &[5; 32], book, Here::default(), store, clock)
}
fn copy() -> String {
    BOOK.replace("one lamp", "a candle")
}

#[test]
fn a_new_work_is_new_and_a_copy_of_it_is_held() {
    let book = Book::default();
    let service = checker(&book, now, Store::in_memory());
    let n = book.offer(1, BOOK);
    let found = service.check(n, BOOK.into()).unwrap();
    assert_eq!(found.check.finding, Finding::New);
    assert!(found.brought);
    // the signature is the one the ledger checks
    VerifyingKey::from_bytes(&service.public_key())
        .unwrap()
        .verify_strict(
            &found.check.bytes(&AUDIENCE),
            &Signature::from_bytes(&found.signature),
        )
        .unwrap();
    // asked again: the same answer
    assert_eq!(service.check(n, BOOK.into()).unwrap(), found);
    // the copy, before the ledger has the first one
    let n = book.offer(2, &copy());
    let held = service.check(n, copy().into()).unwrap();
    let original = capita_prints::hash(BOOK.as_bytes());
    assert_eq!(held.check.finding, Finding::Alike(original));
    assert!(held.alike.unwrap().ppm() >= 500_000);
    // the first seller's next edition
    let next = BOOK.replace("twice", "three times");
    let n = book.offer(1, &next);
    assert_eq!(
        service.check(n, next.into()).unwrap().check.finding,
        Finding::New
    );
}

#[test]
fn whose_a_work_is_the_ledger_says() {
    let look = |prepare: fn(&Book)| {
        let book = Book::default();
        let service = checker(&book, now, Store::in_memory());
        service.check(book.offer(1, BOOK), BOOK.into()).unwrap();
        prepare(&book);
        // the same memory, a day later
        let line = {
            let path = std::env::temp_dir().join(format!("works-{:?}", Instant::now()));
            let mut store = Store::open(&path).unwrap();
            store
                .remember(
                    capita_works_service::store::Line {
                        seller: AccountId([1; 32]),
                        offered: Timestamp::from_secs(T0),
                        compared: now(),
                        prints: capita_prints::Prints::of(BOOK.as_bytes()).unwrap(),
                        held: false,
                        outside: Vec::new(),
                    },
                    capita_core::types::Duration::from_secs(600),
                )
                .unwrap();
            let store = Store::open(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            store
        };
        let service = checker(&book, much_later, line);
        let n = book.offer(2, &copy());
        service.check(n, copy().into()).unwrap().check.finding
    };
    let original = capita_prints::hash(BOOK.as_bytes());
    assert_eq!(
        look(|b| b.register(1, BOOK, false)),
        Finding::Alike(original)
    );
    // decided meanwhile that it is the second seller's: their next edition
    assert_eq!(look(|b| b.register(2, BOOK, false)), Finding::New);
    // found stolen: a person looks at whoever brings it again
    assert_eq!(
        look(|b| b.register(1, BOOK, true)),
        Finding::Alike(original)
    );
    // never came into the registry
    assert_eq!(look(|_| ()), Finding::New);
}

#[test]
fn only_the_offered_file_of_an_open_case() {
    let book = Book::default();
    let service = checker(&book, now, Store::in_memory());
    let n = book.offer(1, BOOK);
    assert_eq!(service.check(9, BOOK.into()), Err(Refusal::NoCase));
    assert_eq!(service.check(n, b"other".to_vec()), Err(Refusal::OtherFile));
    book.cases.lock().unwrap().get_mut(&n).unwrap().stage = Stage::Objected;
    assert_eq!(service.check(n, BOOK.into()), Err(Refusal::NoCase));
    let broken = "%PDF-1.7 and nothing more";
    let n = book.offer(1, broken);
    assert!(matches!(
        service.check(n, broken.into()),
        Err(Refusal::Unreadable(_))
    ));
    *book.down.lock().unwrap() = true;
    let (status, answer) = service.handle("POST", &format!("/v1/check/{n}"), BOOK.into());
    assert_eq!((status, answer["error"].as_str()), (503, Some("later")));
}

#[test]
fn files_that_cannot_be_read_are_not_tried_for_ever() {
    let book = Book::default();
    let service = checker(&book, now, Store::in_memory());
    let broken = "%PDF-1.7 and nothing more";
    let n = book.offer(1, broken);
    let tried = |n| match service.check(n, broken.into()) {
        Err(Refusal::Unreadable(_)) => 422,
        Err(Refusal::Tomorrow) => 429,
        other => panic!("{other:?}"),
    };
    for _ in 0..5 {
        assert_eq!(tried(n), 422);
    }
    assert_eq!(tried(n), 429);
    // A good file of the same seller is not called a bad one for it.
    let good = book.offer(1, BOOK);
    let (status, _) = service.handle("POST", &format!("/v1/check/{good}"), BOOK.into());
    assert_eq!(status, 429);
    // nobody else pays for it
    assert_eq!(tried(book.offer(2, broken)), 422);
}

#[test]
fn two_alike_at_once_are_not_both_new() {
    for _ in 0..20 {
        let book = Book::default();
        let service = checker(&book, now, Store::in_memory());
        let (a, b) = (book.offer(1, BOOK), book.offer(2, &copy()));
        let new = std::thread::scope(|s| {
            let service = &service;
            [(a, BOOK.to_owned()), (b, copy())]
                .map(|(n, file)| s.spawn(move || service.check(n, file.into()).unwrap()))
                .map(|t| t.join().unwrap().check.finding)
                .into_iter()
                .filter(|f| *f == Finding::New)
                .count()
        });
        assert_eq!(new, 1);
    }
}

#[test]
fn the_interface() {
    let book = Book::default();
    let service = checker(&book, now, Store::in_memory());
    let (status, info) = service.handle("GET", "/v1/info", Vec::new());
    assert_eq!((status, info["service"].as_u64()), (200, Some(3)));
    book.offer(1, BOOK);
    book.offer(2, &copy());
    let (status, answer) = service.handle("POST", "/v1/check/0", BOOK.into());
    assert_eq!((status, answer["found"].as_str()), (200, Some("new")));
    assert_eq!(answer["transaction"], book.brought.lock().unwrap()[0]);
    let (_, answer) = service.handle("POST", "/v1/check/1", copy().into());
    assert_eq!(answer["found"], "alike");
    assert!(answer["alikePercent"].as_u64().unwrap() >= 50);
    for path in ["/v1/check/", "/v1/check/-1", "/v1/check/x", "/"] {
        assert_eq!(service.handle("POST", path, Vec::new()).0, 404);
    }
}

/// The app stands at another origin: it must be able to read every answer,
/// a refusal by the server itself too.
#[test]
fn the_app_may_read_every_answer() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .unwrap()
        .port();
    let book: &'static Book = Box::leak(Box::default());
    let service = Box::leak(Box::new(checker(book, now, Store::in_memory())));
    std::thread::spawn(move || {
        capita_works_service::http::serve(service, &format!("127.0.0.1:{port}")).unwrap();
    });
    let ask = |request: String| {
        for _ in 0..100 {
            if let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port)) {
                s.write_all(request.as_bytes()).unwrap();
                let mut text = String::new();
                let _ = std::io::Read::read_to_string(&mut s, &mut text);
                return text.to_lowercase();
            }
            std::thread::sleep(Wait::from_millis(20));
        }
        panic!("nobody listens");
    };
    book.offer(1, BOOK);
    let end = "Host: x\r\nConnection: close\r\n";
    let n = BOOK.len();
    let too_long = 200 * 1024 * 1024;
    for (request, status) in [
        (format!("GET /v1/info HTTP/1.1\r\n{end}\r\n"), "200"),
        (
            format!("POST /v1/check/0 HTTP/1.1\r\n{end}Content-Length: {n}\r\n\r\n{BOOK}"),
            "200",
        ),
        (
            format!("POST /v1/check/7 HTTP/1.1\r\n{end}Content-Length: 1\r\n\r\nx"),
            "404",
        ),
        (
            format!("POST /v1/check/0 HTTP/1.1\r\n{end}Content-Length: {too_long}\r\n\r\n"),
            "413",
        ),
    ] {
        let answer = ask(request);
        assert!(
            answer.starts_with(&format!("http/1.1 {status}")),
            "{answer}"
        );
        assert!(
            answer.contains("access-control-allow-origin: *"),
            "{answer}"
        );
    }
}

#[test]
fn the_memory_outlives_a_power_cut() {
    let path = std::env::temp_dir().join(format!("works-cut-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let book = Book::default();
    checker(&book, now, Store::open(&path).unwrap())
        .check(book.offer(1, BOOK), BOOK.into())
        .unwrap();
    let whole = std::fs::read(&path).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"seller\":")
        .unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.lines().len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), whole);
    // a line broken in the middle is no accident
    std::fs::write(&path, [b"{\"seller\":\n".to_vec(), whole].concat()).unwrap();
    assert!(Store::open(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

fn patient_words() -> Wanted {
    Wanted {
        checked: true,
        sound: true,
    }
}

#[test]
fn a_file_is_read_in_a_process_of_its_own() {
    let apart = |time| Apart {
        program: env!("CARGO_BIN_EXE_capita-works").into(),
        time,
        wanted: patient_words(),
    };
    let here = Here {
        wanted: patient_words(),
    };
    let patient = apart(Wait::from_secs(60));
    // more than a pipe holds
    let long = (0..40_000).map(|n| format!("word{n} ")).collect::<String>();
    for file in [BOOK.as_bytes().to_vec(), long.into_bytes()] {
        assert_eq!(patient.read(file.clone()), here.read(file));
    }
    let broken = b"%PDF-1.7 and nothing more".to_vec();
    assert_eq!(patient.read(broken.clone()), here.read(broken));
    // a page that would run something is not passed on, unless nobody asks
    let page = "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>x()</script><rect width=\"1\" height=\"1\"/></svg>";
    let page = page.as_bytes().to_vec();
    let no = patient.read(page.clone()).unwrap_err();
    assert!(no.0.contains("script"), "{no}");
    assert_eq!(Err(no), here.read(page.clone()));
    let open = Apart {
        wanted: Wanted::default(),
        ..apart(Wait::from_secs(60))
    };
    assert_eq!(open.read(page.clone()), Here::default().read(page));
    // out of time: ended, and an answer all the same
    let begun = Instant::now();
    let slow = apart(Wait::ZERO).read(vec![b'a'; 50_000_000]);
    assert!(slow.is_err() && begun.elapsed() < Wait::from_secs(20));
}

/// The runtime's test holds the same files
/// (`the_checking_service_speaks_the_language_of_the_chain`).
#[test]
fn the_bytes_are_those_of_the_chain() {
    assert_eq!(hex(&case_key(5)), include_str!("case-5.key").trim());
    assert_eq!(
        hex(&work_key(&ContentHash([2; 32]))),
        include_str!("work-2.key").trim()
    );
    assert_eq!(
        hex(&place_key(&AccountId([9; 32]), &ContentHash([2; 32]))),
        include_str!("place-9-2.key").trim()
    );
    let check = Check {
        service: 3,
        case: 5,
        item: ContentHash([2; 32]),
        prints: [4; 32],
        finding: Finding::Alike(ContentHash([6; 32])),
    };
    assert_eq!(
        transaction_hex(&check, &[7; 64]).trim_start_matches("0x"),
        include_str!("found.extrinsic").trim()
    );
}

/// The list of this test holds a harmless story.
#[test]
fn a_forbidden_file_is_no_work() {
    let hex: String = capita_safe::forbidden::hash(BOOK.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let settings = Settings {
        audience: AUDIENCE,
        service: 3,
        rules: capita_rules::alpha::goods().unwrap(),
        forbidden: Box::new(HashList::read(&hex).unwrap()),
        outside: Vec::new(),
    };
    let book = Book::default();
    let path = std::env::temp_dir().join(format!("works-forbidden-{}", std::process::id()));
    let store = Store::open(&path).unwrap();
    let checker = Checker::new(settings, &[5; 32], &book, Here::default(), store, now);
    let case = book.offer(1, BOOK);
    let (status, answer) = checker.handle("POST", &format!("/v1/check/{case}"), BOOK.into());
    assert_eq!((status, &answer["error"]), (451, &"forbidden".into()));
    let other = copy();
    let case = book.offer(1, &other);
    let (status, _) = checker.handle("POST", &format!("/v1/check/{case}"), other.into());
    assert_eq!(status, 200);
    std::fs::remove_file(path).unwrap();
}

/// Reads like [`Here`] and says that a piece lies in the file.
struct Packed([u8; 32]);

impl Reader for Packed {
    fn read(&self, file: Vec<u8>) -> Result<Read, Unreadable> {
        let mut read = Here::default().read(file)?;
        read.inside.push(self.0);
        Ok(read)
    }
}

/// A work remembered before the list grew is looked at again.
#[test]
fn a_longer_list_counts_for_works_known_already() {
    let hex = "ab".repeat(32);
    let path = std::env::temp_dir().join(format!("works-longer-{}", std::process::id()));
    let book = Book::default();
    let case = book.offer(1, BOOK);
    let service = |list: Box<dyn capita_safe::forbidden::Forbidden + Send + Sync>| {
        let settings = Settings {
            audience: AUDIENCE,
            service: 3,
            rules: capita_rules::alpha::goods().unwrap(),
            forbidden: list,
            outside: Vec::new(),
        };
        let store = Store::open(&path).unwrap();
        Checker::new(settings, &[5; 32], &book, Packed([0xab; 32]), store, now)
            .check(case, BOOK.into())
            .map(|_| ())
    };
    assert_eq!(service(Box::new(NoList)), Ok(()));
    let list = || Box::new(HashList::read(&hex).unwrap());
    assert_eq!(service(list()), Err(Refusal::Forbidden));
    // the same file again and again is not read for ever
    let settings = Settings {
        audience: AUDIENCE,
        service: 3,
        rules: capita_rules::alpha::goods().unwrap(),
        forbidden: list(),
        outside: Vec::new(),
    };
    let store = Store::in_memory();
    let service = Checker::new(settings, &[5; 32], &book, Packed([0xab; 32]), store, now);
    for _ in 0..5 {
        assert_eq!(service.check(case, BOOK.into()), Err(Refusal::Forbidden));
    }
    assert_eq!(service.check(case, BOOK.into()), Err(Refusal::Tomorrow));
    std::fs::remove_file(path).unwrap();
}
