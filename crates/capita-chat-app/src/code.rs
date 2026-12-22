// SPDX-License-Identifier: AGPL-3.0-only
//! The code a member shows to be found. It holds everything another phone
//! needs: whose account, which chat key, which mailbox knows where the phone
//! waits. The name in it is only what the shower calls themselves until the
//! chat is open; then the name card counts.
//!
//! `capita:chat?a=<account>&k=<chat key>&m=<mailbox key>&r=<relay>&n=<name>`
//! – keys in hex, relay and name percent-encoded.

use capita_chat::reach::Hop;
use capita_keys::types::AccountBytes;

/// What every code begins with.
pub const PREFIX: &str = "capita:chat?";
/// Longest code taken.
const MAX: usize = 1024;
/// Longest name taken from a code, in characters.
const MAX_NAME: usize = 64;

/// What a code says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// The member's account.
    pub account: AccountBytes,
    /// The phone's chat key.
    pub chat_key: [u8; 32],
    /// The mailbox that knows where the phone waits.
    pub mailbox: Hop,
    /// What the shower calls themselves. Not checked.
    pub name: String,
}

/// Bytes as hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 bytes from hex.
#[must_use]
pub fn key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        let at = i.checked_mul(2)?;
        *o = u8::from_str_radix(text.get(at..at.checked_add(2)?)?, 16).ok()?;
    }
    Some(out)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unescape(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let pair = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(core::str::from_utf8(&pair).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

impl Code {
    /// The code as text, for the QR code and to copy.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = format!(
            "{PREFIX}a={}&k={}&m={}",
            hex(&self.account),
            hex(&self.chat_key),
            hex(&self.mailbox.key)
        );
        for r in &self.mailbox.relays {
            out.push_str("&r=");
            out.push_str(&escape(r));
        }
        if !self.name.is_empty() {
            out.push_str("&n=");
            out.push_str(&escape(&self.name));
        }
        out
    }

    /// Reads a code. `None` for anything that is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX {
            return None;
        }
        let (mut account, mut chat_key, mut mailbox) = (None, None, None);
        let mut relays = Vec::new();
        let mut name = String::new();
        for part in text.strip_prefix(PREFIX)?.split('&') {
            let (k, v) = part.split_once('=')?;
            match k {
                "a" => account = Some(key(v)?),
                "k" => chat_key = Some(key(v)?),
                "m" => mailbox = Some(key(v)?),
                "r" => relays.push(unescape(v)?),
                "n" => {
                    name = unescape(v)?
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(MAX_NAME)
                        .collect::<String>()
                        .trim()
                        .to_owned();
                }
                // A later version may say more.
                _ => {}
            }
        }
        let mailbox = Hop {
            key: mailbox?,
            relays,
            direct: Vec::new(),
        };
        mailbox.valid().ok()?;
        Some(Self {
            account: account?,
            chat_key: chat_key?,
            mailbox,
            name,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn code() -> Code {
        Code {
            account: [1; 32],
            chat_key: [2; 32],
            mailbox: Hop {
                key: [3; 32],
                relays: vec!["https://relay.example:8443".into()],
                direct: Vec::new(),
            },
            name: "Jörg & Söhne = 100 %".into(),
        }
    }

    #[test]
    fn a_code_survives_its_text() {
        let text = code().text();
        assert!(text.is_ascii());
        assert_eq!(Code::parse(&text), Some(code()));
        assert_eq!(Code::parse(&format!(" {text}\n")), Some(code()));
        // More than this version knows is fine.
        assert_eq!(Code::parse(&format!("{text}&z=1")), Some(code()));
    }

    #[test]
    fn what_is_no_code_is_none() {
        let text = code().text();
        for bad in [
            "",
            "https://capitamoney.com",
            "capita:chat?",
            "capita:chat?a=1",
            &text.replace("k=", "q="),
            &text.replace("&m=03", "&m=zz"),
            &text.replace("https", "ftp"),
            &format!("{text}{}", "x".repeat(2000)),
            &text.replace("%25", "%2"),
        ] {
            assert_eq!(Code::parse(bad), None, "{bad}");
        }
    }
}
