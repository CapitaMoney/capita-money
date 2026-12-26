// SPDX-License-Identifier: AGPL-3.0-only
//! One person, two phones (ADR 0188): what one of them says to the other, or
//! to a seller, about purchases made on the other. Signed by a key of the
//! account, so that whoever gets it asks the ledger who that is
//! ([`crate::chain::Ledger::says`]): the secrets of purchases go to nobody
//! else, whoever carried the word.

use capita_keys::encoding::blake2_256;
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{DecodeAll as _, Encode as _};

use crate::bytes::{put_short, u64_of, Reader};
use crate::{Account, Fault};

const TAG: &[u8] = b"capita/market-own-word/v1";
const VERSION: u8 = 1;
/// The largest word as bytes; a passkey's proof is the longest part.
pub const MAX_WORD: usize = 2 * 1024;

/// What is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// „Give me my purchases", from the new phone to the old one.
    Bring,
    /// „Here they are", from the old phone to the new one.
    Give,
    /// „Send me the key again", from a phone to the sellers.
    Again,
}

impl Says {
    fn byte(self) -> u8 {
        match self {
            Self::Bring => 1,
            Self::Give => 2,
            Self::Again => 3,
        }
    }
}

/// See the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// What is said.
    pub says: Says,
    /// The account of who says it.
    pub account: Account,
    /// The key of the account that signs.
    pub signer: DeviceKey,
    /// When (seconds since 1970-01-01).
    pub at: u64,
    /// The box the answer is sealed to; in [`Says::Give`] the one it was.
    pub box_key: [u8; 32],
    /// What it is about: the hand-over ([`Says::Bring`]), or the digest of
    /// what is given in it ([`Says::Give`]); nothing else in
    /// [`Says::Again`], which stands for every purchase of the account.
    pub about: [u8; 32],
    /// The signature over [`Word::challenge`].
    pub proof: Option<Proof>,
}

impl Word {
    fn body(&self) -> Result<Vec<u8>, Fault> {
        let mut out = vec![VERSION, self.says.byte()];
        out.extend_from_slice(&self.account);
        put_short(&mut out, &self.signer.encode(), "signer")?;
        out.extend_from_slice(&self.at.to_le_bytes());
        out.extend_from_slice(&self.box_key);
        out.extend_from_slice(&self.about);
        Ok(out)
    }

    /// The 32 bytes the key signs.
    ///
    /// # Errors
    /// The signer is longer than the format counts.
    pub fn challenge(&self, audience: &Audience) -> Result<[u8; 32], Fault> {
        Ok(blake2_256(&[TAG, &audience.0, &self.body()?].concat()))
    }

    /// The signed word as bytes.
    ///
    /// # Errors
    /// It is not signed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        let mut out = self.body()?;
        let proof = self.proof.as_ref().ok_or(Fault::BadSignature)?;
        put_short(&mut out, &proof.encode(), "proof")?;
        Ok(out)
    }

    /// Reads a word that says this; who signed it, tells the ledger.
    ///
    /// # Errors
    /// Bytes that are no such word.
    pub fn from_bytes(bytes: &[u8], says: Says) -> Result<Self, Fault> {
        if bytes.len() > MAX_WORD {
            return Err(Fault::TooMuch);
        }
        let mut r = Reader::new(bytes);
        if r.u8("word version")? != VERSION || r.u8("word")? != says.byte() {
            return Err(Fault::Malformed("word"));
        }
        let account = r.array("account")?;
        let signer = DeviceKey::decode_all(&mut r.short("signer")?);
        let out = Self {
            says,
            account,
            signer: signer.map_err(|_| Fault::Malformed("signer"))?,
            at: u64_of(&mut r, "at")?,
            box_key: r.array("box key")?,
            about: r.array("about")?,
            proof: Some(
                Proof::decode_all(&mut r.short("proof")?).map_err(|_| Fault::Malformed("proof"))?,
            ),
        };
        r.end("word")?;
        Ok(out)
    }
}

/// A buyer's question to the seller for the key of a purchase whose secret
/// is lost with a phone, as hosts keep it. Everything but its word anybody
/// could write: a word that is moved to another purchase of the same person
/// asks for that one's key, which goes to the same box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    /// The seller.
    pub seller: Account,
    /// The order.
    pub order: [u8; 32],
    /// Who asks ([`Says::Again`]).
    pub word: Word,
}

/// The largest question as bytes.
pub const MAX_AGAIN: usize = MAX_WORD + 64;

impl Again {
    /// The question as bytes.
    ///
    /// # Errors
    /// The word is not signed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Fault> {
        Ok([&self.seller[..], &self.order, &self.word.to_bytes()?].concat())
    }

    /// Reads a question; checks nothing of it.
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Fault> {
        let mut r = Reader::new(bytes);
        let (seller, order) = (r.array("seller")?, r.array("order")?);
        let word = bytes.get(64..).unwrap_or_default();
        Ok(Self {
            seller,
            order,
            word: Word::from_bytes(word, Says::Again)?,
        })
    }
}
