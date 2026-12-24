// SPDX-License-Identifier: AGPL-3.0-only
//! The large files of a host (ADR 0130): what it keeps, for how long, and
//! for whom. For everybody: a work is locked, a sample is a gift.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use capita_chat_net::content::hex;
use capita_chat_net::files::folder::{FolderFiles, Mark};
use capita_chat_net::files::serve::Gate;
use capita_chat_net::files::store::FileStore as _;
use capita_chat_net::files::FileId;

use crate::catalog::{FileState, FolderKeep};
use crate::net::Host;

/// How long a file stays that no offer names any more: whoever bought it on
/// the last day has this long to fetch it.
const KEEP_ENDED: Duration = Duration::from_secs(30 * 86_400);

/// What this host gives and takes.
pub struct FileGate {
    store: Arc<FolderFiles>,
    market: Option<Arc<Host<FolderKeep>>>,
    blocked: BTreeSet<FileId>,
}

impl core::fmt::Debug for FileGate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FileGate").finish_non_exhaustive()
    }
}

impl FileGate {
    /// The files in `store`, for the offers of `market`; `blocked`
    /// (`content.blocked`) never.
    #[must_use]
    pub fn new(
        store: Arc<FolderFiles>,
        market: Option<Arc<Host<FolderKeep>>>,
        blocked: BTreeSet<FileId>,
    ) -> Self {
        Self {
            store,
            market,
            blocked,
        }
    }

    fn state(&self, id: &FileId) -> FileState {
        let market = self.market.as_ref();
        market.map_or(FileState::Unnamed, |m| m.catalog().file(id))
    }

    /// Brings the folder in line with the offers: what was taken down or
    /// blocked goes at once, what nobody names any more after a while.
    pub fn tidy(&self) {
        for id in self.store.ids() {
            let own = self.store.marked(&id, Mark::Own).is_some();
            let state = self.state(&id);
            let mark = |on| {
                if let Err(e) = self.store.mark(&id, Mark::Ended, on) {
                    tracing::warn!("a file was not marked: {e}");
                }
            };
            let goes = match state {
                _ if self.blocked.contains(&id) => true,
                _ if own => false,
                FileState::TakenDown => true,
                FileState::Named(_) => {
                    mark(false);
                    false
                }
                FileState::Unnamed => {
                    mark(true);
                    let since = self.store.marked(&id, Mark::Ended);
                    since
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|t| t > KEEP_ENDED)
                }
            };
            if goes {
                tracing::info!("file {} is not kept any more", hex(&id));
                self.store.remove(&id);
                if let Some(m) = &self.market {
                    m.catalog().forget_file(&id);
                }
            }
        }
    }

    /// The files offers name that are not whole here.
    #[must_use]
    pub fn missing(&self) -> Vec<(FileId, u64)> {
        let Some(market) = &self.market else {
            return Vec::new();
        };
        let mut files = market.catalog().files();
        files.retain(|(id, _)| {
            !self.blocked.contains(id) && !self.store.held(id).is_some_and(|h| h.is_full())
        });
        files
            .into_iter()
            .map(|(id, b)| (id, u64::from(b)))
            .collect()
    }
}

impl Gate for FileGate {
    fn gives(&self, id: &FileId) -> bool {
        !self.blocked.contains(id)
            && (self.state(id) != FileState::TakenDown
                || self.store.marked(id, Mark::Own).is_some())
    }

    fn wants(&self, id: &FileId, bytes: Option<u64>) -> bool {
        match self.state(id) {
            FileState::Named(sizes) if !self.blocked.contains(id) => {
                bytes.is_none_or(|n| sizes.iter().any(|b| u64::from(*b) == n))
            }
            _ => false,
        }
    }
}
