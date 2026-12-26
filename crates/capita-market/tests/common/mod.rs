// SPDX-License-Identifier: AGPL-3.0-only
//! A ledger of a few values, laid out as the runtime writes them.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use capita_chat_net::live::{entry, entry2, twox64_entry, Source};
use capita_chat_net::transport::BoxFuture;
use capita_core::account::{AccountState, AccountStatus};
use capita_core::escrow::Purchase;
use capita_core::types::{AccountId, PersonId, Timestamp};
use capita_goods::sanction::Record;
use capita_keys::types::{Audience, DeviceKey, Proof};
use capita_market::chain::{Ledger, Package, Work};
use capita_market::offer::{Kind, Offer, Photo, Postage, Ways, Zone};
use capita_market::{Account, MarketRules};
use codec::{Decode as _, Encode as _};
use ed25519_dalek::{Signer as _, SigningKey};

/// 2026-12-22 in seconds.
pub const NOW: u64 = 1_797_897_600;
pub const TODAY: u32 = 20_809;
pub const AUDIENCE: Audience = Audience([9; 32]);

pub fn rules() -> MarketRules {
    let set = capita_rulefile::RuleSet::read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/alpha.toml"),
    )
    .unwrap();
    let mut rules = MarketRules::read(&set).unwrap();
    assert!(!rules.open, "the market of the alpha is closed");
    rules.open = true;
    rules.guards = vec![guard().verifying_key().to_bytes()];
    rules
}

pub fn guard() -> SigningKey {
    SigningKey::from_bytes(&[77; 32])
}

#[derive(Default)]
pub struct Chain {
    pub values: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
    pub down: AtomicBool,
    pub now: AtomicU64,
}

struct Handle(Arc<Chain>);

impl Source for Handle {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>> {
        let r = if self.0.down.load(Ordering::SeqCst) {
            Err("cut off".to_string())
        } else {
            Ok(self.0.values.lock().unwrap().get(&address).cloned())
        };
        Box::pin(async move { r })
    }
}

/// A person: an account opened with one Ed25519 key.
pub struct Member {
    pub key: SigningKey,
    pub account: Account,
}

impl Member {
    pub fn device(&self) -> DeviceKey {
        DeviceKey::Ed25519(self.key.verifying_key().to_bytes())
    }
    pub fn sign(&self, challenge: &[u8; 32]) -> Proof {
        Proof::Ed25519(self.key.sign(challenge).to_bytes())
    }
}

/// The account of the member with this seed.
pub fn account(seed: u8) -> Account {
    let key = SigningKey::from_bytes(&[seed; 32]).verifying_key();
    capita_keys::encoding::account_of(&DeviceKey::Ed25519(key.to_bytes()))
}

fn state() -> AccountState {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/tests/state-vectors.json"),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| {
            let hex = a["account"]["bytes"].as_str()?.trim_start_matches("0x");
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            AccountState::decode(&mut bytes.as_slice()).ok()
        })
        .find(|s| s.level.0 > 0 && s.status == AccountStatus::Active)
        .unwrap()
}

impl Chain {
    pub fn new() -> Arc<Self> {
        let c = Self::default();
        c.now.store(NOW, Ordering::SeqCst);
        Arc::new(c)
    }

    pub fn ledger(self: &Arc<Self>) -> Arc<Ledger> {
        let c = self.clone();
        let clock = Arc::new(move || c.now.load(Ordering::SeqCst));
        // Read anew every time.
        Arc::new(Ledger::new(Arc::new(Handle(self.clone())), clock, 0, 600))
    }

    pub fn put(&self, address: Vec<u8>, value: Vec<u8>) {
        self.values.lock().unwrap().insert(address, value);
    }

    pub fn remove(&self, address: &[u8]) {
        self.values.lock().unwrap().remove(address);
    }

    pub fn member(&self, seed: u8, verified: bool) -> Member {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let device = DeviceKey::Ed25519(key.verifying_key().to_bytes());
        let account = capita_keys::encoding::account_of(&device);
        let mut s = state();
        s.id = AccountId(account);
        s.person = Some(PersonId([seed; 32]));
        s.level_until = None;
        s.held_until = None;
        if !verified {
            s.level.0 = 0;
        }
        self.put(entry("Capita", "Accounts", &account), s.encode());
        self.put(entry("Keys", "Keys", &account), vec![device].encode());
        self.put(
            entry("Capita", "PersonAccount", &[seed; 32]),
            account.encode(),
        );
        Member { key, account }
    }

    pub fn register(&self, item: [u8; 32], seller: Account) {
        self.register_at(item, seller, NOW);
    }

    pub fn register_at(&self, item: [u8; 32], seller: Account, at: u64) {
        let work = Work {
            seller,
            registered: Timestamp::from_secs(at),
            prints: [0; 32],
            stolen: false,
        };
        self.put(entry("Works", "Works", &item), work.encode());
    }

    /// A verified person in the hold of a new member until `until`.
    pub fn in_hold(&self, seed: u8, until: u64) -> Member {
        let member = self.member(seed, true);
        let at = entry("Capita", "Accounts", &member.account);
        let bytes = self.values.lock().unwrap().get(&at).cloned().unwrap();
        let mut s = AccountState::decode(&mut bytes.as_slice()).unwrap();
        s.held_until = Some(Timestamp::from_secs(until));
        self.put(at, s.encode());
        member
    }

    pub fn status(&self, account: &Account, status: AccountStatus) {
        let at = entry("Capita", "Accounts", account);
        let bytes = self.values.lock().unwrap().get(&at).cloned().unwrap();
        let mut s = AccountState::decode(&mut bytes.as_slice()).unwrap();
        s.status = status;
        self.put(at, s.encode());
    }

    /// An account nobody has shown an ID for.
    pub fn nobody(&self, seed: u8) -> Member {
        let member = self.member(seed, false);
        let mut s = state();
        s.id = AccountId(member.account);
        s.person = None;
        s.level.0 = 0;
        s.level_until = None;
        self.put(entry("Capita", "Accounts", &member.account), s.encode());
        self.remove(&entry("Capita", "PersonAccount", &[seed; 32]));
        member
    }

    /// Registers a work on place `n` of the seller's 1-cent corner.
    pub fn place(&self, item: [u8; 32], seller: Account, n: u16) {
        self.register(item, seller);
        self.put(entry2("Works", "Places", &seller, &item), n.encode());
    }

    /// Registers a package of these works; its name.
    pub fn pack(&self, works: &[[u8; 32]], seller: Account) -> [u8; 32] {
        let mut works = works.to_vec();
        works.sort_unstable();
        let name = capita_keys::encoding::blake2_256(&[&seller[..], &works.concat()].concat());
        let package = Package { seller, works };
        self.put(entry("Works", "Packages", &name), package.encode());
        name
    }

    pub fn ban(&self, seller: &Account, until: u64) {
        let mut r = Record::CLEAN;
        r.selling_until = Some(Timestamp::from_secs(until));
        self.put(entry("Market", "Sellers", seller), r.encode());
    }

    pub fn buy(&self, number: u64, sale: &Purchase) {
        let seller = sale.seller.0;
        self.put(
            entry2("Market", "Orders", &seller, &sale.order),
            number.encode(),
        );
        self.put(
            twox64_entry("Market", "Purchases", &number.to_le_bytes()),
            sale.encode(),
        );
    }

    pub fn forget(&self, number: u64, sale: &Purchase) {
        self.remove(&entry2("Market", "Orders", &sale.seller.0, &sale.order));
        self.remove(&twox64_entry("Market", "Purchases", &number.to_le_bytes()));
    }
}

/// A small JPEG: start, tables, picture, end.
pub fn photo(n: u8) -> Vec<u8> {
    [
        &[0xff, 0xd8][..],
        &[0xff, 0xe0, 0, 4, 1, n],
        &[0xff, 0xda, 0, 2, n, n, n, 0xff, 0xd9],
    ]
    .concat()
}

pub fn photo_of(bytes: &[u8]) -> Photo {
    Photo {
        sha256: capita_keys::encoding::sha256(bytes),
        bytes: u32::try_from(bytes.len()).unwrap(),
    }
}

pub fn bike(id: u8) -> Offer {
    Offer {
        id: [id; 32],
        kind: Kind::Thing,
        category: 26,
        title: "Fahrrad, 26 Zoll".into(),
        text: "Läuft gut.\nNeue Reifen.".into(),
        lang: "de".into(),
        price: 10_000,
        photos: vec![],
        work: None,
        sample: None,
        country: Some(*b"DE"),
        place: "79098 Freiburg".into(),
        ways: Ways {
            online: false,
            pick_up: true,
            post: vec![
                Postage {
                    zone: Zone::Country(*b"DE"),
                    cash: 500,
                    currency: *b"EUR",
                },
                Postage {
                    zone: Zone::World,
                    cash: 2_500,
                    currency: *b"EUR",
                },
            ],
        },
        since: 0,
        declared: true,
        age: None,
        label: None,
        parts: vec![],
        corner: None,
        listen: None,
        ticket: None,
        gift: false,
    }
}

pub fn song(id: [u8; 32]) -> Offer {
    Offer {
        id,
        kind: Kind::Work,
        category: 1,
        title: "Bitcoin Blues".into(),
        text: "Ein Lied".into(),
        lang: "de".into(),
        price: 1,
        photos: vec![],
        work: None,
        sample: None,
        country: None,
        place: String::new(),
        ways: Ways {
            online: true,
            ..Ways::default()
        },
        since: 0,
        declared: true,
        age: None,
        label: None,
        parts: vec![],
        corner: None,
        listen: None,
        ticket: None,
        gift: false,
    }
}
