// SPDX-License-Identifier: AGPL-3.0-only
//! `capita-chat-mailbox` – the always-on host of the verified chat
//! (ADR 0039): mailboxes for devices that are offline and keeper of forum
//! posts.
//!
//! - Only members: every device shows its Capita identity first
//!   ([`capita_chat_net::hello`]); a box is opened only for an account that
//!   may receive, a letter is taken only from one that may write, within
//!   `chat.messages_per_day`.
//! - Only sealed letters: the mailbox cannot open what it keeps. A letter
//!   is deleted when its device fetched it, at the latest after
//!   `chat.mailbox_keep_days`.
//! - Texts: with a `[content]` section it also keeps the signed content
//!   packages (help, rule explanations) and gives them to whoever asks,
//!   members or not (ADR 0055): one more mirror, over the chat network.
//! - The market: with a `[market]` section it also keeps the sellers'
//!   signed lists of offers, their photos and the sealed order letters
//!   (ADR 0090). It needs a chain: who may sell is asked there.
//! - Large files: with a `[files]` section it also keeps the works and
//!   samples the market's offers name, and files of the operator, and gives
//!   them in pieces to whoever asks (ADR 0130). Works are locked: only a
//!   buyer has the key.
//! - The values come from the rules file (`chat.*`); what is the
//!   operator's own (ports, store, how many boxes) from the configuration.
//!
//! Who is a member it reads from the chain, through the node beside it
//! (`chain.node`), as it meets people; a trial without a chain gives the
//! members in a file (`chain.accounts_file`, test data only).

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use capita_chat::chain::{AccountInfo, ChainView, Person, Refreshing, Trusted};
use capita_chat::quota::Limits as Quota;
use capita_chat::reach::Hop;
use capita_chat_net::check::{system_clock, Checker};
use capita_chat_net::content::{copy_from, serve, ContentRules, FolderShelf};
use capita_chat_net::files::fetch::{fetch, Asking, Wish};
use capita_chat_net::files::folder::FolderFiles;
use capita_chat_net::files::serve::{serve as serve_files, Gate as _, Limits};
use capita_chat_net::files::FileId;
use capita_chat_net::host::{Host, HostConfig};
use capita_chat_net::iroh_net::{IrohConfig, IrohTransport};
use capita_chat_net::live::{read_trusted, LiveChain, ReadRules, Source};
use capita_chat_net::store_fs::FsStore;
use capita_chat_net::transport::BoxFuture;
use capita_keys::types::{AccountBytes, Audience, DeviceKey};
use capita_market::catalog::FolderKeep;
use capita_market::chain::Ledger;
use capita_market::files::FileGate;
use capita_market::MarketRules;
use capita_rulefile::RuleSet;
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::CertificateDer;
use serde::{Deserialize, Serialize};

/// How often the folder of files is compared with the offers.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// How long one file may hold up the others while it is copied.
const COPY_TIME: Duration = Duration::from_secs(600);

/// The market's part of a host.
type Market = capita_market::net::Host<FolderKeep>;

/// How often the accounts file is checked for changes.
pub const ACCOUNTS_RELOAD: Duration = Duration::from_secs(30);

/// Hours between two copies of the texts, unless the operator says more.
const COPY_HOURS: u64 = 6;
/// Minutes between two copies of the market's offers.
const COPY_MINUTES: u64 = 10;
/// Hours between two looks through what the market's folder holds.
const TEND_HOURS: u64 = 6;
/// Sellers a host keeps, unless the operator says otherwise.
const MAX_SELLERS: usize = 1_000;

/// Lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// `N` bytes from hex (with or without `0x`).
///
/// # Errors
/// Not `2 N` hex digits.
pub fn unhex<const N: usize>(text: &str) -> Result<[u8; N], String> {
    let t = text.trim();
    let t = t.strip_prefix("0x").unwrap_or(t);
    if t.len() != N.saturating_mul(2) || !t.is_ascii() {
        return Err(format!("not {N} bytes in hex: {text}"));
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        let pair = t
            .get(i.saturating_mul(2)..i.saturating_mul(2).saturating_add(2))
            .ok_or_else(|| format!("not hex: {text}"))?;
        *o = u8::from_str_radix(pair, 16).map_err(|_| format!("not hex: {text}"))?;
    }
    Ok(out)
}

/// Where a device or host can be reached, as a file (`hop.toml`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HopFile {
    /// The network key (hex).
    pub key: String,
    /// Relay URLs.
    #[serde(default)]
    pub relays: Vec<String>,
    /// Direct addresses.
    #[serde(default)]
    pub direct: Vec<String>,
}

impl HopFile {
    /// From a hop.
    #[must_use]
    pub fn of(hop: &Hop) -> Self {
        Self {
            key: hex(&hop.key),
            relays: hop.relays.clone(),
            direct: hop.direct.clone(),
        }
    }

    /// The hop.
    ///
    /// # Errors
    /// The key is not 32 bytes in hex.
    pub fn hop(&self) -> Result<Hop, String> {
        Ok(Hop {
            key: unhex::<32>(&self.key)?,
            relays: self.relays.clone(),
            direct: self.direct.clone(),
        })
    }

    /// Reads a hop file.
    ///
    /// # Errors
    /// Not readable, not valid.
    pub fn read(path: &Path) -> Result<Hop, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let f: Self = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        f.hop()
    }

    /// The file's text.
    ///
    /// # Errors
    /// Never in practice.
    pub fn text(hop: &Hop) -> Result<String, String> {
        toml::to_string(&Self::of(hop)).map_err(|e| e.to_string())
    }
}

/// One account of the accounts file.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccountEntry {
    /// The account (hex).
    pub account: String,
    /// Its keys: `ed25519:<hex>`, `passkey:<hex>`, `hardware:<hex>`.
    pub keys: Vec<String>,
    /// The person (hex) once verified.
    pub person: Option<String>,
    /// Whether it is active.
    #[serde(default = "yes")]
    pub active: bool,
    /// Whether the person is a minor.
    #[serde(default)]
    pub minor: bool,
    /// Last day (exclusive) of a posting ban.
    pub posting_ban_until: Option<u32>,
    /// Last day (exclusive) of a ban from social interaction.
    pub social_ban_until: Option<u32>,
}

fn yes() -> bool {
    true
}

/// The accounts file: `[[account]]` tables.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccountsFile {
    /// The accounts.
    #[serde(default)]
    pub account: Vec<AccountEntry>,
}

fn device_key(text: &str) -> Result<DeviceKey, String> {
    let (kind, h) = text
        .split_once(':')
        .ok_or_else(|| format!("key without kind: {text}"))?;
    match kind {
        "ed25519" => Ok(DeviceKey::Ed25519(unhex::<32>(h)?)),
        "passkey" => Ok(DeviceKey::Passkey(unhex::<33>(h)?)),
        "hardware" => Ok(DeviceKey::Hardware(unhex::<33>(h)?)),
        _ => Err(format!("unknown kind of key: {kind}")),
    }
}

/// What the chain says about accounts, as far as the chat needs it.
#[derive(Default, Debug)]
struct Accounts {
    accounts: BTreeMap<AccountBytes, AccountInfo>,
    persons: BTreeMap<Person, AccountBytes>,
}

impl AccountsFile {
    fn parse(&self) -> Result<Accounts, String> {
        let mut out = Accounts::default();
        for a in &self.account {
            let account = unhex::<32>(&a.account)?;
            let keys = a
                .keys
                .iter()
                .map(|k| device_key(k))
                .collect::<Result<Vec<_>, _>>()?;
            let person = a.person.as_deref().map(unhex::<32>).transpose()?;
            if let Some(p) = person {
                // The first account of a person counts (one account per
                // person, rule 1): the file's order is the chain's.
                out.persons.entry(p).or_insert(account);
            }
            out.accounts.insert(
                account,
                AccountInfo {
                    keys,
                    person,
                    verified: person.is_some(),
                    minor: a.minor,
                    active: a.active,
                    posting_ban_until: a.posting_ban_until,
                    social_ban_until: a.social_ban_until,
                },
            );
        }
        Ok(out)
    }
}

/// The members of a trial without a chain: an accounts file, read again
/// when it changes.
#[derive(Debug)]
pub struct FileChain {
    path: PathBuf,
    state: RwLock<(Option<SystemTime>, Accounts)>,
}

impl FileChain {
    /// Reads the file.
    ///
    /// # Errors
    /// Not readable, not valid.
    pub fn open(path: PathBuf) -> Result<Arc<Self>, String> {
        let chain = Arc::new(Self {
            path,
            state: RwLock::new((None, Accounts::default())),
        });
        chain.reload()?;
        Ok(chain)
    }

    /// Reads the file again if it changed; answers whether it did.
    ///
    /// # Errors
    /// Not readable, not valid (the old state stays).
    pub fn reload(&self) -> Result<bool, String> {
        let mtime = std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        if self.read().0 == Some(mtime) {
            return Ok(false);
        }
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        let file: AccountsFile =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", self.path.display()))?;
        let accounts = file
            .parse()
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        *self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = (Some(mtime), accounts);
        Ok(true)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, (Option<SystemTime>, Accounts)> {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How many accounts it knows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.read().1.accounts.len()
    }

    /// Whether it knows none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ChainView for FileChain {
    fn knows(&self, _: &AccountBytes) -> bool {
        true
    }
    fn account(&self, account: &AccountBytes) -> Option<AccountInfo> {
        self.read().1.accounts.get(account).cloned()
    }
    fn first_account_of(&self, person: &Person) -> Option<AccountBytes> {
        self.read().1.persons.get(person).copied()
    }
    fn trusted(&self) -> Option<Arc<Trusted>> {
        None
    }
}

/// A node, asked over JSON-RPC (HTTP): the one that runs beside the
/// mailbox, whose answers it trusts.
#[derive(Clone)]
pub struct NodeSource {
    url: String,
    agent: ureq::Agent,
}

impl NodeSource {
    /// The node at `url`, for example `http://127.0.0.1:9944`.
    #[must_use]
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(10))
                .build(),
        }
    }

    fn ask(&self, method: &str, params: serde_json::Value) -> Result<Option<Vec<u8>>, String> {
        let body =
            serde_json::json!({ "id": 1, "jsonrpc": "2.0", "method": method, "params": params });
        let answer: serde_json::Value = self
            .agent
            .post(&self.url)
            .send_json(body)
            .map_err(|e| e.to_string())?
            .into_json()
            .map_err(|e| e.to_string())?;
        if let Some(e) = answer.get("error") {
            return Err(e.to_string());
        }
        match answer.get("result") {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(v) => v
                .as_str()
                .and_then(from_hex)
                .map(Some)
                .ok_or_else(|| "the node's answer is not hex".into()),
        }
    }

    /// The hash of the chain's first block.
    ///
    /// # Errors
    /// The node does not answer.
    pub async fn genesis(&self) -> Result<[u8; 32], String> {
        let node = self.clone();
        tokio::task::spawn_blocking(move || node.ask("chain_getBlockHash", serde_json::json!([0])))
            .await
            .map_err(|e| e.to_string())??
            .and_then(|h| h.try_into().ok())
            .ok_or_else(|| "the node knows no first block".into())
    }
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let t = text.strip_prefix("0x")?;
    if !t.is_ascii() || t.len() % 2 != 0 {
        return None;
    }
    t.as_bytes()
        .chunks(2)
        .map(|p| u8::from_str_radix(core::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

impl Source for NodeSource {
    fn get(&self, address: Vec<u8>) -> BoxFuture<Result<Option<Vec<u8>>, String>> {
        let node = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                node.ask(
                    "state_getStorage",
                    serde_json::json!([format!("0x{}", hex(&address))]),
                )
            })
            .await
            .map_err(|e| e.to_string())?
        })
    }
}

/// Where the members come from.
#[derive(Debug)]
pub enum Members {
    /// The chain, through a node.
    Chain(LiveChain),
    /// A file, for trials without a chain. Test data only.
    File(Arc<FileChain>),
}

impl Members {
    fn view(&self) -> &(dyn ChainView + Send + Sync) {
        match self {
            Self::Chain(c) => c,
            Self::File(f) => f.as_ref(),
        }
    }
}

impl ChainView for Members {
    fn refresh(&self, account: AccountBytes) -> Refreshing<'_> {
        self.view().refresh(account)
    }
    fn knows(&self, account: &AccountBytes) -> bool {
        self.view().knows(account)
    }
    fn account(&self, account: &AccountBytes) -> Option<AccountInfo> {
        self.view().account(account)
    }
    fn first_account_of(&self, person: &Person) -> Option<AccountBytes> {
        self.view().first_account_of(person)
    }
    fn trusted(&self) -> Option<Arc<Trusted>> {
        self.view().trusted()
    }
}

/// The configuration file.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Where boxes, letters and posts are kept.
    pub data_dir: PathBuf,
    /// The rules file (`chat.*` values).
    pub rules: PathBuf,
    /// The network secret key (64 hex digits); made by the `key` command.
    pub key_file: PathBuf,
    /// Relays (own, rule 43). Empty: direct connections only.
    #[serde(default)]
    pub relays: Vec<String>,
    /// UDP addresses to bind, at most one per IP family, e.g.
    /// `["0.0.0.0:7843", "[::]:7843"]` (a fixed port the firewall opens).
    /// Left out: random ports.
    #[serde(default)]
    pub bind: Vec<SocketAddr>,
    /// Whether its direct addresses go into its hop (LAN, public host).
    #[serde(default = "yes")]
    pub publish_direct: bool,
    /// CA certificates (PEM) to trust for the relays, e.g. the alpha's own.
    #[serde(default)]
    pub trust_ca_files: Vec<PathBuf>,
    /// At most this many boxes.
    pub max_boxes: Option<usize>,
    /// At most this many forums kept.
    pub max_forums: Option<usize>,
    /// Minutes between sweeps of old letters and posts.
    pub sweep_minutes: Option<u64>,
    /// Texts it keeps for everybody. Left out: none.
    pub content: Option<ContentSettings>,
    /// Offers to keep and give, if this host does (ADR 0090).
    pub market: Option<MarketSettings>,
    /// Large files to keep and give, if this host does (ADR 0130).
    pub files: Option<FileSettings>,
    /// Who the members are.
    pub chain: ChainSettings,
}

/// The large files of a host (`[files]`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileSettings {
    /// The folder: each file under its name, beside its list of pieces.
    pub dir: PathBuf,
    /// Room for this many gigabytes.
    pub max_gb: u64,
    /// Speed for all readers together, in megabits a second. 100 all day
    /// long are 32 terabytes a month. What the host itself copies from
    /// others comes on top.
    pub max_mbit: Option<u64>,
    /// Readers at the same time.
    pub max_readers: Option<usize>,
    /// Hosts to copy files from that offers name (their `hop.toml` files).
    #[serde(default)]
    pub copy_from: Vec<PathBuf>,
}

impl FileSettings {
    /// The folder.
    ///
    /// # Errors
    /// It cannot be made or read.
    pub fn open(&self) -> Result<FolderFiles, String> {
        FolderFiles::open(self.dir.clone(), self.max_gb.saturating_mul(1_000_000_000))
    }

    fn limits(&self) -> Limits {
        let all = Limits::default();
        Limits {
            readers: self.max_readers.unwrap_or(all.readers),
            speed: self
                .max_mbit
                .map(|m| m.saturating_mul(1_000_000).div_ceil(8)),
            ..all
        }
    }
}

/// The texts of a host (ADR 0055).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ContentSettings {
    /// The folder: `<book>.<lang>.json` and pages by hash, as every mirror
    /// has it (ADR 0041).
    pub dir: PathBuf,
    /// Hosts to copy newer books from (their `hop.toml` files).
    #[serde(default)]
    pub copy_from: Vec<PathBuf>,
    /// Hours between two copies.
    pub copy_hours: Option<u64>,
}

/// Where the market's offers are (`[market]`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MarketSettings {
    /// The folder for lists, offers, photos and order letters.
    pub dir: PathBuf,
    /// Hosts to copy newer lists from (their `hop.toml` files).
    #[serde(default)]
    pub copy_from: Vec<PathBuf>,
    /// Minutes between two copies.
    pub copy_minutes: Option<u64>,
    /// Sellers it keeps at most; each may bring `market.offers.seller_bytes`
    /// of photos.
    pub max_sellers: Option<usize>,
}

/// The rule values of texts (`content.*`) from a rules file.
///
/// # Errors
/// Not readable, not valid.
pub fn content_rules(path: &Path) -> Result<ContentRules, String> {
    let rules = RuleSet::read(path).map_err(|e| e.to_string())?;
    let c = &rules.content;
    let keys = |list: &[String]| list.iter().map(|k| unhex::<32>(k)).collect::<Vec<_>>();
    Ok(ContentRules {
        publishers: keys(&c.publishers.value)
            .into_iter()
            .collect::<Result<_, _>>()?,
        needed: c.needed.value,
        blocked: keys(&c.blocked.value)
            .into_iter()
            .collect::<Result<_, _>>()?,
        page_bytes: usize::try_from(c.page_bytes.value).map_err(|e| e.to_string())?,
    })
}

/// Who the members are.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ChainSettings {
    /// The node beside the mailbox (`http://127.0.0.1:9944`): members,
    /// passkey sites and identity services are read from its chain.
    pub node: Option<String>,
    /// Hash of the chain's first block (hex): what Capita keys sign for.
    /// With a node it may be left out; named, the node must fit it.
    pub audience: Option<String>,
    /// Without a node: keys of the identity services whose name cards
    /// count (hex).
    #[serde(default)]
    pub issuers: Vec<String>,
    /// Without a node: the accounts, from a file (test data).
    pub accounts_file: Option<PathBuf>,
}

impl ChainSettings {
    /// Who the members are and whose signatures count, as configured.
    ///
    /// # Errors
    /// Neither or both of node and file; the node does not answer or
    /// belongs to another chain; the file does not hold.
    pub async fn open(
        &self,
        values: &ChatValues,
    ) -> Result<(Arc<Members>, Audience, Trusted), String> {
        let named = self
            .audience
            .as_deref()
            .map(unhex::<32>)
            .transpose()?
            .map(Audience);
        match (&self.node, &self.accounts_file) {
            (Some(url), None) => {
                let node = NodeSource::new(url);
                let genesis = Audience(node.genesis().await?);
                if named.is_some_and(|a| a != genesis) {
                    return Err(format!("the node at {url} belongs to another chain"));
                }
                let trusted = read_trusted(&node).await?;
                let live = LiveChain::new(Arc::new(node), system_clock(), values.read_rules());
                Ok((Arc::new(Members::Chain(live)), genesis, trusted))
            }
            (None, Some(file)) => {
                let issuers = self.issuers.iter().map(|i| unhex::<32>(i));
                let trusted = Trusted {
                    issuers: issuers.collect::<Result<_, _>>()?,
                    ..Trusted::default()
                };
                Ok((
                    Arc::new(Members::File(FileChain::open(file.clone())?)),
                    named.ok_or("chain.audience is missing")?,
                    trusted,
                ))
            }
            _ => Err("[chain] names either `node` or `accounts_file`".into()),
        }
    }
}

impl Settings {
    /// Reads a configuration file; relative paths are taken from its
    /// directory.
    ///
    /// # Errors
    /// Not readable, not valid.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut s: Self = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        fix(&mut s.data_dir);
        fix(&mut s.rules);
        fix(&mut s.key_file);
        s.chain.accounts_file.iter_mut().for_each(fix);
        s.trust_ca_files.iter_mut().for_each(fix);
        if let Some(m) = &mut s.market {
            let named = core::iter::once(&mut m.dir).chain(&mut m.copy_from);
            named.for_each(fix);
        }
        if let Some(c) = &mut s.content {
            fix(&mut c.dir);
            c.copy_from.iter_mut().for_each(fix);
        }
        if let Some(f) = &mut s.files {
            fix(&mut f.dir);
            f.copy_from.iter_mut().for_each(fix);
        }
        s.chain.audience.as_deref().map(unhex::<32>).transpose()?;
        for i in &s.chain.issuers {
            unhex::<32>(i)?;
        }
        Ok(s)
    }

    /// The network secret key; with `make`, a new one is written if the
    /// file is missing.
    ///
    /// # Errors
    /// Not readable or not writable; not 32 bytes in hex.
    pub fn secret(&self, make: bool) -> Result<[u8; 32], String> {
        read_or_make_secret(&self.key_file, make)
    }

    /// The DER of the CA certificates to trust.
    ///
    /// # Errors
    /// A file is not readable or holds no certificate.
    pub fn roots(&self) -> Result<Vec<Vec<u8>>, String> {
        let mut out = Vec::new();
        for f in &self.trust_ca_files {
            let certs = CertificateDer::pem_file_iter(f)
                .map_err(|e| format!("{}: {e}", f.display()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("{}: {e}", f.display()))?;
            if certs.is_empty() {
                return Err(format!("{}: no certificate", f.display()));
            }
            out.extend(certs.into_iter().map(|c| c.to_vec()));
        }
        Ok(out)
    }
}

/// Reads a secret key file (64 hex digits); with `make`, writes a new one
/// (mode 0600) if it is missing.
///
/// # Errors
/// Not readable, not writable, not valid.
pub fn read_or_make_secret(path: &Path, make: bool) -> Result<[u8; 32], String> {
    match std::fs::read_to_string(path) {
        Ok(t) => unhex::<32>(&t).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if make && e.kind() == std::io::ErrorKind::NotFound => {
            let mut secret = [0u8; 32];
            getrandom::fill(&mut secret).map_err(|e| e.to_string())?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            write_private(path, format!("{}\n", hex(&secret)).as_bytes())?;
            Ok(secret)
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes a file only its owner may read.
///
/// # Errors
/// Not writable.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The rule values the mailbox uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatValues {
    /// `chat.messages_per_day`.
    pub messages_per_day: u32,
    /// `chat.unverified_messages_per_day`.
    pub unverified_messages_per_day: u32,
    /// `chat.posts_per_day`.
    pub posts_per_day: u32,
    /// `chat.cert_days`.
    pub cert_days: u32,
    /// `chat.mailbox_keep_days`.
    pub keep_days: u32,
    /// `chat.mailbox_item_bytes`.
    pub item_bytes: u32,
    /// `chat.mailbox_boxes_per_person`.
    pub boxes_per_account: usize,
    /// `chat.unverified_boxes_per_person`.
    pub unverified_boxes: usize,
    /// `chat.room_members`.
    pub room_members: usize,
    /// `chat.mailbox_box_bytes`.
    pub box_bytes: u32,
    /// `chat.forum_keep_days`.
    pub forum_keep_days: u32,
    /// `chat.chain_fresh_secs`.
    pub chain_fresh_secs: u32,
    /// `chat.chain_stale_secs`.
    pub chain_stale_secs: u32,
    /// `verification.document_level`.
    pub document_level: u8,
    /// `chat.adult_age`.
    pub adult_age: u8,
}

impl ChatValues {
    /// From a rules file.
    ///
    /// # Errors
    /// Not readable, not valid.
    pub fn read(path: &Path) -> Result<Self, String> {
        let rules = RuleSet::read(path).map_err(|e| e.to_string())?;
        let c = &rules.chat;
        Ok(Self {
            messages_per_day: c.messages_per_day.value,
            unverified_messages_per_day: c.unverified_messages_per_day.value,
            posts_per_day: c.posts_per_day.value,
            cert_days: c.cert_days.value,
            keep_days: c.mailbox_keep_days.value,
            item_bytes: c.mailbox_item_bytes.value,
            box_bytes: c.mailbox_box_bytes.value,
            boxes_per_account: usize::from(c.mailbox_boxes_per_person.value),
            unverified_boxes: usize::from(c.unverified_boxes_per_person.value),
            room_members: usize::from(c.room_members.value),
            forum_keep_days: c.forum_keep_days.value,
            chain_fresh_secs: c.chain_fresh_secs.value,
            chain_stale_secs: c.chain_stale_secs.value,
            document_level: rules.verification.document_level.value,
            adult_age: c.adult_age.value,
        })
    }

    /// How the chain is read.
    #[must_use]
    pub fn read_rules(&self) -> ReadRules {
        ReadRules {
            fresh_secs: self.chain_fresh_secs,
            stale_secs: self.chain_stale_secs,
            document_level: self.document_level,
            adult_age: self.adult_age,
        }
    }

    /// The host settings from these values and the operator's own.
    #[must_use]
    pub fn host_config(&self, s: &Settings) -> HostConfig {
        let mut c = HostConfig::new(
            self.keep_days,
            self.item_bytes,
            self.box_bytes,
            self.forum_keep_days,
            Quota {
                messages_per_day: self.messages_per_day,
                unverified_messages_per_day: self.unverified_messages_per_day,
                posts_per_day: self.posts_per_day,
            },
        );
        c.boxes_per_account = self.boxes_per_account;
        c.unverified_boxes = self.unverified_boxes;
        c.room_members = self.room_members;
        if let Some(n) = s.max_boxes {
            c.max_boxes = n;
        }
        if let Some(n) = s.max_forums {
            c.max_forums = n;
        }
        if let Some(m) = s.sweep_minutes {
            c.sweep_every = Duration::from_secs(m.saturating_mul(60).max(60));
        }
        c
    }
}

/// A running mailbox.
pub struct Running {
    /// The host.
    pub host: Host<IrohTransport, Members, FsStore>,
    /// The members.
    pub chain: Arc<Members>,
    /// Whether a relay was reached at start.
    pub online: bool,
}

impl core::fmt::Debug for Running {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Running")
            .field("hop", &self.host.hop())
            .finish_non_exhaustive()
    }
}

/// The transport of a host from its settings.
///
/// # Errors
/// Key or certificates not readable; the socket cannot be bound.
pub async fn transport(s: &Settings) -> Result<IrohTransport, String> {
    IrohTransport::bind(IrohConfig {
        secret: s.secret(false)?,
        relays: s.relays.clone(),
        bind: s.bind.clone(),
        direct: true,
        publish_direct: s.publish_direct,
        known_only: false,
        no_port_mapping: false,
        extra_roots: s.roots()?,
        insecure_relay_tls: false,
    })
    .await
    .map_err(|e| e.to_string())
}

/// Starts the mailbox.
///
/// # Errors
/// The configuration, the rules file or the accounts file do not hold; the
/// node does not answer; the store cannot be opened; the socket cannot be bound.
pub async fn start(s: &Settings) -> Result<Running, String> {
    let values = ChatValues::read(&s.rules)?;
    let (chain, audience, trusted) = s.chain.open(&values).await?;
    let checker = Checker {
        chain: chain.clone(),
        audience,
        trusted: Arc::new(trusted),
        cert_days: values.cert_days,
        clock: system_clock(),
    };
    let store = FsStore::open(&s.data_dir).map_err(|e| e.0)?;
    let transport = transport(s).await?;
    let online = s.relays.is_empty() || transport.online(Duration::from_secs(10)).await;
    let blocked = content_rules(&s.rules)?.blocked;
    if let Some(c) = &s.content {
        start_content(&transport, c, content_rules(&s.rules)?)?;
    }
    let market = match &s.market {
        Some(m) => Some(start_market(&transport, m, s, &values, audience)?),
        None => None,
    };
    if let Some(f) = &s.files {
        start_files(&transport, f, market, blocked)?;
    }
    let host = Host::start(transport, checker, store, values.host_config(s)).await;
    if let Members::File(file) = &*chain {
        let weak = Arc::downgrade(file);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(ACCOUNTS_RELOAD).await;
                let Some(file) = weak.upgrade() else {
                    break;
                };
                match file.reload() {
                    Ok(true) => tracing::info!("accounts file read again: {} accounts", file.len()),
                    Ok(false) => {}
                    Err(e) => tracing::warn!("accounts file kept as it was: {e}"),
                }
            }
        });
    }
    Ok(Running {
        host,
        chain,
        online,
    })
}

/// Gives the texts of the folder to whoever asks, and keeps the folder up
/// to date with other hosts. Ends with the program.
fn start_content(
    transport: &IrohTransport,
    c: &ContentSettings,
    rules: ContentRules,
) -> Result<(), String> {
    let shelf = Arc::new(FolderShelf::open(c.dir.clone())?);
    tokio::spawn(serve(transport.clone(), shelf.clone(), rules.clone()));
    if c.copy_from.is_empty() {
        return Ok(());
    }
    let peers = c
        .copy_from
        .iter()
        .map(|f| HopFile::read(f))
        .collect::<Result<Vec<_>, _>>()?;
    let hours = c.copy_hours.unwrap_or(COPY_HOURS).max(1);
    let transport = transport.clone();
    tokio::spawn(async move {
        loop {
            for peer in &peers {
                match copy_from(&transport, peer, &*shelf, &rules).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("{n} books newer from {}", hex(&peer.key)),
                    Err(e) => tracing::warn!("no texts from {}: {e}", hex(&peer.key)),
                }
            }
            tokio::time::sleep(Duration::from_secs(hours.saturating_mul(3600))).await;
        }
    });
    Ok(())
}

/// Keeps and gives the market's offers, copies from other hosts and looks
/// through its folder now and then. Ends with the program.
fn start_market(
    transport: &IrohTransport,
    m: &MarketSettings,
    s: &Settings,
    values: &ChatValues,
    audience: Audience,
) -> Result<Arc<Market>, String> {
    let node = s
        .chain
        .node
        .as_ref()
        .ok_or("[market] needs a chain: name `node` in [chain]")?;
    let rules = RuleSet::read(&s.rules).map_err(|e| e.to_string())?;
    let rules = MarketRules::read(&rules)?;
    if !rules.open {
        tracing::info!("the market is closed (market.open): no new offers are taken");
    }
    let ledger = Arc::new(Ledger::new(
        Arc::new(NodeSource::new(node)),
        system_clock(),
        values.chain_fresh_secs,
        values.chain_stale_secs,
    ));
    let keep = Arc::new(FolderKeep::open(m.dir.clone())?);
    let max = m.max_sellers.unwrap_or(MAX_SELLERS);
    let host = capita_market::net::Host::new(keep, rules, audience, ledger, max);
    let host = Arc::new(host);
    tokio::spawn(capita_market::net::serve(transport.clone(), host.clone()));
    let tended = host.clone();
    tokio::spawn(async move {
        loop {
            tended.tend().await;
            tokio::time::sleep(Duration::from_secs(TEND_HOURS.saturating_mul(3600))).await;
        }
    });
    let peers = m
        .copy_from
        .iter()
        .map(|f| HopFile::read(f))
        .collect::<Result<Vec<_>, _>>()?;
    if peers.is_empty() {
        return Ok(host);
    }
    let minutes = m.copy_minutes.unwrap_or(COPY_MINUTES).max(1);
    let (transport, copying) = (transport.clone(), host.clone());
    tokio::spawn(async move {
        loop {
            for peer in &peers {
                match copying.copy_from(&transport, peer).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("{n} lists newer from {}", hex(&peer.key)),
                    Err(e) => tracing::warn!("no offers from {}: {e}", hex(&peer.key)),
                }
            }
            tokio::time::sleep(Duration::from_secs(minutes.saturating_mul(60))).await;
        }
    });
    Ok(host)
}

/// Copies the files offers name from the hosts that are there now.
async fn copy_files(
    transport: &IrohTransport,
    peers: &[Hop],
    gate: &Arc<FileGate>,
    store: &Arc<FolderFiles>,
) {
    let ask = gate.clone();
    let missing = tokio::task::spawn_blocking(move || ask.missing());
    let missing = missing.await.unwrap_or_default();
    if missing.is_empty() {
        return;
    }
    let mut there = Vec::new();
    for peer in peers {
        match Asking::from(transport, peer).await {
            Ok(from) => {
                from.close();
                there.push(peer.clone());
            }
            Err(e) => tracing::warn!("no files from {}: {e}", hex(&peer.key)),
        }
    }
    if there.is_empty() {
        return;
    }
    for (id, bytes) in missing {
        // The same room for its seller as if the seller brought it.
        let ask = gate.clone();
        let wanted = tokio::task::spawn_blocking(move || ask.wants(&id, Some(bytes)));
        if !wanted.await.unwrap_or(false) {
            continue;
        }
        let wish = Wish::whole(id, bytes, there.clone());
        // What is not whole by then goes on in the next round.
        match tokio::time::timeout(COPY_TIME, fetch(transport, &wish, store)).await {
            Ok(Ok(_)) => tracing::info!("file {} copied", hex(&id)),
            Ok(Err(e)) => tracing::debug!("file {} not copied: {e}", hex(&id)),
            Err(_) => tracing::debug!("file {} takes long", hex(&id)),
        }
    }
}

/// Gives the files of the folder, takes the ones offers name, and copies
/// those from other hosts. Ends with the program.
fn start_files(
    transport: &IrohTransport,
    settings: &FileSettings,
    market: Option<Arc<Market>>,
    blocked: BTreeSet<FileId>,
) -> Result<(), String> {
    let store = Arc::new(settings.open()?);
    let gate = Arc::new(FileGate::new(store.clone(), market, blocked));
    let peers = settings
        .copy_from
        .iter()
        .map(|f| HopFile::read(f))
        .collect::<Result<Vec<Hop>, _>>()?;
    let limits = settings.limits();
    tokio::spawn(serve_files(
        transport.clone(),
        store.clone(),
        gate.clone(),
        limits,
    ));
    let tidy = gate.clone();
    tokio::spawn(async move {
        loop {
            let tidy = tidy.clone();
            let _ = tokio::task::spawn_blocking(move || tidy.tidy()).await;
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    });
    if peers.is_empty() {
        return Ok(());
    }
    let transport = transport.clone();
    tokio::spawn(async move {
        loop {
            copy_files(&transport, &peers, &gate, &store).await;
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    });
    Ok(())
}

/// The hop of a host before it runs (for the `key` command): its key and
/// relays; direct addresses come once it runs.
///
/// # Errors
/// The key file cannot be read or made.
pub fn planned_hop(s: &Settings, make: bool) -> Result<Hop, String> {
    let secret = s.secret(make)?;
    let key = iroh::SecretKey::from_bytes(&secret).public();
    Ok(Hop {
        key: *key.as_bytes(),
        relays: s
            .relays
            .iter()
            .map(|r| r.parse::<iroh::RelayUrl>().map(|u| u.to_string()))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        direct: Vec::new(),
    })
}
