// SPDX-License-Identifier: AGPL-3.0-only
//! The check of a member: what every app does with every certificate it
//! meets – in a key package, in a group it joins, on a message, on a post.

use capita_keys::check::{verify_proof, Verify};
use capita_keys::types::{AccountBytes, Audience};
use ed25519_dalek::{Signature, VerifyingKey};

use crate::cert::{Kind, SignedCert};
use crate::chain::{ChainView, Person, Trusted};
use crate::codec::Reader;
use crate::name::{ChosenName, NameCard};
use crate::rights::{may_chat, may_post, Writer};
use crate::ChatError;

/// Ed25519 for `capita-keys`, from `ed25519-dalek` (strict check).
pub struct Dalek;

impl Verify for Dalek {
    fn ed25519(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
        VerifyingKey::from_bytes(key)
            .map(|k| {
                k.verify_strict(message, &Signature::from_bytes(signature))
                    .is_ok()
            })
            .unwrap_or(false)
    }
}

/// What a member shows: the certificate, after verification the name card,
/// and what they call themselves. This is the content of the member's MLS credential and travels
/// with every forum post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The chat certificate.
    pub cert: SignedCert,
    /// The name card, if the member has one.
    pub name: Option<NameCard>,
    /// What the member calls themselves, if they said so.
    pub chosen: Option<ChosenName>,
}

impl Identity {
    /// The identity as bytes: certificate, then `0`, `1 ‖ name card`,
    /// `2 ‖ self-chosen name` or `3 ‖ both`.
    ///
    /// # Errors
    /// Fields too long for the format.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = Vec::with_capacity(320);
        self.cert.write(&mut out)?;
        out.push(u8::from(self.name.is_some()) | (u8::from(self.chosen.is_some()) << 1));
        if let Some(card) = &self.name {
            card.write(&mut out)?;
        }
        if let Some(chosen) = &self.chosen {
            chosen.write(&mut out)?;
        }
        Ok(out)
    }

    /// Reads what [`Identity::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no identity.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let cert = SignedCert::read(&mut r)?;
        let flag = r.u8("name flag")?;
        if flag > 3 {
            return Err(ChatError::Malformed("name flag"));
        }
        let name = (flag & 1 != 0)
            .then(|| NameCard::read(&mut r))
            .transpose()?;
        let chosen = (flag & 2 != 0)
            .then(|| ChosenName::read(&mut r))
            .transpose()?;
        r.end("identity")?;
        Ok(Self { cert, name, chosen })
    }
}

/// A member whose identity holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// The Capita account.
    pub account: AccountBytes,
    /// The name an identity service signed, if a valid name card came along.
    pub name: Option<String>,
    /// What the member calls themselves. Nobody checked it.
    pub chosen: Option<String>,
}

impl Checked {
    /// The name to show, and whether an identity service signed it.
    #[must_use]
    pub fn shown(&self) -> (Option<&str>, bool) {
        match &self.name {
            Some(name) => (Some(name), true),
            None => (self.chosen.as_deref(), false),
        }
    }
}

/// Everything a check needs: the chain, the trusted parties, today.
pub struct Context<'a, C: ChainView> {
    /// The chain (the app's light client).
    pub chain: &'a C,
    /// The chain's audience (ADR 0020): a certificate for another chain does
    /// not count.
    pub audience: Audience,
    /// Whose signatures count: passkey sites, identity services.
    pub trusted: &'a Trusted,
    /// Today, in days since 1970-01-01 (UTC).
    pub today: u32,
    /// Days a certificate may hold at most (`chat.cert_days`).
    pub cert_days: u32,
}

impl<C: ChainView> Context<'_, C> {
    /// Checks an identity whose chat key must be `chat_key`: kind person,
    /// valid today and not too long, signer on the account, signature,
    /// name card. Says nothing about the right to write ([`Self::writer`]).
    ///
    /// # Errors
    /// Why the identity does not hold.
    pub fn identity(&self, identity: &Identity, chat_key: &[u8]) -> Result<Checked, ChatError> {
        self.on(self.today, identity, chat_key)
    }

    /// [`Self::identity`], whether or not its days are over: who somebody
    /// is does not change when their phone was off for a while. For who is
    /// in a room – not for who writes.
    ///
    /// # Errors
    /// Why the identity does not hold.
    pub fn who(&self, identity: &Identity, chat_key: &[u8]) -> Result<Checked, ChatError> {
        let c = &identity.cert.cert;
        self.on(
            self.today.clamp(c.from_day, c.until_day.max(c.from_day)),
            identity,
            chat_key,
        )
    }

    fn on(&self, day: u32, identity: &Identity, chat_key: &[u8]) -> Result<Checked, ChatError> {
        let c = &identity.cert.cert;
        if c.kind != Kind::Person {
            return Err(ChatError::KindNotAllowed);
        }
        let span = c
            .until_day
            .checked_sub(c.from_day)
            .ok_or(ChatError::Expired)?;
        if span >= self.cert_days || day < c.from_day || day > c.until_day {
            return Err(ChatError::Expired);
        }
        if c.chat_key.as_slice() != chat_key {
            return Err(ChatError::KeyMismatch);
        }
        let info = self
            .chain
            .account(&c.account)
            .ok_or(ChatError::Denied(crate::Denied::UnknownAccount))?;
        if !info.keys.contains(&c.signer) {
            return Err(ChatError::KeyNotOnAccount);
        }
        verify_proof::<Dalek>(
            &c.signer,
            &c.challenge(&self.audience),
            &identity.cert.proof,
            &self.trusted.relying_parties,
            |o| self.trusted.origins.iter().any(|t| t.as_slice() == o),
        )
        .map_err(|_| ChatError::BadSignature)?;
        let name = match &identity.name {
            // From a service that does not count, or no longer: the name is
            // missing, the person is still who the account says.
            Some(card) if self.trusted.issuers.contains(&card.issuer) => {
                card.verify(&c.account, &self.trusted.issuers)?;
                Some(card.name.clone())
            }
            _ => None,
        };
        if let Some(chosen) = &identity.chosen {
            chosen.verify(&c.account, &c.chat_key)?;
        }
        Ok(Checked {
            account: c.account,
            name,
            chosen: identity.chosen.as_ref().map(|n| n.name.clone()),
        })
    }

    /// [`Self::identity`] from the bytes of an MLS credential.
    ///
    /// # Errors
    /// Why the identity does not hold.
    pub fn identity_bytes(&self, bytes: &[u8], chat_key: &[u8]) -> Result<Checked, ChatError> {
        self.identity(&Identity::from_bytes(bytes)?, chat_key)
    }

    /// Whether a checked member may write in chats today.
    ///
    /// # Errors
    /// [`ChatError::Denied`].
    pub fn writer(&self, member: &Checked) -> Result<Writer, ChatError> {
        Ok(may_chat(self.chain, &member.account, self.today)?)
    }

    /// Whether a checked member may write in public today; the verified
    /// person on success.
    ///
    /// # Errors
    /// [`ChatError::Denied`].
    pub fn poster(&self, member: &Checked) -> Result<Person, ChatError> {
        Ok(may_post(self.chain, &member.account, self.today)?)
    }
}
