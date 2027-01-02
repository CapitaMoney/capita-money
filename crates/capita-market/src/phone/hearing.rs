// SPDX-License-Identifier: AGPL-3.0-only
//! The words of both sides of a quarrel, on the phones of those who wrote
//! them and of those who decide (ADR 0196, [`crate::hearing`]).

use std::collections::BTreeSet;

use capita_chat::seal::seed;
use capita_chat_net::content::hex;
use capita_chat_net::Transport;
use codec::{Decode, DecodeAll as _, Encode};

use super::{lock_it, Phone, DAY, REMEMBER_DAYS};
use crate::catalog::Keep;
use crate::hearing::{hash, Desk, DeskKeys, Hearing, Passed, Subject, Words};
use crate::net::{Asking, MarketError};
use crate::offer::Offer;
use crate::{Account, Fault, Hash};

/// Words are handed to a host again after so many seconds: it may have lost
/// them, or dropped them when somebody did not decide for a while.
const AGAIN: u64 = 6 * 3600;

/// Words this phone keeps.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
struct Held {
    /// The case they are for.
    subject: Subject,
    /// Since when.
    at: u64,
    /// Whether the ledger has shown them there.
    seen: bool,
    /// Since when it does not show them any more.
    gone: Option<u64>,
    words: Vec<u8>,
}

/// An open case as this phone sees it.
#[derive(Clone, Debug)]
pub struct Heard {
    /// The case.
    pub hearing: Hearing,
    /// This person, by the first key of their account.
    pub me: Account,
    /// The words that are here, by their hash.
    pub words: Vec<(Hash, Words)>,
    /// Who decides and has named no desk yet: nothing can be sealed to them.
    pub no_desk: usize,
    /// Who of them has got words of this phone at one host at least.
    pub reached: usize,
}

fn held_name(words: &Hash) -> String {
    format!("z-{}", hex(words))
}
fn seed_name(me: &Account) -> String {
    format!("h-{}", hex(me))
}

impl<T: Transport, K: Keep> Phone<T, K> {
    pub(super) fn hearing_keys(&self, me: &Account) -> Result<DeskKeys, Fault> {
        let name = seed_name(me);
        let kept = self.keep.get(&name).and_then(|b| b.try_into().ok());
        let secret: [u8; 32] = match kept {
            Some(secret) => secret,
            None => {
                let secret = seed()?;
                self.keep.put(&name, &secret).map_err(|_| Fault::NotNow)?;
                secret
            }
        };
        DeskKeys::of(&secret)
    }

    /// This phone's desk, and whether the ledger has it. If not, the app puts
    /// it there (`Deciders::set_desk`) once it has kept its store.
    ///
    /// # Errors
    /// No randomness, no ledger.
    pub async fn hearing_desk(&self, me: &Account) -> Result<(Desk, bool), Fault> {
        let desk = self.hearing_keys(me)?.public();
        let person = self.ledger.first(me).await?;
        let there = self.ledger.desk(&person).await? == Some(desk);
        Ok((desk, there))
    }

    /// Keeps what this person writes about a quarrel, open or about to be; the
    /// hash goes on the ledger once the app has kept its store.
    ///
    /// # Errors
    /// Words that are none, or too long.
    pub async fn write_words(
        &self,
        me: &Account,
        subject: &Subject,
        text: &str,
        about: Option<Offer>,
    ) -> Result<Hash, Fault> {
        let at = self.ledger.now();
        let mut words = Words {
            salt: seed()?,
            by: self.ledger.first(me).await?,
            at,
            text: text.trim().to_owned(),
            // what nobody may read straight, or is no words, stays away
            about: about.filter(Offer::reads_straight),
        };
        let bytes = match words.to_bytes() {
            // without an offer that is too large
            Err(Fault::TooMuch) => {
                words.about = None;
                words.to_bytes()?
            }
            bytes => bytes?,
        };
        let name = hash(&bytes, self.catalog.audience());
        self.hold(&name, *subject, false, bytes)?;
        Ok(name)
    }

    fn hold(&self, name: &Hash, subject: Subject, seen: bool, words: Vec<u8>) -> Result<(), Fault> {
        let held = Held {
            subject,
            at: self.ledger.now(),
            seen,
            gone: None,
            words,
        };
        self.put_held(&held_name(name), &held)
    }
    fn put_held(&self, name: &str, held: &Held) -> Result<(), Fault> {
        let kept = self.keep.put(name, &held.encode());
        kept.map_err(|_| Fault::NotNow)
    }

    fn held(&self, name: &Hash) -> Option<Held> {
        Held::decode_all(&mut self.keep.get(&held_name(name))?.as_slice()).ok()
    }

    /// Every words kept here, with their names in the store.
    fn all_held(&self) -> Vec<(String, Option<Held>)> {
        let names = self.keep.names().into_iter();
        names
            .filter(|name| name.starts_with("z-"))
            .map(|name| {
                let bytes = self.keep.get(&name).unwrap_or_default();
                (name, Held::decode_all(&mut bytes.as_slice()).ok())
            })
            .collect()
    }

    /// The cases this phone has words about, to look after them
    /// ([`Phone::hearing`]). Words that never came to a case are forgotten
    /// after a while, those of one that is over after a day.
    pub fn hearings(&self) -> Vec<Subject> {
        let now = self.ledger.now();
        let over = |since: u64, days: u64| now.saturating_sub(since) > days.saturating_mul(DAY);
        let mut out = Vec::new();
        for (name, held) in self.all_held() {
            match held {
                Some(h)
                    if !h.gone.is_some_and(|since| over(since, 1))
                        && (h.seen || !over(h.at, REMEMBER_DAYS)) =>
                {
                    out.push(h.subject);
                }
                _ => self.keep.remove(&name),
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Notes which words about this case the ledger shows no more. They are
    /// forgotten a day later: one answer alone may come from a node that lags
    /// behind, and nobody can write their words a second time.
    fn fade(&self, subject: &Subject, said: &[(Account, Hash)]) -> Result<(), Fault> {
        let there: Vec<String> = said.iter().map(|(_, name)| held_name(name)).collect();
        for (name, held) in self.all_held() {
            let Some(held) = held.filter(|h| h.subject == *subject) else {
                continue;
            };
            let shown = there.contains(&name);
            let mut now = held.clone();
            now.seen |= shown;
            now.gone = match held.gone {
                _ if shown || !now.seen => None,
                None => Some(self.ledger.now()),
                since => since,
            };
            if now != held {
                self.put_held(&name, &now)?;
            }
        }
        self.hearings();
        Ok(())
    }

    /// Looks at a case: fetches the words this person may read, and hands on
    /// those that are here to everybody who decides. May be repeated; to be
    /// repeated now and then while the case is open, since a seat may be
    /// filled anew. `None`: there is no such case (any more).
    ///
    /// # Errors
    /// No ledger. A host that is not there is none.
    pub async fn hearing(&self, me: &Account, subject: &Subject) -> Result<Option<Heard>, Fault> {
        let person = self.ledger.first(me).await?;
        let Some(hearing) = self.ledger.hearing(subject).await? else {
            self.fade(subject, &[])?;
            return Ok(None);
        };
        self.fade(subject, &hearing.said)?;
        let keys = self.hearing_keys(me)?;
        let reads = hearing.readers.contains(&person);
        let audience = self.catalog.audience();
        // Hosts that stopped answering: each costs its time once, not once
        // per letter.
        let mut silent = BTreeSet::new();
        let mut hosts = Vec::new();
        for host in &self.hosts {
            if let Ok(to) = Asking::from(&self.transport, host).await {
                hosts.push((host.key, to));
            }
        }
        if reads {
            for (host, from) in &hosts {
                if hearing.said.iter().all(|(_, w)| self.held(w).is_some()) {
                    break;
                }
                let Ok(all) = from.passed(subject, &person).await else {
                    silent.insert(*host);
                    continue;
                };
                for passed in all {
                    if self.held(&passed.words).is_some() {
                        continue;
                    }
                    if let Ok((_, bytes)) = passed.open(&keys, &hearing, audience) {
                        self.hold(&passed.words, *subject, true, bytes)?;
                    }
                }
            }
        }
        // What is here and stands on the ledger.
        let mut here = Vec::new();
        for (by, name) in &hearing.said {
            let Some(held) = self.held(name) else {
                continue;
            };
            let Ok(words) = Words::from_bytes(&held.words) else {
                continue;
            };
            if words.by != *by || (*by != person && !reads) {
                continue;
            }
            here.push((*name, words, held.words));
        }
        let now = self.ledger.now();
        lock_it(&self.handed).retain(|(_, of, _, to, _), at| {
            now.saturating_sub(*at) < AGAIN && (of != subject || hearing.readers.contains(to))
        });
        let (mut no_desk, mut reached) = (0_usize, 0_usize);
        for to in hearing.readers.iter().filter(|to| **to != person) {
            let Some(desk) = self.ledger.desk(to).await? else {
                no_desk = no_desk.saturating_add(1);
                continue;
            };
            let mut got = false;
            for (name, _, bytes) in &here {
                let mark = |host: &[u8; 32]| (*host, *subject, *name, *to, desk.box_key);
                let missing = |(host, _): &&([u8; 32], Asking<T::Conn>)| {
                    !lock_it(&self.handed).contains_key(&mark(host))
                };
                let wanted: Vec<_> = hosts.iter().filter(missing).collect();
                got |= wanted.len() < hosts.len();
                if wanted.is_empty() {
                    continue;
                }
                let sealed = Passed::write(
                    bytes,
                    *subject,
                    (person, &keys),
                    (*to, desk.box_key),
                    audience,
                );
                // A desk that is none keeps the others from nothing.
                let Ok(sealed) = sealed.and_then(|p| p.to_bytes()) else {
                    continue;
                };
                for (host, at) in wanted {
                    if silent.contains(host) {
                        continue;
                    }
                    match at.put_passed(&sealed).await {
                        Ok(()) => {
                            lock_it(&self.handed).insert(mark(host), now);
                            got = true;
                        }
                        Err(MarketError::Refused { .. }) => {}
                        Err(_) => {
                            silent.insert(*host);
                        }
                    }
                }
            }
            reached = reached.saturating_add(usize::from(got));
        }
        for (_, host) in &hosts {
            host.close();
        }
        // What somebody reads who no longer decides, they need no more.
        if !reads {
            let mine = |name: &Hash| here.iter().any(|(n, _, _)| n == name);
            for (_, name) in hearing.said.iter().filter(|(_, n)| !mine(n)) {
                self.keep.remove(&held_name(name));
            }
        }
        Ok(Some(Heard {
            hearing,
            me: person,
            words: here.into_iter().map(|(n, w, _)| (n, w)).collect(),
            no_desk,
            reached,
        }))
    }

    /// The offer of a purchase, bought here or sold by this person, as far as
    /// this phone has it: what goes with the words about it.
    pub async fn offer_of_order(&self, me: &Account, order: &[u8; 32]) -> Option<Offer> {
        if let Ok(bought) = self.one_bought(order) {
            return Some(bought.offer);
        }
        self.ordered(me, order).await.ok()?.offer
    }
}
