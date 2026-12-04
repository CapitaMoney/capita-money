// Capita Money – capita-keyshare-service
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! The board of a key ceremony: where the parties post and read.
//!
//! The holder that hosts it opens a board for a [`Plan`] (signed with its
//! own key: nobody else can make it keep data). Then:
//!
//! - every post is checked: a deal signed by a dealer of the session, a
//!   list of complaints signed by a holder (also an empty list: "I have
//!   opened everything"), a confirmation signed by a holder;
//! - a party's first post per round counts, a different second one is
//!   refused (409): everybody reads the same post;
//! - a round closes at its deadline by the board's clock (409 after it);
//!   every view carries that clock, so a reader knows when what it read is
//!   final.
//!
//! The board learns nothing secret (the values are sealed to the holders)
//! and cannot forge a post; it can withhold posts or show different readers
//! different posts. Then the holders end up with different records, and a
//! record needs `t` confirmations of one digest: with `t` more than half of
//! the holders (3 of 5) at most one record can stand, and the ceremony
//! names the holders that confirmed another one.

use std::collections::BTreeMap;

use capita_keyshare::group::hash32;
use capita_keyshare::{wire, Complaint, Deal, Holder, HolderSecret, Session};
use serde::{Deserialize, Serialize};

/// Most boards open at once.
pub const MAX_BOARDS: usize = 4;
/// Longest ceremony, from opening to the last deadline: 7 days.
pub const MAX_SPAN: u64 = 7 * 86_400;
/// How long a board stays readable after its last deadline: 1 day.
pub const KEEP: u64 = 86_400;

/// A ceremony: the session and the deadlines of its three rounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Plan {
    /// Who makes or hands on which key.
    pub session: Session,
    /// Where the board is (address of the hosting holder).
    pub board: String,
    /// End of the round of deals, seconds since 1970 by the board's clock.
    pub deal_by: u64,
    /// End of the round of complaints.
    pub complain_by: u64,
    /// End of the round of confirmations.
    pub confirm_by: u64,
}

impl Plan {
    /// The plan's name on the board: binds the session and the deadlines.
    #[must_use]
    pub fn id(&self) -> [u8; 32] {
        hash32(
            "ceremony",
            &[
                &self.session.context(),
                &self.deal_by.to_be_bytes(),
                &self.complain_by.to_be_bytes(),
                &self.confirm_by.to_be_bytes(),
            ],
        )
    }

    /// Checks the session and that the deadlines rise.
    ///
    /// # Errors
    /// What is wrong.
    pub fn check(&self) -> Result<(), String> {
        self.session.check().map_err(|e| e.to_string())?;
        if self.deal_by < self.complain_by && self.complain_by < self.confirm_by {
            Ok(())
        } else {
            Err("the deadlines must rise: deal, complain, confirm".into())
        }
    }

    /// The dealers: the new holders for a new key, the confirmed old
    /// holders when a key is handed on.
    #[must_use]
    pub fn dealers(&self) -> Vec<Holder> {
        match &self.session.from {
            None => self.session.holders.clone(),
            Some(from) => from
                .active()
                .into_iter()
                .map(|h| h.holder.clone())
                .collect(),
        }
    }

    /// A holder of the new shares by its index.
    #[must_use]
    pub fn holder(&self, index: u16) -> Option<&Holder> {
        self.session.holders.iter().find(|h| h.index == index)
    }
}

/// A holder's complaints of round 2, signed as one list: also empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Complaints {
    /// The holder.
    pub holder: u16,
    /// Its complaints (each about one dealer).
    pub complaints: Vec<Complaint>,
    /// The holder's signature ([`Complaints::message`]).
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

impl Complaints {
    /// What the holder signs: the plan, itself, its complaints.
    #[must_use]
    pub fn message(&self, plan: &Plan) -> [u8; 32] {
        let context = plan.session.context();
        let digests: Vec<u8> = self
            .complaints
            .iter()
            .flat_map(|c| c.digest(&context))
            .collect();
        hash32(
            "complaints",
            &[&plan.id(), &self.holder.to_be_bytes(), &digests],
        )
    }

    /// The list of holder `holder`, signed.
    #[must_use]
    pub fn signed(plan: &Plan, me: &HolderSecret, holder: u16, complaints: Vec<Complaint>) -> Self {
        let mut list = Self {
            holder,
            complaints,
            signature: [0u8; 64],
        };
        list.signature = me.sign(&list.message(plan));
        list
    }

    /// Whether the list is signed by its holder and holds only its own
    /// complaints.
    #[must_use]
    pub fn valid(&self, plan: &Plan) -> bool {
        plan.holder(self.holder).is_some_and(|h| {
            self.complaints.iter().all(|c| c.from == self.holder)
                && self.complaints.len() <= plan.dealers().len()
                && h.signed(&self.message(plan), &self.signature)
        })
    }
}

/// A holder's confirmation of the record it computed (round 3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    /// The holder.
    pub holder: u16,
    /// The digest of the record ([`capita_keyshare::KeyRecord::digest`]).
    #[serde(with = "wire::hex32")]
    pub record: [u8; 32],
    /// [`capita_keyshare::KeyRecord::confirm`].
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

impl Confirmation {
    /// Whether a holder of the plan signed it.
    #[must_use]
    pub fn valid(&self, plan: &Plan) -> bool {
        plan.holder(self.holder)
            .is_some_and(|h| h.signed(&hash32("confirm", &[&self.record]), &self.signature))
    }
}

/// A post.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Post {
    /// Round 1.
    Deal(Deal),
    /// Round 2.
    Complaints(Complaints),
    /// Round 3.
    Confirm(Confirmation),
}

/// The opening of a board: the plan, signed by the hosting holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    /// The plan.
    pub plan: Plan,
    /// The hosting holder's signature over [`Plan::id`].
    #[serde(with = "wire::hex64")]
    pub signature: [u8; 64],
}

/// What a board shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The plan.
    pub plan: Plan,
    /// The board's clock: a round whose deadline is not later is final.
    pub now: u64,
    /// Deals, by rising dealer.
    pub deals: Vec<Deal>,
    /// Lists of complaints, by rising holder.
    pub complaints: Vec<Complaints>,
    /// Confirmations, by rising holder.
    pub confirmations: Vec<Confirmation>,
}

/// Why a board refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not opened by the hosting holder.
    NotOwn,
    /// The plan or the post is not well formed.
    Malformed(String),
    /// Too many boards open.
    Full,
    /// No such board.
    Unknown,
    /// The round is closed.
    Late,
    /// The party posted something else in this round before.
    Taken,
    /// Not signed by a party of the ceremony.
    Signature,
}

impl Refusal {
    /// The HTTP status.
    #[must_use]
    pub const fn status(&self) -> u16 {
        match self {
            Self::NotOwn | Self::Signature => 403,
            Self::Malformed(_) => 400,
            Self::Full => 503,
            Self::Unknown => 404,
            Self::Late | Self::Taken => 409,
        }
    }

    /// Short code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotOwn => "not-own",
            Self::Malformed(_) => "malformed",
            Self::Full => "full",
            Self::Unknown => "unknown",
            Self::Late => "late",
            Self::Taken => "taken",
            Self::Signature => "signature",
        }
    }
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Malformed(what) => write!(f, "malformed: {what}"),
            other => f.write_str(other.code()),
        }
    }
}

struct Entry {
    plan: Plan,
    context: [u8; 32],
    deals: BTreeMap<u16, Deal>,
    complaints: BTreeMap<u16, Complaints>,
    confirmations: BTreeMap<u16, Confirmation>,
}

/// The boards a holder hosts.
pub struct Board {
    own: Holder,
    entries: BTreeMap<[u8; 32], Entry>,
}

fn first<T: PartialEq>(map: &mut BTreeMap<u16, T>, key: u16, value: T) -> Result<(), Refusal> {
    match map.get(&key) {
        Some(old) if *old == value => Ok(()),
        Some(_) => Err(Refusal::Taken),
        None => {
            map.insert(key, value);
            Ok(())
        }
    }
}

impl Board {
    /// The boards of the holder `own` (only its openings count).
    #[must_use]
    pub const fn new(own: Holder) -> Self {
        Self {
            own,
            entries: BTreeMap::new(),
        }
    }

    /// Opens a board for a plan; opening it again changes nothing.
    ///
    /// # Errors
    /// [`Refusal`].
    pub fn open(&mut self, opening: &Opening, now: u64) -> Result<[u8; 32], Refusal> {
        let plan = &opening.plan;
        let id = plan.id();
        if !self.own.signed(&id, &opening.signature) {
            return Err(Refusal::NotOwn);
        }
        plan.check().map_err(Refusal::Malformed)?;
        if self.entries.contains_key(&id) {
            return Ok(id);
        }
        if now >= plan.deal_by {
            return Err(Refusal::Late);
        }
        if plan.confirm_by > now.saturating_add(MAX_SPAN) {
            return Err(Refusal::Malformed("a ceremony of more than 7 days".into()));
        }
        self.entries
            .retain(|_, e| e.plan.confirm_by.saturating_add(KEEP) > now);
        if self.entries.len() >= MAX_BOARDS {
            return Err(Refusal::Full);
        }
        self.entries.insert(
            id,
            Entry {
                context: plan.session.context(),
                plan: plan.clone(),
                deals: BTreeMap::new(),
                complaints: BTreeMap::new(),
                confirmations: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    /// Takes a post.
    ///
    /// # Errors
    /// [`Refusal`].
    pub fn post(&mut self, id: &[u8; 32], post: Post, now: u64) -> Result<(), Refusal> {
        let e = self.entries.get_mut(id).ok_or(Refusal::Unknown)?;
        match post {
            Post::Deal(deal) => {
                if now >= e.plan.deal_by {
                    return Err(Refusal::Late);
                }
                let dealers = e.plan.dealers();
                let dealer = dealers
                    .iter()
                    .find(|h| h.index == deal.dealer)
                    .ok_or(Refusal::Signature)?;
                if !dealer.signed(&deal.digest(&e.context), &deal.signature) {
                    return Err(Refusal::Signature);
                }
                // The shape, so that no dealer can fill the board: `t`
                // commitments, one seal per holder. (The rest of the checks
                // is everybody's, in the blame step.)
                if deal.commitments.len() != usize::from(e.plan.session.threshold)
                    || deal.sealed.len() != e.plan.session.holders.len()
                {
                    return Err(Refusal::Malformed("a deal of another shape".into()));
                }
                first(&mut e.deals, deal.dealer, deal)
            }
            Post::Complaints(list) => {
                if now >= e.plan.complain_by {
                    return Err(Refusal::Late);
                }
                if !list.valid(&e.plan) {
                    return Err(Refusal::Signature);
                }
                first(&mut e.complaints, list.holder, list)
            }
            Post::Confirm(c) => {
                if now >= e.plan.confirm_by {
                    return Err(Refusal::Late);
                }
                if !c.valid(&e.plan) {
                    return Err(Refusal::Signature);
                }
                first(&mut e.confirmations, c.holder, c)
            }
        }
    }

    /// What the board shows of a plan.
    #[must_use]
    pub fn view(&self, id: &[u8; 32], now: u64) -> Option<View> {
        self.entries.get(id).map(|e| View {
            plan: e.plan.clone(),
            now,
            deals: e.deals.values().cloned().collect(),
            complaints: e.complaints.values().cloned().collect(),
            confirmations: e.confirmations.values().cloned().collect(),
        })
    }
}
