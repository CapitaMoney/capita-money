// SPDX-License-Identifier: AGPL-3.0-only
//! Who may write. Reading public forums needs nothing.
//!
//! **Chats** (of two, and rooms; ADR 0110) are open to everybody who has an
//! account, verified or not – they write where they were invited. Needed:
//!
//! 1. the account exists and is active (rule 20);
//! 2. if the chain knows its person – verified now or once –, it is the
//!    first account of that person (rules 21, 29): a double never writes;
//! 3. no ban runs (rule 27 ladder; chat ladder default of the concept);
//! 4. unverified people and minors do not meet ([`may_meet`]): how old an
//!    unverified person is nobody knows.
//!
//! **Forums** and the market are public, so they need more: a verified
//! person (rules 5, 30).
//!
//! A rating of members (task 2.73) would be one more thing [`Writer`] says
//! of somebody and one more condition here.

use capita_keys::types::AccountBytes;

use crate::chain::{ChainView, Person};

/// Why an account may not write. The app shows the matching greyed-out
/// state; none of these is shown as an id or code (rule 16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// No such account on the chain.
    UnknownAccount,
    /// Not verified: „Verify yourself first“.
    NotVerified,
    /// Verified, where only unverified people are.
    Verified,
    /// One of them is a minor, the other not verified.
    Minor,
    /// The account is closed, frozen or moving.
    Inactive,
    /// A younger account of a person who already has one.
    SecondAccount,
    /// Posting ban until this day (exclusive); reading stays.
    PostingBan {
        /// First day writing is allowed again.
        until: u32,
    },
    /// Ban from all social interaction until this day (exclusive).
    SocialBan {
        /// First day the chat opens again.
        until: u32,
    },
}

/// Somebody who may write in chats, as the chain knows them today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writer {
    /// Whom the daily quota counts: the person, else the account.
    pub counted: [u8; 32],
    /// A verified person: carries the tick.
    pub verified: bool,
    /// A minor, or the chain does not say how old the person is.
    pub minor: bool,
}

/// What [`may_chat`] and [`may_receive`] have in common.
fn standing(
    chain: &impl ChainView,
    account: &AccountBytes,
    today: u32,
) -> Result<(Writer, Option<u32>), Denied> {
    let info = chain.account(account).ok_or(Denied::UnknownAccount)?;
    if !info.active {
        return Err(Denied::Inactive);
    }
    if let Some(person) = &info.person {
        if chain.first_account_of(person).as_ref() != Some(account) {
            return Err(Denied::SecondAccount);
        }
    }
    if let Some(until) = info.social_ban_until.filter(|u| today < *u) {
        return Err(Denied::SocialBan { until });
    }
    let writer = Writer {
        counted: info.person.unwrap_or(*account),
        verified: info.verified && info.person.is_some(),
        minor: info.minor,
    };
    Ok((writer, info.posting_ban_until.filter(|u| today < *u)))
}

/// Whether `account` may write in chats on `today`.
///
/// # Errors
/// [`Denied`]: why not.
pub fn may_chat(
    chain: &impl ChainView,
    account: &AccountBytes,
    today: u32,
) -> Result<Writer, Denied> {
    match standing(chain, account, today)? {
        (writer, None) => Ok(writer),
        (_, Some(until)) => Err(Denied::PostingBan { until }),
    }
}

/// Whether `account` may receive private chats on `today` – keep a box at a
/// mailbox: the same as [`may_chat`], except that a posting ban does not
/// stop it (reading stays, ladder step 2). A ban from social interaction
/// does (rule 27, step 3 and further).
///
/// # Errors
/// [`Denied`]: why not.
pub fn may_receive(
    chain: &impl ChainView,
    account: &AccountBytes,
    today: u32,
) -> Result<Writer, Denied> {
    standing(chain, account, today).map(|(writer, _)| writer)
}

/// Whether `account` may write in public – forums, the market – on `today`;
/// the verified person on success.
///
/// # Errors
/// [`Denied`]: why not.
pub fn may_post(
    chain: &impl ChainView,
    account: &AccountBytes,
    today: u32,
) -> Result<Person, Denied> {
    // Not verified comes before a ban: the market passes over the ban.
    match standing(chain, account, today)? {
        (writer, _) if !writer.verified => Err(Denied::NotVerified),
        (_, Some(until)) => Err(Denied::PostingBan { until }),
        (writer, None) => Ok(writer.counted),
    }
}

/// Whether these two may write to each other: not when one is a minor and
/// the other not verified.
///
/// # Errors
/// [`Denied::Minor`].
pub fn may_meet(a: &Writer, b: &Writer) -> Result<(), Denied> {
    if (a.minor && !b.verified) || (b.minor && !a.verified) {
        Err(Denied::Minor)
    } else {
        Ok(())
    }
}
