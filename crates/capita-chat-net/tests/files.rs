// SPDX-License-Identifier: AGPL-3.0-only
//! Large files in pieces (ADR 0130): every piece is checked, a transfer
//! goes on where it stopped, nobody fills a host, devices pass files on
//! only when switched on, and what is locked opens only with its key.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    missing_docs
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use capita_chat::reach::Hop;
use capita_chat_net::files::fetch::{fetch, Asking, Came, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::locked::{lock, locked_size, FileKey, OPEN_PIECE};
use capita_chat_net::files::serve::{serve, Gate, Limits};
use capita_chat_net::files::share::{pass_on, Switch};
use capita_chat_net::files::store::{FileStore, MemoryFiles};
use capita_chat_net::files::{FileId, Held, PieceList, MAX_PIECES, PIECE};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::memory::{MemoryNet, MemoryTransport};
use capita_chat_net::transport::{Admit, NetKey, Public, Topic};
use capita_chat_net::{NetError, Refusal, Transport};
use iroh::RelayMode;

const GB: u64 = 1 << 30;

/// A file nobody can compress or guess, the same for the same seed.
fn file(seed: u64, bytes: usize) -> Vec<u8> {
    let mut dice = capita_hostile::Dice::new(seed);
    let mut out: Vec<u8> = (0..bytes.div_ceil(8))
        .flat_map(|_| dice.throw().to_le_bytes())
        .collect();
    out.truncate(bytes);
    out
}

fn put<S: FileStore>(store: &S, bytes: &[u8]) -> PieceList {
    let list = PieceList::of(bytes).unwrap();
    store.begin(&list).unwrap();
    for (i, piece) in bytes.chunks(PIECE).enumerate() {
        store.put(&list.id(), i as u32, piece).unwrap();
    }
    list
}

fn whole<S: FileStore>(store: &S, id: &FileId) -> Vec<u8> {
    let list = store.list(id).unwrap();
    (0..list.count())
        .flat_map(|i| store.piece(id, i).unwrap())
        .collect()
}

/// Gives everything but `hidden`, wants what `wants` names.
#[derive(Default)]
struct Rules {
    hidden: Mutex<BTreeSet<FileId>>,
    wants: Mutex<BTreeMap<FileId, u64>>,
}
impl Gate for Rules {
    fn gives(&self, id: &FileId) -> bool {
        !self.hidden.lock().unwrap().contains(id)
    }
    fn wants(&self, id: &FileId, bytes: Option<u64>) -> bool {
        let wants = self.wants.lock().unwrap();
        wants.get(id).is_some_and(|b| bytes.is_none_or(|n| n == *b))
    }
}

fn host<S: FileStore>(
    net: &MemoryNet,
    key: u8,
    store: &Arc<S>,
    limits: Limits,
) -> (MemoryTransport, Arc<Rules>) {
    let t = net.transport([key; 32]);
    let rules = Arc::new(Rules::default());
    tokio::spawn(serve(t.clone(), store.clone(), rules.clone(), limits));
    (t, rules)
}

fn store() -> Arc<MemoryFiles> {
    Arc::new(MemoryFiles::new(GB))
}

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("files-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_list_names_exactly_one_file() {
    for bytes in [1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE + 7] {
        let f = file(1, bytes);
        let list = PieceList::of(&f[..]).unwrap();
        assert_eq!(list.bytes(), bytes as u64);
        assert_eq!(list.count() as usize, bytes.div_ceil(PIECE));
        assert_eq!(
            PieceList::named(&list.id(), &list.to_bytes()).unwrap(),
            list
        );
        let last = list.count() - 1;
        assert!(list.holds(last, &f[last as usize * PIECE..]));
        assert!(!list.holds(last, &f[last as usize * PIECE + 1..]));
        assert_eq!(list.len_of(last + 1), 0);
        assert!(!list.holds(last + 1, &[]));
    }
    assert!(PieceList::of(&[][..]).is_err());
    let list = PieceList::of(&file(1, 2 * PIECE)[..]).unwrap().to_bytes();
    // a size that does not fit the pieces, a piece too few, bytes behind
    let mut size = list.clone();
    size[15..23].copy_from_slice(&(PIECE as u64).to_le_bytes());
    let mut huge = list.clone();
    huge[15..23].copy_from_slice(&u64::MAX.to_le_bytes());
    for bad in [
        &size[..],
        &huge,
        &list[..list.len() - 32],
        &[&list[..], &[0]].concat(),
    ] {
        assert!(PieceList::from_bytes(bad).is_err());
    }
    assert!(PieceList::named(&[0; 32], &list).is_err());
}

#[test]
fn held_pieces_travel_as_bits() {
    let mut held = Held::none(11);
    [0, 7, 8, 10].iter().for_each(|i| held.set(*i, true));
    held.set(11, true);
    assert_eq!(held.to_bytes(), [0b1000_0001, 0b0000_0101]);
    assert_eq!(held.missing().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 9]);
    assert_eq!(Held::from_bytes(11, held.to_bytes()).unwrap(), held);
    assert!(Held::from_bytes(11, &[0, 0b1000]).is_err());
    assert!(Held::from_bytes(11, &[0]).is_err());
    assert!(Held::all(11).is_full() && !held.is_full());
}

#[tokio::test]
async fn a_file_arrives_whole_and_only_what_is_missing_is_asked_for() {
    let net = MemoryNet::new();
    let (there, here) = (store(), store());
    let f = file(2, 70 * PIECE + 5);
    let list = put(&*there, &f);
    let (h, rules) = host(&net, 1, &there, Limits::default());
    let me = net.transport([2; 32]);
    let mut wish = Wish::whole(list.id(), list.bytes(), vec![h.hop()]);

    // a player asks for some pieces from the middle first
    wish.pieces = 40..44;
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(came.from_hosts, 4);
    wish.pieces = 0..u32::MAX;
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(
        came,
        Came {
            from_hosts: 67,
            from_devices: 0
        }
    );
    assert_eq!(whole(&*here, &list.id()), f);
    assert_eq!(fetch(&me, &wish, &here).await.unwrap(), Came::default());

    // another size than the offer says, a file nobody gives
    let other = store();
    wish.bytes += 1;
    assert!(fetch(&me, &wish, &other).await.is_err());
    wish.bytes -= 1;
    rules.hidden.lock().unwrap().insert(list.id());
    assert!(fetch(&me, &wish, &other).await.is_err());
    assert!(other.ids().is_empty());
}

#[tokio::test]
async fn a_transfer_goes_on_after_an_interruption_and_at_another_host() {
    let net = MemoryNet::new();
    let (there, here) = (store(), store());
    let f = file(3, 60 * PIECE);
    let list = put(&*there, &f);
    // slow enough to be cut off in the middle
    let slow = Limits {
        speed: Some(40 * PIECE as u64),
        ..Limits::default()
    };
    let (one, _) = host(&net, 1, &there, slow);
    let (two, _) = host(&net, 2, &there, Limits::default());
    let me = net.transport([3; 32]);
    let wish = Wish::whole(list.id(), list.bytes(), vec![one.hop()]);
    let cut = async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        net.set_online(&[1; 32], false);
    };
    let (broken, ()) = tokio::join!(fetch(&me, &wish, &here), cut);
    assert!(broken.is_err());
    let missing = here.held(&list.id()).unwrap().missing().count() as u32;
    assert!((1..60).contains(&missing), "{missing}");
    let wish = Wish::whole(list.id(), list.bytes(), vec![one.hop(), two.hop()]);
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(came.from_hosts, missing);
    assert_eq!(whole(&*here, &list.id()), f);
}

#[tokio::test]
async fn false_pieces_are_neither_given_nor_taken() {
    let net = MemoryNet::new();
    let there = store();
    let f = file(4, 5 * PIECE);
    let list = put(&*there, &f);
    there.put(&list.id(), 3, &file(5, PIECE)).unwrap();
    let (h, _) = host(&net, 1, &there, Limits::default());
    let me = net.transport([2; 32]);
    let here = store();
    let wish = Wish::whole(list.id(), list.bytes(), vec![h.hop()]);
    assert!(fetch(&me, &wish, &here).await.is_err());
    // the host noticed and has it no more; everything else came
    assert_eq!(
        there
            .held(&list.id())
            .unwrap()
            .missing()
            .collect::<Vec<_>>(),
        [3]
    );
    assert_eq!(
        here.held(&list.id()).unwrap().missing().collect::<Vec<_>>(),
        [3]
    );
}

/// A host that answers every question for pieces with the wrong bytes.
struct Liar {
    list: PieceList,
    asked: Mutex<u32>,
}
impl Liar {
    async fn run(self: Arc<Self>, t: MemoryTransport) {
        use capita_chat_net::transport::{
            finish, read_frame, write_frame, Connection as _, Public,
        };
        while let Some(conn) = t.incoming_public(Public::Files).await {
            while let Ok((mut w, mut r)) = conn.accept().await {
                let ask = read_frame(&mut r, 100).await.unwrap();
                let answer = match ask[0] {
                    1 => self.list.to_bytes(),
                    2 => Held::all(self.list.count()).to_bytes().to_vec(),
                    _ => {
                        *self.asked.lock().unwrap() += 1;
                        vec![7; PIECE]
                    }
                };
                let _ = write_frame(&mut w, &[&[1], &answer[..]].concat()).await;
                finish(&mut w).await;
            }
        }
    }
}

#[tokio::test]
async fn a_liar_is_left_for_good_and_the_file_still_arrives() {
    let net = MemoryNet::new();
    let there = store();
    let f = file(6, 9 * PIECE);
    let list = put(&*there, &f);
    let liar = Arc::new(Liar {
        list: list.clone(),
        asked: Mutex::new(0),
    });
    let bad = net.transport([9; 32]);
    tokio::spawn(liar.clone().run(bad.clone()));
    let (h, _) = host(&net, 1, &there, Limits::default());
    let me = net.transport([2; 32]);
    let here = store();
    let mut wish = Wish::whole(list.id(), list.bytes(), vec![bad.hop(), h.hop()]);
    wish.devices = vec![bad.hop()];
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!((came.from_hosts, came.from_devices), (9, 0));
    assert!(*liar.asked.lock().unwrap() <= 2);
    assert_eq!(whole(&*here, &list.id()), f);
}

/// A device that notes whom it dials for something public.
#[derive(Clone)]
struct Watched {
    net: MemoryTransport,
    dialled: Arc<Mutex<Vec<Hop>>>,
}

impl Transport for Watched {
    type Conn = <MemoryTransport as Transport>::Conn;
    fn hop(&self) -> Hop {
        self.net.hop()
    }
    fn learn(&self, hop: &Hop) {
        self.net.learn(hop);
    }
    async fn dial(&self, to: &Hop) -> Result<Self::Conn, NetError> {
        self.net.dial(to).await
    }
    async fn incoming(&self) -> Option<Self::Conn> {
        self.net.incoming().await
    }
    async fn dial_public(&self, to: &Hop, what: Public) -> Result<Self::Conn, NetError> {
        self.dialled.lock().unwrap().push(to.clone());
        self.net.dial_public(to, what).await
    }
    async fn incoming_public(&self, what: Public) -> Option<Self::Conn> {
        self.net.incoming_public(what).await
    }
    async fn join(&self, topic: [u8; 32], peers: Vec<Hop>) -> Result<Topic, NetError> {
        self.net.join(topic, peers).await
    }
    fn allow(&self, key: NetKey, allowed: bool) {
        self.net.allow(key, allowed);
    }
    fn set_admit(&self, admit: Admit) {
        self.net.set_admit(admit);
    }
    async fn shutdown(&self) {
        self.net.shutdown().await;
    }
}

/// Whoever passes a file on names its relay itself, and a host may add
/// addresses: only relays the reader or its hosts use are tried, and no
/// address, from the first question on.
#[tokio::test]
async fn strangers_addresses_are_not_dialled() {
    let net = MemoryNet::new();
    let (there, empty) = (store(), store());
    let list = put(&*there, &file(32, 3 * PIECE));
    let (h, _) = host(&net, 1, &empty, Limits::default());
    let (friend, _) = host(&net, 2, &there, Limits::default());
    let me = Watched {
        net: net.transport([3; 32]),
        dialled: Arc::default(),
    };
    let mut hop = friend.hop();
    hop.relays = vec!["https://attacker.example/".into()];
    hop.direct = vec!["192.168.0.1:80".into()];
    let mut wish = Wish::whole(list.id(), list.bytes(), vec![h.hop()]);
    wish.devices = vec![hop];
    fetch(&me, &wish, &store()).await.unwrap();
    let dialled = me.dialled.lock().unwrap();
    assert!(dialled.iter().any(|d| d.key == friend.hop().key));
    assert!(dialled
        .iter()
        .all(|d| d.relays.is_empty() && d.direct.is_empty()));
}

/// Half pieces a second.
fn at(half_pieces: u64) -> Limits {
    Limits {
        speed: Some(half_pieces * PIECE as u64 / 2),
        ..Limits::default()
    }
}

/// On the clock of the test: nobody waits.
#[tokio::test(start_paused = true)]
async fn a_slow_host_or_device_does_not_hold_the_file_up() {
    let net = MemoryNet::new();
    let there = store();
    let f = file(30, 60 * PIECE);
    let list = put(&*there, &f);
    let (slow, _) = host(&net, 1, &there, at(1));
    let (good, _) = host(&net, 2, &there, at(40));
    let me = net.transport([3; 32]);
    let begin = tokio::time::Instant::now();
    let mut wish = Wish::whole(list.id(), list.bytes(), vec![slow.hop(), good.hop()]);
    let here = store();
    fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(whole(&*here, &list.id()), f);
    // alone the slow one takes two minutes
    let took = begin.elapsed().as_secs();
    assert!(took < 20, "{took}");

    let begin = tokio::time::Instant::now();
    wish.hosts = vec![good.hop()];
    wish.devices = vec![slow.hop()];
    let came = fetch(&me, &wish, &store()).await.unwrap();
    let took = begin.elapsed().as_secs();
    assert!(took < 20, "{took}");
    assert!(came.from_hosts > 40, "{came:?}");
}

#[tokio::test(start_paused = true)]
async fn hosts_rest_while_devices_deliver_and_help_when_they_go() {
    let net = MemoryNet::new();
    let there = store();
    let f = file(31, 300 * PIECE);
    let list = put(&*there, &f);
    let (h, _) = host(&net, 1, &there, at(16));
    let (friend, _) = host(&net, 2, &there, at(8));
    let me = net.transport([3; 32]);
    let mut wish = Wish::whole(list.id(), list.bytes(), vec![h.hop()]);
    wish.devices = vec![friend.hop()];
    // Longer than a host keeps an idle connection.
    let (gone, key) = (net.clone(), friend.hop().key);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(50)).await;
        gone.set_online(&key, false);
    });
    let here = store();
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(whole(&*here, &list.id()), f);
    assert!(came.from_devices > 120, "{came:?}");
    assert_eq!(came.from_hosts + came.from_devices, 300);
}

#[tokio::test]
async fn a_host_takes_only_what_it_wants_and_has_room_for() {
    let net = MemoryNet::new();
    let mine = store();
    let f = file(7, 6 * PIECE + 1);
    let list = put(&*mine, &f);
    let id = list.id();
    let kept = Arc::new(MemoryFiles::new(7 * PIECE as u64));
    let (h, rules) = host(&net, 1, &kept, Limits::default());
    let me = net.transport([2; 32]);
    let to = Asking::from(&me, &h.hop()).await.unwrap();
    let refused = |r| Err(NetError::Refused(r));
    assert_eq!(to.give(&mine, &id).await, refused(Refusal::Denied));
    // named with another size
    rules.wants.lock().unwrap().insert(id, 5);
    assert_eq!(to.give(&mine, &id).await, refused(Refusal::TooLarge));
    rules.wants.lock().unwrap().insert(id, list.bytes());
    assert_eq!(to.give(&mine, &id).await, Ok(()));
    assert_eq!(whole(&*kept, &id), f);
    // again costs nothing; a second file finds no room
    assert_eq!(to.give(&mine, &id).await, Ok(()));
    let second = put(&*mine, &file(8, PIECE));
    rules
        .wants
        .lock()
        .unwrap()
        .insert(second.id(), second.bytes());
    assert_eq!(to.give(&mine, &second.id()).await, refused(Refusal::Busy));
}

#[tokio::test]
async fn places_are_limited_for_one_device_and_for_all() {
    let net = MemoryNet::new();
    let there = store();
    let list = put(&*there, &file(9, 10));
    let limits = Limits {
        readers: 3,
        of_one: 2,
        ..Limits::default()
    };
    let (h, _) = host(&net, 1, &there, limits);
    let (a, b) = (net.transport([2; 32]), net.transport([3; 32]));
    let mut open = Vec::new();
    for (who, served) in [(&a, true), (&a, true), (&a, false), (&b, true), (&b, false)] {
        let from = Asking::from(who, &h.hop()).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(1), from.list(&list.id())).await;
        assert_eq!(matches!(got, Ok(Ok(Some(_)))), served);
        open.push(from);
    }
    // who leaves makes room
    open.drain(..).for_each(|c| c.close());
    drop(open);
    tokio::time::sleep(Duration::from_millis(200)).await;
}

#[tokio::test]
async fn the_speed_is_shared_evenly() {
    let net = MemoryNet::new();
    let there = store();
    let list = put(&*there, &file(10, 20 * PIECE));
    let limits = Limits {
        speed: Some(40 * PIECE as u64),
        ..Limits::default()
    };
    let (h, _) = host(&net, 1, &there, limits);
    let start = Instant::now();
    let mut all = tokio::task::JoinSet::new();
    for k in 0..4u8 {
        let (me, wish) = (
            net.transport([10 + k; 32]),
            Wish::whole(list.id(), list.bytes(), vec![h.hop()]),
        );
        all.spawn(async move {
            fetch(&me, &wish, &store()).await.unwrap();
            Instant::now()
        });
    }
    let ends = all.join_all().await;
    let took: Vec<f64> = ends.iter().map(|e| (*e - start).as_secs_f64()).collect();
    let (first, last) = (
        took.iter().fold(9e9f64, |a, b| a.min(*b)),
        took.iter().fold(0f64, |a, b| a.max(*b)),
    );
    // 80 pieces at 40 a second, and nobody much before the others
    assert!(last > 1.8, "{took:?}");
    assert!(first > last * 0.8, "{took:?}");
}

#[test]
fn a_folder_survives_a_restart_and_finds_spoilt_pieces() {
    let dir = folder("restart");
    let f = file(11, 4 * PIECE + 9);
    let list = PieceList::of(&f[..]).unwrap();
    let id = list.id();
    let piece = |i: usize| &f[i * PIECE..((i + 1) * PIECE).min(f.len())];
    {
        let s = FolderFiles::open(dir.clone(), GB).unwrap();
        s.begin(&list).unwrap();
        [0, 4]
            .iter()
            .for_each(|i| s.put(&id, *i, piece(*i as usize)).unwrap());
    }
    let s = FolderFiles::open(dir.clone(), GB).unwrap();
    assert_eq!(
        s.held(&id).unwrap().missing().collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(s.piece(&id, 1), None);
    [1, 2, 3]
        .iter()
        .for_each(|i| s.put(&id, *i, piece(*i as usize)).unwrap());
    // whole: the file lies there as it is, for any web server
    let path = dir.join(capita_chat_net::content::hex(&id));
    assert_eq!(std::fs::read(&path).unwrap(), f);
    assert!(!path.with_extension("have").exists());
    // a bad disk: found when read, missing after that, also after a restart
    let mut spoilt = f.clone();
    spoilt[2 * PIECE] ^= 1;
    std::fs::write(&path, &spoilt).unwrap();
    use capita_chat_net::files::store::good_piece;
    assert!(good_piece(&s, &id, &list, 1).is_some());
    assert!(good_piece(&s, &id, &list, 2).is_none());
    let s = FolderFiles::open(dir.clone(), GB).unwrap();
    assert_eq!(s.held(&id).unwrap().missing().collect::<Vec<_>>(), [2]);
    // room counts, a removed file is gone
    assert_eq!(s.used(), f.len() as u64);
    s.remove(&id);
    assert!(s.put(&id, 0, piece(0)).is_err());
    let left = std::fs::read_dir(&dir).unwrap();
    let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [".lock"]);
    let small = FolderFiles::open(dir, 10).unwrap();
    assert!(small.begin(&list).is_err());
}

#[test]
fn another_program_can_add_a_file_while_the_host_runs() {
    let dir = folder("added");
    let running = FolderFiles::open(dir.clone(), GB).unwrap();
    let f = file(12, PIECE + 1);
    let from = dir.join("song.mp3");
    std::fs::write(&from, &f).unwrap();
    let other = FolderFiles::open(dir, GB).unwrap();
    let id = other.add(&from).unwrap();
    assert!(running.held(&id).unwrap().is_full());
    assert!(running.is_own(&id));
    assert_eq!(whole(&running, &id), f);
}

#[test]
fn two_programs_do_not_undo_each_others_work() {
    let dir = folder("both");
    let f = file(21, 6 * PIECE);
    let list = PieceList::of(&f[..]).unwrap();
    let id = list.id();
    let piece = |i: usize| &f[i * PIECE..(i + 1) * PIECE];
    // The host has half of it when the operator adds the whole file.
    let running = FolderFiles::open(dir.clone(), GB).unwrap();
    running.begin(&list).unwrap();
    running.put(&id, 0, piece(0)).unwrap();
    running.put(&id, 3, piece(3)).unwrap();
    assert!(running.waiting(&id).is_some());
    let from = folder("both-from");
    std::fs::create_dir_all(&from).unwrap();
    std::fs::write(from.join("song"), &f).unwrap();
    let other = FolderFiles::open(dir.clone(), GB).unwrap();
    assert_eq!(other.add(&from.join("song")).unwrap(), id);
    // It does not know yet, and its next piece takes nothing back.
    assert!(!running.held(&id).unwrap().is_full());
    running.put(&id, 1, piece(1)).unwrap();
    assert!(running.held(&id).unwrap().is_full());
    assert!(running.waiting(&id).is_none());
    assert!(FolderFiles::open(dir.clone(), GB)
        .unwrap()
        .held(&id)
        .unwrap()
        .is_full());
    // What the other one brings or removes counts here after a look.
    std::fs::write(from.join("song"), b"another").unwrap();
    let new = other.add(&from.join("song")).unwrap();
    other.remove(&id);
    running.refresh();
    assert_eq!(running.ids(), [new]);
    assert_eq!(running.used(), 7);
    // What a power cut left without its list is swept away at the start.
    let crumb = dir.join("ab".repeat(32));
    std::fs::write(&crumb, b"half").unwrap();
    assert_eq!(FolderFiles::open(dir, GB).unwrap().ids(), [new]);
    assert!(!crumb.exists());
}

#[test]
fn only_the_key_opens_a_locked_file() {
    for bytes in [1, OPEN_PIECE, 2 * OPEN_PIECE + 3] {
        let work = file(13, bytes);
        let mut locked = Vec::new();
        let key = lock(&work[..], &mut locked).unwrap();
        assert_eq!(locked.len() as u64, locked_size(bytes as u64));
        let open = |key: &FileKey| {
            let pieces = locked.chunks(PIECE).enumerate();
            let opened: Result<Vec<_>, _> = pieces.map(|(i, p)| key.open(i as u32, p)).collect();
            opened.map(|p| p.concat())
        };
        assert_eq!(open(&key).unwrap(), work);
        assert!(open(&FileKey([1; 32])).is_err());
        // pieces in another place, another key each time
        assert!(key.open(1, &locked[..PIECE.min(locked.len())]).is_err());
        assert_ne!(lock(&work[..], &mut Vec::new()).unwrap(), key);
    }
}

#[tokio::test]
async fn devices_pass_on_only_when_switched_on_with_wifi_and_power() {
    let net = MemoryNet::new();
    let there = store();
    let f = file(14, 40 * PIECE);
    let list = put(&*there, &f);
    let id = list.id();
    let (h, _) = host(&net, 1, &there, Limits::default());
    let friend = net.transport([2; 32]);
    let theirs = store();
    put(&*theirs, &f);
    // something the host does not know is not named by it
    let secret = put(&*theirs, &file(15, 20));
    let switch = Arc::new(Switch::default());
    let on = pass_on(friend.clone(), theirs, switch.clone(), vec![h.hop()], None);
    tokio::spawn(on);

    let me = net.transport([3; 32]);
    let ask = Asking::from(&me, &h.hop()).await.unwrap();
    for (want, wifi, power) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        switch.want(want);
        switch.set_state(wifi, power);
        let from = Asking::from(&me, &friend.hop()).await;
        let got = match &from {
            Ok(from) => from.list(&id).await,
            Err(e) => Err(e.clone()),
        };
        assert!(got.is_err(), "{want} {wifi} {power}");
    }
    assert!(ask.sharers(&id).await.unwrap().is_empty());
    switch.set_state(true, true);
    let named = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let named = ask.sharers(&id).await.unwrap();
            if !named.is_empty() {
                return named;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    let devices = named.await.unwrap();
    assert_eq!(devices, [friend.hop()]);
    assert!(ask.sharers(&secret.id()).await.unwrap().is_empty());

    let mut wish = Wish::whole(id, list.bytes(), vec![h.hop()]);
    wish.devices = devices.clone();
    let here = store();
    let came = fetch(&me, &wish, &here).await.unwrap();
    assert_eq!(whole(&*here, &id), f);
    assert_eq!(came.from_hosts + came.from_devices, 40);
    // also without any host
    wish.hosts.clear();
    let came = fetch(&me, &wish, &store()).await.unwrap();
    assert_eq!(came.from_devices, 40);
    // switched off: at once, and soon no host names it any more
    switch.want(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(ask.sharers(&id).await.unwrap().is_empty());
    assert!(
        Asking::from(&me, &devices[0]).await.is_err() || {
            let from = Asking::from(&me, &devices[0]).await.unwrap();
            from.list(&id).await.is_err()
        }
    );
}

async fn device(relay: Option<&iroh::RelayMap>, secret: u8, direct: bool) -> IrohTransport {
    let config = IrohConfig {
        secret: [secret; 32],
        direct,
        publish_direct: relay.is_none(),
        bind: Vec::from_iter(direct.then(|| "127.0.0.1:0".parse().unwrap())),
        insecure_relay_tls: true,
        ..IrohConfig::default()
    };
    let mode = relay.map_or(RelayMode::Disabled, |m| RelayMode::Custom(m.clone()));
    let t = IrohTransport::bind_with(config, mode).await.unwrap();
    if relay.is_some() {
        assert!(t.online(Duration::from_secs(10)).await);
    }
    t
}

/// Real connections: from a host through the relay only (a browser), and
/// from a device that is never asked through the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn over_iroh_and_never_from_a_device_through_a_relay() {
    let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
    let there = store();
    let f = file(16, 30 * PIECE);
    let list = put(&*there, &f);
    let id = list.id();
    let h = device(Some(&map), 31, true).await;
    let rules = Arc::new(Rules::default());
    tokio::spawn(serve(h.clone(), there, rules, Limits::default()));

    // relay only on both sides: the host gives, a device does not
    let browser = device(Some(&map), 32, false).await;
    let kept = store();
    let wish = Wish::whole(id, list.bytes(), vec![h.hop()]);
    let came = fetch(&browser, &wish, &kept).await.unwrap();
    assert_eq!(came.from_hosts, 30);
    let switch = Arc::new(Switch::default());
    switch.want(true);
    switch.set_state(true, true);
    let on = |t: &IrohTransport, s| pass_on(t.clone(), s, switch.clone(), vec![h.hop()], None);
    tokio::spawn(on(&browser, kept.clone()));

    let me = device(Some(&map), 33, true).await;
    let mut wish = Wish::whole(id, list.bytes(), Vec::new());
    wish.hosts = vec![h.hop()];
    wish.devices = vec![browser.hop()];
    let mine = store();
    let came = fetch(&me, &wish, &mine).await.unwrap();
    assert_eq!((came.from_hosts, came.from_devices), (30, 0));

    // a device with a direct way delivers
    let friend = device(Some(&map), 34, true).await;
    tokio::spawn(on(&friend, mine));
    wish.devices = vec![friend.hop()];
    wish.hosts.clear();
    // its relay is this device's own too
    let came = fetch(&me, &wish, &store()).await.unwrap();
    assert_eq!(came.from_devices, 30);
}

#[test]
fn hostile_bytes_are_no_lists() {
    use capita_hostile::{feed, rounds};
    let good: Vec<Vec<u8>> = [1, PIECE + 1, 5 * PIECE]
        .map(|n| PieceList::of(&file(17, n)[..]).unwrap().to_bytes())
        .to_vec();
    feed("piece list", &good, rounds(60_000), |bytes| {
        if let Ok(list) = PieceList::from_bytes(bytes) {
            assert_eq!(list.to_bytes(), bytes);
            assert!((1..=MAX_PIECES).contains(&(list.count() as usize)));
        }
    });
    feed(
        "held",
        &[vec![255, 7], vec![0, 0]],
        rounds(20_000),
        |bytes| {
            if let Ok(held) = Held::from_bytes(11, bytes) {
                assert!(held.missing().count() <= 11);
            }
        },
    );
    let mut locked = Vec::new();
    let key = lock(&[1u8; 500][..], &mut locked).unwrap();
    feed("locked piece", &[locked.clone()], rounds(20_000), |bytes| {
        assert_eq!(key.open(0, bytes).is_ok(), bytes == locked);
    });
}

/// Broken questions to a running host: it answers the next reader as if
/// nothing had been.
#[tokio::test]
async fn hostile_questions_do_not_stop_a_host() {
    use capita_chat_net::transport::{finish, read_frame, write_frame, Connection as _, Public};
    let net = MemoryNet::new();
    let there = store();
    let list = put(&*there, &file(18, 3 * PIECE));
    let id = list.id();
    let limits = Limits {
        readers: 8,
        ..Limits::default()
    };
    let (h, rules) = host(&net, 1, &there, limits);
    rules.wants.lock().unwrap().insert(id, list.bytes());
    let me = net.transport([2; 32]);
    let ask = |kind: u8, tail: &[u8]| [&[kind], &id[..], tail].concat();
    let good = [
        ask(1, &[]),
        ask(2, &[]),
        ask(3, &[0, 0, 0, 0, 2, 0, 0, 0]),
        ask(4, &[]),
        ask(5, &[1, 0, 0, 0]),
        vec![6],
        ask(7, &[]),
    ];
    let bodies = [
        list.to_bytes(),
        [&[0u8][..], &id].concat(),
        [&[1u8, 9, 0][..], b"https://x", &id].concat(),
        vec![0; 40],
    ];
    let mut dice = capita_hostile::Dice::new(19);
    for round in 0..capita_hostile::rounds(1_500) as usize {
        let conn = me.dial_public(&h.hop(), Public::Files).await.unwrap();
        let Ok((mut w, mut r)) = conn.open().await else {
            continue;
        };
        let other = &good[dice.below(good.len())];
        let bad = match round % 3 {
            0 => good[dice.below(good.len())].clone(),
            _ => capita_hostile::spoil(&mut dice, &good[round % good.len()], other),
        };
        let body = &bodies[dice.below(bodies.len())];
        let _ = write_frame(&mut w, &bad).await;
        let _ = write_frame(&mut w, &capita_hostile::spoil(&mut dice, body, &bad)).await;
        finish(&mut w).await;
        drop(w);
        let _ =
            tokio::time::timeout(Duration::from_millis(20), read_frame(&mut r, PIECE + 1)).await;
        conn.close();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let wish = Wish::whole(id, list.bytes(), vec![h.hop()]);
    fetch(&me, &wish, &store()).await.unwrap();
}
