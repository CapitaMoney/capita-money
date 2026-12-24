// SPDX-License-Identifier: AGPL-3.0-only
//! Sealed letters: what travels to one device, directly or through a
//! mailbox (ADR 0039).
//!
//! MLS already encrypts the content of a chat. But an MLS message shows its
//! group id, epoch and kind in the clear, and the same ciphertext goes to
//! every member – a mailbox holding it for several devices could tell who
//! is in which group. So every letter is sealed once more, **to the box key
//! of the one device it is for** (HPKE, RFC 9180, base mode:
//! X25519 + HKDF-SHA256 + AES-128-GCM, from the audited OpenMLS crypto
//! provider – no own cryptography). Padded to steps of
//! [`PAD`] bytes. A mailbox sees a random-looking blob of a rounded size,
//! nothing else.
//!
//! A letter is not signed here: what is inside is (an MLS message carries
//! the sender's signature; a welcome is checked member by member when it is
//! joined; a reach card carries its own). Anybody can seal to a public box
//! key; a forged letter is refused by the layer that reads it.

use capita_keys::encoding::blake2_256;
use openmls::prelude::tls_codec::VLBytes;
use openmls_rust_crypto::RustCrypto;
use openmls_traits::crypto::OpenMlsCrypto as _;
use openmls_traits::random::OpenMlsRand as _;
use openmls_traits::types::{
    HpkeAeadType, HpkeCiphertext, HpkeConfig, HpkeKdfType, HpkeKemType, HpkePrivateKey,
};

use crate::codec::{put_long, Reader};
use crate::message::message_id;
use crate::ChatError;

/// HPKE `info`: binds every seal to this use.
pub const SEAL_INFO: &[u8] = b"capita/chat-seal/v1";
/// Domain tag of the ids of letters that are no MLS messages.
pub const LETTER_ID_TAG: &[u8] = b"capita/chat-letter/v1";
/// Sealed letters are padded to a multiple of this many bytes.
pub const PAD: usize = 256;
/// Version byte of a sealed letter.
const SEAL_VERSION: u8 = 1;
/// Version byte of the letter inside.
const LETTER_VERSION: u8 = 1;
/// Length of an X25519 KEM output.
const KEM_OUTPUT: usize = 32;

const CONFIG: HpkeConfig = HpkeConfig(
    HpkeKemType::DhKem25519,
    HpkeKdfType::HkdfSha256,
    HpkeAeadType::AesGcm128,
);

fn crypto<E: core::fmt::Debug>(e: E) -> ChatError {
    ChatError::Mls(format!("{e:?}"))
}

/// 32 fresh random bytes: the seed of a key a device keeps.
///
/// # Errors
/// The random source failed.
pub fn seed() -> Result<[u8; 32], ChatError> {
    RustCrypto::default().random_array().map_err(crypto)
}

/// What a letter carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LetterKind {
    /// An MLS message of a chat: a message or a change of the group.
    Mls,
    /// An MLS welcome into a chat.
    Welcome,
    /// A new reach card of the sender ([`crate::reach`]).
    Reach,
    /// An MLS key package, so that the receiver can add this device.
    KeyPackage,
    /// „May we write to each other?": the sender's reach card and key
    /// package (`capita-chat-app`, ADR 0070).
    Request,
    /// The sender's renewed identity and reach card.
    Card,
    /// The way into a room: the MLS welcome and the cards of everybody in
    /// it (ADR 0110).
    RoomWelcome,
    /// A change of who is in a room: the MLS commit and the new one's card.
    RoomChange,
    /// A kind this version does not know. Kept, not read.
    Other(u8),
}

impl LetterKind {
    /// The kind as a byte.
    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            Self::Mls => 1,
            Self::Welcome => 2,
            Self::Reach => 3,
            Self::KeyPackage => 4,
            Self::Request => 5,
            Self::Card => 6,
            Self::RoomWelcome => 7,
            Self::RoomChange => 8,
            Self::Other(b) => b,
        }
    }

    /// The kind of a byte.
    #[must_use]
    pub fn from_byte(b: u8) -> Self {
        match b {
            1 => Self::Mls,
            2 => Self::Welcome,
            3 => Self::Reach,
            4 => Self::KeyPackage,
            5 => Self::Request,
            6 => Self::Card,
            7 => Self::RoomWelcome,
            8 => Self::RoomChange,
            b => Self::Other(b),
        }
    }
}

/// One letter to one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    /// What it carries.
    pub kind: LetterKind,
    /// The bytes (an MLS message, a welcome, a reach card …).
    pub body: Vec<u8>,
}

impl Letter {
    /// A letter.
    #[must_use]
    pub fn new(kind: LetterKind, body: Vec<u8>) -> Self {
        Self { kind, body }
    }

    /// The id of the letter: for an MLS message the chat's message id
    /// ([`message_id`]), so that comments and the mailbox speak of the same
    /// thing; else `BLAKE2b-256(LETTER_ID_TAG ‖ kind ‖ body)`. The receiver
    /// drops a second letter with the same id (the same letter came directly
    /// and through the mailbox).
    #[must_use]
    pub fn id(&self) -> [u8; 32] {
        if self.kind == LetterKind::Mls {
            return message_id(&self.body);
        }
        let mut m = Vec::with_capacity(self.body.len().saturating_add(32));
        m.extend_from_slice(LETTER_ID_TAG);
        m.push(self.kind.byte());
        m.extend_from_slice(&self.body);
        blake2_256(&m)
    }

    fn plain(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = Vec::with_capacity(self.body.len().saturating_add(PAD));
        out.push(LETTER_VERSION);
        out.push(self.kind.byte());
        put_long(&mut out, &self.body, "letter")?;
        let rest = out.len() % PAD;
        if rest != 0 {
            out.resize(out.len().saturating_add(PAD.saturating_sub(rest)), 0);
        }
        Ok(out)
    }

    fn from_plain(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        if r.u8("letter version")? != LETTER_VERSION {
            return Err(ChatError::Malformed("letter version"));
        }
        let kind = LetterKind::from_byte(r.u8("letter kind")?);
        let body = r.long("letter")?.to_vec();
        let used = bytes.len().saturating_sub(r.remaining());
        let padding = bytes.get(used..).unwrap_or_default();
        if padding.len() >= PAD || padding.iter().any(|b| *b != 0) {
            return Err(ChatError::Malformed("letter padding"));
        }
        Ok(Self { kind, body })
    }

    /// Seals the letter to the device whose box key is `box_key`.
    ///
    /// # Errors
    /// A box key that is no X25519 key; a body too long for the format.
    pub fn seal(&self, box_key: &[u8; 32]) -> Result<Vec<u8>, ChatError> {
        let rust = RustCrypto::default();
        let ct = rust
            .hpke_seal(CONFIG, box_key, SEAL_INFO, &aad(box_key), &self.plain()?)
            .map_err(crypto)?;
        let kem = ct.kem_output.as_slice();
        if kem.len() != KEM_OUTPUT {
            return Err(ChatError::Malformed("kem output"));
        }
        let mut out = Vec::with_capacity(ct.ciphertext.as_slice().len().saturating_add(40));
        out.push(SEAL_VERSION);
        out.extend_from_slice(kem);
        put_long(&mut out, ct.ciphertext.as_slice(), "sealed letter")?;
        Ok(out)
    }
}

/// The additional data of every seal: the info and the receiver's box key,
/// so a sealed letter cannot be passed off as one for another box.
fn aad(box_key: &[u8; 32]) -> Vec<u8> {
    let mut a = Vec::with_capacity(SEAL_INFO.len().saturating_add(32));
    a.extend_from_slice(SEAL_INFO);
    a.extend_from_slice(box_key);
    a
}

/// A device's box key pair (X25519), from a 32-byte seed the device keeps.
pub struct BoxKey {
    seed: [u8; 32],
    private: HpkePrivateKey,
    public: [u8; 32],
}

impl core::fmt::Debug for BoxKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BoxKey")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

impl BoxKey {
    /// A new box key from fresh random bytes.
    ///
    /// # Errors
    /// The random source failed.
    pub fn generate() -> Result<Self, ChatError> {
        Self::from_seed(seed()?)
    }

    /// The box key of a seed (the device stores the seed).
    ///
    /// # Errors
    /// The key could not be derived.
    pub fn from_seed(seed: [u8; 32]) -> Result<Self, ChatError> {
        let pair = RustCrypto::default()
            .derive_hpke_keypair(CONFIG, &seed)
            .map_err(crypto)?;
        let public = <[u8; 32]>::try_from(pair.public.as_slice())
            .map_err(|_| ChatError::Malformed("box key"))?;
        Ok(Self {
            seed,
            private: pair.private,
            public,
        })
    }

    /// The seed, for the device's own store.
    #[must_use]
    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    /// The public box key, for the reach card.
    #[must_use]
    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// Opens a letter sealed to this key.
    ///
    /// # Errors
    /// [`ChatError::Unreadable`] for a letter that is not for this key or
    /// was changed; [`ChatError::Malformed`] for bytes that are no letter.
    pub fn open(&self, sealed: &[u8]) -> Result<Letter, ChatError> {
        let mut r = Reader::new(sealed);
        if r.u8("seal version")? != SEAL_VERSION {
            return Err(ChatError::Malformed("seal version"));
        }
        let kem = r.array::<KEM_OUTPUT>("kem output")?;
        let ct = r.long("sealed letter")?;
        r.end("sealed letter")?;
        let input = HpkeCiphertext {
            kem_output: VLBytes::new(kem.to_vec()),
            ciphertext: VLBytes::new(ct.to_vec()),
        };
        let plain = RustCrypto::default()
            .hpke_open(CONFIG, &input, &self.private, SEAL_INFO, &aad(&self.public))
            .map_err(|_| ChatError::Unreadable)?;
        Letter::from_plain(&plain)
    }
}
