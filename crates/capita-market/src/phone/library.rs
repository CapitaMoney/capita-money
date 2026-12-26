// SPDX-License-Identifier: AGPL-3.0-only
//! The buyer's side of locked works (ADR 0183): the keys a seller sent are
//! kept, the locked file is fetched from the hosts and opened. What comes out
//! is the very work the registry names; whether it may be shown is asked
//! afterwards (`capita-safe`, ADR 0161).
//!
//! Two things a seller could write wrongly on purpose: how large the file is
//! (looked at before anything is fetched), and a second key after a good one
//! (every key is tried, and one that has opened its work stays).

use std::sync::{Arc, PoisonError};

use capita_chat_net::content::hex;
use capita_chat_net::files::fetch::{fetch, Wish};
use capita_chat_net::files::store::{good_piece, FileStore as _, MemoryFiles};
use capita_chat_net::files::FileId;
use capita_chat_net::Transport;

use super::{Bought, Phone};
use crate::catalog::Keep;
use crate::net::MarketError;
use crate::order::{keys_of, About, WorkKey};
use crate::Fault;

/// Answers with keys that are kept for one purchase: a seller sends one, and
/// perhaps a better one after a complaint. More than hosts hold of one
/// purchase, so that none of theirs pushes another one out.
pub(super) const ANSWERS: usize = 32;
/// Files on their way at the same time.
const COMING: usize = 3;
/// Between two answers in the store; keys are written without it.
pub(super) const BETWEEN: &str = "\n\n";

/// The answers with keys of a purchase, the newest first.
pub(super) fn answers_name(order: &[u8; 32]) -> String {
    format!("g-{}", hex(order))
}
fn opened_of(order: &[u8; 32]) -> String {
    format!("u-{}", hex(order))
}
/// The key that has opened a work of a purchase.
pub(super) fn opened_name(order: &[u8; 32], item: &[u8; 32]) -> String {
    format!("{}{}", opened_of(order), hex(item))
}

/// The file that is on its way, whole or in part: a break costs only the
/// pieces that are missing.
#[derive(Clone)]
pub(super) struct Coming {
    file: FileId,
    here: Arc<MemoryFiles>,
}

impl<T: Transport, K: Keep> Phone<T, K> {
    pub(super) fn kept_answers(&self, order: &[u8; 32]) -> Vec<String> {
        let kept = self.keep.get(&answers_name(order)).unwrap_or_default();
        let text = String::from_utf8(kept).unwrap_or_default();
        let some = text.split(BETWEEN).filter(|t| !t.is_empty());
        some.map(str::to_owned).collect()
    }

    /// The keys to try for a work, the one that has opened it before first.
    fn keys_to(&self, b: &Bought, item: &[u8; 32]) -> Vec<WorkKey> {
        let order = &b.payment.order;
        let opened = self.keep.get(&opened_name(order, item));
        let opened = opened.and_then(|k| WorkKey::read(core::str::from_utf8(&k).ok()?).ok());
        let mut out: Vec<WorkKey> = opened.into_iter().collect();
        for text in self.kept_answers(order) {
            let keys = keys_of(&b.offer, &text).unwrap_or_default();
            out.extend(keys.into_iter().filter(|(i, _)| i == item).map(|(_, k)| k));
        }
        // One work: the very file of the offer. One of a package: its own
        // offer may have changed since, so only the rules bind it.
        if let Some(file) = b.offer.work {
            out.retain(|k| k.file == file);
        }
        out.retain(|k| k.file.bytes <= self.catalog.rules().file_bytes);
        out.dedup_by(|a, b| a.text() == b.text());
        out
    }

    /// Takes the keys the seller sent for a purchase and keeps them: hosts
    /// drop the letters of a sale some time after its end. Answers the works
    /// this phone has a key for; none: the seller's phone has not answered.
    ///
    /// # Errors
    /// Not ordered on this phone; the keys could not be kept.
    pub async fn take_keys(&self, order: &[u8; 32]) -> Result<Vec<[u8; 32]>, Fault> {
        let bought = self.one_bought(order)?;
        if bought.offer.is_ticket() {
            return Ok(Vec::new());
        }
        let came = self.answers(order).await?;
        // Forgotten, or bought anew, while the hosts were asked.
        if self.one_bought(order)?.offer != bought.offer {
            return Err(Fault::Gone);
        }
        let was = self.kept_answers(order);
        let mut all = was.clone();
        for reply in came {
            let good = reply.about == About::Key && keys_of(&bought.offer, &reply.text).is_ok();
            if good && !all.contains(&reply.text) {
                all.insert(0, reply.text);
            }
        }
        all.truncate(ANSWERS);
        if all != was {
            self.keep
                .put(&answers_name(order), all.join(BETWEEN).as_bytes())
                .map_err(|_| Fault::NotNow)?;
        }
        Ok(self.keyed(&bought))
    }

    /// The works of a purchase this phone has a key for, without asking
    /// anybody.
    fn keyed(&self, bought: &Bought) -> Vec<[u8; 32]> {
        let works = bought.offer.works().into_iter();
        works
            .filter(|w| !self.keys_to(bought, w).is_empty())
            .collect()
    }

    /// As [`Phone::take_keys`], from what is kept alone.
    ///
    /// # Errors
    /// Not ordered on this phone.
    pub fn has_keys_of(&self, order: &[u8; 32]) -> Result<Vec<[u8; 32]>, Fault> {
        Ok(self.keyed(&self.one_bought(order)?))
    }

    /// How large the locked file of a bought work is, as its key says; the
    /// seller wrote it, [`Phone::open_bought`] holds it to the rules.
    ///
    /// # Errors
    /// Not ordered on this phone.
    pub fn size_of(&self, order: &[u8; 32], item: &[u8; 32]) -> Result<Option<u32>, Fault> {
        let keys = self.keys_to(&self.one_bought(order)?, item);
        Ok(keys.first().map(|k| k.file.bytes))
    }

    /// A bought work, fetched from the hosts and opened with the seller's
    /// key. After a break the same call goes on where it stopped, as long as
    /// the app runs. The bytes are a stranger's: whoever shows them asks
    /// `capita-safe` first.
    ///
    /// # Errors
    /// [`Fault::Ticket`]: „waiting" (no key yet), „refunded"; not ordered
    /// here, not on the ledger; no host has the file; the key does not open
    /// it, or it is another work ([`Fault::Malformed`]).
    pub async fn open_bought(
        &self,
        order: &[u8; 32],
        item: &[u8; 32],
    ) -> Result<Vec<u8>, MarketError> {
        let bought = self.one_bought(order)?;
        let name = opened_name(order, item);
        // The seller sends a key for what is paid alone: who has one and opens
        // the work months later, when the ledger has forgotten the sale, has
        // bought it all the same.
        let had = self.keep.has(&name) || !self.keys_to(&bought, item).is_empty();
        self.holds(&bought, had).await?;
        let mut last: MarketError = Fault::Ticket("waiting").into();
        let mut net = None;
        let mut tried: Vec<String> = Vec::new();
        // The second time with what the seller has sent since.
        for again in [false, true] {
            if again {
                if let Err(e) = self.take_keys(order).await {
                    net.get_or_insert(e.into());
                    break;
                }
            }
            for key in self.keys_to(&bought, item) {
                let text = key.text();
                if tried.contains(&text) {
                    continue;
                }
                match self.open_with(item, &key).await {
                    Ok(work) => {
                        if self.one_bought(order)?.offer != bought.offer {
                            return Err(Fault::Gone.into());
                        }
                        // Without room for the key the work is there all the
                        // same; the answer it came in is kept already.
                        let _ = self.keep.put(&name, text.as_bytes());
                        self.let_go(&key.file.id);
                        return Ok(work);
                    }
                    // The next key may name a file that hosts do have.
                    Err(e @ MarketError::Net(_)) => {
                        net.get_or_insert(e);
                    }
                    Err(e) => last = e,
                }
                tried.push(text);
            }
        }
        if let Some(e) = net {
            // What is here stays for the next try.
            return Err(e);
        }
        for key in self.keys_to(&bought, item) {
            self.let_go(&key.file.id);
        }
        Err(last)
    }

    async fn open_with(&self, item: &[u8; 32], key: &WorkKey) -> Result<Vec<u8>, MarketError> {
        let (id, bytes) = (key.file.id, u64::from(key.file.bytes));
        let here = self.room_for(&id, bytes);
        let all = Wish::whole(id, bytes, self.hosts.clone());
        // The first piece tells a wrong key, before the rest is fetched.
        let first = Wish {
            pieces: 0..1,
            ..all.clone()
        };
        if let Err(e) = fetch(&self.transport, &first, &here).await {
            if here.list(&id).is_none() {
                self.let_go(&id);
            }
            return Err(e.into());
        }
        let piece = here.list(&id).and_then(|l| good_piece(&*here, &id, &l, 0));
        let piece = piece.ok_or(Fault::Malformed("a piece is missing"))?;
        key.key
            .open(0, &piece)
            .map_err(|_| Fault::Malformed("work key"))?;
        fetch(&self.transport, &all, &here).await?;
        // All at once: a buffer that grows needs up to three times the work,
        // and what a browser's module took it never gives back (ADR 0190).
        let mut out = Vec::with_capacity(usize::try_from(bytes).unwrap_or(0));
        key.open_work(item, &*here, &mut out)?;
        Ok(out)
    }

    fn room_for(&self, file: &FileId, bytes: u64) -> Arc<MemoryFiles> {
        let mut coming = self.coming.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = coming.iter().find(|c| c.file == *file) {
            return c.here.clone();
        }
        let here = Arc::new(MemoryFiles::new(bytes));
        if coming.len() >= COMING {
            coming.remove(0);
        }
        coming.push(Coming {
            file: *file,
            here: here.clone(),
        });
        here
    }

    fn let_go(&self, file: &FileId) {
        let mut coming = self.coming.lock().unwrap_or_else(PoisonError::into_inner);
        coming.retain(|c| c.file != *file);
    }

    /// How much of a bought work that is being fetched is here: pieces, and
    /// of how many.
    #[must_use]
    pub fn on_its_way(&self, order: &[u8; 32], item: &[u8; 32]) -> Option<(u32, u32)> {
        let keys = self.keys_to(&self.one_bought(order).ok()?, item);
        let coming = self.coming.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = |c: &&Coming| keys.iter().any(|k| k.file.id == c.file);
        let c = coming.iter().find(mine)?;
        let all = c.here.list(&c.file)?.count();
        let missing = c.here.held(&c.file).map_or(0, |h| h.missing().count());
        let missing = u32::try_from(missing).unwrap_or(all);
        Some((all.saturating_sub(missing), all))
    }

    /// The keys of a purchase that is forgotten.
    pub(super) fn drop_keys(&self, order: &[u8; 32]) {
        self.keep.remove(&answers_name(order));
        let mine = opened_of(order);
        for name in self.keep.names() {
            if name.starts_with(&mine) {
                self.keep.remove(&name);
            }
        }
    }
}
