// SPDX-License-Identifier: AGPL-3.0-only
//! The chain as the chat reads it while it runs: a mailbox asks the node
//! beside it, the app its light client or its test network's node. Both
//! give raw storage values ([`Source`]); what they mean is decoded here,
//! once, with the types the runtime writes them with.
//!
//! The checks of the chat do not wait ([`ChainView`]), a network does. So
//! an account is read before it is checked ([`ChainView::refresh`]) and
//! counts for `chat.chain_fresh_secs`; then it is read again. When the
//! chain cannot be asked, what was read last counts for
//! `chat.chain_stale_secs` – a short break of the node does not stop the
//! chat, a long one does not let a banned person write on. An account never
//! read is unknown and may do nothing.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest as _};
use capita_chat::chain::{AccountInfo, ChainView, Person, Refreshing, Trusted};
use capita_core::account::{AccountState, AccountStatus};
use capita_core::types::{Date, Timestamp};
use capita_credential::types::{Issuer, IssuerStatus, PublicKey};
use capita_keys::types::{AccountBytes, DeviceKey};
use codec::Decode;

use crate::check::Clock;
use crate::node::lock;
use crate::transport::BoxFuture;

/// Most accounts remembered; the ones read longest ago go first.
const MAX_KNOWN: usize = 20_000;

/// Gives raw storage values of the chain.
pub trait Source: Send + Sync + 'static {
    /// The value at a storage address; `None` if there is none.
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>>;
}

// ------------------------------------------------------------ addresses

fn twox(data: &[u8], seed: u64) -> [u8; 8] {
    use core::hash::Hasher as _;
    let mut h = twox_hash::XxHash64::with_seed(seed);
    h.write(data);
    h.finish().to_le_bytes()
}

fn twox128(data: &[u8]) -> Vec<u8> {
    [twox(data, 0), twox(data, 1)].concat()
}

/// The address of a single value.
#[must_use]
pub fn value(pallet: &str, item: &str) -> Vec<u8> {
    [twox128(pallet.as_bytes()), twox128(item.as_bytes())].concat()
}

fn blake2_128(key: &[u8]) -> [u8; 16] {
    let mut h = Blake2b::<U16>::new();
    h.update(key);
    h.finalize().into()
}

/// The address in a map keyed with `Blake2_128Concat`.
#[must_use]
pub fn entry(pallet: &str, item: &str, key: &[u8]) -> Vec<u8> {
    [value(pallet, item).as_slice(), &blake2_128(key), key].concat()
}

/// The address in a double map keyed with `Blake2_128Concat` twice.
#[must_use]
pub fn entry2(pallet: &str, item: &str, first: &[u8], second: &[u8]) -> Vec<u8> {
    [
        entry(pallet, item, first).as_slice(),
        &blake2_128(second),
        second,
    ]
    .concat()
}

/// The address in a map keyed with `Twox64Concat`.
#[must_use]
pub fn twox64_entry(pallet: &str, item: &str, key: &[u8]) -> Vec<u8> {
    [value(pallet, item).as_slice(), &twox(key, 0), key].concat()
}

/// Reads and decodes a value.
///
/// # Errors
/// The chain cannot be asked, or the value is laid out differently.
pub async fn read<T: Decode>(source: &dyn Source, address: Vec<u8>) -> Result<Option<T>, String> {
    match source.get(address).await? {
        None => Ok(None),
        Some(bytes) => {
            let mut input = bytes.as_slice();
            let v = T::decode(&mut input).map_err(|e| e.to_string())?;
            // A value laid out differently is refused, not guessed.
            if input.is_empty() {
                Ok(Some(v))
            } else {
                Err("a value of the chain this version does not know".into())
            }
        }
    }
}

// ------------------------------------------------------------ what is the same for all

/// Reads whose signatures count.
///
/// # Errors
/// The chain cannot be asked, or a value is laid out differently.
pub async fn read_trusted(source: &dyn Source) -> Result<Trusted, String> {
    let relying_parties = read(source, value("Keys", "RelyingParties")).await?;
    let origins = read(source, value("Keys", "Origins")).await?;
    let count: u32 = read(source, value("Credential", "NextIssuer"))
        .await?
        .unwrap_or(0);
    let mut issuers = Vec::new();
    for n in 0..count {
        let Some(issuer) = read::<Issuer>(
            source,
            twox64_entry("Credential", "Issuers", &n.to_le_bytes()),
        )
        .await?
        else {
            continue;
        };
        if issuer.status == IssuerStatus::Active {
            issuers.extend(issuer.keys.iter().filter_map(|k| match k {
                PublicKey::Ed25519(key) => Some(*key),
                PublicKey::Sr25519(_) => None,
            }));
        }
    }
    Ok(Trusted {
        relying_parties: relying_parties.unwrap_or_default(),
        origins: origins.unwrap_or_default(),
        issuers,
    })
}

// ------------------------------------------------------------ the members

#[derive(Clone, Debug)]
struct Known {
    read_at: u64,
    account: Option<Entry>,
}

#[derive(Clone, Debug)]
struct Entry {
    keys: Vec<DeviceKey>,
    person: Option<Person>,
    /// Verified by document, or higher.
    verified: bool,
    /// The birth date, if the chain knows it.
    born: Option<Date>,
    /// The account the chain names for this person: one person, one account.
    account_of_person: Option<AccountBytes>,
    /// In normal operation (a locked, frozen, moving or closed one is not).
    open: bool,
    /// End of the verification (seconds), if it ends.
    verified_until: Option<u64>,
}

impl Entry {
    fn info(&self, now: u64, adult_age: u8) -> AccountInfo {
        let adult = self
            .born
            .zip(Date::of(Timestamp::from_secs(now)).ok())
            .is_some_and(|(born, today)| born.age_on(today) >= u16::from(adult_age));
        AccountInfo {
            keys: self.keys.clone(),
            person: self.person,
            verified: self.verified && self.verified_until.is_none_or(|end| now < end),
            minor: self.person.is_some() && !adult,
            active: self.open,
            // Offene Frage: bans of the chat as a field on the chain (ADR
            // 0032). Until then a frozen account is the only ban there is.
            posting_ban_until: None,
            social_ban_until: None,
        }
    }
}

/// What was read: the accounts, and whom the chain names for each person.
#[derive(Default)]
struct Memory {
    accounts: BTreeMap<AccountBytes, Known>,
    persons: BTreeMap<Person, AccountBytes>,
}

impl Memory {
    fn put(&mut self, id: AccountBytes, read_at: u64, account: Option<Entry>) {
        if let Some((person, holder)) = account
            .as_ref()
            .and_then(|e| Some((e.person?, e.account_of_person)))
        {
            match holder {
                Some(holder) => self.persons.insert(person, holder),
                None => self.persons.remove(&person),
            };
        }
        self.accounts.insert(id, Known { read_at, account });
        if self.accounts.len() > MAX_KNOWN {
            let oldest = self
                .accounts
                .iter()
                .min_by_key(|(_, k)| k.read_at)
                .map(|(a, _)| *a);
            let gone = oldest.and_then(|a| self.accounts.remove(&a));
            if let Some(person) = gone.and_then(|k| k.account).and_then(|e| e.person) {
                self.persons.remove(&person);
            }
        }
    }
}

/// What the rules file says about reading the chain (`chat.*`,
/// `verification.*`).
#[derive(Clone, Copy, Debug)]
pub struct ReadRules {
    /// `chat.chain_fresh_secs`.
    pub fresh_secs: u32,
    /// `chat.chain_stale_secs`.
    pub stale_secs: u32,
    /// `verification.document_level`: from here on a person is verified.
    pub document_level: u8,
    /// `chat.adult_age`.
    pub adult_age: u8,
}

/// The chain, read as it is needed.
pub struct LiveChain {
    source: Arc<dyn Source>,
    clock: Clock,
    fresh_secs: u64,
    stale_secs: u64,
    document_level: u8,
    adult_age: u8,
    known: Mutex<Memory>,
    /// Whose signatures count, and when that was asked last.
    trusted: Mutex<(u64, Option<Arc<Trusted>>)>,
}

impl core::fmt::Debug for LiveChain {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LiveChain").finish_non_exhaustive()
    }
}

impl LiveChain {
    /// A view on `source`.
    #[must_use]
    pub fn new(source: Arc<dyn Source>, clock: Clock, rules: ReadRules) -> Self {
        Self {
            source,
            clock,
            fresh_secs: u64::from(rules.fresh_secs),
            stale_secs: u64::from(rules.stale_secs.max(rules.fresh_secs)),
            document_level: rules.document_level,
            adult_age: rules.adult_age,
            known: Mutex::new(Memory::default()),
            trusted: Mutex::new((0, None)),
        }
    }

    /// Reads again whose signatures count, if that was long ago. While the
    /// chain cannot be asked, what it said last counts: the accounts
    /// themselves run out then ([`LiveChain::knows`]).
    async fn refresh_trusted(&self, now: u64) {
        let before = {
            let mut t = lock(&self.trusted);
            if t.1.is_some() && now.saturating_sub(t.0) < self.fresh_secs {
                return;
            }
            // Whoever comes meanwhile does not ask as well.
            core::mem::replace(&mut t.0, now)
        };
        match read_trusted(&*self.source).await {
            Ok(said) => lock(&self.trusted).1 = Some(Arc::new(said)),
            Err(e) => {
                lock(&self.trusted).0 = before;
                tracing::warn!("whose signatures count was not read: {e}");
            }
        }
    }

    async fn load(&self, id: &AccountBytes) -> Result<Option<Entry>, String> {
        let source = &*self.source;
        let state: Option<AccountState> = read(source, entry("Capita", "Accounts", id)).await?;
        let Some(state) = state else {
            return Ok(None);
        };
        let keys: Option<Vec<DeviceKey>> = read(source, entry("Keys", "Keys", id)).await?;
        let person = state.person.map(|p| p.0);
        let account_of_person = match &person {
            Some(p) => read(source, entry("Capita", "PersonAccount", p)).await?,
            None => None,
        };
        Ok(Some(Entry {
            keys: keys.unwrap_or_default(),
            person,
            verified: state.level.0 >= self.document_level.max(1),
            born: state.born,
            account_of_person,
            open: state.status == AccountStatus::Active,
            verified_until: state.level_until.map(|t| t.secs()),
        }))
    }

    /// What was read of the account, if it is not too old.
    fn read_lately(&self, account: &AccountBytes) -> Option<Known> {
        let now = (self.clock)();
        lock(&self.known)
            .accounts
            .get(account)
            .filter(|k| now.saturating_sub(k.read_at) < self.stale_secs)
            .cloned()
    }
}

impl ChainView for LiveChain {
    fn refresh(&self, account: AccountBytes) -> Refreshing<'_> {
        Box::pin(async move {
            let now = (self.clock)();
            self.refresh_trusted(now).await;
            let fresh = lock(&self.known)
                .accounts
                .get(&account)
                .is_some_and(|k| now.saturating_sub(k.read_at) < self.fresh_secs);
            if fresh {
                return;
            }
            match self.load(&account).await {
                Ok(found) => lock(&self.known).put(account, now, found),
                Err(e) => tracing::warn!("the chain was not read: {e}"),
            }
        })
    }

    fn knows(&self, account: &AccountBytes) -> bool {
        self.read_lately(account).is_some()
    }

    fn account(&self, account: &AccountBytes) -> Option<AccountInfo> {
        let entry = self.read_lately(account)?.account?;
        Some(entry.info((self.clock)(), self.adult_age))
    }

    fn first_account_of(&self, person: &Person) -> Option<AccountBytes> {
        // Only asked about the person of an account read just before.
        lock(&self.known).persons.get(person).copied()
    }

    fn trusted(&self) -> Option<Arc<Trusted>> {
        lock(&self.trusted).1.clone()
    }
}
