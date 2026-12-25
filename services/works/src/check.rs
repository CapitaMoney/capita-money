// SPDX-License-Identifier: AGPL-3.0-only
//! The check itself: which case, which file, what it is like.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use capita_core::types::{AccountId, Duration, Share, Timestamp};
use capita_goods::case::{Case, Check, Finding, Stage};
use capita_goods::fingerprint::ContentHash;
use capita_goods::registry::{judge, Decision, Match, Print, Work};
use capita_goods::GoodsParams;
use capita_prints::{AcoustPrint, Prints};
use capita_safe::forbidden::Forbidden;
use ed25519_dalek::{Signer, SigningKey};

use crate::chain::{transaction_hex, Ledger};
use crate::outside::{Asked, Hit, Outside};
use crate::reader::{Read, Reader};
use crate::store::{Line, Store};

/// So long a finding may be on its way to the ledger: until then a work the
/// ledger does not have yet counts as its seller's.
const ON_ITS_WAY: Duration = Duration::from_secs(3_600);

const DAY: u64 = 86_400;
/// Answers from outside that are kept for the rest of the day, so that the
/// same question gets the same answer.
const ANSWERS: usize = 10_000;
/// Files of one seller a day that may turn out unreadable.
pub const FAILURES_PER_DAY: u8 = 5;

/// Why there is no finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No such case, or it waits for no check.
    NoCase,
    /// Not the file that was offered.
    OtherFile,
    /// A file on the list of forbidden ones, or one is packed in it.
    Forbidden,
    /// The file cannot be read, or is not safe to pass on.
    Unreadable(String),
    /// The ledger or the memory of the service cannot be reached.
    Later(String),
}

/// A finding, signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// What the ledger gets.
    pub check: Check,
    /// The signature of the service.
    pub signature: [u8; 64],
    /// How much alike, for the seller to read.
    pub alike: Option<Share>,
    /// What it is like in the collections of others. Then the work is held
    /// as „alike", and `check.finding` names the first of these.
    pub outside: Vec<Hit>,
    /// The transaction that brings it, for the app to bring as well.
    pub transaction: String,
    /// Whether a node has taken it.
    pub brought: bool,
}

/// Who the service is and what it goes by.
pub struct Settings {
    /// The hash of the first block of the chain.
    pub audience: [u8; 32],
    /// Its number on the ledger's list.
    pub service: u32,
    /// The goods rules.
    pub rules: GoodsParams,
    /// Files nobody may pass on (ADR 0161).
    pub forbidden: Box<dyn Forbidden + Send + Sync>,
    /// Collections of others that are asked about new works (ADR 0162).
    pub outside: Vec<Box<dyn Outside + Send + Sync>>,
}

/// The checking service.
pub struct Checker<L, R> {
    settings: Settings,
    key: SigningKey,
    ledger: L,
    reader: R,
    store: Mutex<Store>,
    /// Files read since the service started, thus with the list and the
    /// rules of now. What was remembered under others is read again.
    passed: Mutex<BTreeSet<ContentHash>>,
    /// Per seller: the day and the files that could not be read on it.
    failures: Mutex<BTreeMap<AccountId, (u64, u8)>>,
    /// Per file: the day and what is alike outside.
    answers: Mutex<BTreeMap<ContentHash, (u64, Vec<Hit>)>>,
    clock: fn() -> Timestamp,
}

impl<L: Ledger, R: Reader> Checker<L, R> {
    /// A service with its key, ledger, reader and memory.
    pub fn new(
        settings: Settings,
        seed: &[u8; 32],
        ledger: L,
        reader: R,
        store: Store,
        clock: fn() -> Timestamp,
    ) -> Self {
        Self {
            settings,
            key: SigningKey::from_bytes(seed),
            ledger,
            reader,
            store: Mutex::new(store),
            passed: Mutex::default(),
            failures: Mutex::default(),
            answers: Mutex::default(),
            clock,
        }
    }

    /// The public key the ledger lists.
    #[must_use]
    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// Its number on the ledger's list.
    #[must_use]
    pub const fn number(&self) -> u32 {
        self.settings.service
    }

    /// Compares the file of a case with every earlier work.
    ///
    /// The same file again gives the same answer while the case waits, so a
    /// lost answer costs nothing.
    ///
    /// # Errors
    /// See [`Refusal`].
    pub fn check(&self, number: u64, file: Vec<u8>) -> Result<Found, Refusal> {
        // Cheap questions first: anybody can send a file.
        let case = self
            .ledger
            .case(number)
            .map_err(Refusal::Later)?
            .filter(|c| c.stage == Stage::Checking)
            .ok_or(Refusal::NoCase)?;
        if capita_prints::hash(&file) != case.item {
            return Err(Refusal::OtherFile);
        }
        // also a file read before: the list grows
        if self.settings.forbidden.holds(&case.item.0) {
            return Err(Refusal::Forbidden);
        }
        let (prints, sound) = self.read(&case, file)?;
        if prints.hash != case.item {
            return Err(Refusal::OtherFile);
        }
        let digest = prints.digest();
        let (mut finding, mut alike) = self.compare(&case, prints.clone())?;
        let mut outside = Vec::new();
        if finding == Finding::New {
            outside = self.outside(&prints, sound.as_ref())?;
            if let Some(first) = outside.first() {
                finding = Finding::Alike(first.mark());
                alike = Some(first.alike);
            }
        }
        let check = Check {
            service: self.settings.service,
            case: number,
            item: case.item,
            prints: digest,
            finding,
        };
        let signature = self
            .key
            .sign(&check.bytes(&self.settings.audience))
            .to_bytes();
        let transaction = transaction_hex(&check, &signature);
        let brought = match self.ledger.bring(&transaction) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("capita-works: case {number} not brought: {e}");
                false
            }
        };
        Ok(Found {
            check,
            signature,
            alike,
            outside,
            transaction,
            brought,
        })
    }

    /// Asks the collections of others about a work that is new here.
    fn outside(&self, prints: &Prints, sound: Option<&AcoustPrint>) -> Result<Vec<Hit>, Refusal> {
        let today = (self.clock)().secs() / DAY;
        let answers = || self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, hits)) = answers().get(&prints.hash).filter(|(d, _)| *d == today) {
            return Ok(hits.clone());
        }
        let questions = [
            sound.map(Asked::Sound),
            prints.image.as_ref().map(Asked::Picture),
            prints.text.as_ref().map(Asked::Text),
        ];
        let (mut hits, mut asked) = (Vec::new(), false);
        for question in questions.into_iter().flatten() {
            for collection in self.settings.outside.iter().filter(|c| c.knows(question)) {
                asked = true;
                hits.extend(collection.ask(question).map_err(Refusal::Later)?);
            }
        }
        if asked {
            hits.sort_by_key(|h| std::cmp::Reverse(h.alike));
            let mut answers = answers();
            answers.retain(|_, (day, _)| *day == today);
            if answers.len() < ANSWERS {
                answers.insert(prints.hash, (today, hits.clone()));
            }
        }
        Ok(hits)
    }

    /// Compares, and remembers the prints before anything signed leaves the
    /// house. Comparing goes on beside other checks; it counts only if no
    /// work was remembered meanwhile, so that two alike sent at once do not
    /// both count as new.
    fn compare(&self, case: &Case, prints: Prints) -> Result<(Finding, Option<Share>), Refusal> {
        let now = (self.clock)();
        let rules = &self.settings.rules;
        let mut works = Vec::new();
        let mut seen = 0;
        loop {
            let new: Vec<_> = self
                .store()
                .lines()
                .get(seen..)
                .unwrap_or_default()
                .to_vec();
            for line in &new {
                if prints.matches(&line.prints, rules).is_some() {
                    works.extend(self.whose(line, now)?);
                }
            }
            seen = seen.saturating_add(new.len());
            let (finding, alike) = match judge(rules, &prints, &case.seller, &works) {
                Decision::Register | Decision::AlreadyYours(_) => (Finding::New, None),
                Decision::Hold { earlier, why } => (
                    Finding::Alike(earlier.print.hash),
                    match why {
                        Match::SameFile => Some(Share::ONE),
                        Match::Similar(share) => Some(share),
                    },
                ),
            };
            let mut store = self.store();
            if store.lines().len() != seen {
                continue;
            }
            store
                .remember(Line {
                    seller: case.seller,
                    offered: case.offered,
                    compared: now,
                    prints,
                })
                .map_err(Refusal::Later)?;
            return Ok((finding, alike));
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The prints of a file, read once in the life of the service. A file
    /// that cannot be read may cost minutes: each seller has
    /// [`FAILURES_PER_DAY`].
    fn read(&self, case: &Case, file: Vec<u8>) -> Result<(Prints, Option<AcoustPrint>), Refusal> {
        let passed = || self.passed.lock().unwrap_or_else(PoisonError::into_inner);
        let before = passed().contains(&case.item);
        let known = self
            .store()
            .lines()
            .iter()
            .find(|line| before && line.item() == case.item)
            .map(|line| line.prints.clone());
        let today = (self.clock)().secs() / DAY;
        if let Some(prints) = known {
            // the print for outside is not kept: a sound whose answer is
            // not there yet is read again
            let answered = || {
                let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
                answers.get(&prints.hash).is_some_and(|(d, _)| *d == today)
            };
            if prints.sound.is_none() || !self.reader.wants_sound() || answered() {
                return Ok((prints, None));
            }
        }
        let failures = || self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut failures = failures();
            failures.retain(|_, (day, _)| *day == today);
            if failures
                .get(&case.seller)
                .is_some_and(|(_, n)| *n >= FAILURES_PER_DAY)
            {
                return Err(Refusal::Unreadable(
                    "too many files that could not be read; try again tomorrow".into(),
                ));
            }
        }
        let read: Read = self.reader.read(file).map_err(|e| {
            let mut failures = failures();
            let count = failures.entry(case.seller).or_insert((today, 0));
            count.1 = count.1.saturating_add(1);
            why
        };
        let read = self
            .reader
            .read(file)
            .map_err(|e| failed(Refusal::Unreadable(e.0)))?;
        if read.inside.iter().any(|h| self.settings.forbidden.holds(h)) {
            return Err(failed(Refusal::Forbidden));
        }
        passed().insert(case.item);
        Ok((read.prints, read.sound))
    }

    /// Whose a remembered work is now, says the ledger, and whether it was
    /// found stolen. `None`: it never came into the registry.
    fn whose(&self, line: &Line, now: Timestamp) -> Result<Option<Work<Prints>>, Refusal> {
        let item: ContentHash = line.item();
        Ok(match self.ledger.work(&item).map_err(Refusal::Later)? {
            Some(entry) => Some(line.work(entry.seller, entry.registered, entry.stolen)),
            None if line
                .compared
                .checked_add(ON_ITS_WAY)
                .is_ok_and(|until| now < until) =>
            {
                Some(line.work(line.seller, line.offered, false))
            }
            None => None,
        })
    }
}
