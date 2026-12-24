// SPDX-License-Identifier: AGPL-3.0-only
//! Measures a host of large files on one computer (ADR 0130): speed, memory,
//! many readers at once. Host and readers are two programs, so that each
//! one's memory and processor time can be told apart.
//!
//! ```text
//! files_load host <folder> <MB of the file> [MB/s]      prints: key port file bytes
//! files_load read <key> <port> <file> <bytes> <readers> [seconds each reader keeps to]
//! files_load sha                                         hashing alone
//! ```
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use capita_chat::reach::Hop;
use capita_chat_net::content::hex;
use capita_chat_net::files::fetch::{fetch, Asking, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::serve::{serve, Gate, Limits};
use capita_chat_net::files::store::{FileStore, StoreError};
use capita_chat_net::files::{FileId, Held, PieceList, PIECE};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::Transport as _;

struct Everything;
impl Gate for Everything {
    fn gives(&self, _: &FileId) -> bool {
        true
    }
}

/// Counts pieces and throws them away: readers must not measure their disk.
struct Nothing {
    list: PieceList,
    held: std::sync::Mutex<Held>,
}
impl FileStore for Nothing {
    fn ids(&self) -> Vec<FileId> {
        Vec::new()
    }
    fn list(&self, _: &FileId) -> Option<PieceList> {
        Some(self.list.clone())
    }
    fn held(&self, _: &FileId) -> Option<Held> {
        Some(self.held.lock().unwrap().clone())
    }
    fn begin(&self, _: &PieceList) -> Result<(), StoreError> {
        Ok(())
    }
    fn piece(&self, _: &FileId, _: u32) -> Option<Vec<u8>> {
        None
    }
    fn put(&self, _: &FileId, index: u32, _: &[u8]) -> Result<(), StoreError> {
        self.held.lock().unwrap().set(index, true);
        Ok(())
    }
    fn lose(&self, _: &FileId, _: u32) {}
    fn remove(&self, _: &FileId) {}
}

async fn device(port: u16) -> IrohTransport {
    let mut secret = [0u8; 32];
    std::io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").unwrap(),
        &mut secret,
    )
    .unwrap();
    IrohTransport::bind(IrohConfig {
        secret,
        direct: true,
        publish_direct: true,
        bind: vec![format!("127.0.0.1:{port}").parse().unwrap()],
        ..IrohConfig::default()
    })
    .await
    .unwrap()
}

fn unhex(text: &str) -> [u8; 32] {
    let byte = |i: usize| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    core::array::from_fn(byte)
}

/// Peak and present memory (MB) and processor seconds of this program.
fn state() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let mb = |name: &str| {
        let line = status.lines().find(|l| l.starts_with(name)).unwrap();
        let kb = line.split_whitespace().nth(1).unwrap();
        kb.parse::<u64>().unwrap() / 1024
    };
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let f: Vec<&str> = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    let ticks: u64 = f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap();
    format!(
        "memory {} MB (peak {}), processor {:.1} s",
        mb("VmRSS"),
        mb("VmHWM"),
        ticks as f64 / 100.0
    )
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let number = |i: usize| arg(i).and_then(|a| a.parse::<u64>().ok());
    match arg(1) {
        Some("host") => {
            let dir = std::path::PathBuf::from(arg(2).unwrap());
            let bytes = number(3).unwrap() * 1_000_000;
            let store = FolderFiles::open(dir.join("files"), u64::MAX).unwrap();
            let from = dir.join("file");
            let mut random =
                std::io::Read::take(std::fs::File::open("/dev/urandom").unwrap(), bytes);
            std::io::copy(&mut random, &mut std::fs::File::create(&from).unwrap()).unwrap();
            let id = store.add(&from).unwrap();
            std::fs::remove_file(from).unwrap();
            let limits = Limits {
                readers: 4096,
                speed: number(4).map(|mb| mb * 1_000_000),
                ..Limits::default()
            };
            let t = device(0).await;
            let hop = t.hop();
            let port = hop.direct[0].rsplit(':').next().unwrap();
            println!("{} {port} {} {bytes}", hex(&hop.key), hex(&id));
            tokio::spawn(serve(t, Arc::new(store), Arc::new(Everything), limits));
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                eprintln!("host: {}", state());
            }
        }
        Some("read") => {
            let mut hop = Hop::key(unhex(arg(2).unwrap()));
            hop.direct = vec![format!("127.0.0.1:{}", arg(3).unwrap())];
            let id = unhex(arg(4).unwrap());
            let bytes = number(5).unwrap();
            let readers = number(6).unwrap();
            // like a player: the pieces spread over this many seconds
            let seconds = number(7);
            let first = device(0).await;
            let from = Asking::from(&first, &hop).await.unwrap();
            let list = from.list(&id).await.unwrap().unwrap();
            from.close();
            let start = Instant::now();
            let mut all = tokio::task::JoinSet::new();
            for n in 0..readers {
                let (hop, list) = (hop.clone(), list.clone());
                all.spawn(async move {
                    let count = list.count();
                    let store = Arc::new(Nothing {
                        held: Held::none(count).into(),
                        list,
                    });
                    let t = device(0).await;
                    let mut wish = Wish::whole(id, bytes, vec![hop]);
                    let mut worst = Duration::ZERO;
                    let Some(seconds) = seconds else {
                        let done = fetch(&t, &wish, &store).await;
                        t.shutdown().await;
                        return (done.is_ok(), worst);
                    };
                    let step = Duration::from_secs(seconds) / count;
                    tokio::time::sleep(step * (n as u32) / (readers as u32)).await;
                    let begin = Instant::now();
                    for piece in 0..count {
                        let asked = Instant::now();
                        wish.pieces = piece..piece + 1;
                        if fetch(&t, &wish, &store).await.is_err() {
                            return (false, worst);
                        }
                        worst = worst.max(asked.elapsed());
                        let next = begin + step * (piece + 1);
                        tokio::time::sleep_until(next.into()).await;
                    }
                    t.shutdown().await;
                    (true, worst)
                });
            }
            let done = all.join_all().await;
            let took = start.elapsed().as_secs_f64();
            let good = done.iter().filter(|(ok, _)| *ok).count() as u64;
            let worst = done.iter().map(|(_, w)| *w).max().unwrap();
            let mb = (good * bytes) as f64 / 1e6;
            println!(
                "{good} of {readers} readers, {mb:.0} MB in {took:.1} s: {:.0} MB/s = {:.2} Gbit/s; slowest piece {worst:?}; readers' {}",
                mb / took,
                mb * 8.0 / took / 1000.0,
                state()
            );
        }
        _ => {
            let bytes = vec![7u8; PIECE];
            let list = PieceList::of(&bytes[..]).unwrap();
            let start = Instant::now();
            let ok = (0..2000).filter(|_| list.holds(0, &bytes)).count();
            let mb = (ok * PIECE) as f64 / 1e6;
            println!("hashing {:.0} MB/s", mb / start.elapsed().as_secs_f64());
        }
    }
}
