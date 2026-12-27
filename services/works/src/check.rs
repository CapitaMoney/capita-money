// SPDX-License-Identifier: AGPL-3.0-only
//! The check itself: which case, which file, what it is like.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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

/// A work that waits longer for its finding, because somebody could not be
/// asked, is written down again: it is still on its way.
const FRESH: Duration = Duration::from_secs(600);

const DAY: u64 = 86_400;
/// Answers from outside that are kept for the rest of the day, so that the
/// same question gets the same answer.
const ANSWERS: usize = 10_000;
/// Files whose prints for outside are kept; then it starts anew.
const KEPT: usize = 10_000;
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
    /// This seller brought too many files today that could not be read: this
    /// one was not looked at, and may be a good one.
    Tomorrow,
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
    /// rules of now, and their print for outside. What was remembered under
    /// others is read again.
    passed: Mutex<BTreeMap<ContentHash, Option<AcoustPrint>>>,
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
            .ok_or(Refusal::NoCase)?;
        let waits = case.stage == Stage::Checking;
        let held = if waits { None } else { self.held(&case) };
        if !waits && held.is_none() {
            return Err(Refusal::NoCase);
        }
        if capita_prints::hash(&file) != case.item {
            return Err(Refusal::OtherFile);
        }
        // also a file read before: the list grows
        if self.settings.forbidden.holds(&case.item.0) {
            return Err(Refusal::Forbidden);
        }
        // the answer once more, for whoever has the file: the app that lost
        // it, or the person who decides
        if let Some(line) = held {
            let alike = line.outside.first().map(|h| (h.mark(), h.alike));
            let (mark, alike) = alike.ok_or(Refusal::NoCase)?;
            let finding = Finding::Alike(mark);
            let (check, signature, transaction) =
                self.signed(number, &case, line.prints.digest(), finding);
            return Ok(Found {
                check,
                signature,
                alike: Some(alike),
                outside: line.outside.clone(),
                transaction,
                brought: true,
            });
        }
        let is_media = capita_prints::sound::is_media(&file);
        let (prints, sound) = self.read(&case, file)?;
        if prints.hash != case.item {
            return Err(Refusal::OtherFile);
        }
        if is_media {
            self.known_seller(&case, sound.as_ref())?;
        }
        let digest = prints.digest();
        let answered = self.answered(&prints.hash);
        let known = self.uncleared(&case, answered.clone().unwrap_or_default())?;
        let (mut finding, mut alike) = self.compare(&case, prints.clone(), known.clone())?;
        let mut outside = Vec::new();
        if finding == Finding::New {
            outside = known;
            if answered.is_none() {
                outside = self.ask(&prints, sound.as_ref())?;
                outside = self.uncleared(&case, outside)?;
                if !outside.is_empty() {
                    self.remember(&case, prints, true, outside.clone())?;
                }
            }
            if let Some(first) = outside.first() {
                finding = Finding::Alike(first.mark());
                alike = Some(first.alike);
            }
        }
        let (check, signature, transaction) = self.signed(number, &case, digest, finding);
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

    /// Whoever has shown no ID gets no finding for a sound or a film that no
    /// collection of others can be asked about: a known song would count as
    /// theirs, and there is no person to answer for it (ADR 0153). That holds
    /// also for one nobody here can hear, or that is silent or too short:
    /// else the way around the question would be a rare format.
    fn known_seller(&self, case: &Case, sound: Option<&AcoustPrint>) -> Result<(), Refusal> {
        let outside = &self.settings.outside;
        if sound.is_some_and(|s| outside.iter().any(|c| c.knows(Asked::Sound(s)))) {
            return Ok(());
        }
        let place = self.ledger.place(&case.seller, &case.item);
        if place.map_err(Refusal::Later)?.is_none() {
            return Ok(());
        }
        Err(if outside.iter().any(|c| c.hears()) {
            Refusal::Unreadable(
                "without an ID only sound that can be compared with known recordings".into(),
            )
        } else {
            Refusal::Later("without an ID no sound before known recordings can be asked".into())
        })
    }

    fn signed(
        &self,
        number: u64,
        case: &Case,
        prints: [u8; 32],
        finding: Finding,
    ) -> (Check, [u8; 64], String) {
        let check = Check {
            service: self.settings.service,
            case: number,
            item: case.item,
            prints,
            finding,
        };
        let bytes = check.bytes(&self.settings.audience);
        let signature = self.key.sign(&bytes).to_bytes();
        let transaction = transaction_hex(&check, &signature);
        (check, signature, transaction)
    }

    /// What was written down about a work that is held for its likeness to
    /// one in a collection of others.
    fn held(&self, case: &Case) -> Option<Arc<Line>> {
        let store = self.store();
        let line = store.last(&case.seller, &case.item)?;
        let mark = line.outside.first()?.mark();
        let its = match case.stage {
            Stage::Alike(earlier) => earlier == mark,
            Stage::Objected | Stage::Late { .. } => true,
            Stage::Checking
            | Stage::SameFile
            | Stage::Reported(_)
            | Stage::Disputed { .. }
            | Stage::Missed { .. } => false,
        };
        its.then(|| Arc::clone(line))
    }

    /// What the collections of others said about a file today.
    fn answered(&self, item: &ContentHash) -> Option<Vec<Hit>> {
        let today = (self.clock)().secs() / DAY;
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, hits) = answers.get(item).filter(|(d, _)| *d == today)?;
        Some(hits.clone())
    }

    /// Asks the collections of others about a work that is new here.
    fn ask(&self, prints: &Prints, sound: Option<&AcoustPrint>) -> Result<Vec<Hit>, Refusal> {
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
            let today = (self.clock)().secs() / DAY;
            let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
            answers.retain(|_, (day, _)| *day == today);
            if answers.len() < ANSWERS {
                answers.insert(prints.hash, (today, hits.clone()));
            }
        }
        Ok(hits)
    }

    /// Without the recordings this seller was asked about before and may
    /// sell: a work held for the same one stands in the registry now. The
    /// next edition of one's own song is not asked about again.
    fn uncleared(&self, case: &Case, mut hits: Vec<Hit>) -> Result<Vec<Hit>, Refusal> {
        if hits.is_empty() {
            return Ok(hits);
        }
        let before: Vec<Arc<Line>> = self
            .store()
            .of(case.seller)
            .filter(|l| l.item() != case.item && !l.outside.is_empty())
            .map(Arc::clone)
            .collect();
        for line in before {
            let same = |h: &Hit| {
                let one = |o: &Hit| o.source == h.source && o.id == h.id;
                line.outside.iter().any(one)
            };
            if hits.iter().any(same) {
                let entry = self.ledger.work(&line.item()).map_err(Refusal::Later)?;
                if entry.is_some_and(|e| e.seller == case.seller && !e.stolen) {
                    hits.retain(|h| !same(h));
                }
            }
        }
        Ok(hits)
    }

    fn remember(
        &self,
        case: &Case,
        prints: Prints,
        held: bool,
        outside: Vec<Hit>,
    ) -> Result<(), Refusal> {
        let line = Line {
            seller: case.seller,
            offered: case.offered,
            compared: (self.clock)(),
            prints,
            held,
            outside,
        };
        self.store().remember(line, FRESH).map_err(Refusal::Later)
    }

    /// Compares, and remembers the prints before anything signed leaves the
    /// house. Comparing goes on beside other checks; it counts only if no
    /// work was remembered meanwhile, so that two alike sent at once do not
    /// both count as new. `known`: what is alike outside, as far as it is
    /// known already.
    fn compare(
        &self,
        case: &Case,
        prints: Prints,
        known: Vec<Hit>,
    ) -> Result<(Finding, Option<Share>), Refusal> {
        let now = (self.clock)();
        let rules = &self.settings.rules;
        let mut near = Vec::new();
        let mut seen = 0;
        loop {
            let new: Vec<_> = self
                .store()
                .lines()
                .get(seen..)
                .unwrap_or_default()
                .to_vec();
            seen = seen.saturating_add(new.len());
            near.extend(
                new.into_iter()
                    .filter(|line| prints.matches(&line.prints, rules).is_some()),
            );
            near.retain(|line| {
                let store = self.store();
                let last = store.last(&line.seller, &line.item());
                last.is_some_and(|last| Arc::ptr_eq(last, line))
            });
            let mut works = Vec::new();
            for line in &near {
                works.extend(self.whose(line, now)?);
            }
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
            let new = finding == Finding::New;
            let line = Line {
                seller: case.seller,
                offered: case.offered,
                compared: now,
                prints,
                held: !new || !known.is_empty(),
                outside: if new { known } else { Vec::new() },
            };
            store.remember(line, FRESH).map_err(Refusal::Later)?;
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
        let before = passed().get(&case.item).cloned();
        let known = before.and_then(|sound| {
            let store = self.store();
            let line = store.lines().iter().find(|l| l.item() == case.item)?;
            Some((line.prints.clone(), sound))
        });
        if let Some(known) = known {
            return Ok(known);
        }
        let today = (self.clock)().secs() / DAY;
        let failures = || self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut failures = failures();
            failures.retain(|_, (day, _)| *day == today);
            if failures
                .get(&case.seller)
                .is_some_and(|(_, n)| *n >= FAILURES_PER_DAY)
            {
                return Err(Refusal::Tomorrow);
            }
        }
        let failed = |why: Refusal| {
            let mut failures = failures();
            let count = failures.entry(case.seller).or_insert((today, 0));
            count.1 = count.1.saturating_add(1);
            why
        };
        let read: Read = self
            .reader
            .read(file)
            .map_err(|e| failed(Refusal::Unreadable(e.0)))?;
        if read.inside.iter().any(|h| self.settings.forbidden.holds(h)) {
            return Err(failed(Refusal::Forbidden));
        }
        let mut passed = passed();
        if passed.len() >= KEPT {
            passed.clear();
        }
        passed.insert(case.item, read.sound.clone());
        Ok((read.prints, read.sound))
    }

    /// Whose a remembered work is now, says the ledger, and whether it was
    /// found stolen. `None`: it never came into the registry.
    fn whose(&self, line: &Line, now: Timestamp) -> Result<Option<Work<Prints>>, Refusal> {
        let item: ContentHash = line.item();
        Ok(match self.ledger.work(&item).map_err(Refusal::Later)? {
            Some(entry) => Some(line.work(entry.seller, entry.registered, entry.stolen)),
            None if !line.held
                && line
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
