// Capita Money – capita-phone-net
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! # capita-phone-net
//!
//! The network part inside the phone app (`docs/adr/0150-phone-network.md`).
//! The app is a web page in a web view, which has no direct ways to other
//! devices; this library has. It runs `capita-chat-net` over iroh and serves
//! it to the page over a bridge ([`capita_chat_net::bridge`]).
//!
//! - [`PhoneNet`]: takes batches of the page ([`PhoneNet::heard`]), gives
//!   batches for it ([`PhoneNet::next`]), hears from the phone how it is
//!   connected ([`PhoneNet::state`]).
//! - [`door`]: the same for Java and Swift, by numbers instead of pointers.
//!
//! It keeps nothing but the files somebody passes on: the network key comes
//! from the page's store with each start and stays in memory; who sees the
//! contents of a letter is decided above, in the page.
//!
//! **The page must be there.** Without a word of it for [`SILENCE`] – closed,
//! crashed, frozen in the background – everything goes off the network.

mod desk;
pub mod door;
mod files;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use capita_chat_net::bridge::{Outbox, MAX_BATCH};
use capita_chat_net::iroh_net::IrohConfig;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{mpsc, watch};

/// Off the network after this long without a word of the page. It says
/// something every 25 seconds, in the background at least once a minute.
pub const SILENCE: Duration = Duration::from_secs(90);
/// How long closing may take.
const CLOSING: Duration = Duration::from_secs(3);
/// Batches and changes that may wait. The page has at most a window per
/// stream on its way, far below.
const WAITING: usize = 4096;

/// What the desk deals with, one after the other.
pub(crate) enum Word {
    Batch(Vec<u8>),
    State { wifi: bool, power: bool },
    Changed,
}

/// How it runs.
#[derive(Clone, Debug)]
pub struct Setup {
    /// Where files for passing on may lie; without it none are.
    pub dir: Option<PathBuf>,
    /// The patience with a page that says nothing.
    pub silence: Duration,
    /// What every network begins with. Its key, its relays and what a phone
    /// keeps to itself are set over it.
    pub network: IrohConfig,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            dir: None,
            silence: SILENCE,
            network: IrohConfig::default(),
        }
    }
}

/// One line to the page.
pub struct PhoneNet {
    handle: Handle,
    runtime: Mutex<Option<Runtime>>,
    words: mpsc::Sender<Word>,
    outbox: tokio::sync::Mutex<Outbox>,
    closed: watch::Sender<bool>,
    done: watch::Receiver<bool>,
}

impl core::fmt::Debug for PhoneNet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("PhoneNet")
    }
}

impl PhoneNet {
    /// Starts it; nothing is on the network until the page asks.
    ///
    /// # Errors
    /// The phone gives no threads.
    pub fn start(setup: Setup) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("capita-net")
            .enable_all()
            .build()?;
        let (words, heard) = mpsc::channel(WAITING);
        let (out, frames) = mpsc::unbounded_channel();
        let (closed, closing) = watch::channel(false);
        let (finished, done) = watch::channel(false);
        let over = closed.clone();
        runtime.spawn(async move {
            let _guard = Finished(over, finished);
            desk::run(heard, out, closing, setup).await;
        });
        Ok(Self {
            handle: runtime.handle().clone(),
            runtime: Mutex::new(Some(runtime)),
            words,
            outbox: tokio::sync::Mutex::new(Outbox::new(frames, None)),
            closed,
            done,
        })
    }

    fn word(&self, word: Word) {
        // Full: nobody deals with words any more, or somebody floods it.
        if self.words.try_send(word).is_err() {
            self.closed.send_replace(true);
        }
    }

    /// A batch of the page. One that does not hold closes the line.
    pub fn heard(&self, batch: &[u8]) {
        if batch.len() > MAX_BATCH {
            self.closed.send_replace(true);
        } else {
            self.word(Word::Batch(batch.to_vec()));
        }
    }

    /// Waits for the next batch for the page; `None` once the line is
    /// closed. For one thread that is not a runtime's.
    pub fn next(&self) -> Option<Vec<u8>> {
        let mut closed = self.closed.subscribe();
        self.handle.block_on(async {
            let mut outbox = self.outbox.lock().await;
            tokio::select! {
                biased;
                batch = outbox.next() => batch,
                _ = closed.wait_for(|c| *c) => None,
            }
        })
    }

    /// How the phone is connected now.
    pub fn state(&self, wifi: bool, power: bool) {
        self.word(Word::State { wifi, power });
    }

    /// The phone has another network now.
    pub fn changed(&self) {
        self.word(Word::Changed);
    }

    /// Goes off the network; says goodbye to the others if that is quick.
    pub fn close(&self) {
        self.closed.send_replace(true);
        let runtime = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(runtime) = runtime else { return };
        let mut done = self.done.clone();
        // Not on the caller's thread, which may be the one of the screen.
        std::thread::spawn(move || {
            runtime.block_on(async {
                let _ = tokio::time::timeout(CLOSING, done.wait_for(|d| *d)).await;
            });
            runtime.shutdown_background();
        });
    }
}

impl Drop for PhoneNet {
    fn drop(&mut self) {
        self.close();
    }
}

/// Says that the desk is done, also when it fell over.
struct Finished(watch::Sender<bool>, watch::Sender<bool>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.send_replace(true);
        self.1.send_replace(true);
    }
}
