// SPDX-License-Identifier: AGPL-3.0-only
//! Texts from device to device (rules diary 43, ADR 0041 and 0055): any
//! host or device that keeps a book of texts gives it to whoever asks, over
//! the same network as the chat.
//!
//! - **A protocol of its own** ([`crate::CONTENT_ALPN`]). The texts are
//!   public, so nobody shows a Capita identity to read them, and the
//!   connection carries nothing of the chat.
//! - **The bytes decide, not the place.** A package ([`Package::open`])
//!   counts only with a publisher's signature, a page only with the hash
//!   the package names. Who gives has checked them; who takes checks again.
//! - **Three questions**, one per stream: which books, a book's package, a
//!   page by its hash. Nothing can be written to another shelf.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capita_chat::reach::Hop;
use capita_signers::Signed;
use n0_future::time::timeout;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;

use crate::node::lock;
use crate::transport::{finish, read_frame, write_frame, Connection, Public, Transport};
use crate::NetError;

/// What a publisher signs: this tag, then the manifest's bytes.
pub const CONTENT_TAG: &str = "capita/content/v1\n";
/// Largest package (manifest and signature): some thousand pages.
pub const MAX_PACKAGE: usize = 512 * 1024;
/// Most books one shelf names.
pub const MAX_BOOKS: usize = 256;
/// Readers served at the same time; more are sent away.
const MAX_READERS: usize = 64;
/// Questions answered per connection.
const MAX_ASKS: usize = 1024;
/// How long a reader may take for one question, and be silent between two.
const ASK_TIME: Duration = Duration::from_secs(20);
/// How long a device waits for another one's answer.
const ANSWER_TIME: Duration = Duration::from_secs(15);

const ASK_BOOKS: u8 = 1;
const ASK_PACKAGE: u8 = 2;
const ASK_PAGE: u8 = 3;
/// Longest question: a kind and a book's name or a hash.
const MAX_ASK: usize = 128;
const HAVE_NOT: u8 = 0;
const HAVE: u8 = 1;

/// The SHA-256 a page is named by.
pub type PageHash = [u8; 32];

/// The rule values of texts (`content.*` of the rules file).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentRules {
    /// `content.publishers`: the keys whose packages count.
    pub publishers: Vec<[u8; 32]>,
    /// `content.needed`: how many different ones must have signed.
    pub needed: u32,
    /// `content.blocked`: pages and packages nobody gives or takes.
    pub blocked: BTreeSet<PageHash>,
    /// `content.page_bytes`: the largest page.
    pub page_bytes: usize,
}

/// A page as its package names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRef {
    /// Its name within the book.
    pub id: String,
    /// Its title.
    pub title: String,
    /// The hash of its bytes.
    pub sha256: PageHash,
    /// How many bytes.
    pub bytes: usize,
}

/// A checked package: one book in one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// The book.
    pub book: String,
    /// The language.
    pub lang: String,
    /// Rises with every change.
    pub version: u64,
    /// The pages in order.
    pub pages: Vec<PageRef>,
    /// The text as it travels: manifest, key, signature.
    pub text: String,
}

/// Nothing else may stand in it: what no signature covers is not passed on.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    manifest: String,
    key: String,
    sig: String,
    /// Signatures of further publishers (ADR 0102).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    more: Vec<Signed>,
}

#[derive(Deserialize)]
struct Manifest {
    v: u32,
    book: String,
    lang: String,
    version: u64,
    pages: Vec<ManifestPage>,
}

#[derive(Deserialize)]
struct ManifestPage {
    id: String,
    title: String,
    sha256: String,
    bytes: usize,
}

/// `N` bytes from lower-case hex, else nothing (as the app reads it).
#[must_use]
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => c.checked_sub(b'0'),
        b'a'..=b'f' => c.checked_sub(b'a').and_then(|d| d.checked_add(10)),
        _ => None,
    };
    let bytes = text.as_bytes();
    if bytes.len() != N.checked_mul(2)? {
        return None;
    }
    let mut out = [0u8; N];
    for (o, pair) in out.iter_mut().zip(bytes.chunks_exact(2)) {
        let [high, low] = pair else { return None };
        *o = digit(*high)?.checked_mul(16)?.checked_add(digit(*low)?)?;
    }
    Some(out)
}

/// Lower-case hex: the name of a page's file.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    let mut s = String::new();
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hash(bytes: &[u8]) -> PageHash {
    Sha256::digest(bytes).into()
}

/// A page's or book's name: a small letter, then small letters, digits, `-`.
fn is_name(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_lang(s: &str) -> bool {
    (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase())
}

/// The name a book in one language travels and is stored under.
fn name_of(book: &str, lang: &str) -> String {
    format!("{book}.{lang}")
}

/// Book and language of such a name; nothing else is ever looked up, so a
/// question cannot reach another file.
fn split_name(name: &str) -> Option<(&str, &str)> {
    let (book, lang) = name.split_once('.')?;
    (is_name(book) && is_lang(lang)).then_some((book, lang))
}

impl Package {
    /// Checks a package's text: a publisher's signature, not blocked, a
    /// well-formed manifest (the same checks as `app/core/content.js`).
    ///
    /// # Errors
    /// [`NetError::Malformed`] with what does not hold.
    pub fn open(text: &str, rules: &ContentRules) -> Result<Self, NetError> {
        /// The largest whole number JavaScript keeps exactly.
        const MAX_VERSION: u64 = (1 << 53) - 1;
        let bad = NetError::Malformed;
        if text.len() > MAX_PACKAGE {
            return Err(NetError::TooLarge);
        }
        let e: Envelope = serde_json::from_str(text).map_err(|_| bad("not a package"))?;
        let mut all = vec![Signed {
            key: e.key,
            sig: e.sig,
        }];
        all.extend(e.more);
        let mut counts =
            capita_signers::counting(CONTENT_TAG, &e.manifest, &all, &rules.publishers).into_iter();
        let enough = usize::try_from(rules.needed.max(1)).unwrap_or(usize::MAX);
        if counts.len() < enough {
            return Err(bad("not signed by enough publishers"));
        }
        let first = counts.next().ok_or(bad("package signature"))?;
        if rules.blocked.contains(&hash(e.manifest.as_bytes())) {
            return Err(bad("blocked"));
        }
        let m: Manifest = serde_json::from_str(&e.manifest).map_err(|_| bad("manifest"))?;
        // Passed on with the signatures that count, and nothing else.
        let more: Vec<Signed> = counts.collect();
        let text = if all.len() == 1 {
            text.to_owned()
        } else {
            serde_json::to_string(&Envelope {
                manifest: e.manifest,
                key: first.key,
                sig: first.sig,
                more,
            })
            .map_err(|_| bad("package"))?
        };
        if m.v != 1 || !is_name(&m.book) || !is_lang(&m.lang) {
            return Err(bad("manifest"));
        }
        if m.version == 0 || m.version > MAX_VERSION || m.pages.is_empty() {
            return Err(bad("manifest"));
        }
        let mut names = BTreeSet::new();
        let mut pages = Vec::with_capacity(m.pages.len());
        for p in m.pages {
            let title = p.title.encode_utf16().count();
            if !is_name(&p.id) || !names.insert(p.id.clone()) || !(1..=120).contains(&title) {
                return Err(bad("manifest page"));
            }
            if p.bytes == 0 || p.bytes > rules.page_bytes {
                return Err(bad("manifest page size"));
            }
            pages.push(PageRef {
                sha256: unhex(&p.sha256).ok_or(bad("manifest page hash"))?,
                id: p.id,
                title: p.title,
                bytes: p.bytes,
            });
        }
        Ok(Self {
            book: m.book,
            lang: m.lang,
            version: m.version,
            pages,
            text,
        })
    }
}

/// Where a host or device keeps books.
pub trait Shelf: Send + Sync + 'static {
    /// The names of its books, `<book>.<lang>`.
    fn books(&self) -> Vec<String>;
    /// The package of a book, as text.
    fn package(&self, book: &str, lang: &str) -> Option<String>;
    /// A page's bytes.
    fn page(&self, hash: &PageHash) -> Option<Vec<u8>>;
    /// Keeps a page.
    ///
    /// # Errors
    /// It cannot be written.
    fn put_page(&self, hash: &PageHash, bytes: &[u8]) -> Result<(), String>;
    /// Keeps a package; its pages are there already.
    ///
    /// # Errors
    /// It cannot be written.
    fn put_package(&self, package: &Package) -> Result<(), String>;
}

/// A shelf in memory (devices, tests).
#[derive(Debug, Default)]
pub struct MemoryShelf {
    packages: Mutex<BTreeMap<String, String>>,
    pages: Mutex<BTreeMap<PageHash, Vec<u8>>>,
}

impl Shelf for MemoryShelf {
    fn books(&self) -> Vec<String> {
        lock(&self.packages).keys().cloned().collect()
    }
    fn package(&self, book: &str, lang: &str) -> Option<String> {
        lock(&self.packages).get(&name_of(book, lang)).cloned()
    }
    fn page(&self, hash: &PageHash) -> Option<Vec<u8>> {
        lock(&self.pages).get(hash).cloned()
    }
    fn put_page(&self, hash: &PageHash, bytes: &[u8]) -> Result<(), String> {
        lock(&self.pages).insert(*hash, bytes.to_vec());
        Ok(())
    }
    fn put_package(&self, p: &Package) -> Result<(), String> {
        lock(&self.packages).insert(name_of(&p.book, &p.lang), p.text.clone());
        Ok(())
    }
}

/// A folder as every mirror has it (ADR 0041): `<book>.<lang>.json` and
/// each page under its hash. The same folder can stand on a web server.
#[cfg(feature = "fs")]
#[derive(Debug, Clone)]
pub struct FolderShelf {
    dir: std::path::PathBuf,
}

#[cfg(feature = "fs")]
impl FolderShelf {
    /// The shelf in `dir`; the folder is made if it is missing.
    ///
    /// # Errors
    /// It cannot be made.
    pub fn open(dir: std::path::PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self { dir })
    }

    /// A file of the folder, unless it is larger than anything it may hold.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        use std::io::Read as _;
        let limit = u64::try_from(MAX_PACKAGE).ok()?;
        let mut bytes = Vec::new();
        std::fs::File::open(self.dir.join(name))
            .ok()?
            .take(limit.checked_add(1)?)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= MAX_PACKAGE).then_some(bytes)
    }

    /// Written beside, then moved into place: a reader never sees half a file.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let beside = self.dir.join(format!("{name}.new"));
        std::fs::write(&beside, bytes)
            .and_then(|()| std::fs::rename(&beside, self.dir.join(name)))
            .map_err(|e| format!("{}: {e}", beside.display()))
    }
}

#[cfg(feature = "fs")]
impl Shelf for FolderShelf {
    fn books(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = dir
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".json").map(str::to_owned))
            .filter(|n| split_name(n).is_some())
            .collect();
        names.sort();
        names
    }
    fn package(&self, book: &str, lang: &str) -> Option<String> {
        let name = name_of(book, lang);
        split_name(&name)?;
        String::from_utf8(self.read(&format!("{name}.json"))?).ok()
    }
    fn page(&self, hash: &PageHash) -> Option<Vec<u8>> {
        self.read(&hex(hash))
    }
    fn put_page(&self, hash: &PageHash, bytes: &[u8]) -> Result<(), String> {
        self.write(&hex(hash), bytes)
    }
    fn put_package(&self, p: &Package) -> Result<(), String> {
        let name = name_of(&p.book, &p.lang);
        self.write(&format!("{name}.json"), p.text.as_bytes())
    }
}

/// The page of a shelf, if it is what its name says and not blocked.
fn right_page<S: Shelf>(shelf: &S, hash_: &PageHash, rules: &ContentRules) -> Option<Vec<u8>> {
    if rules.blocked.contains(hash_) {
        return None;
    }
    let bytes = shelf.page(hash_)?;
    (bytes.len() <= rules.page_bytes && hash(&bytes) == *hash_).then_some(bytes)
}

/// The package of a shelf, if it holds and is the book it is stored as.
fn right_package<S: Shelf>(
    shelf: &S,
    book: &str,
    lang: &str,
    rules: &ContentRules,
) -> Option<Package> {
    let p = Package::open(&shelf.package(book, lang)?, rules).ok()?;
    (p.book == book && p.lang == lang).then_some(p)
}

/// What a shelf answers to a question.
fn answer<S: Shelf>(ask: &[u8], shelf: &S, rules: &ContentRules) -> Option<Vec<u8>> {
    let (kind, what) = ask.split_first()?;
    match *kind {
        ASK_BOOKS => {
            let mut names = shelf.books();
            names.truncate(MAX_BOOKS);
            Some(names.join("\n").into_bytes())
        }
        ASK_PACKAGE => {
            let (book, lang) = split_name(core::str::from_utf8(what).ok()?)?;
            Some(right_package(shelf, book, lang, rules)?.text.into_bytes())
        }
        ASK_PAGE => right_page(shelf, &what.try_into().ok()?, rules),
        _ => None,
    }
}

/// Answers questions about `shelf` until the network is shut down.
pub async fn serve<T: Transport, S: Shelf>(transport: T, shelf: Arc<S>, rules: ContentRules) {
    let readers = Arc::new(Semaphore::new(MAX_READERS));
    let rules = Arc::new(rules);
    while let Some(conn) = transport.incoming_public(Public::Texts).await {
        let Ok(place) = readers.clone().try_acquire_owned() else {
            conn.close();
            continue;
        };
        let (shelf, rules) = (shelf.clone(), rules.clone());
        n0_future::task::spawn(async move {
            for _ in 0..MAX_ASKS {
                let one = async {
                    let (mut w, mut r) = conn.accept().await?;
                    let ask = read_frame(&mut r, MAX_ASK).await?;
                    let mut out = vec![HAVE_NOT];
                    if let Some(bytes) = answer(&ask, &*shelf, &rules) {
                        out = vec![HAVE];
                        out.extend_from_slice(&bytes);
                    }
                    write_frame(&mut w, &out).await?;
                    finish(&mut w).await;
                    Ok::<(), NetError>(())
                };
                if !matches!(timeout(ASK_TIME, one).await, Ok(Ok(()))) {
                    break;
                }
            }
            conn.close();
            drop(place);
        });
    }
}

/// One question to an open connection; nothing if the other side has it not.
async fn ask<C: Connection>(
    conn: &C,
    kind: u8,
    what: &[u8],
    max: usize,
) -> Result<Option<Vec<u8>>, NetError> {
    let mut question = vec![kind];
    question.extend_from_slice(what);
    let one = async {
        let (mut w, mut r) = conn.open().await?;
        write_frame(&mut w, &question).await?;
        finish(&mut w).await;
        read_frame(&mut r, max.saturating_add(1)).await
    };
    let answer = timeout(ANSWER_TIME, one)
        .await
        .map_err(|_| NetError::Timeout)??;
    Ok(match answer.split_first() {
        Some((&HAVE, bytes)) => Some(bytes.to_vec()),
        _ => None,
    })
}

/// A peer that is being read from.
#[derive(Debug)]
pub struct Reading<C> {
    conn: C,
}

impl<C: Connection> Reading<C> {
    /// Reaches `peer` for its texts.
    ///
    /// # Errors
    /// It is not there, or keeps no texts.
    pub async fn from<T: Transport<Conn = C>>(transport: &T, peer: &Hop) -> Result<Self, NetError> {
        let conn = timeout(ANSWER_TIME, transport.dial_public(peer, Public::Texts))
            .await
            .map_err(|_| NetError::Timeout)??;
        Ok(Self { conn })
    }

    /// The names of its books; what is no name is left out.
    ///
    /// # Errors
    /// It stopped answering.
    pub async fn books(&self) -> Result<Vec<String>, NetError> {
        let bytes = ask(&self.conn, ASK_BOOKS, &[], MAX_PACKAGE).await?;
        let text = String::from_utf8(bytes.unwrap_or_default())
            .map_err(|_| NetError::Malformed("books"))?;
        Ok(text
            .lines()
            .filter(|n| split_name(n).is_some())
            .take(MAX_BOOKS)
            .map(str::to_owned)
            .collect())
    }

    /// Its package of a book, checked; nothing if it has none.
    ///
    /// # Errors
    /// It stopped answering, or what it sent does not hold.
    pub async fn package(
        &self,
        book: &str,
        lang: &str,
        rules: &ContentRules,
    ) -> Result<Option<Package>, NetError> {
        let name = name_of(book, lang);
        let Some(bytes) = ask(&self.conn, ASK_PACKAGE, name.as_bytes(), MAX_PACKAGE).await? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes).map_err(|_| NetError::Malformed("package"))?;
        let p = Package::open(&text, rules)?;
        if p.book != book || p.lang != lang {
            return Err(NetError::Malformed("another book"));
        }
        Ok(Some(p))
    }

    /// The page its package names, checked; nothing if it has it not.
    ///
    /// # Errors
    /// It stopped answering, or sent other bytes.
    pub async fn page(
        &self,
        page: &PageRef,
        rules: &ContentRules,
    ) -> Result<Option<Vec<u8>>, NetError> {
        if rules.blocked.contains(&page.sha256) || page.bytes > rules.page_bytes {
            return Ok(None);
        }
        let Some(bytes) = ask(&self.conn, ASK_PAGE, &page.sha256, page.bytes).await? else {
            return Ok(None);
        };
        if bytes.len() != page.bytes || hash(&bytes) != page.sha256 {
            return Err(NetError::Malformed("another page"));
        }
        Ok(Some(bytes))
    }
}

/// Brings `shelf` up to date with one peer: every book it has in a higher
/// version, pages first, then the package – the shelf never names a page it
/// does not hold. Answers how many books changed.
///
/// # Errors
/// The peer is not there or stopped answering, or the shelf cannot be
/// written. Books taken before stay.
pub async fn copy_from<T: Transport, S: Shelf>(
    transport: &T,
    peer: &Hop,
    shelf: &S,
    rules: &ContentRules,
) -> Result<usize, NetError> {
    let from = Reading::from(transport, peer).await?;
    let done = copy_books(&from, shelf, rules).await;
    from.conn.close();
    done
}

async fn copy_books<C: Connection, S: Shelf>(
    from: &Reading<C>,
    shelf: &S,
    rules: &ContentRules,
) -> Result<usize, NetError> {
    let mut changed: usize = 0;
    for name in from.books().await? {
        let Some((book, lang)) = split_name(&name) else {
            continue;
        };
        let theirs = match from.package(book, lang, rules).await {
            Ok(Some(p)) => p,
            // One bad book does not keep the others away.
            Ok(None) | Err(NetError::Malformed(_)) => continue,
            Err(e) => return Err(e),
        };
        let ours = right_package(shelf, book, lang, rules).map_or(0, |p| p.version);
        if theirs.version <= ours {
            continue;
        }
        if take_pages(from, &theirs, shelf, rules).await? {
            shelf.put_package(&theirs).map_err(NetError::Transport)?;
            changed = changed.saturating_add(1);
        }
    }
    Ok(changed)
}

/// Takes the pages of `package` the shelf has not; answers whether it has
/// all of them now (but for blocked ones, which nobody shows).
async fn take_pages<C: Connection, S: Shelf>(
    from: &Reading<C>,
    package: &Package,
    shelf: &S,
    rules: &ContentRules,
) -> Result<bool, NetError> {
    for page in &package.pages {
        if rules.blocked.contains(&page.sha256) || right_page(shelf, &page.sha256, rules).is_some()
        {
            continue;
        }
        match from.page(page, rules).await {
            Ok(Some(bytes)) => shelf
                .put_page(&page.sha256, &bytes)
                .map_err(NetError::Transport)?,
            Ok(None) | Err(NetError::Malformed(_)) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}
