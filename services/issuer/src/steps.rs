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

//! Verification steps besides the document (`docs/adr/0120-years-of-life.md`):
//! the interface only. Nothing here runs: no check exists, no part of the
//! service calls it, and the rules have these steps closed. The checks – a
//! cent from a bank account, a code by letter – need contracts with others.
//!
//! A step ends with [`Proven`]: the one thing it established, in the one
//! way of writing it. [`Service::step`] turns that into a claim which says
//! "step proven" and nothing about the person: its reference is the keyed
//! hash of what was proven, so that the chain can refuse the same bank
//! account for a second person and nobody can read it from there.

use capita_core::attributes::{AttrValue, Attribute, VerificationLevel};
use capita_core::issuance::years::{StepKind, YearsParams};
use capita_core::types::{AccountId, Timestamp};
use capita_credential::encoding::claim_bytes;
use capita_credential::types::{Claim, Serial, SubjectRef};
use capita_person_key::{person_key, KeyError, KeyService};
use ed25519_dalek::Signer as _;

use crate::issue::{Service, CLOCKS};
use crate::store::Store;

/// How long a claim about a step can be handed in, in seconds: a week.
const VALID: u64 = 7 * 86_400;

/// Text before what was proven, so that no such key can be the key of a
/// person or of another step.
const DOMAIN: &str = "capita-step/v1";

/// One way to prove a step: with a bank, a letter service. The e-mail step
/// comes before the account and has its own ([`crate::email`]).
pub trait StepCheck {
    /// The step it proves.
    fn kind(&self) -> StepKind;

    /// Begins: sends the letter, names the account to which the cent goes.
    /// `to`: what the person typed. Answers a number for [`StepCheck::finish`]
    /// and what the person has to do, in words of the app.
    ///
    /// # Errors
    /// [`StepRefusal`].
    fn start(&mut self, account: &[u8; 32], to: &str, now: u64) -> Result<Started, StepRefusal>;

    /// Ends: the code of the letter, or a look whether the cent arrived. A
    /// session ends once, and only for the account that began it.
    ///
    /// # Errors
    /// [`StepRefusal::Waiting`] while there is nothing to see yet.
    fn finish(
        &mut self,
        session: u64,
        account: &[u8; 32],
        code: &str,
        now: u64,
    ) -> Result<Proven, StepRefusal>;
}

/// A step has begun.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    /// The number of the session.
    pub session: u64,
    /// What the person needs: the reference text of the transfer, say.
    pub hint: String,
}

/// What a step established: not empty, and always written the same way
/// (an IBAN without spaces in capitals, an address in small letters).
#[derive(Clone, PartialEq, Eq)]
pub struct Proven(String);

impl Proven {
    /// `what`, brought into the one way of writing it: without white space,
    /// in capitals. `None`: nothing is left.
    #[must_use]
    pub fn new(what: &str) -> Option<Self> {
        let one: String = what
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_uppercase)
            .collect();
        (!one.is_empty()).then_some(Self(one))
    }
}

/// Never in a log: it is a person's bank account or address.
impl core::fmt::Debug for Proven {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Proven(…)")
    }
}

/// Why a step is not proven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepRefusal {
    /// The rules do not offer this step.
    Closed,
    /// Nothing to see yet; ask again later.
    Waiting,
    /// No such session of this account.
    Unknown,
    /// Not the code of the letter.
    WrongCode,
    /// What was typed is no bank account, no address.
    Unreadable,
    /// The person keys cannot be computed.
    Key(KeyError),
    /// Clock or random numbers.
    System(&'static str),
}

/// A claim that a step was proven, for `credential.prove`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepClaim {
    /// The claim.
    pub claim: Claim,
    /// The signature of the service under it (Ed25519).
    pub signature: [u8; 64],
}

impl<K: KeyService, S: Store> Service<K, S> {
    /// Signs that the holder of `account` proved the step `kind`, if
    /// `rules` offer it. The document is no such step: it makes a member
    /// ([`Service::issue`]).
    ///
    /// # Errors
    /// [`StepRefusal::Closed`], or what keeps the service from signing.
    pub fn step(
        &self,
        rules: &YearsParams,
        kind: StepKind,
        account: [u8; 32],
        proven: &Proven,
        now: u64,
    ) -> Result<StepClaim, StepRefusal> {
        let offered = rules.steps.iter().any(|s| s.kind == kind && s.open);
        if !rules.on || !offered || kind == StepKind::Document {
            return Err(StepRefusal::Closed);
        }
        let text = format!("{DOMAIN}\0{}\0{}", kind.name(), proven.0);
        let key = person_key(self.person_keys(), text.as_bytes(), 0).map_err(StepRefusal::Key)?;
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(|_| StepRefusal::System("no random numbers"))?;
        let stated = now.saturating_sub(CLOCKS);
        let ends = now
            .checked_add(VALID)
            .ok_or(StepRefusal::System("clock outside the calendar"))?;
        let claim = Claim {
            issuer: self.settings().issuer,
            serial: Serial(serial),
            subject: AccountId(account),
            subject_ref: SubjectRef(key),
            replaces: None,
            level: VerificationLevel(1),
            residence: None,
            born: None,
            attributes: vec![Attribute {
                key: kind.attribute(),
                value: AttrValue(1),
            }],
            issued_at: Timestamp::from_secs(stated),
            expires_at: Some(Timestamp::from_secs(ends)),
        };
        let signature = self
            .signing()
            .sign(&claim_bytes(&self.settings().audience, &claim))
            .to_bytes();
        Ok(StepClaim { claim, signature })
    }
}
