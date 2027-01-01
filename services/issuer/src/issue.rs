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

//! From a checked person to a signed claim.
//!
//! [`Service::issue`] takes what a check established about a person and the
//! account the person wants verified, and decides:
//!
//! | the person key …                     | the claim is for        |
//! |--------------------------------------|-------------------------|
//! | is new                               | `credential.present`    |
//! | belongs to this account              | `credential.present` (verified again) |
//! | belongs to another account, and the person says they had one before | `credential.requestMove` (a lost key) |
//! | belongs to another account, and the person says they never had one  | held for the board: a namesake (ADR 0051) |
//! | – a child under `children.own_check_from_age`                         | only by a parent's check ([`Request::child`], ADR 0052) |
//! | is new, but the same data under an earlier secret, or the former name the person states, belongs to this account | `credential.present`, the claim names the key it replaces |
//!
//! Whether a second account is refused is not decided here: the host
//! refuses it. The service only has to give the same person the same key.
//!
//! The data about the person is consumed by the call and dropped; what is
//! kept is in [`crate::store`] – and, when the rules switch face dedup on
//! (rule 33), the sealed face print of the chip photo in [`crate::dedup`].

use std::collections::BTreeSet;

use capita_core::attributes::VerificationLevel;
use capita_core::types::{AccountId, Date as Born, Timestamp};
use capita_credential::encoding::{claim_bytes, revocation_bytes};
use capita_credential::types::{Audience, Claim, IssuerId, Revocation, Serial, SubjectRef};
use capita_door::check::{check_ticket, Verify};
use capita_door::encoding::canonical_ticket;
use capita_door::types::{Audience as DoorAudience, DoorId};
use capita_person_key::canonical::{self, Basis, DataError, Date, Name};
use capita_person_key::{namesake_tag, person_key, KeyError, KeyService};
use capita_rulefile::RuleSet;
use ed25519_dalek::{Signer, SigningKey};

use crate::dedup::{Dedup, Outcome};
use crate::namesake::{Case, MemoryNamesakes, Namesakes, Verdict};
use crate::store::{Done, Record, Store};
use crate::{hex, unhex_n};

/// The signature check for tickets of a euro door.
pub(crate) struct Dalek;

impl capita_keys::check::Verify for Dalek {
    fn ed25519(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
        <Self as Verify>::ed25519(key, message, signature)
    }
}

impl Verify for Dalek {
    fn ed25519(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
        ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| {
            key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(signature))
                .is_ok()
        })
    }
}

const DAY: u64 = 86_400;
/// How far the clocks of this service, a front desk and the chain may
/// differ, in seconds.
pub(crate) const CLOCKS: u64 = 300;

/// The kind of proof of a child a parent checked ([`Request::child`]).
pub const VIA_PARENT: &str = "via-parent";

/// The account of the child `mark` of `family` – the first account the parent
/// had –, as the chain computes it (`pallets/family`, ADR 0052): BLAKE2b-256
/// of `capita/child/v1`, the family, the mark (16 random bytes of the
/// parent's phone). No key belongs to it: only the family can use a claim
/// made out to it. Nobody can guess it: this service binds an account to the
/// first person it is asked about, and must not be led to bind a child's.
#[must_use]
pub fn child_account(family: &[u8; 32], mark: &[u8; 16]) -> [u8; 32] {
    use blake2::digest::{consts::U32, Digest};
    let mut hash = blake2::Blake2b::<U32>::new();
    hash.update(b"capita/child/v1");
    hash.update(family);
    hash.update(mark);
    hash.finalize().into()
}

/// Most people with the same canonical data the service tells apart.
pub const MAX_NAMESAKES: u8 = 4;

/// What a check established about a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Person {
    /// From an identity document: name and date of birth.
    NameBirthdate {
        /// The name.
        name: Name,
        /// The date of birth.
        born: Date,
        /// The place of birth, if the document states it: tells namesakes
        /// apart.
        place_of_birth: Option<String>,
    },
    /// From a letter with a code: name and postal address.
    NameAddress {
        /// The name.
        name: Name,
        /// Country, two letters.
        country: String,
        /// Postcode.
        postcode: String,
        /// The line with street and house number.
        street: String,
    },
    /// From an identity document: the document itself.
    Document {
        /// Issuing state, three letters.
        state: String,
        /// Kind of document.
        kind: String,
        /// Its number.
        number: String,
        /// The date of birth, if read.
        born: Option<Date>,
    },
}

impl Person {
    /// What the data can make a person key from.
    #[must_use]
    pub const fn basis(&self) -> Basis {
        match self {
            Self::NameBirthdate { .. } => Basis::NameBirthdate,
            Self::NameAddress { .. } => Basis::NameAddress,
            Self::Document { .. } => Basis::Document,
        }
    }

    fn canonical(&self) -> Result<Vec<u8>, DataError> {
        match self {
            Self::NameBirthdate { name, born, .. } => canonical::name_birthdate(name, *born),
            Self::NameAddress {
                name,
                country,
                postcode,
                street,
            } => canonical::name_address(name, country, postcode, street),
            Self::Document {
                state,
                kind,
                number,
                ..
            } => canonical::document(state, kind, number),
        }
    }

    const fn born(&self) -> Option<Date> {
        match self {
            Self::NameBirthdate { born, .. } => Some(*born),
            Self::Document { born, .. } => *born,
            Self::NameAddress { .. } => None,
        }
    }

    fn discriminator(&self) -> Option<String> {
        match self {
            Self::NameBirthdate {
                place_of_birth: Some(place),
                ..
            } => Some(canonical::discriminator(place)).filter(|d| !d.is_empty()),
            _ => None,
        }
    }
}

/// One request for a claim, after the check.
#[derive(Clone, Debug)]
pub struct Request {
    /// The account to verify.
    pub account: [u8; 32],
    /// What the check established.
    pub person: Person,
    /// The kind of proof, as the store keeps it (`test`, `letter` …).
    pub proof: String,
    /// What the person says they were known as before (a former name),
    /// unchecked. Used only to find the key their account is bound to.
    pub former: Option<Person>,
    /// A ticket that pays for the verification, if tickets are in use.
    pub ticket: Option<String>,
    /// The account of the helper whose phone ran the check (ADR 0022),
    /// hexadecimal; `None` on the person's own device.
    pub helper: Option<String>,
    /// The face print of the chip photo, from a document check: compared
    /// and kept by face dedup when the rules switch it on, else dropped.
    pub face: Option<capita_face::embed::Print>,
    /// The person's answer to „Did you have a Capita account before?“,
    /// asked only when the same data belong to another account already
    /// ([`Refusal::AskBefore`]); `None`: not asked yet.
    pub before: Option<bool>,
    /// A parent checked the passport chip of their child, without a face
    /// check; `account` is a child's ([`child_account`]). The claim states
    /// `children.level` and ends on the birthday the parent's check stops
    /// counting on.
    pub child: bool,
    /// The check at the front desk this request comes from (ADR 0056): the
    /// same check asked for again – the power failed before its answer was
    /// kept – gets the same answer and costs nothing twice.
    pub check: Option<String>,
}

/// The rule values the service follows, from the rules file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// What a person key is made from (`identity.person_key_basis`).
    pub basis: Basis,
    /// Youngest age verified, in years; 0 = none (`identity.minimum_age`).
    pub minimum_age: u8,
    /// How long a claim without a date of birth holds, in seconds
    /// (`identity.membership_period`).
    pub validity: u64,
    /// A claim with a date of birth holds until the day after the next
    /// birthday at least this many seconds away (`identity.claim_min`).
    pub claim_min: u64,
    /// Most document checks of one account a day; 0 = no limit
    /// (`verification.sessions_per_day`).
    pub sessions_per_day: u32,
    /// How long before the end of a claim the app asks for the next check,
    /// in seconds (`identity.renew_window`).
    pub renew_window: u64,
    /// The verification level the claims state.
    pub level: u8,
    /// Face dedup at every document check (`identity.face_dedup`, rule 33).
    pub face_dedup: bool,
    /// The level of a child a parent checked (`children.level`).
    pub child_level: u8,
    /// From this age on a child passes the check itself
    /// (`children.own_check_from_age`).
    pub own_check_from_age: u16,
    /// Until this age a parent may renew the check of a child already
    /// theirs (`children.parent_check_until_age`).
    pub parent_check_until_age: u16,
    /// Whether people without a document are checked (`vouching.on`,
    /// [`crate::vouched`]).
    pub vouching: bool,
}

impl Rules {
    /// The values of a rules file. `level` is what this service is trusted
    /// to state – without a number the level of a document check
    /// (`verification.document_level`); it cannot be above the highest level
    /// the rules know.
    pub fn from_set(set: &RuleSet, level: Option<u8>) -> Result<Self, String> {
        let level = level.unwrap_or(set.verification.document_level.value);
        let basis = Basis::from_word(set.identity.person_key_basis.value.as_str())
            .ok_or("identity.person_key_basis: unknown basis")?;
        if level == 0 || level > set.top_level() {
            return Err(format!(
                "level {level}: the rules know the levels 1 to {}",
                set.top_level()
            ));
        }
        Ok(Self {
            basis,
            minimum_age: set.identity.minimum_age.value,
            validity: set.identity.membership_period.value.0.secs(),
            claim_min: set.identity.claim_min.value.0.secs(),
            renew_window: set.identity.renew_window.value.0.secs(),
            sessions_per_day: set.verification.sessions_per_day.value,
            level,
            face_dedup: set.identity.face_dedup.value,
            child_level: set.children.level.value,
            own_check_from_age: set.children.own_check_from_age.value,
            parent_check_until_age: set.children.parent_check_until_age.value,
            vouching: set.vouching.on.value,
        })
    }

    /// Until when a claim issued at `now` holds. With a date of birth: to
    /// the end of the day after the next birthday that is at least
    /// `claim_min` away, so that birthdays – the days money is created on –
    /// are always covered and the next check falls before one.
    fn claim_end(&self, born: Option<Born>, now: u64) -> Option<u64> {
        let Some(born) = born else {
            return now.checked_add(self.validity);
        };
        let day = |secs: u64| u32::try_from(secs / DAY).ok();
        let earliest = Born::from_day_number(day(now)?.checked_add(day(self.claim_min)?)?).ok()?;
        let age = born.age_on(earliest);
        let birthday = born
            .birthday(age)
            .filter(|b| *b >= earliest)
            .or_else(|| born.birthday(age.checked_add(1)?))?;
        u64::from(birthday.day_number()?)
            .checked_add(2)?
            .checked_mul(DAY)
    }

    /// The last second a parent's check of a child counts: it stops on the
    /// birthday from which on the person needs the own check.
    fn child_end(&self, born: Born) -> Option<u64> {
        let birthday = born.birthday(self.parent_check_until_age)?;
        u64::from(birthday.day_number()?).checked_mul(DAY)
    }

    /// Whether a person of `age` may be checked this way. By themselves from
    /// `own_check_from_age` on. By a parent before that – or, for a child
    /// this account holds already by a parent's check (`holder`), until
    /// `parent_check_until_age`.
    fn right_check(
        &self,
        child: bool,
        age: u16,
        account: &str,
        holder: Option<&Record>,
    ) -> Result<(), Refusal> {
        if !child {
            return if age < self.own_check_from_age {
                Err(Refusal::NeedsParent)
            } else {
                Ok(())
            };
        }
        let until = match holder {
            Some(record) if record.proof == VIA_PARENT && record.account == account => {
                self.parent_check_until_age
            }
            _ => self.own_check_from_age,
        };
        if age < until {
            Ok(())
        } else {
            Err(Refusal::NeedsOwnCheck)
        }
    }
}

/// How a verification is paid for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payment {
    /// Not checked by the service (test chains; or checked elsewhere).
    Off,
    /// By a ticket a sponsor paid for, each once: one of `codes`, or a
    /// ticket signed by one of `doors` – number and public key of a euro
    /// door (`capita-door`), whose payment bought it.
    Tickets {
        /// Codes handed out by hand.
        codes: BTreeSet<String>,
        /// Doors whose tickets count.
        doors: Vec<(DoorId, [u8; 32])>,
    },
}

/// What the service is set up with.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The host the claims are for: the genesis hash of the chain.
    pub audience: Audience,
    /// The number of this service on the list of the host.
    pub issuer: IssuerId,
    /// The rule values.
    pub rules: Rules,
    /// How verifications are paid for.
    pub payment: Payment,
    /// Whether a person may state a former name to keep the account
    /// (`Request::former`).
    pub allow_name_change: bool,
}

/// What the holder does with the claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Present it: `credential.present`.
    Present,
    /// The person holds another account: ask for its move to this one,
    /// `credential.requestMove`.
    Move {
        /// The account the person holds so far.
        from: [u8; 32],
    },
}

impl Done {
    fn new(check: String, action: Action, replaces: Option<[u8; 32]>) -> Self {
        Self {
            check,
            moved_from: match action {
                Action::Present => None,
                Action::Move { from } => Some(hex(&from)),
            },
            replaces: replaces.map(|key| hex(&key)),
        }
    }

    fn read(&self) -> Option<(Action, Option<[u8; 32]>)> {
        let action = match &self.moved_from {
            None => Action::Present,
            Some(from) => Action::Move {
                from: unhex_n::<32>(from)?,
            },
        };
        let replaces = match &self.replaces {
            None => None,
            Some(key) => Some(unhex_n::<32>(key)?),
        };
        Some((action, replaces))
    }
}

/// A signed claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issued {
    /// The claim.
    pub claim: Claim,
    /// The signature of the service under it (Ed25519).
    pub signature: [u8; 64],
    /// What to do with it.
    pub action: Action,
    /// The name card for the chat ([`crate::names`]); none for a child or a
    /// check without a name.
    pub name_card: Option<Vec<u8>>,
}

/// Why no claim is issued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The check established other data than the rules make a person key
    /// from.
    WrongBasis,
    /// The data has no canonical form.
    Data(DataError),
    /// The rules name a minimum age, and the check gave no date of birth.
    AgeUnknown,
    /// Younger than the rules allow.
    TooYoung,
    /// A child too young for the own check: a parent does it (ADR 0052).
    NeedsParent,
    /// Too old to be checked by a parent, or checked by themselves already.
    NeedsOwnCheck,
    /// The former data stated is not what this account is bound to, or
    /// stating one is not allowed.
    FormerDataUnknown,
    /// The account is bound to another person.
    AccountOfAnotherPerson,
    /// People without a document are not checked here.
    NoVouching,
    /// The account was verified by a document: a check without one does not
    /// renew it.
    HasDocument,
    /// No valid, unused ticket.
    NotPaid,
    /// More people with the same name and birthday than the service tells
    /// apart.
    TooManyNamesakes,
    /// The person key could not be computed.
    Key(KeyError),
    /// Face dedup: the face looks like the face of another person of the
    /// same date of birth; the verification waits for the Verein board.
    /// `contact`: where the person turns to.
    Held {
        /// Where the person turns to.
        contact: String,
    },
    /// Face dedup: the board found that this person holds an account
    /// already (rule 21).
    DoubleAccount,
    /// The same name and birthday belong to another account already, and
    /// nothing on the document tells the two apart: the person is asked
    /// whether they had an account before ([`Request::before`]).
    AskBefore,
    /// They said they had none: a namesake. A person of the association
    /// looks at the document in a video call first (ADR 0051).
    HeldNamesake {
        /// Where the person turns to.
        contact: String,
    },
    /// The store failed; nothing was issued.
    Store(String),
    /// No random numbers, or a clock outside the calendar.
    System(&'static str),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongBasis => {
                f.write_str("this check does not establish what a person key is made from")
            }
            Self::Data(e) => write!(f, "{e}"),
            Self::AgeUnknown => f.write_str("date of birth needed"),
            Self::TooYoung => f.write_str("below the minimum age"),
            Self::NeedsParent => {
                f.write_str(
                    "a child of this age is verified by a parent, on the parent's phone (a passport \
                     names the year of birth with two digits: if you are about a hundred years \
                     old, please write to us, and a person will check it)",
                )
            }
            Self::NeedsOwnCheck => {
                f.write_str("old enough to be verified on their own phone, with their own passport")
            }
            Self::FormerDataUnknown => f.write_str("former data does not match this account"),
            Self::AccountOfAnotherPerson => f.write_str("account belongs to another person"),
            Self::NoVouching => f.write_str("people without a document are not checked here"),
            Self::HasDocument => f.write_str(
                "this account was verified by a document; it is renewed by a document",
            ),
            Self::NotPaid => f.write_str("no valid ticket"),
            Self::TooManyNamesakes => f.write_str("too many people with the same data"),
            Self::AskBefore => f.write_str(
                "somebody with the same name and birthday has an account; did you have a Capita account before?",
            ),
            Self::Held { contact } | Self::HeldNamesake { contact } => write!(
                f,
                "your verification needs a short check by a person before it counts; please contact {contact}"
            ),
            Self::DoubleAccount => {
                f.write_str("this person holds an account already; one person holds one account")
            }
            Self::Key(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "store: {e}"),
            Self::System(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Refusal {}

/// A short word for a refusal, for programs.
impl Refusal {
    /// The word.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::WrongBasis => "wrong-basis",
            Self::Data(_) => "data",
            Self::AgeUnknown => "age-unknown",
            Self::TooYoung => "too-young",
            Self::NeedsParent => "needs-parent",
            Self::NeedsOwnCheck => "needs-own-check",
            Self::FormerDataUnknown => "former-data-unknown",
            Self::AccountOfAnotherPerson => "account-of-another-person",
            Self::NoVouching => "no-vouching",
            Self::HasDocument => "has-document",
            Self::NotPaid => "not-paid",
            Self::TooManyNamesakes => "too-many-namesakes",
            Self::Held { .. } => "held",
            Self::DoubleAccount => "double-account",
            Self::AskBefore => "ask-before",
            Self::HeldNamesake { .. } => "held-namesake",
            Self::Key(_) => "key",
            Self::Store(_) => "store",
            Self::System(_) => "system",
        }
    }
}

/// What a claim is to say.
pub(crate) struct Statement {
    pub(crate) account: [u8; 32],
    pub(crate) person: SubjectRef,
    /// The key the same person had before.
    pub(crate) replaces: Option<SubjectRef>,
    pub(crate) level: VerificationLevel,
    pub(crate) born: Option<Born>,
    /// Ends at the latest then, if anything ends it earlier than the rules.
    pub(crate) until: Option<u64>,
    pub(crate) now: u64,
}

/// The day of `now`.
pub(crate) fn today(now: u64) -> Result<Born, Refusal> {
    u32::try_from(now / DAY)
        .ok()
        .and_then(|day| Born::from_day_number(day).ok())
        .ok_or(Refusal::System("clock outside the calendar"))
}

/// The identity service without its network side.
pub struct Service<K: KeyService, S: Store> {
    settings: Settings,
    key: K,
    previous: Vec<K>,
    signing: SigningKey,
    store: S,
    dedup: Option<Dedup>,
    namesakes: Box<dyn Namesakes>,
    contact: String,
}

/// Whose the data of a person are, as far as the service can tell.
struct Found {
    /// The person key.
    key: [u8; 32],
    /// The tag that tells namesakes apart, if the document states a place
    /// of birth.
    tag: Option<String>,
    /// The claim last issued for the key, if any.
    record: Option<Record>,
    /// Whether the board said the record is this person's.
    decided: bool,
    /// The other accounts these data may belong to.
    accounts: Vec<String>,
}

/// Where a held person turns to when the configuration names nobody.
const CONTACT: &str = "the association";

impl<K: KeyService, S: Store> Service<K, S> {
    /// `key`: the secret of the person keys. `previous`: secrets used
    /// before, newest first – people verified under them keep their
    /// account (the claim names the key it replaces). `signing_seed`: the
    /// Ed25519 secret the claims are signed with.
    pub fn new(
        settings: Settings,
        key: K,
        previous: Vec<K>,
        signing_seed: &[u8; 32],
        store: S,
    ) -> Self {
        Self {
            settings,
            key,
            previous,
            signing: SigningKey::from_bytes(signing_seed),
            store,
            dedup: None,
            namesakes: Box::new(MemoryNamesakes::default()),
            contact: CONTACT.into(),
        }
    }

    /// The service with the board's list of namesakes (ADR 0051) and the
    /// address a held person turns to.
    #[must_use]
    pub fn with_namesakes(
        mut self,
        namesakes: Box<dyn Namesakes>,
        contact: Option<String>,
    ) -> Self {
        self.namesakes = namesakes;
        if let Some(contact) = contact {
            self.contact = contact;
        }
        self
    }

    /// The secret of the person keys, as the function it computes.
    pub(crate) const fn person_keys(&self) -> &K {
        &self.key
    }

    /// The key the claims are signed with.
    pub(crate) const fn signing(&self) -> &SigningKey {
        &self.signing
    }

    /// Where somebody turns to whom a person has to help.
    #[must_use]
    pub fn contact(&self) -> &str {
        &self.contact
    }

    /// The board's list of namesakes.
    #[must_use]
    pub fn namesakes(&self) -> &dyn Namesakes {
        self.namesakes.as_ref()
    }

    /// The board's list of namesakes.
    pub fn namesakes_mut(&mut self) -> &mut dyn Namesakes {
        self.namesakes.as_mut()
    }

    /// The open namesake cases of the person a document names: the board
    /// finds the case in the video call.
    ///
    /// # Errors
    /// Data without canonical form, or the list cannot be read.
    pub fn namesake_cases_of(&self, person: &Person) -> Result<Vec<Case>, Refusal> {
        let mut accounts = Vec::new();
        for key in std::iter::once(&self.key).chain(&self.previous) {
            match self.find(key, person, None) {
                Ok(found) => accounts.extend(found.accounts),
                Err(Refusal::TooManyNamesakes) => {}
                Err(why) => return Err(why),
            }
        }
        let cases = self.namesakes.open_cases().map_err(Refusal::Store)?;
        Ok(cases
            .into_iter()
            .filter(|case| case.others.iter().any(|other| accounts.contains(other)))
            .collect())
    }

    /// The service with face dedup (rule 33): used when the rules switch it
    /// on (`identity.face_dedup`).
    #[must_use]
    pub fn with_dedup(mut self, dedup: Dedup) -> Self {
        self.dedup = Some(dedup);
        self
    }

    /// Face dedup, if the service has it: the board's commands.
    #[must_use]
    pub const fn dedup(&self) -> Option<&Dedup> {
        self.dedup.as_ref()
    }

    /// Face dedup, if the service has it: the board's commands.
    pub fn dedup_mut(&mut self) -> Option<&mut Dedup> {
        self.dedup.as_mut()
    }

    /// The person key the service gives `person` now. The board finds a
    /// held verification by the data of the document it is shown.
    ///
    /// # Errors
    /// Data without canonical form, too many namesakes, the key service
    /// failed.
    pub fn person_key_of(&self, person: &Person) -> Result<[u8; 32], Refusal> {
        self.find(&self.key, person, None).map(|found| found.key)
    }

    /// The keyed function of the person keys (for the log).
    #[must_use]
    pub const fn person_key_service(&self) -> &K {
        &self.key
    }

    /// Signs what the front desk tells the app in this service's name
    /// (ADR 0056), with the key the ledger lists for this service.
    #[must_use]
    pub fn sign_word(&self, word: &serde_json::Value) -> crate::desk::Signed {
        crate::desk::Signed::new(crate::desk::WORD_TAG, word, &self.signing)
    }

    /// The public key the host lists for this service.
    #[must_use]
    pub fn public_key(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    /// What the service is set up with.
    #[must_use]
    pub const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// What the service remembers.
    #[must_use]
    pub const fn store(&self) -> &S {
        &self.store
    }

    /// The key of a person under one secret, and the claim last issued for
    /// it. Of the keys whose record carries the same tag – or no tag on
    /// either side – this person's is the one the board said it is, else the
    /// one bound to this very account, else the first; one the board said is
    /// somebody else's never is. Without any: the first free one.
    fn find(&self, key: &K, person: &Person, account: Option<&str>) -> Result<Found, Refusal> {
        let data = person.canonical().map_err(Refusal::Data)?;
        let tag = person
            .discriminator()
            .map(|d| namesake_tag(key, &data, &d).map(|tag| hex(&tag)))
            .transpose()
            .map_err(Refusal::Key)?;
        let mut free = None;
        let mut best: Option<(u8, [u8; 32], Record)> = None;
        let mut accounts = Vec::new();
        for counter in 0..MAX_NAMESAKES {
            let candidate = person_key(key, &data, counter).map_err(Refusal::Key)?;
            let Some(record) = self.store.by_person(&hex(&candidate)) else {
                free = Some(candidate);
                break;
            };
            let same = match (&tag, &record.namesake_tag) {
                (Some(mine), Some(theirs)) => mine == theirs,
                _ => true,
            };
            if !same {
                continue;
            }
            let own = account == Some(record.account.as_str());
            let verdict = match account {
                Some(account) if !own => self
                    .namesakes
                    .verdict(account, &record.account)
                    .map_err(Refusal::Store)?,
                _ => None,
            };
            let rank = match (own, verdict) {
                (true, _) => 3,
                (_, Some(Verdict::Same)) => 2,
                (_, None) => 1,
                (_, Some(Verdict::Different)) => continue,
            };
            if !own {
                accounts.push(record.account.clone());
            }
            if best
                .as_ref()
                .is_none_or(|(rank_so_far, ..)| rank > *rank_so_far)
            {
                best = Some((rank, candidate, record));
            }
        }
        if let Some((rank, key, record)) = best {
            // A tag once known stays known: a later check without the
            // further fact must not make this person match everybody.
            return Ok(Found {
                key,
                tag: tag.or_else(|| record.namesake_tag.clone()),
                record: Some(record),
                decided: rank == 2,
                accounts,
            });
        }
        Ok(Found {
            key: free.ok_or(Refusal::TooManyNamesakes)?,
            tag,
            record: None,
            decided: false,
            accounts,
        })
    }

    /// Whether these data may move the account they already belong to
    /// (ADR 0051): only after the person said they had one before – a
    /// namesake would else lock a stranger's account – and only if there is
    /// one such account; everything else a person of the association
    /// decides.
    fn may_move(
        &mut self,
        found: &Found,
        account: &str,
        before: Option<bool>,
        proof: &str,
        now: u64,
    ) -> Result<(), Refusal> {
        if found.decided {
            return Ok(());
        }
        match before {
            None => Err(Refusal::AskBefore),
            // The link to a check at Didit can be sent to somebody else, who
            // then hands a stranger their account (ADR 0059): a person of
            // the association decides. The German card the same, until a run
            // with the real AusweisApp has shown that it refuses a token
            // from a strange address (ADR 0103, point 5).
            Some(true)
                if found.accounts.len() == 1
                    && proof != crate::didit::PROOF
                    && proof != crate::state_id::Kind::CardPhone.proof() =>
            {
                Ok(())
            }
            Some(_) => {
                self.namesakes
                    .hold(account, &found.accounts, now)
                    .map_err(Refusal::Store)?;
                Err(Refusal::HeldNamesake {
                    contact: self.contact.clone(),
                })
            }
        }
    }

    /// Issues a claim for `request` at `now` (seconds since the Unix
    /// epoch), or says why not. Consumes the data about the person.
    pub fn issue(&mut self, request: Request, now: u64) -> Result<Issued, Refusal> {
        let rules = self.settings.rules;
        let Request {
            account,
            person,
            proof,
            former,
            ticket,
            helper,
            face,
            before,
            child,
            check,
        } = request;
        if person.basis() != rules.basis {
            return Err(Refusal::WrongBasis);
        }
        if rules.minimum_age > 0 {
            let born = person.born().ok_or(Refusal::AgeUnknown)?;
            let today = Date::from_days_since_epoch(now / 86_400)
                .ok_or(Refusal::System("clock outside the calendar"))?;
            if born.years_until(today) < u16::from(rules.minimum_age) {
                return Err(Refusal::TooYoung);
            }
        }
        // The date of birth goes into the claim: the rules issue money by
        // age (ADR 0026). It is the one fact about the person that leaves
        // this service besides the person key.
        let born = person
            .born()
            .map(|born| Born::new(born.year(), born.month(), born.day()))
            .transpose()
            .map_err(|_| Refusal::System("date of birth outside the calendar"))?;
        let account_hex = hex(&account);
        let today = today(now)?;
        let right_check = |holder: Option<&Record>| match born {
            Some(born) => rules.right_check(child, born.age_on(today), &account_hex, holder),
            None if child => Err(Refusal::AgeUnknown),
            None => Ok(()),
        };
        let found = self.find(&self.key, &person, Some(&account_hex))?;
        if found.record.is_some() {
            right_check(found.record.as_ref())?;
        }
        let again = found.record.as_ref().and_then(|record| {
            let done = record.check.as_ref()?;
            (record.account == account_hex && Some(&done.check) == check.as_ref())
                .then(|| done.clone())
        });
        let (action, replaces) = match &found.record {
            _ if again.is_some() => again
                .as_ref()
                .and_then(Done::read)
                .ok_or(Refusal::System("the record of this check cannot be read"))?,
            Some(record) if record.account == account_hex => (Action::Present, None),
            Some(record) => {
                let action = Self::move_from(record)?;
                self.may_move(&found, &account_hex, before, &proof, now)?;
                (action, None)
            }
            None => match self.earlier(&person, former.as_ref(), &account_hex)? {
                Some(old) => {
                    let record = old
                        .record
                        .as_ref()
                        .ok_or(Refusal::System("an earlier key without a record"))?;
                    right_check(Some(record))?;
                    if record.account == account_hex {
                        (Action::Present, Some(old.key))
                    } else {
                        let action = Self::move_from(record)?;
                        self.may_move(&old, &account_hex, before, &proof, now)?;
                        (action, Some(old.key))
                    }
                }
                None => {
                    // A check at Didit or with the German card moves no
                    // account without a person of the association
                    // (`may_move`).
                    let here = proof != crate::didit::PROOF
                        && proof != crate::state_id::Kind::CardPhone.proof();
                    let stood_for = if child {
                        None
                    } else {
                        self.document_at_last(
                            &hex(&found.key),
                            &account_hex,
                            face.as_ref(),
                            before,
                            here,
                        )?
                    };
                    if stood_for.is_none() && self.store.by_account(&account_hex).is_some() {
                        return Err(Refusal::AccountOfAnotherPerson);
                    }
                    right_check(None)?;
                    stood_for.map_or((Action::Present, None), |(action, old)| (action, Some(old)))
                }
            },
        };
        let Found {
            key, tag, record, ..
        } = found;
        let (paid, said) = record.map_or((None, None), |record| (record.ticket, record.replaces));
        let replaces = match said {
            Some(said) if replaces.is_none() => Some(
                unhex_n::<32>(&said)
                    .ok_or_else(|| Refusal::Store("record with a malformed person key".into()))?,
            ),
            _ => replaces,
        };
        let ticket = match &self.settings.payment {
            Payment::Off => None,
            Payment::Tickets { .. } if again.is_some() => paid,
            Payment::Tickets { .. } => self.paid(ticket)?,
        };
        // Face dedup (rule 33, ADR 0030): when the rules switch it on, for a
        // check that brings a face print. Before anything is signed: a held
        // verification leaves no claim behind and uses no ticket.
        let keep = match (rules.face_dedup && again.is_none(), face) {
            (true, Some(print)) => {
                let birth = person.born().ok_or(Refusal::AgeUnknown)?;
                let dedup = self.dedup.as_mut().ok_or(Refusal::System(
                    "face dedup is on, but the service has no face store",
                ))?;
                let earlier: Vec<String> = replaces.iter().map(|old| hex(old)).collect();
                match dedup
                    .check(&hex(&key), birth, &print, &earlier, now)
                    .map_err(Refusal::Store)?
                {
                    Outcome::Clear => Some((birth, print)),
                    Outcome::Double => return Err(Refusal::DoubleAccount),
                    Outcome::Held(_) => {
                        return Err(Refusal::Held {
                            contact: dedup.contact().to_owned(),
                        })
                    }
                }
            }
            _ => None,
        };
        let until = match child {
            true => Some(
                born.and_then(|born| rules.child_end(born))
                    .ok_or(Refusal::AgeUnknown)?,
            ),
            false => None,
        };
        let (claim, signature) = self.state(Statement {
            account,
            person: SubjectRef(key),
            replaces: replaces.map(SubjectRef),
            level: VerificationLevel(if child {
                rules.child_level
            } else {
                rules.level
            }),
            born,
            until,
            now,
        })?;
        if let (Some((birth, print)), Some(dedup)) = (&keep, self.dedup.as_mut()) {
            let old = replaces.map(|old| hex(&old));
            dedup
                .keep(&hex(&key), *birth, print, old.as_deref(), now)
                .map_err(Refusal::Store)?;
        }
        // Remembered before the claim leaves: a claim nobody remembers
        // could not be told from a second person later.
        self.remember(Record {
            person: hex(&key),
            account: account_hex,
            serial: hex(&claim.serial.0),
            issued_at: now,
            proof,
            namesake_tag: tag,
            ticket,
            helper,
            replaces: replaces.map(|old| hex(&old)),
            check: check.map(|check| Done::new(check, action, replaces)),
        })?;
        let name_card = match &person {
            Person::NameBirthdate { name, .. } | Person::NameAddress { name, .. } if !child => {
                u32::try_from(now / DAY).ok().and_then(|day| {
                    crate::names::card(&self.signing, &account, &crate::names::shown(name), day)
                })
            }
            _ => None,
        };
        Ok(Issued {
            claim,
            signature,
            action,
            name_card,
        })
    }

    /// The claim that says so, signed.
    pub(crate) fn state(&self, what: Statement) -> Result<(Claim, [u8; 64]), Refusal> {
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(|_| Refusal::System("no random numbers"))?;
        // The chain refuses a claim from the future, and its time is that of
        // the last block: a claim dates back by what clocks may differ.
        let stated = what.now.saturating_sub(CLOCKS);
        let end = self
            .settings
            .rules
            .claim_end(what.born, stated)
            .ok_or(Refusal::System("clock outside the calendar"))?;
        let claim = Claim {
            issuer: self.settings.issuer,
            serial: Serial(serial),
            subject: AccountId(what.account),
            subject_ref: what.person,
            replaces: what.replaces,
            level: what.level,
            residence: None,
            born: what.born,
            attributes: Vec::new(),
            issued_at: Timestamp::from_secs(stated),
            expires_at: Some(Timestamp::from_secs(
                what.until.map_or(end, |until| until.min(end)),
            )),
        };
        let bytes = claim_bytes(&self.settings.audience, &claim);
        Ok((claim, self.signing.sign(&bytes).to_bytes()))
    }

    /// Remembers a claim ([`Store::record`]).
    pub(crate) fn remember(&mut self, record: Record) -> Result<(), Refusal> {
        self.store.record(record).map_err(Refusal::Store)
    }

    /// The ticket, if this service takes one and it is good and unused.
    ///
    /// # Errors
    /// [`Refusal::NotPaid`].
    pub fn paid(&self, ticket: Option<String>) -> Result<Option<String>, Refusal> {
        let Payment::Tickets { codes, doors } = &self.settings.payment else {
            return Ok(None);
        };
        let ticket = ticket.ok_or(Refusal::NotPaid)?;
        let ticket = if codes.contains(&ticket) {
            ticket
        } else {
            let door = DoorAudience(self.settings.audience.0);
            check_ticket::<Dalek>(&door, doors, &ticket).map_err(|_| Refusal::NotPaid)?;
            canonical_ticket(&ticket).ok_or(Refusal::NotPaid)?
        };
        if self.store.ticket_used(&ticket) {
            return Err(Refusal::NotPaid);
        }
        Ok(Some(ticket))
    }

    /// The key the same person had before, with its record: the same data
    /// under an earlier secret, or the former data the person states –
    /// which counts only if this very account is bound to it.
    fn earlier(
        &self,
        person: &Person,
        former: Option<&Person>,
        account_hex: &str,
    ) -> Result<Option<Found>, Refusal> {
        for old in &self.previous {
            let found = self.find(old, person, Some(account_hex))?;
            if found.record.is_some() {
                return Ok(Some(found));
            }
        }
        let Some(former) = former else {
            return Ok(None);
        };
        let comparable = self.settings.allow_name_change
            && former.basis() == person.basis()
            && former.born() == person.born();
        if !comparable {
            return Err(Refusal::FormerDataUnknown);
        }
        let keys = std::iter::once(&self.key).chain(&self.previous);
        for key in keys {
            let found = self.find(key, former, Some(account_hex))?;
            let own = |record: &Record| record.account == account_hex;
            if found.record.as_ref().is_some_and(own) {
                return Ok(Some(found));
            }
        }
        Err(Refusal::FormerDataUnknown)
    }

    pub(crate) fn move_from(record: &Record) -> Result<Action, Refusal> {
        let from = unhex_n::<32>(&record.account)
            .ok_or_else(|| Refusal::Store("record with a malformed account".into()))?;
        Ok(Action::Move { from })
    }

    /// Signs the revocation of a claim of this service.
    #[must_use]
    pub fn revoke(&self, serial: [u8; 16]) -> (Revocation, [u8; 64]) {
        let revocation = Revocation {
            issuer: self.settings.issuer,
            serial: Serial(serial),
        };
        let bytes = revocation_bytes(&self.settings.audience, &revocation);
        (revocation, self.signing.sign(&bytes).to_bytes())
    }
}
