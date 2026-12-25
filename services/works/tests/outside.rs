// SPDX-License-Identifier: AGPL-3.0-only
//! Asking a collection of others, against a made-up AcoustID on this
//! computer. Nothing here ever speaks to the real one.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use capita_core::types::{AccountId, Share, Timestamp};
use capita_goods::case::{After, Case, Finding, Stage, Step};
use capita_goods::fingerprint::ContentHash;
use capita_prints::{AcoustPrint, Unreadable};
use capita_safe::forbidden::NoList;
use capita_works_service::chain::{Entry, Ledger};
use capita_works_service::check::{Checker, Refusal, Settings};
use capita_works_service::config::Config;
use capita_works_service::outside::{AcoustId, Asked, Hit, Nobody, Outside};
use capita_works_service::reader::{Here, Read as Seen, Reader, Wanted};
use capita_works_service::store::Store;

const T0: u64 = 1_800_000_000;
const TRACK: &str = "0123abcd-0000-4000-8000-00000000000a";
const SONG: &str = "0123abcd-0000-4000-8000-00000000000b";

/// What the made-up service was asked, and what it says next.
#[derive(Default)]
struct Script {
    asked: Vec<String>,
    /// Status and body; the last one is said again.
    says: Vec<(u16, String)>,
}

/// A made-up AcoustID: its address and its script.
fn made_up(says: &[(u16, String)]) -> (String, Arc<Mutex<Script>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v2/lookup", listener.local_addr().unwrap());
    let script = Arc::new(Mutex::new(Script {
        says: says.to_vec(),
        ..Script::default()
    }));
    let its = Arc::clone(&script);
    std::thread::spawn(move || {
        for caller in listener.incoming() {
            let mut caller = caller.unwrap();
            let mut from = BufReader::new(caller.try_clone().unwrap());
            let (mut length, mut head) = (0, String::new());
            loop {
                let mut line = String::new();
                from.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            from.read_exact(&mut body).unwrap();
            let (status, answer) = {
                let mut script = its.lock().unwrap();
                script
                    .asked
                    .push(format!("{head}\n{}", String::from_utf8(body).unwrap()));
                if script.says.len() > 1 {
                    script.says.remove(0)
                } else {
                    script.says[0].clone()
                }
            };
            let _ = write!(
                caller,
                "HTTP/1.1 {status} x\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, script)
}

fn hit(score: &str) -> String {
    format!(
        r#"{{"status":"ok","results":[{{"id":"{TRACK}","score":{score},"recordings":[{{"id":"{SONG}"}}]}}]}}"#
    )
}
fn nothing() -> String {
    r#"{"status":"ok","results":[]}"#.into()
}
fn acoustid(url: &str) -> AcoustId {
    let least = Share::from_ppm(800_000).unwrap();
    AcoustId::new(
        url,
        "madeupkey".into(),
        Some("madeupuser".into()),
        least,
        100,
    )
    .unwrap()
    .with_times(Duration::from_secs(5), Duration::ZERO)
}
fn print() -> AcoustPrint {
    AcoustPrint {
        seconds: 30,
        print: "AQAAA-_x".into(),
    }
}

/// Thirty seconds of a made-up tune, as WAV: every `seed` another one.
fn tune(seed: u32) -> Vec<u8> {
    let rate = 11_025_u32;
    let samples: Vec<u8> = (0..rate * 30)
        .flat_map(|n| {
            let note = (n / (rate / 3)).wrapping_mul(seed.wrapping_mul(2_654_435_761) | 1) >> 7;
            let period = 20 + note % 60;
            let up = (n % period) * 2 < period;
            (if up { 6_000_i16 } else { -6_000 }).to_le_bytes()
        })
        .collect();
    let length = u32::try_from(samples.len()).unwrap();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + length).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(length.to_le_bytes());
    wav.extend(samples);
    wav
}

/// One case that waits for its check; nothing is registered.
struct Book(Case, Option<u16>);

/// A ledger whose cases and works the test changes.
#[derive(Default)]
struct Pages {
    cases: Mutex<Vec<Case>>,
    works: Mutex<BTreeMap<[u8; 32], Entry>>,
}

impl Pages {
    fn offer(&self, seller: u8, file: &[u8]) -> u64 {
        let mut cases = self.cases.lock().unwrap();
        cases.push(Case {
            seller: AccountId([seller; 32]),
            ..service_case(file)
        });
        u64::try_from(cases.len()).unwrap() - 1
    }
    fn stage(&self, number: usize, stage: Stage) {
        self.cases.lock().unwrap()[number].stage = stage;
    }
}

impl Ledger for &Pages {
    fn case(&self, number: u64) -> Result<Option<Case>, String> {
        let at = usize::try_from(number).unwrap();
        Ok(self.cases.lock().unwrap().get(at).copied())
    }
    fn place(&self, _: &AccountId, _: &ContentHash) -> Result<Option<u16>, String> {
        Ok(None)
    }
    fn work(&self, item: &ContentHash) -> Result<Option<Entry>, String> {
        Ok(self.works.lock().unwrap().get(&item.0).cloned())
    }
    fn bring(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Reads like [`Here`] and counts.
struct Counted(AtomicUsize);

impl Reader for &Counted {
    fn read(&self, file: Vec<u8>) -> Result<Seen, Unreadable> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let wanted = Wanted {
            checked: true,
            sound: true,
        };
        Here { wanted }.read(file)
    }
}

/// A clock the test sets, one for each test.
macro_rules! clock {
    ($name:ident) => {
        static $name: AtomicU64 = AtomicU64::new(T0 + 100);
    };
}

fn on<'a>(
    pages: &'a Pages,
    reader: &'a Counted,
    url: &str,
    store: Store,
    clock: fn() -> Timestamp,
) -> Checker<&'a Pages, &'a Counted> {
    let settings = Settings {
        audience: [8; 32],
        service: 3,
        rules: capita_rules::alpha::goods().unwrap(),
        forbidden: Box::new(NoList),
        outside: vec![Box::new(acoustid(url))],
    };
    Checker::new(settings, &[5; 32], pages, reader, store, clock)
}

impl Ledger for Book {
    fn case(&self, _: u64) -> Result<Option<Case>, String> {
        Ok(Some(self.0))
    }
    fn place(&self, seller: &AccountId, _: &ContentHash) -> Result<Option<u16>, String> {
        assert_eq!(*seller, self.0.seller);
        Ok(self.1)
    }
    fn work(&self, _: &ContentHash) -> Result<Option<Entry>, String> {
        Ok(None)
    }
    fn bring(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

fn now() -> Timestamp {
    Timestamp::from_secs(T0 + 100)
}

fn checker(file: &[u8], outside: Vec<Box<dyn Outside + Send + Sync>>) -> Checker<Book, Here> {
    placed(file, outside, None)
}

/// The same for a work on this place of its seller's 1-cent corner.
fn placed(
    file: &[u8],
    outside: Vec<Box<dyn Outside + Send + Sync>>,
    place: Option<u16>,
) -> Checker<Book, Here> {
    let case = Case {
        seller: AccountId([1; 32]),
        item: capita_prints::hash(file),
        offered: Timestamp::from_secs(T0),
        stage: Stage::Checking,
        due: None,
    };
    let wanted = Wanted {
        checked: true,
        sound: !outside.is_empty(),
    };
    let settings = Settings {
        audience: [8; 32],
        service: 3,
        rules: capita_rules::alpha::goods().unwrap(),
        forbidden: Box::new(NoList),
        outside,
    };
    let store = Store::in_memory();
    let book = Book(case, place);
    Checker::new(settings, &[5; 32], book, Here { wanted }, store, now)
}

/// The rule that matters most: a hit holds the work and asks; without an
/// objection the offer lapses, and never is there a sanction.
#[test]
fn a_hit_is_a_question_and_never_a_sanction() {
    let file = tune(7);
    let (url, script) = made_up(&[(200, hit("0.97"))]);
    let service = checker(&file, vec![Box::new(acoustid(&url))]);
    let found = service.check(0, file.clone()).unwrap();
    let Finding::Alike(mark) = found.check.finding else {
        panic!("not held");
    };
    assert_eq!(mark, found.outside[0].mark());
    assert_eq!(found.alike.unwrap().ppm(), 970_000);
    // the same question again: the same answer, and nobody is asked twice
    assert_eq!(service.check(0, file.clone()).unwrap(), found);
    assert_eq!(script.lock().unwrap().asked.len(), 1);
    // what the app gets to show
    let (status, answer) = service.handle("POST", "/v1/check/0", file.clone());
    assert_eq!((status, &answer["found"]), (200, &"alike".into()));
    let outside = &answer["outside"][0];
    assert_eq!(outside["source"], "acoustid");
    assert_eq!(
        outside["links"][0],
        format!("https://musicbrainz.org/recording/{SONG}")
    );
    // what the ledger does with it
    let rules = capita_rules::alpha::goods().unwrap();
    let waits = service_case(&file);
    let After::Goes(held) = waits
        .after(Step::Found(found.check.finding), &rules, now())
        .unwrap()
    else {
        panic!("not held");
    };
    assert_eq!(held.stage, Stage::Alike(mark));
    let after = held.after(Step::TimeUp, &rules, held.due.unwrap());
    assert_eq!(after.unwrap(), After::Dropped);
    let After::Goes(asked) = held.after(Step::Object, &rules, now()).unwrap() else {
        panic!("a person decides");
    };
    assert_eq!(asked.stage, Stage::Objected);
}

fn service_case(file: &[u8]) -> Case {
    Case {
        seller: AccountId([1; 32]),
        item: capita_prints::hash(file),
        offered: Timestamp::from_secs(T0),
        stage: Stage::Checking,
        due: None,
    }
}

#[test]
fn the_question_holds_the_print_and_nothing_about_the_seller() {
    let file = tune(3);
    let (url, script) = made_up(&[(200, nothing())]);
    let service = checker(&file, vec![Box::new(acoustid(&url))]);
    let found = service.check(0, file.clone()).unwrap();
    assert_eq!(found.check.finding, Finding::New);
    assert!(found.outside.is_empty());
    let asked = script.lock().unwrap().asked.clone();
    let print = AcoustPrint::of(&file).unwrap().unwrap();
    let (head, body) = asked[0].split_once("\n\n").unwrap_or_else(|| {
        let at = asked[0].rfind('\n').unwrap();
        asked[0].split_at(at)
    });
    assert!(head.starts_with("POST /v2/lookup "), "{head}");
    let mut words: Vec<&str> = body.trim().split('&').collect();
    words.sort_unstable();
    assert_eq!(
        words,
        [
            "client=madeupkey",
            "duration=30",
            &format!("fingerprint={}", print.print),
            "format=json",
            "meta=recordingids",
            "user=madeupuser"
        ]
    );
    let item: String = capita_prints::hash(&file)
        .0
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(!asked[0].contains(&item) && !asked[0].contains(&"01".repeat(32)));
}

#[test]
fn what_is_no_sound_goes_nowhere_and_nobody_is_asked_when_off() {
    let (url, script) = made_up(&[(200, hit("1.0"))]);
    let story = b"A story about a mill and a river, long enough to be read and to have a print of its own, with one lamp and a miller who counts.";
    let service = checker(story, vec![Box::new(acoustid(&url))]);
    assert_eq!(
        service.check(0, story.to_vec()).unwrap().check.finding,
        Finding::New
    );
    let file = tune(5);
    let off = checker(&file, Vec::new());
    assert_eq!(off.check(0, file).unwrap().check.finding, Finding::New);
    assert!(script.lock().unwrap().asked.is_empty());
}

/// No answer is no „new": the work waits.
#[test]
fn while_it_cannot_be_asked_the_work_waits() {
    let file = tune(9);
    let bad: Vec<(u16, String)> = vec![
        (500, "oops".into()),
        (200, "<html>".into()),
        (
            200,
            r#"{"status":"error","error":{"code":4,"message":"invalid API key madeupkey"}}"#.into(),
        ),
        (400, r#"{"status":"error","error":{"code":21}}"#.into()),
        (302, nothing()),
        (200, hit("1.5")),
        (200, hit("-0.1")),
        (
            200,
            r#"{"status":"ok","results":[{"id":"../../evil","score":0.9}]}"#.into(),
        ),
        (200, "[".repeat(200_000)),
        (200, " ".repeat(3_000_000) + &nothing()),
        (200, r#"{"status":"ok"}"#.into()),
        (200, hit("0.95")),
    ];
    let (url, script) = made_up(&bad);
    let service = checker(&file, vec![Box::new(acoustid(&url))]);
    for (status, _) in &bad[..bad.len() - 1] {
        let Err(Refusal::Later(why)) = service.check(0, file.clone()) else {
            panic!("{status}: an answer out of nothing");
        };
        // the log never shows a key
        assert!(!why.contains("madeup"), "{why}");
    }
    let found = service.check(0, file).unwrap();
    assert!(matches!(found.check.finding, Finding::Alike(_)));
    assert_eq!(script.lock().unwrap().asked.len(), bad.len());
}

#[test]
fn a_little_alike_is_nothing_and_many_hits_are_few() {
    let one = |n: u32, score: &str| {
        format!(r#"{{"id":"0123abcd-0000-4000-8000-{n:012}","score":{score}}}"#)
    };
    let many: Vec<String> = (0..40).map(|n| one(n, &format!("0.{}", 60 + n))).collect();
    let (url, _) = made_up(&[(
        200,
        format!(r#"{{"status":"ok","results":[{}]}}"#, many.join(",")),
    )]);
    let hits = acoustid(&url).ask(Asked::Sound(&print())).unwrap();
    assert_eq!(hits.len(), 5);
    assert_eq!(hits[0].alike.ppm(), 990_000);
    assert!(hits.iter().all(|h| h.alike.ppm() >= 800_000));
    // a hit without a name at MusicBrainz still has a page
    assert_eq!(
        hits[0].links,
        [format!("https://acoustid.org/track/{}", hits[0].id)]
    );
}

#[test]
fn it_never_asks_faster_than_allowed() {
    let (url, script) = made_up(&[(200, nothing())]);
    let least = Share::from_ppm(800_000).unwrap();
    let slow = AcoustId::new(&url, "k".into(), None, least, 10).unwrap();
    let begun = Instant::now();
    std::thread::scope(|all| {
        for _ in 0..6 {
            all.spawn(|| slow.ask(Asked::Sound(&print())).unwrap());
        }
    });
    assert!(begun.elapsed() >= Duration::from_millis(500));
    assert_eq!(script.lock().unwrap().asked.len(), 6);
    // told „too many", or without an answer, it is quiet for a while and
    // says so at once
    let told = r#"{"status":"error","error":{"code":14}}"#;
    for (status, told) in [(429, told), (200, told), (503, "down")] {
        let (url, script) = made_up(&[(status, told.into())]);
        let minute = Duration::from_secs(60);
        let service = acoustid(&url).with_times(minute, minute);
        assert!(service.ask(Asked::Sound(&print())).is_err());
        assert!(service.ask(Asked::Sound(&print())).is_err());
        assert_eq!(script.lock().unwrap().asked.len(), 1);
    }
}

#[test]
fn keys_go_only_over_a_locked_line() {
    let new =
        |url: &str, key: &str| AcoustId::new(url, key.into(), None, Share::ONE, 3).map(|_| ());
    assert!(new(AcoustId::URL, "abc").is_ok());
    for url in [
        "http://api.acoustid.org/v2/lookup",
        "http://127.0.0.1.example.org/",
        "ftp://127.0.0.1:1/",
        "http://127.0.0.1:x@127.0.0.2/",
        "http://127.0.0.1:80@example.org/",
        "https://api.acoustid.org@example.org/",
        "https:///v2/lookup",
        "",
    ] {
        assert!(new(url, "abc").is_err(), "{url}");
    }
    for key in ["", "a b", "a\nb", &"a".repeat(101)] {
        assert!(new(AcoustId::URL, key).is_err(), "{key}");
    }
}

#[test]
fn a_mark_names_its_collection() {
    let hit = |source: &str, id: &str| Hit {
        source: source.into(),
        id: id.into(),
        alike: Share::ONE,
        links: Vec::new(),
    };
    assert_ne!(hit("a", "bc").mark(), hit("ab", "c").mark());
    assert_ne!(hit("a", "b").mark(), hit("a", "c").mark());
}

/// Rules and configuration have to say the same, or the service does not
/// start.
#[test]
fn it_is_off_and_one_who_should_ask_and_cannot_does_not_start() {
    let folder = std::env::temp_dir().join(format!("works-outside-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let alpha = include_str!("../../../rules/alpha.toml");
    let at = alpha.find("[safety.outside_sound]").unwrap();
    let (before, after) = alpha.split_at(at);
    let on = format!("{before}{}", after.replacen("\"none\"", "\"acoustid\"", 1));
    std::fs::write(folder.join("off.toml"), alpha).unwrap();
    std::fs::write(folder.join("on.toml"), on).unwrap();
    std::fs::write(folder.join("seed"), "05".repeat(32)).unwrap();
    std::fs::write(folder.join("key"), "madeupkey\n").unwrap();
    let starts = |rules: &str, more: &str| {
        let text = format!(
            "listen = \"127.0.0.1:0\"\nrules = \"{rules}.toml\"\nstore = \"store\"\naudience = \"{}\"\nservice = 0\nsigning_seed_file = \"seed\"\nrpc_url = \"http://127.0.0.1:1\"\n{more}",
            "00".repeat(32)
        );
        let path = folder.join("works.toml");
        std::fs::write(&path, text).unwrap();
        Config::load(&path).and_then(|c| c.checker()).map(|_| ())
    };
    let way = "[acoustid]\nclient_key_file = \"key\"\n";
    assert_eq!(starts("off", ""), Ok(()));
    assert_eq!(starts("on", way), Ok(()));
    assert!(starts("on", "").unwrap_err().contains("acoustid"));
    assert!(starts("off", way).unwrap_err().contains("outside_sound"));
    assert!(starts("on", "[acoustid]\nclient_key_file = \"gone\"\n").is_err());
    std::fs::remove_dir_all(folder).unwrap();
}

/// Midnight, a restart, an answer that got lost: a hit stays a hit.
#[test]
fn a_hit_is_not_forgotten() {
    clock!(NOW);
    let now = || Timestamp::from_secs(NOW.load(Ordering::SeqCst));
    let path = std::env::temp_dir().join(format!("works-hits-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let (url, script) = made_up(&[(200, hit("0.97"))]);
    let (pages, reader, file) = (Pages::default(), Counted(AtomicUsize::new(0)), tune(7));
    let case = pages.offer(1, &file);
    let service = on(&pages, &reader, &url, Store::open(&path).unwrap(), now);
    let found = service.check(case, file.clone()).unwrap();
    let Finding::Alike(mark) = found.check.finding else {
        panic!("not held");
    };
    // the next day the same file is asked about again, not read again
    NOW.fetch_add(86_400, Ordering::SeqCst);
    assert_eq!(service.check(case, file.clone()).unwrap(), found);
    assert_eq!(script.lock().unwrap().asked.len(), 2);
    assert_eq!(reader.0.load(Ordering::SeqCst), 1);
    // the ledger has it; a service that started anew still knows what it was
    let service = on(&pages, &reader, &url, Store::open(&path).unwrap(), now);
    for stage in [Stage::Alike(mark), Stage::Objected] {
        pages.stage(0, stage);
        let again = service.check(case, file.clone()).unwrap();
        assert_eq!(
            (again.outside, again.check),
            (found.outside.clone(), found.check)
        );
        assert_eq!(service.check(case, tune(8)), Err(Refusal::OtherFile));
    }
    assert_eq!(reader.0.load(Ordering::SeqCst), 1);
    // held for something else: that is not the answer
    for stage in [Stage::Alike(ContentHash([1; 32])), Stage::SameFile] {
        pages.stage(0, stage);
        assert_eq!(service.check(case, file.clone()), Err(Refusal::NoCase));
    }
    std::fs::remove_file(path).unwrap();
}

/// While nobody answers, the file is read once and two alike do not both
/// become new, however long it takes.
#[test]
fn waiting_costs_nothing_and_changes_nothing() {
    clock!(NOW);
    let now = || Timestamp::from_secs(NOW.load(Ordering::SeqCst));
    let (url, script) = made_up(&[(500, "oops".into())]);
    let (pages, reader, file) = (Pages::default(), Counted(AtomicUsize::new(0)), tune(7));
    // the same tune, one sample another
    let mut other = file.clone();
    let end = other.len() - 2;
    other[end] ^= 1;
    let (a, b) = (pages.offer(1, &file), pages.offer(2, &other));
    let service = on(&pages, &reader, &url, Store::in_memory(), now);
    for _ in 0..5 {
        assert!(matches!(
            service.check(a, file.clone()),
            Err(Refusal::Later(_))
        ));
        NOW.fetch_add(1_000, Ordering::SeqCst);
    }
    assert_eq!(reader.0.load(Ordering::SeqCst), 1);
    let held = service.check(b, other.clone()).unwrap();
    assert!(matches!(held.check.finding, Finding::Alike(_)));
    assert!(held.outside.is_empty());
    script.lock().unwrap().says = vec![(200, nothing())];
    // the one held for its likeness does not hold the first one
    assert_eq!(service.check(a, file).unwrap().check.finding, Finding::New);
    assert_eq!(
        service.check(b, other).unwrap().check.finding,
        held.check.finding
    );
}

/// Both waited longer than a finding may be on its way.
#[test]
fn two_that_waited_long_are_not_both_new() {
    clock!(NOW);
    let now = || Timestamp::from_secs(NOW.load(Ordering::SeqCst));
    let (url, script) = made_up(&[(500, "oops".into())]);
    let (pages, reader, file) = (Pages::default(), Counted(AtomicUsize::new(0)), tune(7));
    let mut other = file.clone();
    let end = other.len() - 2;
    other[end] ^= 1;
    let (a, b) = (pages.offer(1, &file), pages.offer(2, &other));
    let service = on(&pages, &reader, &url, Store::in_memory(), now);
    for (case, file) in [(a, &file), (b, &other)] {
        assert!(matches!(
            service.check(case, file.clone()),
            Err(Refusal::Later(_))
        ));
        NOW.fetch_add(7_200, Ordering::SeqCst);
    }
    script.lock().unwrap().says = vec![(200, nothing())];
    let first = service.check(a, file).unwrap().check.finding;
    let second = service.check(b, other).unwrap().check.finding;
    assert_eq!(first, Finding::New);
    assert!(matches!(second, Finding::Alike(_)));
}

#[test]
fn the_next_edition_of_a_cleared_song_is_not_asked_about_again() {
    let (url, _) = made_up(&[(200, hit("0.97"))]);
    let (pages, reader) = (Pages::default(), Counted(AtomicUsize::new(0)));
    let (first, next) = (tune(7), tune(8));
    let service = on(&pages, &reader, &url, Store::in_memory(), now);
    let alike = |seller, file: &Vec<u8>| {
        let case = pages.offer(seller, file);
        let found = service.check(case, file.clone()).unwrap();
        matches!(found.check.finding, Finding::Alike(_))
    };
    assert!(alike(1, &first));
    // nobody has decided yet
    assert!(alike(1, &next));
    let entry = |seller, stolen| Entry {
        seller: AccountId([seller; 32]),
        registered: now(),
        stolen,
        prints: [0; 32],
    };
    let is = |entry| {
        let item = capita_prints::hash(&first).0;
        pages.works.lock().unwrap().insert(item, entry);
    };
    is(entry(1, true));
    assert!(alike(1, &next));
    is(entry(1, false));
    assert!(!alike(1, &next));
    // that clears it for this seller only
    assert!(alike(2, &tune(9)));
}

/// An error about one sound is the end of its question, not of all others;
/// an odd entry takes nothing from a good one.
#[test]
fn one_sound_that_cannot_be_compared() {
    for code in [3, 8] {
        let told = format!(r#"{{"status":"error","error":{{"code":{code}}}}}"#);
        let (url, _) = made_up(&[(400, told)]);
        assert_eq!(acoustid(&url).ask(Asked::Sound(&print())), Ok(Vec::new()));
    }
    let entries = format!(
        r#"{{"status":"ok","results":[{{"id":"x","score":0.1}},{{"id":"..","score":0.9}},{{"id":"{TRACK}","score":0.9,"recordings":[{{"id":"?"}},{{"id":"{SONG}"}}]}}]}}"#
    );
    let (url, _) = made_up(&[(200, entries)]);
    let hits = acoustid(&url).ask(Asked::Sound(&print())).unwrap();
    assert_eq!((hits.len(), hits[0].links.len()), (1, 2));
}

/// Whoever takes the call and says nothing does not hold the service.
#[test]
fn a_silent_other_side_does_not_hold_us() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    // a locked line that is never agreed on
    let url = format!("https://{}/v2/lookup", silent.local_addr().unwrap());
    let service = acoustid(&url).with_times(Duration::from_millis(300), Duration::ZERO);
    let begun = Instant::now();
    for _ in 0..8 {
        assert!(service.ask(Asked::Sound(&print())).is_err());
    }
    assert!(
        begun.elapsed() < Duration::from_secs(4),
        "{:?}",
        begun.elapsed()
    );
}

/// Without an ID there is nobody to answer for a stolen song: no finding
/// while no collection of others is asked about sound (ADR 0153).
#[test]
fn sound_without_an_id_is_new_only_after_others_were_asked() {
    let file = tune(11);
    assert!(checker(&file, vec![]).check(0, file.clone()).is_ok());
    for outside in [
        vec![],
        vec![Box::new(Nobody) as Box<dyn Outside + Send + Sync>],
    ] {
        let got = placed(&file, outside, Some(1)).check(0, file.clone());
        assert!(matches!(got, Err(Refusal::Later(_))), "{got:?}");
    }
    let (url, _script) = made_up(&[(200, nothing())]);
    let asks = placed(&file, vec![Box::new(acoustid(&url))], Some(1));
    let found = asks.check(0, file).unwrap();
    assert_eq!(found.check.finding, Finding::New);
    // One nobody can hear, or that begins with two minutes of nothing: the
    // question cannot be asked, so there is no answer either.
    let mut unheard = tune(12);
    unheard[20] = 0x77;
    let mut late = tune(13);
    let quiet = vec![0; 2 * 11_025 * 121];
    late.splice(44..44, quiet);
    let length = u32::try_from(late.len()).unwrap();
    late[4..8].copy_from_slice(&(length - 8).to_le_bytes());
    late[40..44].copy_from_slice(&(length - 44).to_le_bytes());
    for file in [unheard, late] {
        let (url, script) = made_up(&[(200, nothing())]);
        let got = placed(&file, vec![Box::new(acoustid(&url))], Some(1)).check(0, file.clone());
        assert!(matches!(got, Err(Refusal::Unreadable(_))), "{got:?}");
        assert!(script.lock().unwrap().asked.is_empty());
        // A person answers for it: as before.
        let known = checker(&file, vec![Box::new(acoustid(&url))]);
        assert!(known.check(0, file).is_ok());
    }
    // What is no sound is compared here and nowhere else, as before.
    let text = b"Nobody asked the miller how many sacks there were. ".repeat(5);
    assert!(placed(&text, vec![], Some(1))
        .check(0, text.clone())
        .is_ok());
}
