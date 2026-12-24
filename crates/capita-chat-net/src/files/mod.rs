// SPDX-License-Identifier: AGPL-3.0-only
//! Large files – sound, pictures, video, books – in pieces, from hosts and
//! from other devices (ADR 0130).
//!
//! - **A file is named by the hash of its piece list** ([`PieceList`]): the
//!   size and the SHA-256 of every piece of 256 KiB. Whoever knows the name
//!   can check the list, and with the list every single piece as it comes.
//!   Nobody who hands a file on can change it.
//! - **A piece is the smallest thing that travels.** What is there stays
//!   there ([`store`]); after an interruption only the missing ones are
//!   asked for, from the same place or another one ([`fetch`]).
//! - **Nobody shows who they are.** What may not be read by everybody is
//!   locked before it leaves the seller ([`locked`]): hosts and devices pass
//!   on what they cannot open, and need not ask who bought it.
//! - **Who gives decides what** ([`serve::Gate`]) and how much at once
//!   ([`serve::Limits`]). Devices give only on Wi-Fi and power, and only
//!   once somebody switched it on ([`share`]).

pub mod fetch;
#[cfg(all(feature = "fs", not(target_family = "wasm")))]
pub mod folder;
pub mod locked;
pub mod serve;
pub mod share;
pub mod store;

use std::io::Read;

use sha2::{Digest as _, Sha256};

use crate::NetError;

/// Bytes of a piece; the last one of a file may be shorter.
pub const PIECE: usize = 256 * 1024;
/// Most pieces of a file: 4 GiB.
pub const MAX_PIECES: usize = 16 * 1024;
/// The first bytes of a list: nothing else has the same name by chance.
const TAG: &[u8; 15] = b"capita/file/v1\n";
/// Tag and size.
const HEAD: usize = TAG.len() + 8;
/// The largest list as bytes.
pub const MAX_LIST: usize = HEAD + MAX_PIECES * 32;

/// The name of a file: the SHA-256 of its [`PieceList`] as bytes.
pub type FileId = [u8; 32];

/// What a file consists of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PieceList {
    bytes: u64,
    pieces: Vec<[u8; 32]>,
}

/// How many pieces a file of `bytes` bytes has.
fn pieces_of(bytes: u64) -> Option<usize> {
    let count = bytes.div_ceil(u64::try_from(PIECE).ok()?);
    usize::try_from(count)
        .ok()
        .filter(|n| (1..=MAX_PIECES).contains(n))
}

impl PieceList {
    /// Reads a whole file and lists its pieces.
    ///
    /// # Errors
    /// It cannot be read, is empty, or larger than [`MAX_PIECES`] pieces.
    pub fn of(mut file: impl Read) -> std::io::Result<Self> {
        let piece = u64::try_from(PIECE).unwrap_or(u64::MAX);
        let (mut bytes, mut pieces) = (0u64, Vec::new());
        let mut buf = Vec::with_capacity(PIECE);
        loop {
            buf.clear();
            let n = (&mut file).take(piece).read_to_end(&mut buf)?;
            if n == 0 {
                break;
            }
            if pieces.len() >= MAX_PIECES {
                return Err(std::io::Error::other("file too large"));
            }
            pieces.push(Sha256::digest(&buf).into());
            bytes = bytes.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
            if n < PIECE {
                break;
            }
        }
        if pieces.is_empty() {
            return Err(std::io::Error::other("empty file"));
        }
        Ok(Self { bytes, pieces })
    }

    /// The list as bytes: tag, size (little-endian), hashes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = TAG.to_vec();
        out.extend_from_slice(&self.bytes.to_le_bytes());
        out.extend(self.pieces.iter().flatten());
        out
    }

    /// Reads what [`PieceList::to_bytes`] wrote; exactly one text for each
    /// list.
    ///
    /// # Errors
    /// Bytes that are no list.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        const BAD: NetError = NetError::Malformed("piece list");
        let rest = bytes.strip_prefix(TAG.as_slice()).ok_or(BAD)?;
        let (size, hashes) = rest.split_first_chunk::<8>().ok_or(BAD)?;
        let size = u64::from_le_bytes(*size);
        let (pieces, rest) = hashes.as_chunks::<32>();
        if !rest.is_empty() || pieces_of(size) != Some(pieces.len()) {
            return Err(BAD);
        }
        Ok(Self {
            bytes: size,
            pieces: pieces.to_vec(),
        })
    }

    /// The list that `id` names, if these bytes are it.
    ///
    /// # Errors
    /// They are another one, or none.
    pub fn named(id: &FileId, bytes: &[u8]) -> Result<Self, NetError> {
        if <[u8; 32]>::from(Sha256::digest(bytes)) != *id {
            return Err(NetError::Malformed("another piece list"));
        }
        Self::from_bytes(bytes)
    }

    /// The name of the file.
    #[must_use]
    pub fn id(&self) -> FileId {
        Sha256::digest(self.to_bytes()).into()
    }

    /// The size of the file.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// How many pieces it has.
    #[must_use]
    pub fn count(&self) -> u32 {
        u32::try_from(self.pieces.len()).unwrap_or(u32::MAX)
    }

    /// How many bytes piece `index` has; 0 if there is none.
    #[must_use]
    pub fn len_of(&self, index: u32) -> usize {
        let at = start_of(index);
        if index >= self.count() {
            return 0;
        }
        usize::try_from(self.bytes.saturating_sub(at)).map_or(PIECE, |left| left.min(PIECE))
    }

    /// Whether these bytes are piece `index`.
    #[must_use]
    pub fn holds(&self, index: u32, bytes: &[u8]) -> bool {
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        self.pieces.get(at).is_some_and(|h| {
            bytes.len() == self.len_of(index) && <[u8; 32]>::from(Sha256::digest(bytes)) == *h
        })
    }
}

/// Where piece `index` begins within the file.
#[must_use]
pub fn start_of(index: u32) -> u64 {
    u64::from(index).saturating_mul(u64::try_from(PIECE).unwrap_or(u64::MAX))
}

/// Which pieces of a file are there, one bit each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    count: u32,
    bits: Vec<u8>,
}

impl Held {
    /// None of `count` pieces.
    #[must_use]
    pub fn none(count: u32) -> Self {
        let bytes = usize::try_from(count.div_ceil(8)).unwrap_or(0);
        Self {
            count,
            bits: vec![0; bytes],
        }
    }

    /// All of `count` pieces.
    #[must_use]
    pub fn all(count: u32) -> Self {
        let mut held = Self::none(count);
        (0..count).for_each(|i| held.set(i, true));
        held
    }

    /// From [`Held::to_bytes`] of a file with `count` pieces.
    ///
    /// # Errors
    /// Of another length, or with pieces the file does not have.
    pub fn from_bytes(count: u32, bytes: &[u8]) -> Result<Self, NetError> {
        let mut held = Self::none(count);
        if bytes.len() != held.bits.len() {
            return Err(NetError::Malformed("held pieces"));
        }
        held.bits = bytes.to_vec();
        let beyond = count..count.next_multiple_of(8);
        if beyond.into_iter().any(|i| held.bit(i)) {
            return Err(NetError::Malformed("held pieces"));
        }
        Ok(held)
    }

    /// One bit per piece, the first piece in the lowest bit.
    #[must_use]
    pub fn to_bytes(&self) -> &[u8] {
        &self.bits
    }

    fn place(index: u32) -> (usize, u8) {
        let byte = usize::try_from(index >> 3).unwrap_or(usize::MAX);
        (byte, 1u8 << (index & 7))
    }

    fn bit(&self, index: u32) -> bool {
        let (byte, bit) = Self::place(index);
        self.bits.get(byte).is_some_and(|b| b & bit != 0)
    }

    /// Whether piece `index` is there.
    #[must_use]
    pub fn has(&self, index: u32) -> bool {
        index < self.count && self.bit(index)
    }

    /// Notes that a piece is there, or not any more.
    pub fn set(&mut self, index: u32, there: bool) {
        let (byte, bit) = Self::place(index);
        if let Some(b) = self.bits.get_mut(byte).filter(|_| index < self.count) {
            if there {
                *b |= bit;
            } else {
                *b &= !bit;
            }
        }
    }

    /// Adds those another note of the same file has.
    pub fn add(&mut self, other: &Self) {
        if self.count == other.count {
            let pairs = self.bits.iter_mut().zip(&other.bits);
            pairs.for_each(|(mine, theirs)| *mine |= theirs);
        }
    }

    /// Whether all are there.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.missing().next().is_none()
    }

    /// The pieces that are not there.
    pub fn missing(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.count).filter(|i| !self.has(*i))
    }
}
