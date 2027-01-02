// SPDX-License-Identifier: AGPL-3.0-only
//! Reports, on the phones of those who write them and of the board that reads
//! them (ADR 0196, [`crate::report`]).

use capita_chat::seal::seed;
use capita_chat_net::Transport;
use capita_keys::types::{Audience, DeviceKey, Proof};
use codec::{Decode, DecodeAll as _, Encode};
use ed25519_dalek::SigningKey;

use super::{lock_it, Phone};
use crate::catalog::Keep;
use crate::net::{Asking, MarketError};
use crate::report::{
    digest, in_line, open, Case, Cause, Content, Name, Report, Sent, Slip, Subject, QUOTE_CHARS,
    TITLE_CHARS,
};
use crate::{Account, Fault, Hash};

/// Reports a phone of the board takes from one host.
const MOST: usize = 2_000;

/// A report as the phone of whoever wrote it keeps it, to send it to each
/// member of the board, also to those who come later.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
pub struct Draft {
    at: u64,
    by: Account,
    signer: DeviceKey,
    /// The bytes of its [`Content`].
    content: Vec<u8>,
    /// The secret of [`Slip::hand`].
    hand: [u8; 32],
    /// The signature of the account, once it is there.
    pub proof: Option<Proof>,
}

impl Draft {
    /// The outside; a key of the account signs its [`Slip::challenge`].
    #[must_use]
    pub fn slip(&self, audience: &Audience) -> Slip {
        Slip {
            at: self.at,
            by: self.by,
            signer: self.signer.clone(),
            hand: SigningKey::from_bytes(&self.hand)
                .verifying_key()
                .to_bytes(),
            digest: digest(&self.content, audience),
            proof: self.proof.clone(),
        }
    }

    /// Reads what its `encode` wrote.
    ///
    /// # Errors
    /// Bytes that are none.
    pub fn from_bytes(mut bytes: &[u8]) -> Result<Self, Fault> {
        Self::decode_all(&mut bytes).map_err(|_| Fault::Malformed("draft"))
    }
}

/// Where a report got to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reached {
    /// Members of the board.
    pub board: usize,
    /// Those of them without a desk: nothing can be sealed to them yet.
    pub no_desk: usize,
    /// Those a host has it for.
    pub reached: usize,
}

impl<T: Transport, K: Keep> Phone<T, K> {
    /// Writes a report. It goes out once it is signed ([`Draft::slip`]).
    ///
    /// # Errors
    /// No randomness; longer than the format counts.
    pub fn write_report(
        &self,
        me: &Account,
        mut about: Subject,
        cause: Cause,
        words: &str,
        signer: DeviceKey,
    ) -> Result<Draft, Fault> {
        match &mut about {
            Subject::Room { title, .. } => *title = Content::clean(title, TITLE_CHARS),
            Subject::Message { text, .. } => *text = Content::clean(text, QUOTE_CHARS),
            _ => {}
        }
        let content = Content {
            salt: seed()?,
            about,
            cause,
            words: Content::clean(words, self.catalog.rules().reports.chars),
        };
        Ok(Draft {
            at: self.ledger.now(),
            by: *me,
            signer,
            content: content.to_bytes()?,
            hand: seed()?,
            proof: None,
        })
    }

    /// Gives a report to the hosts, sealed for each member of the board. May
    /// be repeated: somebody may join the board, or get a new desk.
    ///
    /// # Errors
    /// No ledger; bytes that are no report; what a host says against it, if
    /// none took it.
    pub async fn tell_report(&self, draft: &Draft) -> Result<Reached, MarketError> {
        let audience = self.catalog.audience();
        let slip = draft.slip(audience);
        slip.in_time(&self.catalog.rules().reports, self.ledger.now())?;
        let name = slip.name();
        let board = self.ledger.board().await?;
        let mut out = Reached {
            board: board.len(),
            ..Reached::default()
        };
        let mut hosts = Vec::new();
        for host in &self.hosts {
            if let Ok(to) = Asking::from(&self.transport, host).await {
                hosts.push((host.key, to));
            }
        }
        let mut refused = None;
        for to in &board {
            let Some(desk) = self.ledger.desk(to).await? else {
                out.no_desk = out.no_desk.saturating_add(1);
                continue;
            };
            let sent = Sent::write(
                &slip,
                &draft.content,
                &draft.hand,
                (*to, desk.box_key),
                audience,
            );
            // A desk that is none keeps the others from nothing.
            let Ok(sent) = sent.and_then(|s| s.to_bytes()) else {
                continue;
            };
            let mut got = false;
            for (host, at) in &hosts {
                let mark = (*host, name, *to, desk.box_key);
                if lock_it(&self.told).contains(&mark) {
                    got = true;
                    continue;
                }
                match at.put_report(&sent).await {
                    Ok(()) => {
                        lock_it(&self.told).insert(mark);
                        got = true;
                    }
                    Err(e) => refused = Some(e),
                }
            }
            out.reached = out.reached.saturating_add(usize::from(got));
        }
        for (_, host) in &hosts {
            host.close();
        }
        match refused {
            Some(why) if out.reached == 0 => Err(why),
            _ => Ok(out),
        }
    }

    /// What was reported, for a member of the board: the most pressing first.
    ///
    /// # Errors
    /// No ledger. A host that is not there is none.
    pub async fn reports(&self, me: &Account) -> Result<Vec<(Name, Case)>, Fault> {
        let person = self.ledger.first(me).await?;
        let keys = self.hearing_keys(me)?;
        let (audience, rules) = (self.catalog.audience(), &self.catalog.rules().reports);
        let now = self.ledger.now();
        let mut found = std::collections::BTreeMap::<Hash, Report>::new();
        for host in &self.hosts {
            let Ok(from) = Asking::from(&self.transport, host).await else {
                continue;
            };
            let all = from.reports(&person, MOST).await.unwrap_or_default();
            from.close();
            for (name, sealed) in all {
                if found.contains_key(&name) {
                    continue;
                }
                let Ok((slip, content)) = open(&sealed, &keys, rules, audience) else {
                    continue;
                };
                if slip.name() != name || slip.in_time(rules, now).is_err() {
                    continue;
                }
                // A host could have made it up.
                let verified = match self.ledger.reporter(&slip, audience).await {
                    Ok((_, verified)) => verified,
                    Err(Fault::NotNow) => return Err(Fault::NotNow),
                    Err(_) => continue,
                };
                let report = Report {
                    slip,
                    content,
                    verified,
                };
                found.insert(name, report);
            }
        }
        Ok(in_line(found.into_values()))
    }
}
