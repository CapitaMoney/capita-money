// SPDX-License-Identifier: AGPL-3.0-only
//! What the chat reads from the chain. The app answers it from its light
//! client (rule 31 direction: every app checks the chain itself); tests and
//! examples use [`MemoryChain`] with test data.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use capita_keys::types::{AccountBytes, DeviceKey};

/// A person's pseudonym on the chain (the person key, ADR 0013).
pub type Person = [u8; 32];

/// What the chain says about one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountInfo {
    /// The keys that act for the account (keys pallet, ADR 0020).
    pub keys: Vec<DeviceKey>,
    /// The person the account was verified for, if any (credential pallet)
    /// – also once the verification ran out: who the chain knows cannot
    /// start again as somebody new.
    pub person: Option<Person>,
    /// Verified today: by document (rule 30), and not run out (rule 9).
    pub verified: bool,
    /// The person is a minor, or the chain does not say how old they are.
    /// Of an account without a person nobody knows it: `false`.
    pub minor: bool,
    /// Not frozen, locked, moving or closed (rule 20).
    pub active: bool,
    /// No posting until this day (exclusive): ladder step 2 for chat
    /// violations (concept default).
    pub posting_ban_until: Option<u32>,
    /// No social interaction at all until this day (exclusive): ladder step
    /// 3 and further (rule 27).
    pub social_ban_until: Option<u32>,
}

/// What the chain says about whose signatures count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trusted {
    /// SHA-256 of the relying party ids of passkeys (`Keys::RelyingParties`).
    pub relying_parties: Vec<[u8; 32]>,
    /// Origins of passkeys (`Keys::Origins`).
    pub origins: Vec<Vec<u8>>,
    /// Ed25519 keys of the identity services that are active
    /// (`Credential::Issuers`): theirs are the name cards that count.
    pub issuers: Vec<[u8; 32]>,
}

/// What [`ChainView::refresh`] answers.
pub type Refreshing<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// The chain as the chat needs it.
pub trait ChainView {
    /// Asked before `account` is checked: a view that reads the chain over
    /// a network brings what it knows of the account up to date here, so
    /// that the checks themselves need not wait. A view that always knows
    /// (tests) does nothing.
    fn refresh(&self, account: AccountBytes) -> Refreshing<'_> {
        let _ = account;
        Box::pin(core::future::ready(()))
    }
    /// Whether the answers about `account` count: a view that could not
    /// read the chain (and holds nothing fresh enough) says `false`, and
    /// whoever asks tries again later instead of refusing for good.
    /// No default on purpose: a view that wraps another one has to pass the
    /// question on.
    fn knows(&self, account: &AccountBytes) -> bool;
    /// The account, if it exists.
    fn account(&self, account: &AccountBytes) -> Option<AccountInfo>;
    /// The first (oldest) account of a person. A younger one is a double
    /// (rule 21) and may not write.
    fn first_account_of(&self, person: &Person) -> Option<AccountBytes>;
    /// Whose signatures count, as the chain said last: a new identity
    /// service counts, and one that was withdrawn stops counting, while the
    /// chat runs. `None`: this view does not say, or has not read it yet –
    /// then what the checker was started with counts.
    fn trusted(&self) -> Option<Arc<Trusted>>;
}

/// A chain in memory, for tests and examples. Test data only.
#[derive(Clone, Debug, Default)]
pub struct MemoryChain {
    accounts: BTreeMap<AccountBytes, AccountInfo>,
    /// Accounts of each person, oldest first.
    persons: BTreeMap<Person, Vec<AccountBytes>>,
}

impl MemoryChain {
    /// An empty chain.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens an account with one key, not verified.
    pub fn open(&mut self, account: AccountBytes, key: DeviceKey) {
        self.accounts.insert(
            account,
            AccountInfo {
                keys: vec![key],
                active: true,
                ..AccountInfo::default()
            },
        );
    }

    /// Records a verification: the account belongs to `person`.
    pub fn verify(&mut self, account: &AccountBytes, person: Person) {
        if let Some(info) = self.accounts.get_mut(account) {
            info.person = Some(person);
            info.verified = true;
            let list = self.persons.entry(person).or_default();
            if !list.contains(account) {
                list.push(*account);
            }
        }
    }

    /// Changes an account in place.
    pub fn update(&mut self, account: &AccountBytes, f: impl FnOnce(&mut AccountInfo)) {
        if let Some(info) = self.accounts.get_mut(account) {
            f(info);
        }
    }
}

impl ChainView for MemoryChain {
    fn knows(&self, _: &AccountBytes) -> bool {
        true
    }

    fn account(&self, account: &AccountBytes) -> Option<AccountInfo> {
        self.accounts.get(account).cloned()
    }

    fn first_account_of(&self, person: &Person) -> Option<AccountBytes> {
        self.persons.get(person).and_then(|l| l.first()).copied()
    }

    fn trusted(&self) -> Option<Arc<Trusted>> {
        None
    }
}
