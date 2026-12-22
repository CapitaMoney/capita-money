// SPDX-License-Identifier: AGPL-3.0-only
//! The reach card: where a device waits on the network, signed by its chat
//! key (ADR 0039).
//!
//! The chain binds the account's Capita key; the chat certificate binds the
//! device's chat key to it ([`crate::cert`]); the reach card binds the
//! device's **network key** – the key the transport authenticates every
//! connection with (iroh: the endpoint id) – and its **box key**, the key
//! letters are sealed to ([`crate::seal`]). So every connection, every
//! letter and every mailbox belongs to a Capita account, and nobody needs a
//! server to say so:
//!
//! `Capita key → chat key (certificate) → network key + box key (reach card)`.
//!
//! Why the network key is not the chat key itself: the transport signs its
//! handshakes with its key, MLS signs messages with the chat key – one key
//! per job. The network key may also change (a new install, a fresh key for
//! less tracking by relays) without a fingerprint prompt: the chat key signs
//! the new card.

use std::net::SocketAddr;

use ed25519_dalek::{Signature, VerifyingKey};

use crate::codec::{put_short, Reader};
use crate::ChatError;

/// Domain tag of what the chat key signs.
pub const REACH_TAG: &[u8] = b"capita/chat-reach/v1";
/// Version byte of the encoding.
const VERSION: u8 = 1;
/// Most relays and most direct addresses per hop.
pub const MAX_ADDRS: usize = 4;
/// Longest relay URL, in bytes.
pub const MAX_URL: usize = 200;

/// One place on the network: a key and where it may be found.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hop {
    /// The network key (Ed25519 public key; with iroh the endpoint id).
    pub key: [u8; 32],
    /// Relays where it waits (`https://…` or `http://…`), home relay first.
    pub relays: Vec<String>,
    /// Direct addresses (`ip:port`), if it has any worth naming.
    pub direct: Vec<String>,
}

impl Hop {
    /// A hop with only a key.
    #[must_use]
    pub fn key(key: [u8; 32]) -> Self {
        Self {
            key,
            relays: Vec::new(),
            direct: Vec::new(),
        }
    }

    /// Whether these are addresses at all, and not too many.
    ///
    /// # Errors
    /// [`ChatError::Malformed`].
    pub fn valid(&self) -> Result<(), ChatError> {
        if self.relays.len() > MAX_ADDRS || self.direct.len() > MAX_ADDRS {
            return Err(ChatError::Malformed("too many addresses"));
        }
        for url in &self.relays {
            let rest = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .ok_or(ChatError::Malformed("relay url"))?;
            if url.len() > MAX_URL || rest.is_empty() || !url.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(ChatError::Malformed("relay url"));
            }
        }
        for addr in &self.direct {
            addr.parse::<SocketAddr>()
                .map_err(|_| ChatError::Malformed("direct address"))?;
        }
        Ok(())
    }

    /// The hop as bytes.
    ///
    /// # Errors
    /// Addresses that are no addresses.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = Vec::with_capacity(100);
        self.write(&mut out)?;
        Ok(out)
    }

    /// Reads what [`Hop::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no hop.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let hop = Self::read(&mut r)?;
        r.end("hop")?;
        Ok(hop)
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<(), ChatError> {
        self.valid()?;
        out.extend_from_slice(&self.key);
        for list in [&self.relays, &self.direct] {
            out.push(u8::try_from(list.len()).map_err(|_| ChatError::Malformed("addresses"))?);
            for a in list {
                put_short(out, a.as_bytes(), "address")?;
            }
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, ChatError> {
        let key = r.array("hop key")?;
        let mut lists = [Vec::new(), Vec::new()];
        for list in &mut lists {
            let n = usize::from(r.u8("addresses")?);
            if n > MAX_ADDRS {
                return Err(ChatError::Malformed("too many addresses"));
            }
            for _ in 0..n {
                let a = String::from_utf8(r.short("address")?.to_vec())
                    .map_err(|_| ChatError::Malformed("address"))?;
                list.push(a);
            }
        }
        let [relays, direct] = lists;
        let hop = Self {
            key,
            relays,
            direct,
        };
        hop.valid()?;
        Ok(hop)
    }
}

/// What a device says about itself on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    /// The device itself: its network key and where it waits.
    pub device: Hop,
    /// The device's box key (X25519): letters to it are sealed to this key
    /// ([`crate::seal`]).
    pub box_key: [u8; 32],
    /// The mailbox that keeps the device's letters while it is offline, if
    /// it has one: the mailbox host's network key and where it waits.
    pub mailbox: Option<Hop>,
    /// First day the card holds (days since 1970-01-01, UTC).
    pub from_day: u32,
    /// Last day it holds.
    pub until_day: u32,
}

impl Reach {
    /// The card as bytes, without signature.
    ///
    /// # Errors
    /// Addresses that are not addresses, or too many of them.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = Vec::with_capacity(200);
        out.push(VERSION);
        self.device.write(&mut out)?;
        out.extend_from_slice(&self.box_key);
        match &self.mailbox {
            None => out.push(0),
            Some(hop) => {
                out.push(1);
                hop.write(&mut out)?;
            }
        }
        out.extend_from_slice(&self.from_day.to_le_bytes());
        out.extend_from_slice(&self.until_day.to_le_bytes());
        Ok(out)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, ChatError> {
        if r.u8("reach version")? != VERSION {
            return Err(ChatError::Malformed("reach version"));
        }
        let device = Hop::read(r)?;
        let box_key = r.array("box key")?;
        let mailbox = match r.u8("mailbox flag")? {
            0 => None,
            1 => Some(Hop::read(r)?),
            _ => return Err(ChatError::Malformed("mailbox flag")),
        };
        let from_day = r.u32("from day")?;
        let until_day = r.u32("until day")?;
        Ok(Self {
            device,
            box_key,
            mailbox,
            from_day,
            until_day,
        })
    }

    /// The bytes the chat key signs: `REACH_TAG ‖ chat key ‖ card`.
    pub(crate) fn signed_message(&self, chat_key: &[u8; 32]) -> Result<Vec<u8>, ChatError> {
        let mut m = Vec::with_capacity(256);
        m.extend_from_slice(REACH_TAG);
        m.extend_from_slice(chat_key);
        m.extend_from_slice(&self.to_bytes()?);
        Ok(m)
    }
}

/// A reach card with the chat key's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedReach {
    /// The card.
    pub reach: Reach,
    /// The chat key that signed it (must be the key of the member's
    /// certificate).
    pub chat_key: [u8; 32],
    /// Ed25519 signature of the chat key over [`REACH_TAG`] ‖ chat key ‖
    /// card.
    pub signature: [u8; 64],
}

impl SignedReach {
    /// Checks the card for a member whose certificate names `chat_key`:
    /// the same key, the signature, valid `today`, not longer than
    /// `max_days` (`chat.cert_days`).
    ///
    /// # Errors
    /// [`ChatError::KeyMismatch`], [`ChatError::BadSignature`],
    /// [`ChatError::Expired`], or an address that is no address.
    pub fn verify(&self, chat_key: &[u8; 32], today: u32, max_days: u32) -> Result<(), ChatError> {
        if &self.chat_key != chat_key {
            return Err(ChatError::KeyMismatch);
        }
        let r = &self.reach;
        let span = r
            .until_day
            .checked_sub(r.from_day)
            .ok_or(ChatError::Expired)?;
        if span >= max_days || today < r.from_day || today > r.until_day {
            return Err(ChatError::Expired);
        }
        let vk = VerifyingKey::from_bytes(chat_key).map_err(|_| ChatError::BadSignature)?;
        vk.verify_strict(
            &r.signed_message(chat_key)?,
            &Signature::from_bytes(&self.signature),
        )
        .map_err(|_| ChatError::BadSignature)
    }

    /// The signed card as bytes.
    ///
    /// # Errors
    /// A card that cannot be encoded.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = self.reach.to_bytes()?;
        out.extend_from_slice(&self.chat_key);
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads what [`SignedReach::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no signed card.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let reach = Reach::read(&mut r)?;
        let chat_key = r.array("chat key")?;
        let signature = r.array("signature")?;
        r.end("reach")?;
        Ok(Self {
            reach,
            chat_key,
            signature,
        })
    }
}
