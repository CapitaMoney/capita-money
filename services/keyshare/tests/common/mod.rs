// Capita Money – capita-keyshare-service tests: parties, a board in memory,
// a clock that runs as fast as the parties wait.
// SPDX-License-Identifier: AGPL-3.0-only

#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use capita_keyshare::{
    answer, Answer, Ask, Gate, Holder, HolderSecret, Holders, KeyRecord, KeyShare,
};
use capita_keyshare_service::board::{Board, Opening, Plan, Post, View};
use capita_keyshare_service::ceremony::{run, Clock, Done, Link, LinkError, Part};
use rand_core::OsRng;

pub const START: u64 = 1_800_000_000;

pub struct Fake(pub AtomicU64);

impl Clock for Fake {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
    fn wait(&self) {
        std::thread::sleep(std::time::Duration::from_millis(1));
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct Mem {
    pub board: Arc<Mutex<Board>>,
    pub clock: Arc<Fake>,
}

impl Link for Mem {
    fn open(&self, opening: &Opening) -> Result<(), LinkError> {
        self.board
            .lock()
            .unwrap()
            .open(opening, self.clock.now())
            .map(|_| ())
            .map_err(|r| LinkError::Refused(r.to_string()))
    }
    fn post(&self, id: &[u8; 32], post: &Post) -> Result<(), LinkError> {
        self.board
            .lock()
            .unwrap()
            .post(id, post.clone(), self.clock.now())
            .map_err(|r| LinkError::Refused(r.to_string()))
    }
    fn view(&self, id: &[u8; 32]) -> Result<Option<View>, LinkError> {
        Ok(self.board.lock().unwrap().view(id, self.clock.now()))
    }
}

pub fn seed(tag: u8, index: u16) -> [u8; 32] {
    let mut s = [tag; 32];
    s[0] = u8::try_from(index & 0xff).unwrap();
    s
}

pub fn secret(tag: u8, index: u16) -> HolderSecret {
    HolderSecret::from_seed(&seed(tag, index))
}

pub fn holders(tag: u8, n: u16) -> Vec<Holder> {
    (1..=n)
        .map(|i| secret(tag, i).public(i, &format!("http://holder-{i}")))
        .collect()
}

pub fn plan(session: capita_keyshare::Session, span: u64) -> Plan {
    Plan {
        session,
        board: "http://holder-1".into(),
        deal_by: START + span,
        complain_by: START + 2 * span,
        confirm_by: START + 3 * span,
    }
}

/// Runs the parties (seed, old share, whether it opens the board) at once.
pub fn ceremony(
    plan: &Plan,
    parties: Vec<(HolderSecret, Option<KeyShare>, bool)>,
) -> Vec<Result<Done, String>> {
    let host = plan.session.holders[0].clone();
    let link = Mem {
        board: Arc::new(Mutex::new(Board::new(host))),
        clock: Arc::new(Fake(AtomicU64::new(START))),
    };
    std::thread::scope(|scope| {
        let runs: Vec<_> = parties
            .iter()
            .map(|(me, old, open_board)| {
                let link = link.clone();
                scope.spawn(move || {
                    let log = |_: &str| {};
                    let part = Part {
                        plan,
                        me,
                        old: old.as_ref(),
                        open_board: *open_board,
                        log: &log,
                    };
                    run(&part, &link, link.clock.as_ref())
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    })
}

/// The holders in memory, each behind its gate.
pub struct MemHolders {
    pub shares: BTreeMap<u16, KeyShare>,
    pub record: KeyRecord,
    pub gates: Mutex<BTreeMap<u16, Gate>>,
}

impl MemHolders {
    pub fn new(shares: BTreeMap<u16, KeyShare>, record: KeyRecord, client: [u8; 32]) -> Self {
        let gates = shares
            .keys()
            .map(|&i| {
                let mut clients = BTreeMap::new();
                clients.insert(client, "test".to_owned());
                (i, Gate::new(clients, 100, 300))
            })
            .collect();
        Self {
            shares,
            record,
            gates: Mutex::new(gates),
        }
    }
}

impl Holders for MemHolders {
    fn ask_all(&self, holders: &[&Holder], ask: &Ask) -> Vec<Result<Answer, String>> {
        holders
            .iter()
            .map(|h| {
                let share = self.shares.get(&h.index).ok_or("absent")?;
                self.gates
                    .lock()
                    .unwrap()
                    .get_mut(&h.index)
                    .ok_or("no gate")?
                    .admit(ask, &self.record.key_id(), ask.time)
                    .map_err(|e| e.code().to_owned())?;
                answer(share, &self.record, ask, &mut OsRng).map_err(|e| e.code().to_owned())
            })
            .collect()
    }
}
