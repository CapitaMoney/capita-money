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

//! The e-mail step (`docs/adr/0181-joining.md`): a code sent to an address,
//! typed in by whoever reads its mail. Off unless `[checks.email]` stands in
//! the configuration, and what stands there today can only be `post =
//! "play"`: no mail leaves this service, the app is handed the code itself.
//! Who sends real mail is one more [`Post`], once that is decided.
//!
//! It is not a [`crate::steps::StepCheck`]: the address is confirmed before
//! there is an account, so nothing here knows an account. The claim about it
//! ([`Service::step`](crate::issue::Service::step)) comes when the rules
//! offer the step; [`EmailCheck::confirm`] already answers what it needs.
//!
//! What is kept: the address and the code, in the memory of this process, at
//! most [`Limits::minutes`] and only until the code was right. For the limit
//! of a day a hash of the address, salted anew every day. Nothing on a disk,
//! nothing in a log, never the address on a chain.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::hex;
use crate::steps::Proven;

/// Digits of a code.
const DIGITS: usize = 6;
/// How many codes there are: `DIGITS` digits.
const CODES: u64 = 1_000_000;
/// Longest address (RFC 5321).
const LONGEST: usize = 254;
const DAY: u64 = 86_400;

/// `[checks.email]` of the configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmailConfig {
    /// How a mail gets on its way.
    pub post: PostKind,
    /// The name of the app in the mail.
    #[serde(default = "app_name")]
    pub app: String,
    /// The limits.
    #[serde(default)]
    pub limits: Limits,
}

fn app_name() -> String {
    "SysTr".into()
}

/// The ways to send a mail that exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostKind {
    /// None is sent: the answer to the app holds the code. It proves
    /// nothing. Test chains only.
    Play,
}

/// What one person, one address and everybody together may cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// How long a code counts, in minutes.
    pub minutes: u64,
    /// How often one code may be typed wrong.
    pub tries: u8,
    /// Seconds between two mails to one address.
    pub again_secs: u64,
    /// Mails to one address in a day.
    pub address_a_day: u32,
    /// Mails to everybody in a day: the cap on the bill, and on what a
    /// stranger can make this service send. Used up, nobody new can join
    /// until the next day: before real mails go out the web server in front
    /// has to limit each caller too (ADR 0181).
    pub mails_a_day: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            minutes: 30,
            tries: 5,
            again_secs: 60,
            address_a_day: 5,
            mails_a_day: 2_000,
        }
    }
}

/// A mail as it goes out: plain text, no picture, no link.
#[derive(Clone, PartialEq, Eq)]
pub struct Mail {
    /// The address, checked by [`read_address`].
    pub to: String,
    /// The subject, one line.
    pub subject: String,
    /// The text.
    pub text: String,
}

/// Sends mails: a server of our own, or a company.
pub trait Post: Send + Sync {
    /// Hands `mail` over.
    ///
    /// # Errors
    /// Why not, for the operator's log: without the address or the code.
    fn send(&self, mail: &Mail) -> Result<(), String>;
}

/// Why there is no code, or it does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    /// What was typed is no address.
    Unreadable,
    /// A mail to this address went out a moment ago.
    Wait,
    /// This address had its mails for today.
    TooMany,
    /// The mail did not get on its way, or no more go out today.
    NotSent,
    /// Not the code of the mail.
    WrongCode,
    /// No such code any more: too old, used, or typed wrong too often.
    Over,
}

impl No {
    /// The word the app knows it by.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Wait => "wait",
            Self::TooMany => "too-many",
            Self::NotSent => "not-sent",
            Self::WrongCode => "wrong-code",
            Self::Over => "over",
        }
    }
}

/// A code is on its way.
#[derive(Clone, PartialEq, Eq)]
pub struct Sent {
    /// The number of the session: only who asked for the code knows it.
    pub session: String,
    /// How long the code counts, in minutes.
    pub minutes: u64,
    /// The code itself, only where no mail is sent.
    pub code: Option<String>,
}

struct Session {
    to: String,
    code: String,
    until: u64,
    wrong: u8,
}

/// What this process remembers.
#[derive(Default)]
struct Memory {
    sessions: BTreeMap<String, Session>,
    /// The day the rest is about.
    day: u64,
    salt: [u8; 32],
    /// Hash of an address → mails today, and when the last one went out.
    addresses: BTreeMap<[u8; 32], (u32, u64)>,
    mails: u32,
}

/// The e-mail step.
pub struct EmailCheck {
    /// `None`: the code is handed to the app.
    post: Option<Box<dyn Post>>,
    app: String,
    limits: Limits,
    memory: Mutex<Memory>,
}

fn random<const N: usize>() -> Result<[u8; N], No> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| No::NotSent)?;
    Ok(bytes)
}

/// An address a mail can go to, without white space around it; the app reads
/// it the same way (`app/features/join/mail.js`). Not every address the
/// standard allows, but nearly every one people have. Plain letters only (a
/// host with others in its `xn--` form): two addresses that look or fold
/// alike are never taken for one another, and nothing can be a second
/// address, a second line of the mail's head or an option of a mail program.
#[must_use]
pub fn read_address(text: &str) -> Option<String> {
    let to = text.trim();
    let (name, host) = to.split_once('@')?;
    let letter = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~-".contains(c);
    let label = |l: &str| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let (_, last) = host.rsplit_once('.')?;
    let fits = to.len() <= LONGEST
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(letter))
        && host.split('.').all(label)
        && last.len() >= 2;
    fits.then(|| to.to_owned())
}

/// The box behind an address [`read_address`] took: in small letters and
/// without what people put behind a `+` (`ada+shop@…` is Ada's box). It is
/// what the limits count and what is proven.
fn mailbox(to: &str) -> String {
    let to = to.to_ascii_lowercase();
    match to.split_once('@') {
        Some((name, host)) => match name.split_once('+') {
            Some((own, _)) if !own.is_empty() => format!("{own}@{host}"),
            _ => to,
        },
        None => to,
    }
}

/// The mail with `code`, in German or else in English.
#[must_use]
pub fn mail(to: &str, code: &str, app: &str, minutes: u64, lang: &str) -> Mail {
    let (subject, text) = if lang == "de" {
        (
            format!("Ihr Code für {app}: {code}"),
            format!(
                "Guten Tag,\n\nIhr Code für {app} ist {code}. Er gilt {minutes} Minuten.\n\n\
                 Wenn Sie keinen Code angefordert haben, brauchen Sie nichts zu tun. \
                 {app} fragt nie am Telefon oder per E-Mail nach diesem Code.\n"
            ),
        )
    } else {
        (
            format!("Your code for {app}: {code}"),
            format!(
                "Hello,\n\nYour code for {app} is {code}. It counts for {minutes} minutes.\n\n\
                 If you did not ask for a code, there is nothing to do. \
                 {app} never asks for this code by phone or by mail.\n"
            ),
        )
    };
    Mail {
        to: to.to_owned(),
        subject,
        text,
    }
}

impl EmailCheck {
    /// The step as the configuration says.
    #[must_use]
    pub fn new(config: &EmailConfig) -> Self {
        let post = match config.post {
            PostKind::Play => None,
        };
        Self::with(post, &config.app, config.limits)
    }

    /// The step with mails going out by `post`; `None`: no mail, the code is
    /// handed to the app.
    #[must_use]
    pub fn with(post: Option<Box<dyn Post>>, app: &str, limits: Limits) -> Self {
        Self {
            post,
            app: app.to_owned(),
            limits,
            memory: Mutex::new(Memory::default()),
        }
    }

    /// Sends a code to what the person typed; `lang`: the language of the mail.
    ///
    /// # Errors
    /// [`No::Unreadable`], [`No::Wait`], [`No::TooMany`], [`No::NotSent`].
    pub fn start(&self, to: &str, lang: &str, now: u64) -> Result<Sent, No> {
        let to = read_address(to).ok_or(No::Unreadable)?;
        let session = hex(&random::<16>()?);
        let number = u64::from_le_bytes(random()?) % CODES;
        let code = format!("{number:0DIGITS$}");
        self.count(&to, now)?;
        let until = now.saturating_add(self.limits.minutes.saturating_mul(60));
        // Before the mail is on its way: it may be read faster than it is sent.
        self.memory
            .lock()
            .map_err(|_| No::NotSent)?
            .sessions
            .insert(
                session.clone(),
                Session {
                    to: to.clone(),
                    code: code.clone(),
                    until,
                    wrong: 0,
                },
            );
        let minutes = self.limits.minutes;
        let Some(post) = &self.post else {
            return Ok(Sent {
                session,
                minutes,
                code: Some(code),
            });
        };
        if let Err(why) = post.send(&mail(&to, &code, &self.app, minutes, lang)) {
            eprintln!("capita-issuer: a mail with a code was not sent: {why}");
            if let Ok(mut memory) = self.memory.lock() {
                memory.sessions.remove(&session);
            }
            return Err(No::NotSent);
        }
        Ok(Sent {
            session,
            minutes,
            code: None,
        })
    }

    /// Counts a mail to `to`, or says why none goes out. Forgets what is over.
    fn count(&self, to: &str, now: u64) -> Result<(), No> {
        let mut memory = self.memory.lock().map_err(|_| No::NotSent)?;
        memory.sessions.retain(|_, s| s.until > now);
        let today = now / DAY;
        if memory.day != today {
            memory.salt = random()?;
            memory.day = today;
            memory.addresses.clear();
            memory.mails = 0;
        }
        let mut hash = Sha256::new();
        hash.update(memory.salt);
        hash.update(mailbox(to));
        let who: [u8; 32] = hash.finalize().into();
        let (count, last) = memory.addresses.get(&who).copied().unwrap_or((0, 0));
        if count >= self.limits.address_a_day {
            return Err(No::TooMany);
        }
        if count > 0 && now < last.saturating_add(self.limits.again_secs) {
            return Err(No::Wait);
        }
        if memory.mails >= self.limits.mails_a_day {
            return Err(No::NotSent);
        }
        memory.mails = memory.mails.saturating_add(1);
        memory.addresses.insert(who, (count.saturating_add(1), now));
        Ok(())
    }

    /// The code of the mail: right once, and the address is forgotten here.
    ///
    /// # Errors
    /// [`No::WrongCode`], or [`No::Over`] when a new code is needed.
    pub fn confirm(&self, session: &str, code: &str, now: u64) -> Result<Proven, No> {
        let mut memory = self.memory.lock().map_err(|_| No::Over)?;
        memory.sessions.retain(|_, s| s.until > now);
        let open = memory.sessions.get_mut(session).ok_or(No::Over)?;
        if open.code != code {
            open.wrong = open.wrong.saturating_add(1);
            if open.wrong < self.limits.tries {
                return Err(No::WrongCode);
            }
            memory.sessions.remove(session);
            return Err(No::Over);
        }
        let done = memory.sessions.remove(session).ok_or(No::Over)?;
        Proven::new(&mailbox(&done.to)).ok_or(No::Over)
    }

    /// How many addresses are kept at `now`.
    #[must_use]
    pub fn open(&self, now: u64) -> usize {
        self.memory.lock().map_or(0, |mut memory| {
            memory.sessions.retain(|_, s| s.until > now);
            memory.sessions.len()
        })
    }
}
