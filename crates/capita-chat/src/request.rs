// SPDX-License-Identifier: AGPL-3.0-only
//! The **request**: „I want to chat with you" – the reach card and a key
//! package of the asking phone, signed for the one phone it asks.
//!
//! Without the receiver in the signature whoever got a request could hand
//! it on: somebody else would read „Alice wants to chat", which Alice never
//! said, or give up an open chat with her for a new one she knows nothing
//! about.
//!
//! **Invited.** Who is not verified asks only where they were invited (ADR
//! 0110). The code of a phone holds an *invitation*, a secret only that phone
//! can make; a request brings it back. The id of a room does the same for
//! the room: only its code and those in it know it.

use capita_keys::encoding::blake2_256;
use ed25519_dalek::{Signature, VerifyingKey};

use crate::codec::{put_long, Reader};
use crate::group::ChatDevice;
use crate::reach::SignedReach;
use crate::ChatError;

/// Tag of the invitation in a phone's code.
pub const INVITE_TAG: &[u8] = b"capita/chat-invite/v1";
/// Tag of the signature.
pub const REQUEST_TAG: &[u8] = b"capita/chat-request/v1";

/// The invitation in a phone's code, from a secret of the phone.
#[must_use]
pub fn invitation(secret: &[u8; 32]) -> [u8; 16] {
    let long = blake2_256(&[INVITE_TAG, secret].concat());
    let mut short = [0; 16];
    short.iter_mut().zip(long).for_each(|(s, l)| *s = l);
    short
}

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// A chat with the phone, with the invitation of its code if there is
    /// one.
    Phone(Option<[u8; 16]>),
    /// The room with this id, which the phone opened.
    Room([u8; 32]),
}

/// A request as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRequest {
    /// Where the asking phone waits.
    pub reach: SignedReach,
    /// Its key package.
    pub key_package: Vec<u8>,
    /// Sent because theirs came while this phone's own was on its way: both
    /// want the chat, and they shall open it.
    pub answer: bool,
    /// What it is for.
    pub door: Door,
    /// Ed25519 signature of the asking chat key over `REQUEST_TAG ‖ chat key
    /// asked ‖ BLAKE2b-256(reach card, key package, answer, door)`.
    pub signature: [u8; 64],
}

fn content(
    reach: &SignedReach,
    key_package: &[u8],
    answer: bool,
    door: &Door,
) -> Result<Vec<u8>, ChatError> {
    let mut out = Vec::with_capacity(1024);
    put_long(&mut out, &reach.to_bytes()?, "reach")?;
    put_long(&mut out, key_package, "key package")?;
    out.push(u8::from(answer));
    match door {
        Door::Phone(None) => out.push(0),
        Door::Phone(Some(invitation)) => {
            out.push(1);
            out.extend_from_slice(invitation);
        }
        Door::Room(id) => {
            out.push(2);
            out.extend_from_slice(id);
        }
    }
    Ok(out)
}

fn signed_message(to: &[u8; 32], content: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(96);
    m.extend_from_slice(REQUEST_TAG);
    m.extend_from_slice(to);
    m.extend_from_slice(&blake2_256(content));
    m
}

impl SignedRequest {
    /// Asks the phone with the chat key `to`.
    ///
    /// # Errors
    /// A card that cannot be encoded; the signer failed.
    pub fn new(
        device: &ChatDevice,
        to: &[u8; 32],
        reach: SignedReach,
        key_package: Vec<u8>,
        answer: bool,
        door: Door,
    ) -> Result<Self, ChatError> {
        let content = content(&reach, &key_package, answer, &door)?;
        let signature = device.sign(&signed_message(to, &content))?;
        Ok(Self {
            reach,
            key_package,
            answer,
            door,
            signature,
        })
    }

    fn content(&self) -> Result<Vec<u8>, ChatError> {
        content(&self.reach, &self.key_package, self.answer, &self.door)
    }

    /// Whether `from` asked the phone with the chat key `to` – this very
    /// phone, not another one that handed the request on.
    ///
    /// # Errors
    /// [`ChatError::BadSignature`].
    pub fn verify(&self, from: &[u8; 32], to: &[u8; 32]) -> Result<(), ChatError> {
        let vk = VerifyingKey::from_bytes(from).map_err(|_| ChatError::BadSignature)?;
        vk.verify_strict(
            &signed_message(to, &self.content()?),
            &Signature::from_bytes(&self.signature),
        )
        .map_err(|_| ChatError::BadSignature)
    }

    /// The request as bytes.
    ///
    /// # Errors
    /// A card that cannot be encoded.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = self.content()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }

    /// Reads what [`SignedRequest::to_bytes`] wrote.
    ///
    /// # Errors
    /// Bytes that are no request.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ChatError> {
        let mut r = Reader::new(bytes);
        let reach = SignedReach::from_bytes(r.long("reach")?)?;
        let key_package = r.long("key package")?.to_vec();
        let answer = match r.u8("answer")? {
            0 => false,
            1 => true,
            _ => return Err(ChatError::Malformed("answer")),
        };
        let door = match r.u8("door")? {
            0 => Door::Phone(None),
            1 => Door::Phone(Some(r.array("invitation")?)),
            2 => Door::Room(r.array("room")?),
            _ => return Err(ChatError::Malformed("door")),
        };
        let signature = r.array("signature")?;
        r.end("request")?;
        Ok(Self {
            reach,
            key_package,
            answer,
            door,
            signature,
        })
    }
}
