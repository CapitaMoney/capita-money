// SPDX-License-Identifier: AGPL-3.0-only
//! The name card: the name a member is shown with, signed by an identity
//! service at verification. The app keeps it and hands it on inside its
//! chats and posts; no chain and no Capita server holds names (diary 24).
//!
//! Which part of the name is shown is the owner's choice (concept
//! `verified-chat.md`, Offene Frage 1). Default: first given name + family
//! name as on the document. The identity service writes it; this crate only
//! checks the signature.
//!
//! Who is not verified has no name card and calls themselves something
//! ([`ChosenName`], ADR 0110). Nobody checked it, and the app says so. The
//! chat key signs it, so that nobody else changes it on the way.

use capita_keys::types::AccountBytes;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};

use crate::codec::{put_short, Reader};
use crate::ChatError;

/// Domain tag of what the identity service signs.
pub const NAME_TAG: &[u8] = b"capita/name-card/v1";
/// Longest name, in bytes of UTF-8.
pub const MAX_NAME: usize = 128;

/// Domain tag of what the chat key signs.
pub const CHOSEN_TAG: &[u8] = b"capita/chosen-name/v1";
/// Longest self-chosen name, in characters.
pub const MAX_CHOSEN: usize = 40;

/// Whether a character may stand in a self-chosen name or a title. Letters
/// of every script may; what looks like a mark of the app (✓, emoji), turns
/// the text around, is not seen or makes an address may not. The tick of a
/// verified person can so never be written.
fn plain(c: char) -> bool {
    match c {
        ' ' | '\'' | '-' | '.' | ',' | '(' | ')' | '&' => true,
        _ if c.is_ascii() => c.is_ascii_alphanumeric(),
        // Joiners, hyphen and apostrophe that scripts need.
        '\u{200C}' | '\u{200D}' | '\u{2010}' | '\u{2019}' => true,
        '\u{AA}' | '\u{B7}' | '\u{BA}' => true,
        '\u{3005}'..='\u{3007}' => true,
        // Control, signs of Latin-1, soft hyphen.
        '\u{80}'..='\u{BF}' | '\u{D7}' | '\u{F7}' => false,
        // Invisible: joiners, fillers, direction marks, vowel separators.
        '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' => false,
        '\u{180B}'..='\u{180F}' | '\u{3164}' | '\u{FFA0}' | '\u{FEFF}' => false,
        // Punctuation, arrows, signs, dingbats, circled letters, Braille.
        '\u{2000}'..='\u{2BFF}' | '\u{2E00}'..='\u{2E7F}' | '\u{2FF0}'..='\u{303F}' => false,
        '\u{3200}'..='\u{33FF}' | '\u{FE00}'..='\u{FE1F}' | '\u{FFF0}'..='\u{FFFF}' => false,
        // For private use: a font may draw anything there.
        '\u{E000}'..='\u{F8FF}' => false,
        // Old signs, notes, letters as pictures, emoji.
        '\u{10100}'..='\u{101FF}' | '\u{1BCA0}'..='\u{1BCAF}' => false,
        '\u{1D000}'..='\u{1D7FF}' | '\u{1F000}'..='\u{1FFFF}' => false,
        // Tags, variation selectors, private use.
        _ => c < '\u{E0000}' && !c.is_control(),
    }
}

/// A self-chosen name or a title as it may be shown: only plain characters,
/// single spaces, at most `max` characters, at least one letter or digit.
/// `None`: nothing is left.
#[must_use]
pub fn clean(text: &str, max: usize) -> Option<String> {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| plain(*c))
        .collect();
    let words: Vec<&str> = kept.split(' ').filter(|w| !w.is_empty()).collect();
    let short: String = words.join(" ").chars().take(max).collect();
    let short = short.trim_end().to_owned();
    short.chars().any(char::is_alphanumeric).then_some(short)
}

/// What somebody calls themselves, signed by their chat key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenName {
    /// The name.
    pub name: String,
    /// The chat key's signature over tag, account and name.
    pub signature: [u8; 64],
}

impl ChosenName {
    pub(crate) fn message(account: &AccountBytes, name: &str) -> Vec<u8> {
        [CHOSEN_TAG, account, name.as_bytes()].concat()
    }

    /// Whether it is a name that may be shown, signed by `chat_key` for
    /// `account`.
    ///
    /// # Errors
    /// [`ChatError::BadNameCard`].
    pub fn verify(&self, account: &AccountBytes, chat_key: &[u8; 32]) -> Result<(), ChatError> {
        if clean(&self.name, MAX_CHOSEN).as_ref() != Some(&self.name) {
            return Err(ChatError::BadNameCard);
        }
        VerifyingKey::from_bytes(chat_key)
            .and_then(|k| {
                k.verify_strict(
                    &Self::message(account, &self.name),
                    &Signature::from_bytes(&self.signature),
                )
            })
            .map_err(|_| ChatError::BadNameCard)
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), ChatError> {
        put_short(out, self.name.as_bytes(), "chosen name")?;
        out.extend_from_slice(&self.signature);
        Ok(())
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, ChatError> {
        Ok(Self {
            name: String::from_utf8(r.short("chosen name")?.to_vec())
                .map_err(|_| ChatError::Malformed("chosen name"))?,
            signature: r.array("chosen name signature")?,
        })
    }
}

/// A name, signed by an identity service for one account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameCard {
    /// The account the name belongs to.
    pub account: AccountBytes,
    /// The name to show.
    pub name: String,
    /// Day of the verification that gave the name.
    pub day: u32,
    /// The identity service's Ed25519 key.
    pub issuer: [u8; 32],
    /// Its signature over the card.
    pub signature: [u8; 64],
}

/// The bytes the identity service signs: `NAME_TAG ‖ account ‖ day ‖
/// issuer ‖ len ‖ name`.
fn message(
    account: &AccountBytes,
    name: &str,
    day: u32,
    issuer: &[u8; 32],
) -> Result<Vec<u8>, ChatError> {
    let mut m = Vec::with_capacity(96 + MAX_NAME);
    m.extend_from_slice(NAME_TAG);
    m.extend_from_slice(account);
    m.extend_from_slice(&day.to_le_bytes());
    m.extend_from_slice(issuer);
    put_short(&mut m, name.as_bytes(), "name")?;
    Ok(m)
}

impl NameCard {
    /// Signs a name card (the identity service's side).
    ///
    /// # Errors
    /// An empty name or one longer than [`MAX_NAME`].
    pub fn sign(
        key: &SigningKey,
        account: AccountBytes,
        name: &str,
        day: u32,
    ) -> Result<Self, ChatError> {
        if name.trim().is_empty() || name.len() > MAX_NAME {
            return Err(ChatError::Malformed("name"));
        }
        let issuer = key.verifying_key().to_bytes();
        let signature = key.sign(&message(&account, name, day, &issuer)?).to_bytes();
        Ok(Self {
            account,
            name: name.to_owned(),
            day,
            issuer,
            signature,
        })
    }

    /// Checks the card: signed by one of `issuers`, for `account`.
    ///
    /// # Errors
    /// [`ChatError::BadNameCard`].
    pub fn verify(&self, account: &AccountBytes, issuers: &[[u8; 32]]) -> Result<(), ChatError> {
        if &self.account != account || !issuers.contains(&self.issuer) || self.name.len() > MAX_NAME
        {
            return Err(ChatError::BadNameCard);
        }
        let key = VerifyingKey::from_bytes(&self.issuer).map_err(|_| ChatError::BadNameCard)?;
        let m = message(&self.account, &self.name, self.day, &self.issuer)?;
        key.verify_strict(&m, &Signature::from_bytes(&self.signature))
            .map_err(|_| ChatError::BadNameCard)
    }

    /// The card as bytes, as the identity service hands it out.
    ///
    /// # Errors
    /// A name too long for the format.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = Vec::with_capacity(160);
        self.write(&mut out)?;
        Ok(out)
    }

    /// Reads what [`NameCard::to_bytes`] wrote. Says nothing about the
    /// signature ([`NameCard::verify`]).
    ///
    /// # Errors
    /// Bytes that are no name card.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let card = Self::read(&mut r)?;
        r.end("name card")?;
        Ok(card)
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), ChatError> {
        out.extend_from_slice(&self.account);
        out.extend_from_slice(&self.day.to_le_bytes());
        out.extend_from_slice(&self.issuer);
        put_short(out, self.name.as_bytes(), "name")?;
        out.extend_from_slice(&self.signature);
        Ok(())
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, ChatError> {
        let account = r.array("name account")?;
        let day = r.u32("name day")?;
        let issuer = r.array("name issuer")?;
        let name = String::from_utf8(r.short("name")?.to_vec())
            .map_err(|_| ChatError::Malformed("name"))?;
        let signature = r.array("name signature")?;
        Ok(Self {
            account,
            name,
            day,
            issuer,
            signature,
        })
    }
}
