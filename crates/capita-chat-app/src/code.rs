// SPDX-License-Identifier: AGPL-3.0-only
//! The code a member shows to be found. It holds everything another phone
//! needs: whose account, which chat key, which mailbox knows where the phone
//! waits. The name in it is only what the shower calls themselves until the
//! chat is open; then the name card counts.
//!
//! `capita:chat?a=<account>&k=<chat key>&m=<mailbox key>&r=<relay>&i=<invitation>&n=<name>`
//! – keys in hex, relay and name percent-encoded.
//!
//! The code of a room ([`RoomCode`], ADR 0110) names its opener the same
//! way, and says what the room is: everybody in it can show it.
//!
//! `capita:room?a=…&k=…&m=…&r=…&f=<for whom: 0 all, 1 verified, 2 not>&s=<salt>&t=<title>`

use capita_chat::name::clean;
use capita_chat::reach::Hop;
use capita_chat::room::{Room, RoomKind, MAX_TITLE};
use capita_keys::types::AccountBytes;

/// What every code begins with.
pub const PREFIX: &str = "capita:chat?";
/// What every code of a room begins with.
pub const ROOM_PREFIX: &str = "capita:room?";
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
    /// The invitation: who is not verified may ask only with it.
    pub invitation: Option<[u8; 16]>,
    /// What the shower calls themselves. Not checked.
    pub name: String,
}

/// What the code of a room says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomCode {
    /// The room.
    pub room: Room,
    /// The mailbox that knows where the opener's phone waits.
    pub mailbox: Hop,
}

/// Bytes as hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes of a known number from hex.
fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N.checked_mul(2)? || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        let at = i.checked_mul(2)?;
        *o = u8::from_str_radix(text.get(at..at.checked_add(2)?)?, 16).ok()?;
    }
    Some(out)
}

/// 32 bytes from hex.
#[must_use]
pub fn key(text: &str) -> Option<[u8; 32]> {
    unhex(text)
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

/// What both codes begin with: whose phone, and where it is asked for.
fn address(prefix: &str, account: &AccountBytes, chat_key: &[u8; 32], mailbox: &Hop) -> String {
    let mut out = format!(
        "{prefix}a={}&k={}&m={}",
        hex(account),
        hex(chat_key),
        hex(&mailbox.key)
    );
    for r in &mailbox.relays {
        out.push_str("&r=");
        out.push_str(&escape(r));
    }
    out
}

/// The parts of a code.
struct Parts<'a> {
    account: AccountBytes,
    chat_key: [u8; 32],
    mailbox: Hop,
    all: Vec<(&'a str, &'a str)>,
}

impl<'a> Parts<'a> {
    fn read(prefix: &str, text: &'a str) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX {
            return None;
        }
        // A later version may say more: what is not known stays unread.
        let all = text
            .strip_prefix(prefix)?
            .split('&')
            .map(|part| part.split_once('='))
            .collect::<Option<Vec<_>>>()?;
        let relays = all.iter().filter(|(k, _)| *k == "r");
        let mut parts = Self {
            account: [0; 32],
            chat_key: [0; 32],
            mailbox: Hop {
                key: [0; 32],
                relays: relays.map(|(_, v)| unescape(v)).collect::<Option<_>>()?,
                direct: Vec::new(),
            },
            all,
        };
        parts.account = key(parts.get("a")?)?;
        parts.chat_key = key(parts.get("k")?)?;
        parts.mailbox.key = key(parts.get("m")?)?;
        parts.mailbox.valid().ok()?;
        Some(parts)
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        self.all.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
    }
}

impl Code {
    /// The code as text, for the QR code and to copy.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = address(PREFIX, &self.account, &self.chat_key, &self.mailbox);
        if let Some(i) = &self.invitation {
            out.push_str("&i=");
            out.push_str(&hex(i));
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
        let parts = Parts::read(PREFIX, text)?;
        let invitation = match parts.get("i") {
            Some(i) => Some(unhex(i)?),
            None => None,
        };
        let name = match parts.get("n") {
            Some(n) => clean(&unescape(n)?, MAX_NAME).unwrap_or_default(),
            None => String::new(),
        };
        Some(Self {
            account: parts.account,
            chat_key: parts.chat_key,
            mailbox: parts.mailbox,
            invitation,
            name,
        })
    }
}

impl RoomCode {
    /// The code as text, for the QR code and to copy.
    #[must_use]
    pub fn text(&self) -> String {
        let r = &self.room;
        let address = address(ROOM_PREFIX, &r.account, &r.opener, &self.mailbox);
        format!(
            "{address}&f={}&s={}&t={}",
            r.kind.byte(),
            hex(&r.salt),
            escape(&r.title)
        )
    }

    /// Reads the code of a room. `None` for anything that is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let parts = Parts::read(ROOM_PREFIX, text)?;
        let title = unescape(parts.get("t")?)?;
        // Its id counts every letter of the title: one that would be shown
        // otherwise is none.
        if clean(&title, MAX_TITLE).as_ref() != Some(&title) {
            return None;
        }
        Some(Self {
            room: Room {
                kind: RoomKind::from_byte(parts.get("f")?.parse().ok()?)?,
                opener: parts.chat_key,
                account: parts.account,
                salt: unhex(parts.get("s")?)?,
                title,
            },
            mailbox: parts.mailbox,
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
            invitation: Some([4; 16]),
            name: "Jörg & Söhne".into(),
        }
    }

    fn room() -> RoomCode {
        RoomCode {
            room: Room {
                kind: RoomKind::Unverified,
                opener: [2; 32],
                account: [1; 32],
                salt: [5; 16],
                title: "Gärten & Höfe".into(),
            },
            mailbox: code().mailbox,
        }
    }

    #[test]
    fn a_rooms_code_survives_its_text_and_is_no_other_code() {
        let text = room().text();
        assert!(text.is_ascii());
        assert_eq!(RoomCode::parse(&text), Some(room()));
        assert_eq!(Code::parse(&text), None);
        assert_eq!(RoomCode::parse(&code().text()), None);
        for bad in [
            &text.replace("&f=2", "&f=3"),
            &text.replace("&s=05", "&s=5"),
            &text.replace("&t=", "&t=%E2%9C%93"),
            &text.replace("&t=", "&u="),
        ] {
            assert_eq!(RoomCode::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_name_in_a_code_holds_no_tick() {
        let text = code().text().replace("&n=", "&n=%E2%9C%93%20");
        assert_eq!(Code::parse(&text), Some(code()));
        let old = text.replace(&format!("&i={}", hex(&[4; 16])), "");
        assert_eq!(Code::parse(&old).unwrap().invitation, None);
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
            &text.replace("%26", "%2"),
        ] {
            assert_eq!(Code::parse(bad), None, "{bad}");
        }
    }
}
