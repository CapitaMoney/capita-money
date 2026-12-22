// SPDX-License-Identifier: AGPL-3.0-only
//! The **request**: „I want to chat with you" – the reach card and a key
//! package of the asking phone, signed for the one phone it asks.
//!
//! Without the receiver in the signature whoever got a request could hand
//! it on: somebody else would read „Alice wants to chat", which Alice never
//! said, or give up an open chat with her for a new one she knows nothing
//! about.

use capita_keys::encoding::blake2_256;
use ed25519_dalek::{Signature, VerifyingKey};

use crate::codec::{put_long, Reader};
use crate::group::ChatDevice;
use crate::reach::SignedReach;
use crate::ChatError;

/// Tag of the signature.
pub const REQUEST_TAG: &[u8] = b"capita/chat-request/v1";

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
    /// Ed25519 signature of the asking chat key over `REQUEST_TAG ‖ chat key
    /// asked ‖ BLAKE2b-256(reach card, key package, answer)`.
    pub signature: [u8; 64],
}

fn content(reach: &SignedReach, key_package: &[u8], answer: bool) -> Result<Vec<u8>, ChatError> {
    let mut out = Vec::with_capacity(1024);
    put_long(&mut out, &reach.to_bytes()?, "reach")?;
    put_long(&mut out, key_package, "key package")?;
    out.push(u8::from(answer));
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
    ) -> Result<Self, ChatError> {
        let signature =
            device.sign(&signed_message(to, &content(&reach, &key_package, answer)?))?;
        Ok(Self {
            reach,
            key_package,
            answer,
            signature,
        })
    }

    /// Whether `from` asked the phone with the chat key `to` – this very
    /// phone, not another one that handed the request on.
    ///
    /// # Errors
    /// [`ChatError::BadSignature`].
    pub fn verify(&self, from: &[u8; 32], to: &[u8; 32]) -> Result<(), ChatError> {
        let vk = VerifyingKey::from_bytes(from).map_err(|_| ChatError::BadSignature)?;
        vk.verify_strict(
            &signed_message(to, &content(&self.reach, &self.key_package, self.answer)?),
            &Signature::from_bytes(&self.signature),
        )
        .map_err(|_| ChatError::BadSignature)
    }

    /// The request as bytes.
    ///
    /// # Errors
    /// A card that cannot be encoded.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ChatError> {
        let mut out = content(&self.reach, &self.key_package, self.answer)?;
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
        let signature = r.array("signature")?;
        r.end("request")?;
        Ok(Self {
            reach,
            key_package,
            answer,
            signature,
        })
    }
}
