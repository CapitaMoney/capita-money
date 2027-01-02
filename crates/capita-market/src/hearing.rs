// SPDX-License-Identifier: AGPL-3.0-only
//! The words of both sides, on their way to those who decide (ADR 0196).
//!
//! The ledger has who quarrels, who decides and the hash of each side's
//! words (`pallet-capita-deciders`). The [`Words`] themselves go by way of
//! the hosts, sealed to the desk of each one who decides and to nobody else
//! ([`Passed`]).
//!
//! **Whoever may read the words hands them on.** A seat that is filled anew
//! needs them too, and the phone of whoever wrote them may be off. So the
//! phones of those who sit on the case seal them again for the new one. None
//! of them can change a letter: the hash on the ledger says what was written.
//!
//! A host takes such a letter only from the writer or from somebody who
//! sits on the case, and only for somebody who does; it reads that from the
//! ledger. When the case is over, hosts and phones forget the words.

use capita_chat::seal::{BoxKey, Letter, LetterKind};
use capita_keys::encoding::blake2_256;
use capita_keys::types::Audience;
use codec::{Decode, Encode};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};

use crate::bytes::{put_long, u64_of, Reader};
use crate::offer::Offer;
use crate::{Account, Fault, Hash};

const WORDS_TAG: &[u8] = b"capita/hearing-words/v1";
const PASSED_TAG: &[u8] = b"capita/hearing-passed/v1";
const VERSION: u8 = 1;
/// The kind of the sealed letter ([`LetterKind`]).
const WORDS_LETTER: u8 = 67;
/// The longest words of one side (characters).
pub const WORDS_CHARS: usize = 4_000;
/// The largest offer that goes with them, as bytes; a larger one stays away.
pub const MAX_ABOUT: usize = 24 * 1024;
/// The largest words as bytes.
const MAX_WORDS: usize = 4 * WORDS_CHARS + MAX_ABOUT + 128;
/// The largest letter as bytes.
pub const MAX_PASSED: usize = MAX_WORDS + 1024;
/// Letters about one case for one person at most: the words of six parties and
/// of whoever opened it, each from its writer and from fourteen others who
/// decide. The ledger has no more of either ([`Hearing::may_pass`]).
pub const MOST_PASSED: usize = 7 * 15;

/// What is to be decided, as `pallet-capita-deciders` writes it.
// the derived encoding casts the variant's index to a byte
#[allow(clippy::cast_possible_truncation)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Encode, Decode)]
pub enum Subject {
    /// The complaint about a sale.
    #[codec(index = 0)]
    Sale(u64),
    /// The objection or the report about a work, by its case.
    #[codec(index = 1)]
    Work(u64),
    /// A stopped move to a new key, by the old account.
    #[codec(index = 2)]
    Move(Account),
    /// A reported offer, by its hash.
    #[codec(index = 3)]
    Offer(Hash),
    /// A late objection, by its case.
    #[codec(index = 4)]
    Late(u64),
}

/// A desk, as the ledger has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Desk {
    /// Words are sealed to it.
    pub box_key: [u8; 32],
    /// Signs what its owner hands on.
    pub sign_key: [u8; 32],
}

/// The keys of a desk, from the 32 bytes the phone keeps.
#[derive(Debug)]
pub struct DeskKeys {
    open: BoxKey,
    sign: SigningKey,
}

impl DeskKeys {
    /// The keys of a seed.
    ///
    /// # Errors
    /// They could not be derived.
    pub fn of(seed: &[u8; 32]) -> Result<Self, Fault> {
        let part = |tag: &[u8]| blake2_256(&[tag, seed].concat());
        Ok(Self {
            open: BoxKey::from_seed(part(b"capita/hearing-desk/box/v1"))?,
            sign: SigningKey::from_bytes(&part(b"capita/hearing-desk/sign/v1")),
        })
    }

    /// What goes on the ledger (`Deciders::set_desk`).
    #[must_use]
    pub fn public(&self) -> Desk {
        Desk {
            box_key: self.open.public(),
            sign_key: self.sign.verifying_key().to_bytes(),
        }
    }

    /// Opens what is sealed to this desk.
    pub(crate) fn open(&self, sealed: &[u8]) -> Result<Letter, Fault> {
        Ok(self.open.open(sealed)?)
    }
}

/// An open case, as far as the words need it. People are named by the first
/// key their account ever had.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hearing {
    /// Who quarrels.
    pub parties: Vec<Account>,
    /// Who decides: those drawn, or the board without the parties.
    pub readers: Vec<Account>,
    /// Whether they were drawn.
    pub jury: bool,
    /// Who wrote, and the hash of it.
    pub said: Vec<(Account, Hash)>,
}

impl Hearing {
    /// Whether the ledger has these words as those of `by`. Two may have put
    /// the same hash there: the second copied it, and has no words to it.
    #[must_use]
    pub fn wrote(&self, by: &Account, words: &Hash) -> bool {
        self.said
            .iter()
            .any(|(who, hash)| who == by && hash == words)
    }

    /// Whether `from` may hand these words to `to`: the writer may, and
    /// whoever decides too; to somebody who decides, and nobody else.
    #[must_use]
    pub fn may_pass(&self, words: &Hash, from: &Account, to: &Account) -> bool {
        let said = self.said.iter().any(|(_, hash)| hash == words);
        self.readers.contains(to)
            && (self.wrote(from, words) || (said && self.readers.contains(from)))
    }
}

/// What one side wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    /// So that nobody finds out short words by trying.
    pub salt: [u8; 32],
    /// Who wrote it, by the first key of their account.
    pub by: Account,
    /// When (seconds since 1970-01-01), as the writer says.
    pub at: u64,
    /// The words.
    pub text: String,
    /// The offer it is about, as the writer has it.
    pub about: Option<Offer>,
}

/// Signs that steer a text, or hide in it.
pub(crate) fn steers(c: char) -> bool {
    (c.is_control() && c != '\n') || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

impl Words {
    fn check(&self) -> Result<(), Fault> {
        let long = self.text.chars().count() > WORDS_CHARS;
        if long || self.text.trim().is_empty() || self.text.chars().any(steers) {
            return Err(Fault::Field("words"));
        }
        // A text that turns round what stands beside it deceives those who
        // decide, also in the offer.
        if !self.about.as_ref().is_none_or(Offer::reads_straight) {
            return Err(Fault::Field("about"));
        }
        Ok(())
    }

    /// The words as bytes.
    ///
    /// # Errors
    /// None, too long, or with signs that steer a text.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        self.check()?;
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&self.by);
        out.extend_from_slice(&self.at.to_le_bytes());
        put_long(&mut out, self.text.as_bytes(), "words")?;
        let about = self.about.as_ref().map(Offer::to_bytes).transpose()?;
        let about = about.unwrap_or_default();
        if about.len() > MAX_ABOUT {
            return Err(Fault::TooMuch);
        }
        put_long(&mut out, &about, "about")?;
        Ok(out)
    }

    /// Reads what [`Words::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no words.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_WORDS {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("words version")? != VERSION {
            return Err(Fault::Malformed("words version"));
        }
        let (salt, by) = (r.array("salt")?, r.array("by")?);
        let at = u64_of(&mut r, "at")?;
        let text = String::from_utf8(r.long("words")?.to_vec());
        let about = r.long("about")?;
        let out = Self {
            salt,
            by,
            at,
            text: text.map_err(|_| Fault::Malformed("words"))?,
            about: match about {
                [] => None,
                offer if offer.len() > MAX_ABOUT => return Err(Fault::TooMuch),
                offer => Some(Offer::from_bytes(offer)?),
            },
        };
        r.end("words")?;
        out.check()?;
        Ok(out)
    }
}

/// The hash of these bytes of [`Words`], as it stands on the ledger.
#[must_use]
pub fn hash(words: &[u8], audience: &Audience) -> Hash {
    blake2_256(&[WORDS_TAG, &audience.0, words].concat())
}

/// Words on their way to one person who decides, as hosts keep them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passed {
    /// Which case.
    pub subject: Subject,
    /// The hash of the words.
    pub words: Hash,
    /// For whom.
    pub to: Account,
    /// Who hands them on.
    pub from: Account,
    /// The desk of `to` they are sealed to ([`Desk::box_key`]).
    pub box_key: [u8; 32],
    /// The sealed words.
    pub sealed: Vec<u8>,
    /// The signature of `from` ([`Desk::sign_key`]) over everything.
    pub signature: [u8; 64],
}

impl Passed {
    /// Seals the bytes of words for `to`, whose desk has `box_key`.
    ///
    /// # Errors
    /// A desk that is none.
    pub fn write(
        words: &[u8],
        subject: Subject,
        (from, desk): (Account, &DeskKeys),
        (to, box_key): (Account, [u8; 32]),
        audience: &Audience,
    ) -> Result<Self, Fault> {
        let letter = Letter::new(LetterKind::Other(WORDS_LETTER), words.to_vec());
        let mut out = Self {
            subject,
            words: hash(words, audience),
            to,
            from,
            box_key,
            sealed: letter.seal(&box_key)?,
            signature: [0; 64],
        };
        out.signature = desk.sign.sign(&out.signed(audience)?).to_bytes();
        Ok(out)
    }

    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.subject.encode());
        for part in [&self.words, &self.to, &self.from, &self.box_key] {
            out.extend_from_slice(part);
        }
        put_long(&mut out, &self.sealed, "sealed words")?;
        Ok(out)
    }

    fn signed(&self, audience: &Audience) -> Result<Vec<u8>, Fault> {
        Ok([PASSED_TAG, &audience.0, &self.body()?].concat())
    }

    /// The letter as bytes.
    ///
    /// # Errors
    /// Longer than the format counts.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads a letter; who signed it, tells the ledger ([`Passed::is_from`]).
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        if bytes.len() > MAX_PASSED {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("letter version")? != VERSION {
            return Err(Fault::Malformed("letter version"));
        }
        let subject = match r.u8("subject")? {
            0 => Subject::Sale(u64_of(&mut r, "subject")?),
            1 => Subject::Work(u64_of(&mut r, "subject")?),
            2 => Subject::Move(r.array("subject")?),
            3 => Subject::Offer(r.array("subject")?),
            4 => Subject::Late(u64_of(&mut r, "subject")?),
            _ => return Err(Fault::Malformed("subject")),
        };
        let out = Self {
            subject,
            words: r.array("words")?,
            to: r.array("to")?,
            from: r.array("from")?,
            box_key: r.array("box key")?,
            sealed: r.long("sealed words")?.to_vec(),
            signature: r.array("signature")?,
        };
        r.end("letter")?;
        Ok(out)
    }

    /// Whether the desk of `from` signed it.
    ///
    /// # Errors
    /// [`Fault::BadSignature`].
    pub fn is_from(&self, desk: &Desk, audience: &Audience) -> Result<(), Fault> {
        VerifyingKey::from_bytes(&desk.sign_key)
            .and_then(|key| {
                let signature = Signature::from_bytes(&self.signature);
                key.verify_strict(&self.signed(audience).unwrap_or_default(), &signature)
            })
            .map_err(|_| Fault::BadSignature)
    }

    /// The bytes of the words, if they are those on the ledger and whoever
    /// wrote them put them there.
    ///
    /// # Errors
    /// Not for this desk, or other words.
    pub fn open(
        &self,
        desk: &DeskKeys,
        hearing: &Hearing,
        audience: &Audience,
    ) -> Result<(Words, Vec<u8>), Fault> {
        let letter = desk.open(&self.sealed)?;
        if letter.kind != LetterKind::Other(WORDS_LETTER)
            || hash(&letter.body, audience) != self.words
        {
            return Err(Fault::Malformed("sealed words"));
        }
        let words = Words::from_bytes(&letter.body)?;
        if !hearing.wrote(&words.by, &self.words) {
            return Err(Fault::Malformed("writer"));
        }
        Ok((words, letter.body))
    }
}
