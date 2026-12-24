// SPDX-License-Identifier: AGPL-3.0-only
//! Passing files on: a device that has a file gives it to others, so that a
//! song many people want does not come from the hosts each time.
//!
//! Off until somebody switches it on, and then only on Wi-Fi and power. It
//! gives what lies in the store of files for passing on, and nothing else;
//! hosts are told which files these are, and no internet address. So the
//! list says something about its owner: `transport` has to be one with a
//! network key made for this alone ([`crate::iroh_net::IrohConfig::secret`]),
//! and only locked works and samples belong into the store, never an opened
//! work.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use capita_chat::reach::Hop;
use n0_future::time::{sleep, Instant};

use super::fetch::Asking;
use super::serve::{aside, serve, Gate, Limits, MAX_SHARED};
use super::store::FileStore;
use super::FileId;
use crate::transport::Transport;
use crate::NetError;

/// How often the hosts are told; they forget after ten minutes.
const TELL_AGAIN: Duration = Duration::from_secs(240);
/// How often it is looked whether passing on is on now.
const LOOK: Duration = Duration::from_secs(1);
/// Readers one device serves at once.
const READERS: usize = 4;

/// The switch, and what the device says about itself.
#[derive(Debug, Default)]
pub struct Switch {
    wanted: AtomicBool,
    wifi: AtomicBool,
    power: AtomicBool,
}

impl Switch {
    /// Somebody wants to pass files on, or not any more.
    pub fn want(&self, on: bool) {
        self.wanted.store(on, Ordering::SeqCst);
    }

    /// How the device is connected just now. What it cannot tell is a no.
    pub fn set_state(&self, wifi: bool, power: bool) {
        self.wifi.store(wifi, Ordering::SeqCst);
        self.power.store(power, Ordering::SeqCst);
    }

    /// Whether it passes files on at this moment.
    #[must_use]
    pub fn is_on(&self) -> bool {
        [&self.wanted, &self.wifi, &self.power]
            .iter()
            .all(|b| b.load(Ordering::SeqCst))
    }
}

/// Everything in the store, while the switch is on.
struct WhileOn(Arc<Switch>);

impl Gate for WhileOn {
    fn is_open(&self) -> bool {
        self.0.is_on()
    }
    fn gives(&self, _: &FileId) -> bool {
        self.0.is_on()
    }
}

/// Passes on what is in `store` whenever `switch` says so, and tells the
/// hosts, until the network is shut down or this is dropped.
pub async fn pass_on<T: Transport, S: FileStore>(
    transport: T,
    store: Arc<S>,
    switch: Arc<Switch>,
    hosts: Vec<Hop>,
    speed: Option<u64>,
) {
    let limits = Limits {
        readers: READERS,
        of_one: 1,
        speed,
        direct_only: true,
        names_sharers: false,
    };
    let gate = Arc::new(WhileOn(switch.clone()));
    let giving = serve(transport.clone(), store.clone(), gate, limits);
    let telling = async {
        let mut told: Option<Instant> = None;
        loop {
            let on = switch.is_on();
            let due = match told {
                Some(at) => !on || at.elapsed() > TELL_AGAIN,
                None => on,
            };
            if due {
                told = on.then(Instant::now);
                for host in &hosts {
                    // Off: the hosts forget this device at once.
                    let store = switch.is_on().then_some(&store);
                    if let Err(e) = tell(&transport, host, store).await {
                        tracing::debug!("a host was not told what is passed on: {e}");
                    }
                }
            }
            sleep(LOOK).await;
        }
    };
    tokio::select! {
        () = giving => {}
        () = telling => {}
    }
}

async fn tell<T: Transport, S: FileStore>(
    transport: &T,
    host: &Hop,
    store: Option<&Arc<S>>,
) -> Result<(), NetError> {
    let mut ids = Vec::new();
    if let Some(store) = store.cloned() {
        ids = aside(move || store.ids()).await?;
    }
    ids.truncate(MAX_SHARED);
    let from = Asking::from(transport, host).await?;
    let told = from.tell_shared(&transport.hop().relays, &ids).await;
    from.close();
    told
}
