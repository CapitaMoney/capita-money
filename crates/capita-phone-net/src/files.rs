// SPDX-License-Identifier: AGPL-3.0-only
//! Files on the phone (ADR 0130): loading into the folder for passing on,
//! and passing on from it – off until the owner wants it, and only on Wi-Fi
//! and power. Each has a network key of its own, made for this run and tied
//! to nothing else: hosts and readers learn an internet address and which
//! files, no person.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use capita_chat::reach::Hop;
use capita_chat_net::bridge::Frame;
use capita_chat_net::files::fetch::{fetch, Asking, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::share::{pass_on, Switch};
use capita_chat_net::files::FileId;
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::{NetError, Transport as _};
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::JoinHandle;

use crate::desk::{fresh_secret, lock};

/// Room for files somebody passes on.
const MOST: u64 = 1_000_000_000;
/// How long to wait for a relay.
const RELAY: Duration = Duration::from_secs(8);
/// After switching off, the hosts are told; then the network is left.
const TELLING: Duration = Duration::from_secs(4);
/// Files loaded at a time.
const LOADS: usize = 2;
/// Files that may wait for that.
const QUEUE: usize = 16;

/// What the owner wants and how the phone stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Wanted {
    on: bool,
    hosts: Vec<Hop>,
    page: bool,
    wifi: bool,
    power: bool,
}

type Folder = Arc<OnceLock<Option<Arc<FolderFiles>>>>;

fn open(folder: &Folder, dir: Option<PathBuf>) -> Option<Arc<FolderFiles>> {
    let make = || Some(Arc::new(FolderFiles::open(dir?, MOST).ok()?));
    folder.get_or_init(make).clone()
}

/// A network for files: direct ways, a key of its own.
async fn network(base: &IrohConfig, hosts: &[Hop]) -> Result<IrohTransport, NetError> {
    let mut relays: Vec<String> = Vec::new();
    for url in hosts.iter().flat_map(|h| &h.relays) {
        if !relays.contains(url) && relays.len() < 4 {
            relays.push(url.clone());
        }
    }
    IrohTransport::bind(IrohConfig {
        secret: fresh_secret()?,
        relays,
        direct: true,
        no_port_mapping: true,
        ..base.clone()
    })
    .await
}

struct Passing {
    transport: IrohTransport,
    task: JoinHandle<()>,
    hosts: Vec<Hop>,
}

impl Passing {
    async fn stop(self) {
        tokio::time::sleep(TELLING).await;
        self.task.abort();
        self.transport.shutdown().await;
    }
}

pub(crate) struct Files {
    out: mpsc::UnboundedSender<Frame>,
    wanted: watch::Sender<Wanted>,
    switch: Arc<Switch>,
    task: JoinHandle<()>,
    dir: Option<PathBuf>,
    base: IrohConfig,
    folder: Folder,
    loads: Arc<Semaphore>,
    queue: Arc<Semaphore>,
    running: Arc<Mutex<Option<IrohTransport>>>,
}

impl Files {
    pub(crate) fn new(
        out: mpsc::UnboundedSender<Frame>,
        dir: Option<PathBuf>,
        base: IrohConfig,
    ) -> Self {
        let (wanted, mut changes) = watch::channel(Wanted {
            page: true,
            ..Wanted::default()
        });
        let (switch, folder, running) =
            (Arc::<Switch>::default(), Folder::default(), Arc::default());
        let (sw, fo, di, say) = (switch.clone(), folder.clone(), dir.clone(), out.clone());
        let here: Arc<Mutex<Option<IrohTransport>>> = running;
        let running = here.clone();
        let own = base.clone();
        let task = tokio::spawn(async move {
            let mut passing: Option<Passing> = None;
            loop {
                let now = changes.borrow_and_update().clone();
                let on = sw.is_on() && !now.hosts.is_empty();
                let state = |passing| {
                    let (wifi, power) = (now.wifi, now.power);
                    let _ = say.send(Frame::State {
                        wifi,
                        power,
                        passing,
                    });
                };
                if let Some(p) = passing.take_if(|p| !on || p.hosts != now.hosts) {
                    lock(&here).take();
                    state(false);
                    p.stop().await;
                }
                if on && passing.is_none() {
                    let store = open(&fo, di.clone());
                    if let (Some(store), Ok(t)) = (store, network(&own, &now.hosts).await) {
                        // Readers find this phone through its relay.
                        t.online(RELAY).await;
                        lock(&here).replace(t.clone());
                        let hosts = now.hosts.clone();
                        passing = Some(Passing {
                            transport: t.clone(),
                            task: tokio::spawn(pass_on(t, store, sw.clone(), hosts, None)),
                            hosts: now.hosts.clone(),
                        });
                    }
                }
                state(passing.is_some() && sw.is_on());
                if changes.changed().await.is_err() {
                    break;
                }
            }
        });
        Self {
            out,
            wanted,
            switch,
            task,
            dir,
            base,
            folder,
            loads: Arc::new(Semaphore::new(LOADS)),
            queue: Arc::new(Semaphore::new(QUEUE)),
            running,
        }
    }

    fn change(&self, f: impl FnOnce(&mut Wanted)) {
        self.wanted.send_if_modified(|w| {
            let before = w.clone();
            f(w);
            // At once: what is on its way stops here, not after the task.
            self.switch.want(w.on && w.page);
            self.switch.set_state(w.wifi, w.power);
            *w != before
        });
    }

    pub(crate) fn want(&self, on: bool, hosts: Vec<Hop>) {
        self.change(|w| {
            w.on = on;
            w.hosts = hosts;
        });
    }

    pub(crate) fn state(&self, wifi: bool, power: bool) {
        self.change(|w| {
            w.wifi = wifi;
            w.power = power;
        });
    }

    /// Whether the page is there: without it nothing is passed on.
    pub(crate) fn page(&self, there: bool) {
        self.change(|w| w.page = there);
    }

    pub(crate) async fn changed(&self) {
        let running = lock(&self.running).clone();
        if let Some(t) = running {
            t.network_changed().await;
        }
    }

    pub(crate) fn load(&self, id: FileId, bytes: u64, hosts: Vec<Hop>) {
        let (out, folder, dir) = (self.out.clone(), self.folder.clone(), self.dir.clone());
        let (loads, base) = (self.loads.clone(), self.base.clone());
        let Ok(place) = self.queue.clone().try_acquire_owned() else {
            let _ = out.send(Frame::Loaded { id, there: false });
            return;
        };
        let mut wanted = self.wanted.subscribe();
        tokio::spawn(async move {
            let _place = place;
            let mut left = None;
            let work = async {
                let _one = loads.acquire().await.ok()?;
                let store = open(&folder, dir)?;
                let t = network(&base, &hosts).await.ok()?;
                left = Some(t.clone());
                let mut wish = Wish::whole(id, bytes, hosts);
                for host in &wish.hosts {
                    if let Ok(from) = Asking::from(&t, host).await {
                        wish.devices
                            .extend(from.sharers(&id).await.unwrap_or_default());
                        from.close();
                    }
                }
                fetch(&t, &wish, &store).await.ok()
            };
            // Not without the page; what came stays.
            let there = tokio::select! {
                done = work => done.is_some(),
                () = async { let _ = wanted.wait_for(|w| !w.page).await; } => false,
            };
            let _ = out.send(Frame::Loaded { id, there });
            // Saying goodbye takes seconds.
            if let Some(t) = left {
                t.shutdown().await;
            }
        });
    }

    pub(crate) async fn close(&self) {
        self.page(false);
        self.task.abort();
        let running = lock(&self.running).take();
        if let Some(t) = running {
            t.shutdown().await;
        }
    }
}
