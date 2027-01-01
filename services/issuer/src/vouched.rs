// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! People without any document (ADR 0195): a helper films the face, the
//! service says whether this face has an account already, and the chain takes
//! the claim only if the helper and others who know the person gave their
//! word for them (`family.vouch`).
//!
//! No name is asked and none is kept. What tells this person from everybody
//! else is the face print alone, compared with every print the service keeps
//! – so this exists only together with face dedup. The person key is made of
//! the first account of the person; whoever moves to a new one keeps it.

use capita_core::attributes::VerificationLevel;
use capita_core::types::Date as Born;
use capita_credential::types::SubjectRef;
use capita_face::embed::Print;
use capita_person_key::{person_key, KeyService};
use serde::Deserialize;

use crate::dedup::Outcome;
use crate::didit::Signed;
use crate::issue::{Action, Issued, Refusal, Service, Statement};
use crate::store::{Record, Store};
use crate::{hex, unhex_n};

/// The kind of proof of somebody others stand for.
pub const VIA_VOUCHED: &str = "via-vouched";

/// What a helper's account signs for one check starts with this; the name of
/// the session follows.
const HELPER_TAG: &[u8] = b"capita vouched check v1\0";

/// What the person keys here are made of, before the account.
const KEY_TAG: &[u8] = b"capita vouched person v1\0";

/// What the phone signs in place of a passport's data page: this and the
/// date of birth the helper was told.
const BORN_TAG: &str = "capita vouched v1 ";

/// `[checks.vouched]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VouchedConfig {
    /// The accounts of the helpers whose phones may run this check, 32 bytes
    /// each in hexadecimal. The chain keeps its own list
    /// (`family.accredit`); this one spares a check that would count for
    /// nothing there.
    pub helpers: Vec<String>,
    /// The sites whose passkeys a helper may sign with.
    #[serde(default)]
    pub sites: Vec<String>,
}

/// The helpers of a service.
pub struct Helpers {
    accounts: Vec<[u8; 32]>,
    sites: Vec<String>,
}

impl Helpers {
    /// The list of a configuration.
    ///
    /// # Errors
    /// No helper, or something that is no account.
    pub fn load(config: &VouchedConfig) -> Result<Self, String> {
        let accounts = config
            .helpers
            .iter()
            .map(|text| unhex_n::<32>(text))
            .collect::<Option<Vec<_>>>()
            .filter(|accounts| !accounts.is_empty())
            .ok_or("[checks.vouched] helpers: accounts, 32 bytes each in hexadecimal")?;
        Ok(Self {
            accounts,
            sites: config.sites.clone(),
        })
    }

    /// Whether `account` is on the list.
    #[must_use]
    pub fn has(&self, account: &[u8; 32]) -> bool {
        self.accounts.contains(account)
    }

    /// Whether `helper` signed for this very check, just now.
    #[must_use]
    pub fn signed(
        &self,
        word: &Signed,
        helper: &[u8; 32],
        session: &str,
        audience: &[u8; 32],
        now: u64,
    ) -> bool {
        self.has(helper) && word.says(&helper_tag(session), helper, audience, &self.sites, now)
    }
}

/// What the word of a helper for the check `session` starts with
/// ([`crate::didit::challenge`]).
#[must_use]
pub fn helper_tag(session: &str) -> Vec<u8> {
    [HELPER_TAG, session.as_bytes()].concat()
}

/// What the phone signs in place of DG1 ([`BORN_TAG`]).
#[must_use]
pub fn born_line(born: Born) -> String {
    format!(
        "{BORN_TAG}{:04}-{:02}-{:02}",
        born.year(),
        born.month(),
        born.day()
    )
}

/// A passed face check of somebody without a document.
#[derive(Clone, Debug)]
pub struct Ask {
    /// The account to verify.
    pub account: [u8; 32],
    /// The date of birth the person states. Nothing proves it: until a
    /// document does, the chain counts it up to a lid
    /// (`issuance.unproven_age`).
    pub born: Born,
    /// The print of the face in front of the phone.
    pub print: Print,
    /// The helper's account, hexadecimal.
    pub helper: String,
    /// A ticket that pays for the verification, if tickets are in use.
    pub ticket: Option<String>,
    /// The answer to „Did you have a Capita account before?“; `None`: not
    /// asked yet.
    pub before: Option<bool>,
}

impl<K: KeyService, S: Store> Service<K, S> {
    /// The person key of somebody without a document whose first account is
    /// `account`. The same at every try, so that a held case and the board's
    /// answer to it find each other.
    ///
    /// # Errors
    /// The key service failed.
    pub fn vouched_key(&self, account: &[u8; 32]) -> Result<[u8; 32], Refusal> {
        let data = [KEY_TAG, account.as_slice()].concat();
        person_key(self.person_key_service(), &data, 0).map_err(Refusal::Key)
    }

    /// The claim last issued for `account`, if its person is still there and
    /// nobody but others stood for them.
    fn vouched_record(&self, account: &str) -> Option<Record> {
        self.store()
            .by_account(account)
            .filter(|record| record.proof == VIA_VOUCHED)
            .filter(|record| {
                let last = self.store().by_person(&record.person);
                last.is_some_and(|last| last.account == account)
            })
    }

    /// Issues the claim for somebody without a document, or says why not.
    ///
    /// # Errors
    /// [`Refusal`].
    pub fn issue_vouched(&mut self, ask: Ask, now: u64) -> Result<Issued, Refusal> {
        let rules = self.settings().rules;
        if !(rules.vouching && rules.face_dedup) {
            return Err(Refusal::NoVouching);
        }
        let age = ask.born.age_on(crate::issue::today(now)?);
        if age < u16::from(rules.minimum_age) {
            return Err(Refusal::TooYoung);
        }
        if age < rules.own_check_from_age {
            return Err(Refusal::NeedsParent);
        }
        let account = hex(&ask.account);
        let no_store = Refusal::System("face dedup is on, but the service has no face store");
        let faces = self.dedup().ok_or(no_store.clone())?;
        let (key, action) = match self.store().by_account(&account) {
            Some(record) if record.proof != VIA_VOUCHED => return Err(Refusal::HasDocument),
            Some(_) => {
                // The same person again: the face must be the one of before.
                let record = self
                    .vouched_record(&account)
                    .filter(|record| faces.fits(&record.person, &ask.print) == Ok(true))
                    .ok_or(Refusal::AccountOfAnotherPerson)?;
                (key_of(&record)?, Action::Present)
            }
            None => {
                let new = self.vouched_key(&ask.account)?;
                match self.vouched_before(&hex(&new), &ask.print, ask.before)? {
                    Some(record) => (key_of(&record)?, Self::move_from(&record)?),
                    None => (new, Action::Present),
                }
            }
        };
        let ticket = self.paid(ask.ticket)?;
        let person = hex(&key);
        let faces = self.dedup_mut().ok_or(no_store)?;
        match faces
            .check_everybody(&person, &ask.print, now)
            .map_err(Refusal::Store)?
        {
            Outcome::Clear => {}
            Outcome::Double => return Err(Refusal::DoubleAccount),
            Outcome::Held(_) => {
                return Err(Refusal::Held {
                    contact: faces.contact().to_owned(),
                })
            }
        }
        let (claim, signature) = self.state(Statement {
            account: ask.account,
            person: SubjectRef(key),
            replaces: None,
            level: VerificationLevel(rules.child_level),
            born: Some(ask.born),
            until: None,
            now,
        })?;
        if let Some(faces) = self.dedup_mut() {
            faces
                .keep_vouched(&person, &ask.print, now)
                .map_err(Refusal::Store)?;
        }
        self.remember(Record {
            person,
            account,
            serial: hex(&claim.serial.0),
            issued_at: now,
            proof: VIA_VOUCHED.into(),
            namesake_tag: None,
            ticket,
            helper: Some(ask.helper),
            check: None,
        })?;
        Ok(Issued {
            claim,
            signature,
            action,
            name_card: None,
        })
    }

    /// The account of somebody others stood for whose face this is, if
    /// `person` says they had one. More than one such face, or a person who
    /// says they had none, goes on to the comparison that holds the check
    /// for the board.
    fn vouched_before(
        &self,
        person: &str,
        print: &Print,
        before: Option<bool>,
    ) -> Result<Option<Record>, Refusal> {
        let Some(faces) = self.dedup() else {
            return Ok(None);
        };
        let alike = faces.vouched_alike(person, print).map_err(Refusal::Store)?;
        let [one] = alike.as_slice() else {
            return Ok(None);
        };
        match before {
            None => Err(Refusal::AskBefore),
            Some(false) => Ok(None),
            Some(true) => Ok(self.store().by_person(&one.person)),
        }
    }

    /// Somebody others stood for so far shows a document: the key their
    /// account is bound to, and what to do with the claim. `None`: nothing
    /// of that kind. `person`: the key the document names.
    pub(crate) fn document_at_last(
        &self,
        person: &str,
        account: &str,
        print: Option<&Print>,
        before: Option<bool>,
        may_move: bool,
    ) -> Result<Option<(Action, [u8; 32])>, Refusal> {
        let (Some(print), Some(faces)) = (print, self.dedup()) else {
            return Ok(None);
        };
        if !self.settings().rules.face_dedup {
            return Ok(None);
        }
        if self.store().by_account(account).is_some() {
            return match self.vouched_record(account) {
                Some(record) if faces.fits(&record.person, print) == Ok(true) => {
                    Ok(Some((Action::Present, key_of(&record)?)))
                }
                _ => Ok(None),
            };
        }
        if !may_move {
            return Ok(None);
        }
        match self.vouched_before(person, print, before)? {
            Some(record) => Ok(Some((Self::move_from(&record)?, key_of(&record)?))),
            None => Ok(None),
        }
    }
}

fn key_of(record: &Record) -> Result<[u8; 32], Refusal> {
    unhex_n::<32>(&record.person)
        .ok_or_else(|| Refusal::Store("record with a malformed person key".into()))
}
