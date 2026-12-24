// SPDX-License-Identifier: AGPL-3.0-only
//! A **room**: a chat of several people (ADR 0110). Whoever opens it says
//! for whom it is and lets people in, one by one; nobody else can. What the
//! room is – who opened it, for whom, its title – is hashed into its id, and
//! the id is the id of the MLS group: whoever joins by a code gets the room
//! the code speaks of, or none.

use capita_keys::encoding::blake2_256;
use capita_keys::types::AccountBytes;

use crate::codec::{put_short, Reader};
use crate::name::clean;
use crate::rights::{Denied, Writer};
use crate::ChatError;

/// Domain tag of room ids.
pub const ROOM_TAG: &[u8] = b"capita/chat-room/v1";
/// Longest title, in characters.
pub const MAX_TITLE: usize = 40;

/// Whom a room is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    /// Everybody, except minors: unverified people may be here.
    All,
    /// Verified people only.
    Verified,
    /// Unverified people only.
    Unverified,
}

impl RoomKind {
    /// The kind as a byte.
    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            Self::All => 0,
            Self::Verified => 1,
            Self::Unverified => 2,
        }
    }

    /// The kind of a byte.
    #[must_use]
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(Self::All),
            1 => Some(Self::Verified),
            2 => Some(Self::Unverified),
            _ => None,
        }
    }

    /// Whether somebody may be in such a room.
    ///
    /// # Errors
    /// [`Denied`]: why not.
    pub fn fits(self, who: &Writer) -> Result<(), Denied> {
        match self {
            Self::Verified if !who.verified => Err(Denied::NotVerified),
            Self::Verified => Ok(()),
            Self::Unverified if who.verified => Err(Denied::Verified),
            // A minor whose verification ran out stays a minor.
            Self::All | Self::Unverified if who.minor => Err(Denied::Minor),
            Self::All | Self::Unverified => Ok(()),
        }
    }
}

/// What a room is. Never changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    /// Whom it is for.
    pub kind: RoomKind,
    /// The chat key of the phone that opened it: the only one that lets
    /// people in and out.
    pub opener: [u8; 32],
    /// The account that opened it.
    pub account: AccountBytes,
    /// Random, so that nobody guesses the id.
    pub salt: [u8; 16],
    /// The title.
    pub title: String,
}

impl Room {
    /// The room's id, also the id of its MLS group.
    ///
    /// # Errors
    /// A title that is none ([`clean`]).
    pub fn id(&self) -> Result<[u8; 32], ChatError> {
        Ok(blake2_256(&[ROOM_TAG, &self.to_bytes()?].concat()))
    }

    /// The room as bytes.
    ///
    /// # Errors
    /// As [`Room::id`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        if clean(&self.title, MAX_TITLE).as_ref() != Some(&self.title) {
            return Err(ChatError::Malformed("room title"));
        }
        let mut out = vec![self.kind.byte()];
        out.extend_from_slice(&self.opener);
        out.extend_from_slice(&self.account);
        out.extend_from_slice(&self.salt);
        put_short(&mut out, self.title.as_bytes(), "room title")?;
        Ok(out)
    }

    /// Reads what [`Room::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no room.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let room = Self {
            kind: RoomKind::from_byte(r.u8("room kind")?)
                .ok_or(ChatError::Malformed("room kind"))?,
            opener: r.array("room opener")?,
            account: r.array("room account")?,
            salt: r.array("room salt")?,
            title: String::from_utf8(r.short("room title")?.to_vec())
                .map_err(|_| ChatError::Malformed("room title"))?,
        };
        r.end("room")?;
        room.to_bytes()?;
        Ok(room)
    }
}
