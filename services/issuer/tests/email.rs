// Capita Money – capita-issuer
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or
// FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License
// for more details: <https://www.gnu.org/licenses/>.

//! The e-mail step (ADR 0181): a code to an address, before there is an
//! account. No mail leaves the tests.
#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

mod common;

use std::sync::{Arc, Mutex};

use capita_issuer::config::Config;
use capita_issuer::email::{mail, read_address, EmailCheck, Limits, Mail, No, Post};
use capita_issuer::steps::Proven;
use serde_json::json;

const NOW: u64 = 1_798_000_000;
const MINUTE: u64 = 60;
const DAY: u64 = 86_400;

/// Keeps the mails instead of sending them; `down`: none gets through.
#[derive(Clone, Default)]
struct Box_ {
    mails: Arc<Mutex<Vec<Mail>>>,
    down: Arc<Mutex<bool>>,
}
impl Post for Box_ {
    fn send(&self, mail: &Mail) -> Result<(), String> {
        if *self.down.lock().unwrap() {
            return Err("no route".into());
        }
        self.mails.lock().unwrap().push(mail.clone());
        Ok(())
    }
}
impl Box_ {
    /// The code in the last mail.
    fn code(&self) -> String {
        let mails = self.mails.lock().unwrap();
        mails
            .last()
            .unwrap()
            .subject
            .rsplit(' ')
            .next()
            .unwrap()
            .to_owned()
    }
}

fn check(limits: Limits) -> (EmailCheck, Box_) {
    let post = Box_::default();
    (
        EmailCheck::with(Some(Box::new(post.clone())), "SysTr", limits),
        post,
    )
}
fn other(code: &str) -> &'static str {
    if code == "000000" {
        "000001"
    } else {
        "000000"
    }
}

#[test]
fn a_code_counts_once_and_the_address_is_forgotten() {
    let (email, post) = check(Limits::default());
    let sent = email.start(" Ada+capita@Example.org ", "en", NOW).unwrap();
    assert!(sent.code.is_none(), "the code is in the mail only");
    assert_eq!(sent.session.len(), 32);
    assert_eq!(email.open(NOW), 1);
    let code = post.code();
    assert_eq!(post.mails.lock().unwrap()[0].to, "Ada+capita@Example.org");
    assert_eq!(
        email.confirm(&sent.session, other(&code), NOW).err(),
        Some(No::WrongCode)
    );
    let proven = email.confirm(&sent.session, &code, NOW).unwrap();
    assert!(
        proven == Proven::new("ada@example.org").unwrap(),
        "one way of writing it"
    );
    assert_eq!(email.open(NOW), 0);
    assert_eq!(
        email.confirm(&sent.session, &code, NOW).err(),
        Some(No::Over)
    );
}

#[test]
fn a_code_ends_with_its_time_and_with_the_fifth_wrong_try() {
    let (email, post) = check(Limits::default());
    let old = email.start("ada@example.org", "en", NOW).unwrap();
    let code = post.code();
    assert_eq!(
        email.confirm(&old.session, &code, NOW + 30 * MINUTE).err(),
        Some(No::Over)
    );
    assert_eq!(email.open(NOW + 30 * MINUTE), 0);

    let guessed = email.start("ben@example.org", "en", NOW).unwrap();
    let code = post.code();
    for _ in 0..4 {
        assert_eq!(
            email.confirm(&guessed.session, other(&code), NOW).err(),
            Some(No::WrongCode)
        );
    }
    assert_eq!(
        email.confirm(&guessed.session, other(&code), NOW).err(),
        Some(No::Over)
    );
    assert_eq!(
        email.confirm(&guessed.session, &code, NOW).err(),
        Some(No::Over)
    );
}

#[test]
fn nobody_can_fill_a_strangers_box() {
    let (email, post) = check(Limits {
        mails_a_day: 7,
        ..Limits::default()
    });
    let start = |to: &str, at: u64| email.start(to, "en", at).err();
    assert_eq!(start("ada@example.org", NOW), None);
    assert_eq!(start("ADA@example.org", NOW + 59), Some(No::Wait));
    for n in 1..5 {
        assert_eq!(start("ada@example.org", NOW + n * MINUTE), None);
    }
    assert_eq!(
        start("ada@example.org", NOW + 10 * MINUTE),
        Some(No::TooMany)
    );
    // What stands behind a plus reaches the same box.
    let same_box = start("Ada+2@example.org", NOW + 10 * MINUTE);
    assert_eq!(same_box, Some(No::TooMany));
    // Everybody together: two more, then none until tomorrow.
    assert_eq!(start("ben@example.org", NOW), None);
    assert_eq!(start("eve@example.org", NOW), None);
    assert_eq!(start("kim@example.org", NOW), Some(No::NotSent));
    assert_eq!(post.mails.lock().unwrap().len(), 7);
    assert_eq!(start("ada@example.org", NOW + DAY), None);
}

#[test]
fn a_mail_that_does_not_go_out_leaves_nothing_behind() {
    let (email, post) = check(Limits::default());
    *post.down.lock().unwrap() = true;
    assert_eq!(
        email.start("ada@example.org", "en", NOW).err(),
        Some(No::NotSent)
    );
    assert_eq!(email.open(NOW), 0);
}

#[test]
fn an_address_is_one_address_on_one_line() {
    for good in [
        "a@b.de",
        "ada.lovelace+capita@mail.example.org",
        " o'neil_1@xn--bcher-kva.example ",
    ] {
        assert_eq!(read_address(good).as_deref(), Some(good.trim()));
    }
    let long = format!("{}@example.org", "a".repeat(65));
    for bad in [
        "",
        "ada",
        "ada@",
        "@example.org",
        "ada@example",
        "ada@example.o",
        "a@b@example.org",
        "ada@example.org, eve@example.org",
        "ada@example.org\r\nBcc: eve@example.org",
        "ada@example.org\nx",
        "Ada <ada@example.org>",
        "a..b@example.org",
        "ada@.org",
        "ada@example..org",
        "ada@example.org.",
        "ada@[127.0.0.1]",
        "a\0b@example.org",
        "-ada@example.org",
        "ada@-example.org",
        "ada@exa_mple.org",
        "v\u{131}ctim@example.org",
        "ada\u{200b}@example.org",
        "jörg@example.org",
        "ada@bücher.example",
        &long,
    ] {
        assert_eq!(read_address(bad), None, "{bad:?}");
    }
}

#[test]
fn the_mail_is_in_the_language_of_the_app() {
    let german = mail("ada@example.org", "012345", "SysTr", 30, "de");
    assert_eq!(german.subject, "Ihr Code für SysTr: 012345");
    assert!(german.text.contains("012345") && german.text.contains("30 Minuten"));
    let english = mail("ada@example.org", "012345", "SysTr", 30, "fr");
    assert!(english.text.contains("30 minutes"));
    assert!(!format!("{}{}", german.text, english.text).contains("http"));
}

#[test]
fn over_http_and_off_by_default() {
    let set = common::rule_set(&|text| text);
    let start = json!({ "to": "ada@example.org", "lang": "en" });
    let off = common::without_document(&set);
    assert_eq!(common::post(&off, "/v1/email/start", &start).0, 404);
    assert!(!off.info().1["checks"]
        .as_array()
        .unwrap()
        .contains(&json!("email")));

    // Played: the answer holds the code, and says so by holding it.
    let app = common::without_document(&set).with_email(EmailCheck::with(
        None,
        "SysTr",
        Limits::default(),
    ));
    assert!(app.info().1["checks"]
        .as_array()
        .unwrap()
        .contains(&json!("email")));
    let (status, sent) = common::post(&app, "/v1/email/start", &start);
    assert_eq!((status, &sent["minutes"]), (200, &json!(30)));
    let code = sent["code"].as_str().unwrap();
    let word = |code: &str| json!({ "session": sent["session"], "code": code });
    let (status, no) = common::post(&app, "/v1/email/confirm", &word(other(code)));
    assert_eq!((status, &no["error"]), (422, &json!("wrong-code")));
    // Nothing about the address comes back.
    assert_eq!(
        common::post(&app, "/v1/email/confirm", &word(code)),
        (200, json!({}))
    );
    let (status, no) = common::post(&app, "/v1/email/confirm", &word(code));
    assert_eq!((status, &no["error"]), (410, &json!("over")));
    let (status, no) = common::post(&app, "/v1/email/start", &start);
    assert_eq!((status, &no["error"]), (429, &json!("wait")));

    // By mail: the code is not in the answer.
    let app = common::without_document(&set).with_email(check(Limits::default()).0);
    let (_, sent) = common::post(&app, "/v1/email/start", &start);
    assert!(sent["code"].is_null() && sent["session"].is_string());
}

#[test]
fn the_example_leaves_it_off_and_a_way_nobody_built_is_refused() {
    let example = include_str!("../issuer.example.toml");
    let off: Config = toml::from_str(example).unwrap();
    assert!(off.checks.email.is_none());
    let with =
        |lines: &str| toml::from_str::<Config>(&format!("{example}\n[checks.email]\n{lines}\n"));
    let on = with("post = \"play\"\nlimits = { tries = 3 }").unwrap();
    let email = on.checks.email.as_ref().unwrap();
    assert_eq!((email.limits.tries, email.limits.minutes), (3, 30));
    // Played codes prove nothing: only beside the test check.
    assert!(on.email().is_err());
    let test = toml::from_str::<Config>(&format!(
        "{}\n[checks.email]\npost = \"play\"\n",
        example.replace("test = false", "test = true")
    ))
    .unwrap();
    assert!(test.email().unwrap().is_some());
    assert!(with("post = \"smtp\"").is_err());
}
