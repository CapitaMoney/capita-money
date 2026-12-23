// SPDX-License-Identifier: AGPL-3.0-only
//! What strangers send, broken in every way a dice finds (task 2.69,
//! `tools/hostile`): nothing here may crash or hang.
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, missing_docs)]

use capita_hostile::{feed, rounds};

use capita_door::encoding::{parse_ticket, ticket_text};
use capita_door::types::{DoorId, DoorSignature, Ticket, TicketSerial};

#[test]
fn tickets() {
    let ticket = Ticket {
        door: DoorId(7),
        serial: TicketSerial([9; 16]),
    };
    let text = ticket_text(&ticket, &DoorSignature([0xab; 64]));
    assert!(parse_ticket(&text).is_some());
    feed("ticket", &[text.into_bytes()], rounds(60_000), |bytes| {
        let text = String::from_utf8_lossy(bytes);
        if let Some((ticket, signature)) = parse_ticket(&text) {
            assert_eq!(ticket_text(&ticket, &signature), text.trim().to_lowercase());
        }
    });
}
