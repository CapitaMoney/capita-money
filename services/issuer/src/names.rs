// SPDX-License-Identifier: AGPL-3.0-only
//! The name card (ADR 0032): the name a member is shown with in the chat,
//! signed for the account. It goes to the phone with the claim, and only
//! there: this service does not keep it, the chain never sees it.
//!
//! The bytes are those of `capita_chat::name::NameCard` (a test holds them
//! together): written here in a few lines, so that the identity service does
//! not carry a whole chat along.

use capita_person_key::canonical::Name;
use ed25519_dalek::{Signer as _, SigningKey};

/// Domain tag of what is signed.
const TAG: &[u8] = b"capita/name-card/v1";
/// Longest name, in bytes of UTF-8.
const MAX: usize = 128;

/// `ERIKA` of a machine-readable line as `Erika`; a name that has small
/// letters already stays as it is.
fn written(name: &str) -> String {
    if name.chars().any(char::is_lowercase) {
        return name.to_owned();
    }
    let mut out = String::with_capacity(name.len());
    let mut start = true;
    for c in name.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphanumeric();
    }
    out
}

/// The shown name: first given name and family name, as on the document
/// (default of `verified-chat.md`, an open question of the owner).
#[must_use]
pub fn shown(name: &Name) -> String {
    let first = name.given.split_whitespace().next().unwrap_or_default();
    let family = name.family.split_whitespace().collect::<Vec<_>>().join(" ");
    written(format!("{first} {family}").trim())
}

/// The signed card for `account`, or `None` for a name that is empty or too
/// long to show.
#[must_use]
pub fn card(key: &SigningKey, account: &[u8; 32], name: &str, day: u32) -> Option<Vec<u8>> {
    let len = u16::try_from(name.len()).ok().filter(|n| *n > 0)?;
    if name.len() > MAX {
        return None;
    }
    let body = [
        &account[..],
        &day.to_le_bytes(),
        &key.verifying_key().to_bytes(),
        &len.to_le_bytes(),
        name.as_bytes(),
    ]
    .concat();
    let signature = key.sign(&[TAG, &body].concat()).to_bytes();
    Some([&body[..], &signature].concat())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use capita_chat::name::NameCard;

    fn name(given: &str, family: &str) -> String {
        shown(&Name {
            given: given.into(),
            family: family.into(),
        })
    }

    #[test]
    fn the_first_given_name_and_the_family_name() {
        assert_eq!(name("ERIKA MARIA", "MUSTERMANN"), "Erika Mustermann");
        assert_eq!(name("ANNA", "VON DER  HEIDE"), "Anna Von Der Heide");
        assert_eq!(name("JEAN-LUC", "O'NEIL"), "Jean-Luc O'Neil");
        assert_eq!(name("Zoë", "de Vries"), "Zoë de Vries");
        assert_eq!(name("", "MADONNA"), "Madonna");
    }

    #[test]
    fn every_app_takes_the_card_for_its_account_only() {
        let key = SigningKey::from_bytes(&[5; 32]);
        let trusted = [key.verifying_key().to_bytes()];
        let bytes = card(&key, &[1; 32], "Erika Mustermann", 20_500).unwrap();
        let card = NameCard::from_bytes(&bytes).unwrap();
        assert_eq!((card.name.as_str(), card.day), ("Erika Mustermann", 20_500));
        assert_eq!(card.verify(&[1; 32], &trusted), Ok(()));
        assert!(card.verify(&[2; 32], &trusted).is_err());
        assert!(card.verify(&[1; 32], &[[9; 32]]).is_err());
    }

    #[test]
    fn no_card_for_a_name_nobody_can_show() {
        let key = SigningKey::from_bytes(&[5; 32]);
        assert_eq!(card(&key, &[1; 32], "", 1), None);
        assert_eq!(card(&key, &[1; 32], &"x".repeat(129), 1), None);
    }
}
