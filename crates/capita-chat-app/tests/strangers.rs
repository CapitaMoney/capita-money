// SPDX-License-Identifier: AGPL-3.0-only
//! What strangers send, broken in every way a dice finds (task 2.69,
//! `tools/hostile`): nothing here may crash or hang.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, missing_docs)]

use capita_hostile::{feed, rounds};

use capita_chat::reach::Hop;
use capita_chat_app::Code;

#[test]
fn codes() {
    let code = Code {
        account: [1; 32],
        chat_key: [2; 32],
        mailbox: Hop {
            key: [3; 32],
            relays: vec!["https://relay.example/".into()],
            direct: vec![],
        },
        name: "Zoë & 100 %".into(),
    };
    assert_eq!(Code::parse(&code.text()), Some(code.clone()));
    feed(
        "code",
        &[code.text().into_bytes()],
        rounds(60_000),
        |bytes| {
            if let Some(code) = Code::parse(&String::from_utf8_lossy(bytes)) {
                assert_eq!(Code::parse(&code.text()), Some(code));
            }
        },
    );
}
