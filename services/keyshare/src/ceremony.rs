// Capita Money – capita-keyshare-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! One party's part in a key ceremony (ADR 0038, section 6), through a
//! board ([`crate::board`]).
//!
//! 1. **Deal** (dealers): post the deal; wait until every dealer posted or
//!    the round closed.
//! 2. **Complain** (holders): open every deal; post the list of complaints,
//!    also an empty one; wait until every holder posted or the round
//!    closed.
//! 3. **Blame** (everybody, no messages): `capita_keyshare::resolve` over
//!    the deals and the complaints of signed lists. The result is the same
//!    for everybody who read the same board.
//! 4. **Confirm** (holders): compute the share, post a confirmation of the
//!    record; wait; put in every confirmation of the same record. The
//!    record stands with at least `t` of them.
//!
//! A post the board refuses or cannot take is not the end: the ceremony
//! goes on without it (a dealer less, a holder unconfirmed) as long as the
//! threshold is met.

use std::time::Duration;

use capita_keyshare::dkg::Opened;
use capita_keyshare::{open, resolve, share_of, Blame, Deal, HolderSecret, KeyRecord, KeyShare};
use rand_core::OsRng;

use crate::board::{Complaints, Confirmation, Opening, Plan, Post, View};

/// What may go wrong between a party and the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// The board answered no (it will not change its mind).
    Refused(String),
    /// The board could not be reached (try again).
    Unreachable(String),
}

impl core::fmt::Display for LinkError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Refused(why) => write!(f, "refused: {why}"),
            Self::Unreachable(why) => write!(f, "unreachable: {why}"),
        }
    }
}

/// How a party reaches the board: HTTP ([`crate::client::HttpBoard`]) or,
/// in tests, memory.
pub trait Link {
    /// Opens the board.
    ///
    /// # Errors
    /// [`LinkError`].
    fn open(&self, opening: &Opening) -> Result<(), LinkError>;
    /// Posts.
    ///
    /// # Errors
    /// [`LinkError`].
    fn post(&self, id: &[u8; 32], post: &Post) -> Result<(), LinkError>;
    /// Reads; `None` if there is no such board.
    ///
    /// # Errors
    /// [`LinkError`].
    fn view(&self, id: &[u8; 32]) -> Result<Option<View>, LinkError>;
}

/// The party's clock and its pause between two reads of the board.
pub trait Clock {
    /// Seconds since 1970.
    fn now(&self) -> u64;
    /// Waits a little.
    fn wait(&self);
}

/// The machine's clock, reading the board every `poll`.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock {
    /// The pause.
    pub poll: Duration,
}

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        crate::now()
    }

    fn wait(&self) {
        std::thread::sleep(self.poll);
    }
}

/// How long after a deadline by its own clock a party still waits for the
/// board to show the round closed (clocks differ; boards are slow).
pub const GRACE: u64 = 600;

/// One party.
pub struct Part<'a> {
    /// The ceremony.
    pub plan: &'a Plan,
    /// The party's secrets.
    pub me: &'a HolderSecret,
    /// When handing a key on: this old holder's share of it.
    pub old: Option<&'a KeyShare>,
    /// Whether this party opens the board (the hosting holder).
    pub open_board: bool,
    /// Where the party's notes go.
    pub log: &'a dyn Fn(&str),
}

/// What a party takes home.
#[derive(Debug)]
pub struct Done {
    /// Its share of the key, if it is a holder that was not left out.
    pub share: Option<KeyShare>,
    /// The record of the key, with the confirmations that came.
    pub record: KeyRecord,
    /// Who was left out, and why.
    pub blamed: Vec<Blame>,
    /// Holders of the record without a confirmation (they are not asked).
    pub unconfirmed: Vec<u16>,
}

fn post(part: &Part<'_>, link: &dyn Link, clock: &dyn Clock, post: &Post, until: u64) -> bool {
    let id = part.plan.id();
    loop {
        match link.post(&id, post) {
            Ok(()) => return true,
            Err(LinkError::Refused(why)) => {
                (part.log)(&format!("the board refused the post: {why}"));
                return false;
            }
            Err(LinkError::Unreachable(why)) => {
                if clock.now() >= until {
                    (part.log)(&format!("the board could not be reached in time: {why}"));
                    return false;
                }
                clock.wait();
            }
        }
    }
}

/// Reads the board until `done` holds or the round closed by the board's
/// clock; the board must exist.
fn round(
    part: &Part<'_>,
    link: &dyn Link,
    clock: &dyn Clock,
    deadline: u64,
    done: &dyn Fn(&View) -> bool,
) -> Result<View, String> {
    let id = part.plan.id();
    loop {
        match link.view(&id) {
            Ok(Some(view)) => {
                if view.plan != *part.plan {
                    return Err("the board shows another plan under this name".into());
                }
                if done(&view) || view.now >= deadline {
                    return Ok(view);
                }
            }
            Ok(None) => return Err("the board has no such ceremony".into()),
            Err(e) => (part.log)(&format!("reading the board: {e}")),
        }
        if clock.now() > deadline.saturating_add(GRACE) {
            return Err("the board did not close the round in time".into());
        }
        clock.wait();
    }
}

/// Takes part in the ceremony.
///
/// # Errors
/// If this party is not one of the ceremony, the board cannot be read, or
/// the key cannot be made (fewer than `t` honest dealers or holders).
pub fn run(part: &Part<'_>, link: &dyn Link, clock: &dyn Clock) -> Result<Done, String> {
    let plan = part.plan;
    plan.check()?;
    let session = &plan.session;
    let id = plan.id();
    let me = part.me;
    let key = me.verifying_key();
    let dealers = plan.dealers();
    // the session must list this party with its own sealing key, not only
    // its signing key (ADR 0038: holder cards)
    if dealers
        .iter()
        .chain(session.holders.iter())
        .any(|h| h.sign == key && !h.is_me(me))
    {
        return Err(
            "the session lists this seed's signing key with another sealing key: refused".into(),
        );
    }
    let as_dealer = dealers.iter().find(|h| h.is_me(me)).map(|h| h.index);
    let as_holder = session
        .holders
        .iter()
        .find(|h| h.is_me(me))
        .map(|h| h.index);
    if as_dealer.is_none() && as_holder.is_none() {
        return Err("this seed is no party of the ceremony".into());
    }
    match (session.from.is_some(), as_dealer, part.old) {
        (true, Some(index), Some(old)) if old.index == index => {}
        (true, Some(_), _) => {
            return Err("an old holder hands its share on: give its old share".into())
        }
        (_, _, Some(_)) => return Err("an old share belongs only to an old holder".into()),
        _ => {}
    }
    if part.open_board {
        link.open(&Opening {
            plan: plan.clone(),
            signature: me.sign(&id),
        })
        .map_err(|e| format!("opening the board: {e}"))?;
    }
    // the board, once it is there
    loop {
        match link.view(&id) {
            Ok(Some(_)) => break,
            Ok(None) | Err(LinkError::Unreachable(_)) if clock.now() < plan.deal_by => {
                clock.wait();
            }
            Ok(None) => return Err("the board was not opened before the deals closed".into()),
            Err(e) => return Err(format!("the board: {e}")),
        }
    }
    let mut rng = OsRng;

    // 1. deal
    if let Some(index) = as_dealer {
        let deal = match part.old {
            Some(old) => Deal::hand_on(session, me, old, &mut rng),
            None => Deal::make(session, me, index, None, &mut rng),
        }
        .map_err(|e| format!("dealing: {e}"))?;
        post(part, link, clock, &Post::Deal(deal), plan.deal_by);
    }
    let all_dealers = dealers.len();
    let view = round(part, link, clock, plan.deal_by, &|v| {
        v.deals.len() >= all_dealers
    })?;
    let deals = view.deals;

    // 2. complain
    if let Some(index) = as_holder {
        let mut complaints = Vec::new();
        for deal in &deals {
            if let Some(Opened::Complain(c)) =
                open(session, deal, me, index, &mut rng).map_err(|e| e.to_string())?
            {
                (part.log)(&format!(
                    "the value of dealer {} does not fit: complaint",
                    deal.dealer
                ));
                complaints.push(c);
            }
        }
        let list = Complaints::signed(plan, me, index, complaints);
        post(part, link, clock, &Post::Complaints(list), plan.complain_by);
    }
    let all_holders = session.holders.len();
    let view = round(part, link, clock, plan.complain_by, &|v| {
        v.complaints.len() >= all_holders
    })?;
    if view.deals != deals {
        return Err("the board changed the deals after their round".into());
    }

    // 3. blame
    let complaints: Vec<_> = view
        .complaints
        .iter()
        .filter(|list| list.valid(plan))
        .flat_map(|list| list.complaints.iter().cloned())
        .collect();
    let resolution = resolve(session, &deals, &complaints).map_err(|e| e.to_string())?;
    for b in &resolution.blamed {
        (part.log)(&format!("left out: {:?} – {:?}", b.party, b.why));
    }

    // 4. confirm
    let share = match as_holder {
        Some(index) => match share_of(session, &resolution, &deals, me, index) {
            Ok(share) => Some(share),
            Err(e) => {
                (part.log)(&format!("no share for this holder: {e}"));
                None
            }
        },
        None => None,
    };
    let mut record = resolution.record.clone();
    let digest = record.digest();
    if let Some(share) = &share {
        let c = Confirmation {
            holder: share.index,
            record: digest,
            signature: record.confirm(me),
        };
        post(part, link, clock, &Post::Confirm(c), plan.confirm_by);
    }
    let in_record = record.holders.len();
    let view = round(part, link, clock, plan.confirm_by, &|v| {
        v.confirmations
            .iter()
            .filter(|c| c.record == digest)
            .count()
            >= in_record
    })?;
    for c in &view.confirmations {
        if c.record != digest {
            (part.log)(&format!(
                "holder {} confirmed another record: it or the board misbehaves",
                c.holder
            ));
        } else if record.add_confirmation(c.holder, c.signature).is_err() {
            (part.log)(&format!(
                "holder {}: a confirmation that does not fit",
                c.holder
            ));
        }
    }
    record
        .check()
        .map_err(|e| format!("the key record does not stand: {e}"))?;
    let unconfirmed = record
        .holders
        .iter()
        .filter(|h| h.confirmation.is_none())
        .map(|h| h.holder.index)
        .collect();
    Ok(Done {
        share,
        record,
        blamed: resolution.blamed,
        unconfirmed,
    })
}
