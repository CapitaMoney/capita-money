// SPDX-License-Identifier: AGPL-3.0-only
//! What a chat message holds (inside the encryption): the text and,
//! for a comment, the message it comments on (owner: „comments under each
//! chat“). Threads are built by the app from these parents.

use capita_keys::encoding::blake2_256;

use crate::codec::{option, put_long, put_option, Reader};
use crate::ChatError;

/// Domain tag of message ids.
pub const MESSAGE_ID_TAG: &[u8] = b"capita/chat-message/v1";
/// Longest text, in bytes of UTF-8.
pub const MAX_TEXT: usize = 16 * 1024;

/// One chat message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    /// The message this one comments on, if any ([`message_id`]).
    pub parent: Option<[u8; 32]>,
    /// The text.
    pub text: String,
}

impl ChatMessage {
    /// A message that starts a thread.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self {
            parent: None,
            text: text.to_owned(),
        }
    }

    /// A comment under `parent`.
    #[must_use]
    pub fn comment(parent: [u8; 32], text: &str) -> Self {
        Self {
            parent: Some(parent),
            text: text.to_owned(),
        }
    }

    /// The message as bytes: version, parent, text.
    ///
    /// # Errors
    /// Empty text or text longer than [`MAX_TEXT`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        check_text(&self.text)?;
        let mut out = Vec::with_capacity(self.text.len().saturating_add(40));
        out.push(1);
        put_option(&mut out, self.parent.as_ref());
        put_long(&mut out, self.text.as_bytes(), "text")?;
        Ok(out)
    }

    /// Reads what [`ChatMessage::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no message.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        if r.u8("message version")? != 1 {
            return Err(ChatError::Malformed("message version"));
        }
        let parent = option(&mut r, "parent")?;
        let text = String::from_utf8(r.long("text")?.to_vec())
            .map_err(|_| ChatError::Malformed("text"))?;
        r.end("message")?;
        check_text(&text)?;
        Ok(Self { parent, text })
    }
}

/// Longest description of a call (SDP), in bytes.
pub const MAX_CALL: usize = 32 * 1024;

/// A step of a video call between two (ADR 0072). Only what the two phones
/// tell each other to find the way; picture and sound go from phone to
/// phone, sealed with keys whose fingerprints stand in these texts. So who
/// is on the picture is who signed the step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallStep {
    /// Calls; the text describes the caller's side. The message's id names
    /// the call.
    Ring(String),
    /// Takes the call with this id; the text describes the other side.
    Answer([u8; 32], String),
    /// Ends the call with this id, or does not take it.
    End([u8; 32]),
}

/// A [`CallStep`] with the time it was written: a call that comes late is a
/// missed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSignal {
    /// Seconds since 1970-01-01 by the sender's clock.
    pub at: u64,
    /// The step.
    pub step: CallStep,
}

/// A step in a room that is not a message (ADR 0110).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomStep {
    /// To the opener: takes themselves out of the room.
    Leave,
    /// From the opener: the room is over.
    End,
}

/// What a letter of a chat holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// Something written.
    Text(ChatMessage),
    /// A step of a call.
    Call(CallSignal),
    /// A step in a room.
    Room(RoomStep),
}

/// First byte of a call's step; a [`ChatMessage`] begins with 1.
const CALL: u8 = 2;
/// First byte of a step in a room.
const ROOM: u8 = 3;

impl Body {
    /// As bytes.
    ///
    /// # Errors
    /// Text or description empty or too long.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let CallSignal { at, step } = match self {
            Self::Text(m) => return m.to_bytes(),
            Self::Call(c) => c,
            Self::Room(RoomStep::Leave) => return Ok(vec![ROOM, 0]),
            Self::Room(RoomStep::End) => return Ok(vec![ROOM, 1]),
        };
        let (kind, ring, text) = match step {
            CallStep::Ring(text) => (0, None, text.as_str()),
            CallStep::Answer(ring, text) => (1, Some(ring), text.as_str()),
            CallStep::End(ring) => (2, Some(ring), ""),
        };
        check_call(kind, text)?;
        let mut out = vec![CALL, kind];
        out.extend_from_slice(&at.to_le_bytes());
        put_option(&mut out, ring);
        put_long(&mut out, text.as_bytes(), "call")?;
        Ok(out)
    }

    /// Reads what [`Body::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are neither.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        match bytes {
            [ROOM, 0] => return Ok(Self::Room(RoomStep::Leave)),
            [ROOM, 1] => return Ok(Self::Room(RoomStep::End)),
            _ => {}
        }
        if bytes.first() != Some(&CALL) {
            return ChatMessage::from_bytes(bytes).map(Self::Text);
        }
        let mut r = Reader::new(bytes);
        r.u8("call version")?;
        let kind = r.u8("call step")?;
        let at = u64::from_le_bytes(r.array("call time")?);
        let ring = option(&mut r, "call")?;
        let text = String::from_utf8(r.long("call")?.to_vec())
            .map_err(|_| ChatError::Malformed("call"))?;
        r.end("call")?;
        check_call(kind, &text)?;
        let step = match (kind, ring) {
            (0, None) => CallStep::Ring(text),
            (1, Some(ring)) => CallStep::Answer(ring, text),
            (2, Some(ring)) => CallStep::End(ring),
            _ => return Err(ChatError::Malformed("call step")),
        };
        Ok(Self::Call(CallSignal { at, step }))
    }
}

fn check_call(kind: u8, text: &str) -> Result<(), ChatError> {
    if text.len() > MAX_CALL || text.is_empty() != (kind == 2) {
        Err(ChatError::Malformed("call"))
    } else {
        Ok(())
    }
}

pub(crate) fn check_text(text: &str) -> Result<(), ChatError> {
    if text.trim().is_empty() || text.len() > MAX_TEXT {
        Err(ChatError::Malformed("text"))
    } else {
        Ok(())
    }
}

/// The id of a message: BLAKE2b-256 of `MESSAGE_ID_TAG ‖` the encrypted
/// message as sent. Sender and receivers hold the same bytes.
#[must_use]
pub fn message_id(wire: &[u8]) -> [u8; 32] {
    let mut m = Vec::with_capacity(wire.len().saturating_add(32));
    m.extend_from_slice(MESSAGE_ID_TAG);
    m.extend_from_slice(wire);
    blake2_256(&m)
}
