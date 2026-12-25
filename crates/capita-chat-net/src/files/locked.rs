// SPDX-License-Identifier: AGPL-3.0-only
//! Files only a buyer can open (ADR 0130). The seller locks a work once,
//! with a key of its own; hosts and devices keep and pass on the locked
//! file like any other, without learning what is in it or asking who may
//! have it. The key travels in the seller's sealed answer to a purchase.
//!
//! Each piece is locked for itself (ChaCha20-Poly1305), so that a song can
//! play before all of it is there, and a wrong key shows at the first piece.

use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use super::PIECE;
use crate::NetError;

/// What the seal adds to each piece.
const SEAL: usize = 16;
/// Bytes of the work in one locked piece.
pub const OPEN_PIECE: usize = PIECE - SEAL;
const TAG: &[u8] = b"capita/locked-file/v1";

/// The key of one locked file. Never used for another one: [`lock`] makes
/// it.
#[derive(Clone, PartialEq, Eq)]
pub struct FileKey(pub [u8; 32]);

impl core::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("FileKey")
    }
}

impl FileKey {
    fn cipher(&self) -> ChaCha20Poly1305 {
        ChaCha20Poly1305::new(&Key::from(self.0))
    }

    /// Opens piece `index` of the locked file.
    ///
    /// # Errors
    /// Another key, another piece, or no locked file at all.
    pub fn open(&self, index: u32, piece: &[u8]) -> Result<Vec<u8>, NetError> {
        let locked = Payload {
            msg: piece,
            aad: TAG,
        };
        self.cipher()
            .decrypt(&nonce(index), locked)
            .map_err(|_| NetError::Malformed("locked piece"))
    }
}

/// Every piece of a file has its own; every file has its own key.
fn nonce(index: u32) -> Nonce {
    let mut n = [0u8; 12];
    let (low, _) = n.split_at_mut(4);
    low.copy_from_slice(&index.to_le_bytes());
    n.into()
}

/// How large a work of `bytes` bytes is when it is locked.
#[must_use]
pub fn locked_size(bytes: u64) -> u64 {
    let seal = u64::try_from(SEAL).unwrap_or(0);
    let piece = u64::try_from(OPEN_PIECE).unwrap_or(u64::MAX);
    bytes.saturating_add(bytes.div_ceil(piece).saturating_mul(seal))
}

/// Locks a work with a new key.
///
/// # Errors
/// It cannot be read or written, or there is no randomness.
pub fn lock(work: impl Read, out: impl Write) -> std::io::Result<FileKey> {
    let seed = capita_chat::seal::seed();
    let key = FileKey(seed.map_err(|e| std::io::Error::other(e.to_string()))?);
    lock_again(&key, work, out)?;
    Ok(key)
}

/// Locks **the very same work** once more with the key it had: the same
/// file comes out, so a transfer goes on after a break. Two different works
/// under one key would open each other; the caller has checked the work by
/// its hash.
///
/// # Errors
/// It cannot be read or written.
pub fn lock_again(key: &FileKey, mut work: impl Read, mut out: impl Write) -> std::io::Result<()> {
    let bad = |why: String| std::io::Error::other(why);
    let cipher = key.cipher();
    let take = u64::try_from(OPEN_PIECE).unwrap_or(u64::MAX);
    let mut buf = Vec::with_capacity(OPEN_PIECE);
    for index in 0u32.. {
        buf.clear();
        (&mut work).take(take).read_to_end(&mut buf)?;
        if buf.is_empty() {
            break;
        }
        let open = Payload {
            msg: &buf,
            aad: TAG,
        };
        let locked = cipher.encrypt(&nonce(index), open);
        out.write_all(&locked.map_err(|_| bad("locking failed".into()))?)?;
    }
    out.flush()
}
