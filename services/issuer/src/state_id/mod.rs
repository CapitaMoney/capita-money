// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Checks by what a state has checked already (`docs/adr/0103-state-id.md`,
//! ways `eid-de` and `eudi` of ADR 0021): the EU wallet ([`wallet`]) and
//! the German online identity card ([`card`]). Both give name and date of
//! birth, as the chip of a passport does, and the claim is made in the same
//! way. Off until the rules switch it on (`verification.state_id`).
//!
//! 1. `POST /v1/state-id/start` – the account asks, with its own signature;
//!    answers a name for the check and the address that opens wallet or
//!    `AusweisApp`.
//! 2. Those speak to this service at addresses only they are told.
//! 3. The browser of whoever agreed comes back to the app with a word that
//!    counts once ([`Coming`]).
//! 4. `POST /v1/state-id/result` – the app shows the word and gets its claim.
//!
//! The word is what keeps identities from being stolen: somebody could send
//! the address of step 1 to another person, who agrees in good faith – but
//! the word then arrives on that person's device, not on the sender's.
//!
//! Nothing is kept: open checks live in memory, for minutes.

pub mod card;
pub mod keys;
pub mod mdoc;
pub mod sd_jwt;
pub mod status;
pub mod wallet;
pub mod xml;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use capita_person_key::canonical::{Date, Name};
use serde::Deserialize;
use serde_json::Value;

use crate::hex;
use crate::issue::Person;
use card::{Card, CardConfig};
use wallet::{Asker, Question, WalletConfig};

/// The kind of the credential, as text and as binary data (PID rulebook).
pub const VCT: &str = "urn:eudi:pid:1";
/// The same as document type; also the name of its statements' space.
pub const DOCTYPE: &str = "eu.europa.ec.eudi.pid.1";
/// How long a person has, in seconds.
pub const OPEN_SECS: u64 = 15 * 60;
/// Before the bytes an account signs to open a check.
pub const START_TAG: &[u8] = b"capita/state-id-start/v1";
/// Most open checks at a time.
const MOST_OPEN: usize = 10_000;

/// Which of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// The EU wallet on this phone.
    Wallet,
    /// The German card with the `AusweisApp` on this phone.
    CardPhone,
    /// The same on a computer.
    CardComputer,
}

impl Kind {
    /// The kind of proof a claim is remembered with.
    #[must_use]
    pub const fn proof(self) -> &'static str {
        match self {
            Self::Wallet => "eudi-pid",
            Self::CardPhone | Self::CardComputer => "eid",
        }
    }
}

/// What a credential is measured by.
pub struct Asked<'a> {
    /// Name of this service towards wallets.
    pub client: &'a str,
    /// The random number of the question.
    pub nonce: &'a str,
    /// Name of the key the answer is encrypted for.
    pub thumbprint: &'a [u8; 32],
    /// Where the answer goes.
    pub answer_to: &'a str,
    /// Seconds since 1970.
    pub now: u64,
}

/// What a state said about a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    /// Family name.
    pub family: String,
    /// Given names.
    pub given: String,
    /// `YYYY-MM-DD`.
    pub born: String,
    /// Where to look whether it was taken back.
    pub status: Option<Value>,
    /// From its beginning to its end, in seconds, if it names both.
    pub lives: Option<u64>,
}

/// Why a check brings nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// Not in the agreed form; what is wrong.
    Broken(&'static str),
    /// Not signed by a state known here.
    Issuer,
    /// Another credential than the personal data of a state.
    Kind,
    /// Expired, or not valid yet.
    Expired,
    /// Taken back.
    Revoked,
    /// Not the word of the person's own device for this question.
    Binding,
    /// Name or date of birth is missing.
    Missing,
    /// The date of birth is not a whole one.
    Birthday,
    /// The name is not in Latin letters throughout.
    Letters,
    /// The person said no.
    Declined,
    /// Not now: why, for the operator.
    Later(String),
}

impl Claims {
    /// The person, written as every other check writes them.
    ///
    /// # Errors
    /// A date that is none, or a name with other letters: another person
    /// key would come out than from the passport (ADR 0059).
    pub fn person(&self) -> Result<Person, Unfit> {
        let name = |text: &str| crate::didit::latin(text).ok_or(Unfit::Letters);
        Ok(Person::NameBirthdate {
            name: Name {
                family: name(&self.family)?,
                given: name(&self.given)?,
            },
            born: Date::parse(&self.born).map_err(|_| Unfit::Birthday)?,
            place_of_birth: None,
        })
    }
}

/// Where a check stands.
enum Stage {
    /// Opened; nobody has answered.
    Asked,
    /// Being asked elsewhere: whoever else comes now gets nothing.
    Busy,
    /// Card: the `AusweisApp` has the token; the session at the eID server
    /// and how often it was asked.
    Reading(String, u32),
    /// Wallet: all good, but the list of revoked ones could not be read.
    Unlisted(Claims),
    /// The state's word is here.
    Said(Result<Person, Unfit>),
}

/// One check.
struct Check {
    account: [u8; 32],
    kind: Kind,
    since: u64,
    /// In the addresses wallet and `AusweisApp` are given.
    path: String,
    /// In the address the browser comes back to; the card's only.
    back: String,
    /// The word that counts once the browser has come back.
    word: String,
    /// Whether it has.
    returned: bool,
    question: Option<Question>,
    stage: Stage,
}

/// Where the browser goes: an address of the app with the word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coming(pub String);

/// Both ways and the open checks.
pub struct StateId {
    wallet: Option<(Asker, String)>,
    card: Option<(Card, String, String)>,
    open: Arc<Mutex<Checks>>,
    most: usize,
}

type Checks = BTreeMap<String, Check>;

fn open_ones(all: &Mutex<Checks>, now: u64) -> MutexGuard<'_, Checks> {
    let mut all = all
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|_, c| now.saturating_sub(c.since) < OPEN_SECS);
    all
}

/// Forgets what is over also when nobody comes any more: names must not lie
/// in memory until the next visitor.
fn sweep(all: &Arc<Mutex<Checks>>) {
    let all = Arc::downgrade(all);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
        let Some(all) = all.upgrade() else { return };
        drop(open_ones(&all, crate::http::now()));
    });
}

fn random() -> Result<String, Unfit> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Unfit::Later(e.to_string()))?;
    Ok(hex(&bytes))
}

/// Whether both are the same, without telling by the time how far.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && openssl::memcmp::eq(a.as_bytes(), b.as_bytes())
}

impl StateId {
    /// From the configuration; `None` if it names neither.
    ///
    /// # Errors
    /// What is missing or does not fit.
    pub fn load(
        wallet: Option<&WalletConfig>,
        card: Option<&CardConfig>,
    ) -> Result<Option<Self>, String> {
        if wallet.is_none() && card.is_none() {
            return Ok(None);
        }
        for address in wallet
            .iter()
            .flat_map(|w| [&w.url, &w.app])
            .chain(card.iter().flat_map(|c| [&c.url, &c.app]))
        {
            if !address.starts_with("https://") || address.contains(['#', '"', '<', ' ']) {
                return Err(format!(
                    "[checks.wallet], [checks.eid]: {address} is no https address"
                ));
            }
        }
        let ids = Self::new(
            wallet
                .map(|w| Asker::load(w).map(|a| (a, w.app.clone())))
                .transpose()?,
            card.map(|c| Card::load(c).map(|s| (s, c.url.clone(), c.app.clone())))
                .transpose()?,
        );
        sweep(&ids.open);
        Ok(Some(ids))
    }

    /// From its parts: a wallet's asker and the app's address; an eID
    /// server, this service's address and the app's.
    #[must_use]
    pub fn new(wallet: Option<(Asker, String)>, card: Option<(Card, String, String)>) -> Self {
        Self {
            wallet,
            card,
            open: Arc::default(),
            most: MOST_OPEN,
        }
    }

    /// With another number of checks open at a time.
    #[must_use]
    pub const fn at_most(mut self, most: usize) -> Self {
        self.most = most;
        self
    }

    /// The names of the ways that are on, for the app.
    #[must_use]
    pub fn ways(&self) -> Vec<&'static str> {
        let wallet = self.wallet.is_some().then_some("eudi");
        let card = self.card.is_some().then_some("eid-de");
        wallet.into_iter().chain(card).collect()
    }

    /// The sites whose passkeys may ask: the app's.
    #[must_use]
    pub fn sites(&self) -> Vec<String> {
        let apps = self.wallet.iter().map(|w| &w.1);
        apps.chain(self.card.iter().map(|c| &c.2))
            .map(|app| app.split('/').take(3).collect::<Vec<_>>().join("/"))
            .collect()
    }

    /// The checks still open; the others are forgotten.
    fn checks(&self, now: u64) -> MutexGuard<'_, Checks> {
        open_ones(&self.open, now)
    }

    /// How many are open.
    #[must_use]
    pub fn count(&self, now: u64) -> usize {
        self.checks(now).len()
    }

    /// Opens a check for `account`; an older one of the same account ends.
    /// Answers its name and the address that opens wallet or `AusweisApp`.
    ///
    /// # Errors
    /// This way is off, or too many are open.
    pub fn start(
        &self,
        account: [u8; 32],
        kind: Kind,
        now: u64,
    ) -> Result<(String, String), Unfit> {
        let (name, path, back, word) = (random()?, random()?, random()?, random()?);
        let off = Unfit::Broken("this way is off");
        let (link, question) = match kind {
            Kind::Wallet => {
                let (asker, _) = self.wallet.as_ref().ok_or(off)?;
                (
                    asker.link(&path),
                    Some(Question::new().map_err(Unfit::Later)?),
                )
            }
            Kind::CardPhone | Kind::CardComputer => {
                let (_, url, _) = self.card.as_ref().ok_or(off)?;
                let token = format!("{url}/v1/eid/token/{path}");
                (card::link(&token, kind == Kind::CardPhone), None)
            }
        };
        let mut checks = self.checks(now);
        checks.retain(|_, c| c.account != account);
        if checks.len() >= self.most {
            // Accounts cost nothing, so anybody can open many. The oldest
            // one without a good answer goes, not the one who comes now.
            let oldest = checks
                .iter()
                .filter(|(_, c)| matches!(c.stage, Stage::Asked | Stage::Said(Err(_))))
                .min_by_key(|(_, c)| c.since)
                .map(|(name, _)| name.clone())
                .ok_or(Unfit::Later("too many open checks".into()))?;
            checks.remove(&oldest);
        }
        checks.insert(
            name.clone(),
            Check {
                account,
                kind,
                since: now,
                path,
                back,
                word,
                returned: false,
                question,
                stage: Stage::Asked,
            },
        );
        Ok((name, link))
    }

    fn with<T>(
        &self,
        now: u64,
        which: impl Fn(&Check) -> bool,
        then: impl FnOnce(&mut Check) -> Option<T>,
    ) -> Option<T> {
        let mut checks = self.checks(now);
        let found = checks.values_mut().find(|c| which(c))?;
        then(found)
    }

    /// The wallet fetches the question. `None`: there is none.
    #[must_use]
    pub fn question(&self, path: &str, wallet_nonce: Option<&str>, now: u64) -> Option<String> {
        let (asker, _) = self.wallet.as_ref()?;
        self.with(
            now,
            |c| same(&c.path, path),
            |c| match (&c.stage, &c.question) {
                (Stage::Asked, Some(q)) => asker.question(path, q, wallet_nonce).ok(),
                _ => None,
            },
        )
    }

    /// The wallet answers: `sealed`, or `None` if the person said no.
    /// `None`: this is no answer to an open question. Of several answers
    /// the first one that can be opened counts.
    #[must_use]
    pub fn answer(&self, path: &str, sealed: Option<&str>, now: u64) -> Option<Coming> {
        let (asker, app) = self.wallet.as_ref()?;
        // Taken out: looking at the answer may take a while.
        let (question, answer) = self.with(
            now,
            |c| same(&c.path, path),
            |c| {
                if !matches!(c.stage, Stage::Asked) {
                    return None;
                }
                let answer = match sealed {
                    Some(sealed) => Some(c.question.as_ref()?.open(sealed)?),
                    None => None,
                };
                Some((c.question.take()?, answer))
            },
        )?;
        let said = answer
            .ok_or(Unfit::Declined)
            .and_then(|answer| asker.person(path, &question, &answer, now))
            .map_or_else(
                |why| Stage::Said(Err(why)),
                |claims| listed(asker, claims, now),
            );
        self.with(
            now,
            |c| same(&c.path, path),
            |c| {
                c.stage = said;
                c.returned = true;
                Some(Coming(format!("{app}#state-id={}", c.word)))
            },
        )
    }

    /// The `AusweisApp` fetches its token: once, if there is one.
    ///
    /// # Errors
    /// The eID server opens no session.
    pub fn token(&self, path: &str, now: u64) -> Result<Option<String>, Unfit> {
        let Some((card, url, _)) = &self.card else {
            return Ok(None);
        };
        // Claimed first: of two that ask at once only one gets a session.
        let claimed = self.with(
            now,
            |c| c.question.is_none() && same(&c.path, path),
            |c| {
                let fresh = c.kind != Kind::Wallet && matches!(c.stage, Stage::Asked);
                fresh.then(|| {
                    c.stage = Stage::Busy;
                    c.back.clone()
                })
            },
        );
        let Some(back) = claimed else {
            return Ok(None);
        };
        let session = card.open(now);
        self.with(
            now,
            |c| same(&c.path, path),
            |c| {
                c.stage = session.as_ref().map_or(Stage::Asked, |session| {
                    Stage::Reading(session.id.clone(), 0)
                });
                Some(())
            },
        );
        let session = session?;
        Ok(Some(Card::token(
            &session,
            &format!("{url}/v1/eid/back/{back}"),
        )))
    }

    /// The browser comes back from the card: once. `fine`: whether the
    /// `AusweisApp` says it went well. Before the word is given out, the eID
    /// server has to have read a card: whoever only fetched the token and
    /// comes here with what it says ends the check.
    ///
    /// # Errors
    /// [`Unfit::Later`]: the eID server does not answer; come again.
    pub fn back(&self, back: &str, fine: bool, now: u64) -> Result<Option<Coming>, Unfit> {
        let Some((card, _, app)) = &self.card else {
            return Ok(None);
        };
        let this = |c: &Check| c.kind != Kind::Wallet && same(&c.back, back);
        let reading = self.with(now, this, |c| {
            let Stage::Reading(session, count) = &c.stage else {
                return None;
            };
            let session = (session.clone(), count.saturating_add(1));
            c.stage = Stage::Busy;
            Some(session)
        });
        let Some((session, count)) = reading else {
            return Ok(None);
        };
        let said = if fine {
            match card.result(&session, count, now) {
                Ok(Some(claims)) => claims.person(),
                Ok(None) => Err(Unfit::Declined),
                Err(why) => Err(why),
            }
        } else {
            Err(Unfit::Declined)
        };
        if let Err(Unfit::Later(why)) = said {
            self.with(now, this, |c| {
                c.stage = Stage::Reading(session, count);
                Some(())
            });
            return Err(Unfit::Later(why));
        }
        Ok(self.with(now, this, |c| {
            c.stage = Stage::Said(said);
            c.returned = true;
            Some(Coming(format!("{app}#state-id={}", c.word)))
        }))
    }

    /// The app asks how the check `name` of its `account` ended and shows
    /// the word its browser came back with. The answer stays until the
    /// check's time is over: a lost one can be asked for again.
    ///
    /// # Errors
    /// [`Unfit::Binding`] for another account or word, or a check that is
    /// over; else why the check brings nothing.
    pub fn result(
        &self,
        name: &str,
        account: &[u8; 32],
        word: &str,
        now: u64,
    ) -> Result<(Kind, Person), Unfit> {
        let look = |check: &Check| match &check.stage {
            Stage::Said(said) => Ok(said.clone().map(|p| (check.kind, p))),
            Stage::Unlisted(claims) => Err(claims.clone()),
            Stage::Asked | Stage::Busy | Stage::Reading(..) => Ok(Err(Unfit::Binding)),
        };
        let claims = match self
            .checks(now)
            .get(name)
            .filter(|c| c.returned && c.account == *account && same(&c.word, word))
            .map(look)
            .ok_or(Unfit::Binding)?
        {
            Ok(said) => return said,
            Err(claims) => claims,
        };
        // The list could not be read before: again, without the table.
        let (asker, _) = self.wallet.as_ref().ok_or(Unfit::Binding)?;
        if let Err(why) = asker.stands(&claims, now) {
            if !matches!(why, Unfit::Later(_)) {
                self.say(name, Err(why.clone()), now);
            }
            return Err(why);
        }
        let person = claims.person();
        self.say(name, person.clone(), now);
        person.map(|p| (Kind::Wallet, p))
    }

    /// Writes down how a check ended, if that is still open.
    fn say(&self, name: &str, said: Result<Person, Unfit>, now: u64) {
        if let Some(check) = self.checks(now).get_mut(name) {
            if matches!(check.stage, Stage::Unlisted(_)) {
                check.stage = Stage::Said(said);
            }
        }
    }
}

/// Where a wallet's good answer stands once the state's list was asked.
fn listed(asker: &Asker, claims: Claims, now: u64) -> Stage {
    match asker.stands(&claims, now) {
        Ok(()) => Stage::Said(claims.person()),
        Err(Unfit::Later(_)) => Stage::Unlisted(claims),
        Err(why) => Stage::Said(Err(why)),
    }
}

/// Seconds since 1970 of `2026-12-23T04:00:00Z`; whole seconds only.
#[must_use]
pub fn seconds(text: &str) -> Option<u64> {
    let (day, time) = text.strip_suffix('Z')?.split_once('T')?;
    let day = Date::parse(day).ok()?;
    let mut parts = time.split(':').map(|p| {
        (p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<u64>().ok())
            .flatten()
    });
    let (hour, minute, second) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from the calendar (H. Hinnant), for years from 1970 on.
    let year = u64::from(day.year()).checked_sub(u64::from(day.month() <= 2))?;
    let era = year / 400;
    let of_era = year % 400;
    let month = (u64::from(day.month()).checked_add(9)?) % 12;
    let of_year = (153u64.checked_mul(month)?.checked_add(2)? / 5)
        .checked_add(u64::from(day.day()))?
        .checked_sub(1)?;
    let days = era
        .checked_mul(146_097)?
        .checked_add(of_era.checked_mul(365)?)?
        .checked_add(of_era / 4)?
        .checked_sub(of_era / 100)?
        .checked_add(of_year)?
        .checked_sub(719_468)?;
    days.checked_mul(86_400)?
        .checked_add(hour.checked_mul(3_600)?)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)
}

/// The other way round.
#[must_use]
pub fn utc(at: u64) -> String {
    let day = Date::from_days_since_epoch(at / 86_400);
    let (y, m, d) = day.map_or((1970, 1, 1), |d| (d.year(), d.month(), d.day()));
    let time = at % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time % 3_600 / 60,
        time % 60
    )
}
