// SPDX-License-Identifier: AGPL-3.0-only
//! What can go wrong on the network, and why the other side said no.

use capita_chat::ChatError;

/// Why the other side refused a request. Travels as one byte; the app
/// turns it into words (rule 16: never a code on screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// Bytes that are no request.
    Malformed,
    /// The chat certificate does not hold (signature, days, key not on the
    /// account, a bot).
    Identity,
    /// The reach card does not hold or names another network key.
    Reach,
    /// A host showed itself where a member was expected, or a member asked
    /// a host-only thing of a device.
    Role,
    /// The account may not do this (not verified, banned, a second
    /// account).
    Denied,
    /// The daily quota is used up (diary 32).
    Quota,
    /// No box for this device here.
    UnknownBox,
    /// The device's box is full; the sender keeps the letter and tries
    /// again later.
    BoxFull,
    /// Larger than the rules allow.
    TooLarge,
    /// A request this side does not know.
    Unsupported,
    /// The host keeps as many boxes or forums as it can.
    Busy,
    /// Something only the box's own device may do.
    NotYours,
    /// Not now: this side cannot read the chain at the moment, or could not
    /// keep the letter. The sender tries the mailbox, or again later.
    NotNow,
}

impl Refusal {
    /// The byte on the wire.
    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            Self::Malformed => 1,
            Self::Identity => 2,
            Self::Reach => 3,
            Self::Role => 4,
            Self::Denied => 5,
            Self::Quota => 6,
            Self::UnknownBox => 7,
            Self::BoxFull => 8,
            Self::TooLarge => 9,
            Self::Unsupported => 10,
            Self::Busy => 11,
            Self::NotYours => 12,
            Self::NotNow => 13,
        }
    }

    /// The refusal of a byte; unknown bytes read as [`Refusal::Unsupported`].
    #[must_use]
    pub fn from_byte(b: u8) -> Self {
        match b {
            1 => Self::Malformed,
            2 => Self::Identity,
            3 => Self::Reach,
            4 => Self::Role,
            5 => Self::Denied,
            6 => Self::Quota,
            7 => Self::UnknownBox,
            8 => Self::BoxFull,
            9 => Self::TooLarge,
            11 => Self::Busy,
            12 => Self::NotYours,
            13 => Self::NotNow,
            _ => Self::Unsupported,
        }
    }

    /// The refusal for a failed check of the chat layer.
    #[must_use]
    pub fn of(e: &ChatError) -> Self {
        match e {
            ChatError::Denied(_) => Self::Denied,
            ChatError::QuotaReached => Self::Quota,
            ChatError::Malformed(_) => Self::Malformed,
            _ => Self::Identity,
        }
    }
}

/// An error of the network layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The other side could not be reached (offline, no path).
    Unreachable(String),
    /// The connection or stream ended early.
    Closed,
    /// No answer in time.
    Timeout,
    /// A frame larger than allowed.
    TooLarge,
    /// The other side refused.
    Refused(Refusal),
    /// A check of the chat layer failed here.
    Chat(ChatError),
    /// Bytes that are not what the protocol describes.
    Malformed(&'static str),
    /// An error of the transport.
    Transport(String),
}

impl NetError {
    /// Whether trying again later or elsewhere (the mailbox) may help: the
    /// other side was not there or could not just now, not that it said no.
    #[must_use]
    pub fn is_unreachable(&self) -> bool {
        matches!(
            self,
            Self::Unreachable(_)
                | Self::Closed
                | Self::Timeout
                | Self::Transport(_)
                | Self::Refused(Refusal::NotNow)
        )
    }
}

impl core::fmt::Display for NetError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for NetError {}

impl From<ChatError> for NetError {
    fn from(e: ChatError) -> Self {
        Self::Chat(e)
    }
}
