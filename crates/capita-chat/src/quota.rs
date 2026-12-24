// SPDX-License-Identifier: AGPL-3.0-only
//! The free daily quota (rules diary 32: no fees). Receiving apps and
//! mailboxes count per person and day and drop what goes beyond. The
//! numbers come from the rules file (`[chat]` of `rules/alpha.toml`).

use std::collections::BTreeMap;

use crate::rights::Writer;
use crate::ChatError;

/// Whom to count: a person, or an account without one.
type Counted = [u8; 32];

/// The limits of the rules file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Chat messages per person and day (`chat.messages_per_day`).
    pub messages_per_day: u32,
    /// Chat messages of an unverified account and day
    /// (`chat.unverified_messages_per_day`).
    pub unverified_messages_per_day: u32,
    /// Forum posts and comments per person and day (`chat.posts_per_day`).
    pub posts_per_day: u32,
}

/// What is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    /// A chat message.
    Message,
    /// A forum post or comment.
    Post,
}

/// The counts of one app or mailbox.
#[derive(Clone, Debug, Default)]
pub struct Quota {
    counts: BTreeMap<(Counted, u32, What), u32>,
}

impl Quota {
    /// No counts yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts one chat message of `writer` on `day`, by the limit for
    /// verified or for unverified people.
    ///
    /// # Errors
    /// [`ChatError::QuotaReached`].
    pub fn message(&mut self, limits: &Limits, writer: &Writer, day: u32) -> Result<(), ChatError> {
        let limit = if writer.verified {
            limits.messages_per_day
        } else {
            limits.unverified_messages_per_day
        };
        self.count(limit, &writer.counted, day, What::Message)
    }

    /// Counts one forum post of a verified person on `day`.
    ///
    /// # Errors
    /// [`ChatError::QuotaReached`].
    pub fn post(&mut self, limits: &Limits, person: &Counted, day: u32) -> Result<(), ChatError> {
        self.count(limits.posts_per_day, person, day, What::Post)
    }

    /// Counts one item of `who` on `day`; refused beyond the limit.
    /// Counts of earlier days are dropped.
    fn count(&mut self, limit: u32, who: &Counted, day: u32, what: What) -> Result<(), ChatError> {
        self.counts.retain(|(_, d, _), _| *d >= day);
        let n = self.counts.entry((*who, day, what)).or_insert(0);
        if *n >= limit {
            return Err(ChatError::QuotaReached);
        }
        *n = n.saturating_add(1);
        Ok(())
    }
}
