// Capita Money – capita-rulefile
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

//! # capita-rulefile
//!
//! Reads a rules file of [Capita Money](https://capitamoney.com) – one file
//! that holds every rule value, written for people (`rules/alpha.toml`) –
//! and checks it (`docs/adr/0012-rules-file.md`).
//!
//! Two users:
//! - the build of `capita-rules` turns the files of `rules/` into constants
//!   and parameters every host of this repository is built with
//!   ([`codegen`]);
//! - a service host or a tool reads a file while it runs
//!   ([`RuleSet::from_toml`], [`RuleSet::params`]).
//!
//! A rules file holds two kinds of entries: values the software reads
//! (money, time spans, shares, lists), and a register of rules that are
//! behaviour and live in code, with the place where. Every entry carries its
//! [`Status`]: decided by the owner, a working default, or an example.

#![forbid(unsafe_code)]

pub mod codegen;
pub mod units;

use core::fmt;

use capita_core::attributes::{AttrKey, VerificationLevel};
use std::path::Path;

use capita_core::issuance::policy::{
    BackingPolicy, DistributionPolicy, PayoutPolicy, Policies, ReleasePolicy,
};
use capita_core::issuance::years::{StepKind, StepRule, YearsParams};
use capita_core::params::{
    AgeGroup, AgeGroups, BackingParams, BaselineParams, CapParams, ClosedBalance, CountryCap,
    CountryGni, DemurrageParams, DoseParams, GniParams, IssuanceParams, LadderStep, LoanParams,
    Params, PayoutCeilingParams, UnprovenAge, WelcomeParams, YearlyCap,
};
use capita_core::types::{CountryCode, ParamsVersion, Rate, TierId, Timestamp};
use serde::Deserialize;

use crate::units::{CapValue, Money, MonthDay, Multiplier, Percent, Ratio, Span};

/// What is wrong with a rules file, in words for the person who edits it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    fn at(rule: &str, problem: impl fmt::Display) -> Self {
        Self(format!("{rule}: {problem}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for Error {}

/// How firm a rule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Decided by the owner.
    Decided,
    /// A working assumption until the owner decides.
    Default,
    /// A placeholder number with no decision behind it.
    Example,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Decided => "decided",
            Self::Default => "default",
            Self::Example => "example",
        })
    }
}

/// One rule with a value the software reads.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule<T> {
    /// The rule itself.
    pub value: T,
    /// How firm it is.
    pub status: Status,
    /// Where it comes from: rule of the diary, question of the interview,
    /// or a design decision of this repository.
    pub source: String,
    /// What the value means.
    pub note: String,
}

/// Name and version of a rule set.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetInfo {
    /// Short name; equals the name of the file without `.toml`.
    pub name: String,
    /// Name for people.
    pub title: String,
    /// The version of the owner's rules diary the file mirrors.
    pub diary: String,
    /// Version of the monetary rules, as a host counts them.
    pub params_version: u32,
}

/// One step of the ladder.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// Stable number of the step.
    pub step: u16,
    /// Name for people.
    pub name: String,
    /// Verification level needed to stand on the step.
    pub min_level: u8,
    /// Amount issued …
    pub amount: Money,
    /// … every this long.
    pub per: Span,
    /// How firm the step is.
    pub status: Status,
    /// Where it comes from.
    pub source: String,
    /// What it means.
    pub note: String,
}

/// One age group of the payout schedule (rule 4 v0.41, ADR 0036).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgeGroupRules {
    /// Times the counted years of age.
    pub group_weight: Rule<Multiplier>,
    /// Years of age counted at most; none = the full age.
    #[serde(default)]
    pub age_lid: Option<Rule<u16>>,
    /// Most Capita per person and year: `"gni"` or a lower amount.
    pub yearly_cap: Rule<CapValue>,
}

/// The age groups: kids below `working_from_age`, pension age from
/// `pension_from_age`, working age in between.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgeGroupsRules {
    /// First year of working age.
    pub working_from_age: Rule<u16>,
    /// First year of pension age.
    pub pension_from_age: Rule<u16>,
    /// Kids.
    pub kids: AgeGroupRules,
    /// Working age.
    pub working: AgeGroupRules,
    /// Pension age.
    pub pension: AgeGroupRules,
}

/// GNI per person: the yearly caps.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GniRules {
    /// Used while the residence is unknown or unproven.
    pub default: Rule<Money>,
    /// The file with one line per country, next to the rules file.
    pub table: Rule<String>,
}

/// The distribution baseline.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineRules {
    /// Steps of the baseline, rounded down.
    pub step: Rule<Money>,
    /// Revenue ÷ this − circulation = uncovered room.
    pub backing_target: Rule<Ratio>,
}

/// The payout ceiling.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayoutCeilingRules {
    /// The lowest ceiling.
    pub start: Rule<Money>,
    /// The highest ceiling.
    pub max: Rule<Money>,
    /// Days the baseline must hold.
    pub hold_days: Rule<u16>,
}

/// Which version of an open formula is in force: `<formula>.policy`
/// names one implementation of `capita_core::issuance::policy` (ADR 0034
/// point 2, ADR 0037).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRules {
    /// The name of the implementation.
    pub policy: Rule<String>,
}

/// The backing measure: how many new Capita may come.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackingRules {
    /// The name of the implementation.
    pub policy: Rule<String>,
    /// `money-target`: months of average monthly revenue, 1 to 12.
    pub money_target_months: Rule<u8>,
}

/// The implementation `rule` names, out of `all`.
fn pick<P: Copy>(
    path: &str,
    rule: &Rule<String>,
    all: &[P],
    name: impl Fn(P) -> &'static str,
) -> Result<P, Error> {
    all.iter()
        .copied()
        .find(|p| name(*p) == rule.value)
        .ok_or_else(|| {
            let known: Vec<_> = all.iter().map(|p| format!("\"{}\"", name(*p))).collect();
            Error::at(
                path,
                format!(
                    "unknown name \"{}\"; known: {}",
                    rule.value,
                    known.join(", ")
                ),
            )
        })
}

/// The welcome gift.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WelcomeRules {
    /// Capita per verified member, once.
    pub seed: Rule<Money>,
}

/// One line of the GNI table (`rules/gni.csv`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GniRow {
    /// Two capital letters (ISO 3166-1; World Bank codes).
    pub country: String,
    /// GNI per person and year, as Capita.
    pub gni_per_person: Money,
    /// The year of the number.
    pub year: u16,
    /// The country for people.
    pub name: String,
}

/// The header line of a GNI table.
pub const GNI_HEADER: &str = "country,gni_per_person,year,name";

/// Reads a GNI table: a header line, then `country,gni_per_person,year,name`
/// per line; empty lines and lines starting with `#` are skipped.
pub fn parse_gni_table(file: &str, text: &str) -> Result<Vec<GniRow>, Error> {
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(n, line)| (n.saturating_add(1), line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));
    match lines.next() {
        Some((_, GNI_HEADER)) => {}
        _ => {
            return Err(Error::at(
                file,
                format!("the first line must be \"{GNI_HEADER}\""),
            ))
        }
    }
    lines
        .map(|(n, line)| {
            let at = format!("{file} line {n}");
            let mut parts = line.splitn(4, ',');
            let (Some(country), Some(gni), Some(year), Some(name)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(Error::at(
                    &at,
                    "four fields: country,gni_per_person,year,name",
                ));
            };
            Ok(GniRow {
                country: country.trim().to_owned(),
                gni_per_person: gni.trim().parse().map_err(|e: String| Error::at(&at, e))?,
                year: year
                    .trim()
                    .parse()
                    .map_err(|_| Error::at(&at, "the year is a number like 2025"))?,
                name: name.trim().to_owned(),
            })
        })
        .collect()
}

/// The age ladder with two use signals (rule 4 O-V5, ADR 0050).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoseRules {
    /// Capita per year of age at the start.
    pub start: Rule<Money>,
    /// By how much one decision raises the step.
    pub rise: Rule<Money>,
    /// The highest step.
    pub max: Rule<Money>,
    /// The day of the year the step is decided on: `"MM-DD"`.
    pub step_date: Rule<MonthDay>,
    /// Days the signals look back.
    pub window_days: Rule<u16>,
    /// Active members the signals need.
    pub min_active_members: Rule<u32>,
    /// Too many: more than this share lies unused.
    pub unspent_hold_above: Rule<Percent>,
    /// Too few: more than this share of the buyers ran empty.
    pub empty_rise_above: Rule<Percent>,
    /// Empty: less than this share of the last payout left.
    pub empty_below: Rule<Percent>,
    /// The working-age lid.
    pub working_age_lid: Rule<bool>,
    /// Pension age × this.
    pub elderly_factor: Rule<Multiplier>,
    /// Whether the two signals decide; off: the ladder stays on `start`.
    pub signals: Rule<bool>,
}

/// One verification step (`[[issuance.years.step]]`), in the order the app
/// shows them.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YearStep {
    /// Which: a name of `capita_core::issuance::years::StepKind`.
    pub name: String,
    /// The years of life it claims at once.
    pub years: u8,
    /// Whether it is offered now.
    pub open: bool,
    /// How firm the step is.
    pub status: Status,
    /// Where it comes from.
    pub source: String,
    /// What it means.
    pub note: String,
}

/// One verification per year of life (rules 4 and 5, ADR 0120).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YearsRules {
    /// In force.
    pub on: Rule<bool>,
    /// The step the full payout by the real age begins with.
    pub full_from: Rule<String>,
    /// Days between two past years that flow in; 0 = they do not.
    pub back_pay_days: Rule<u16>,
    /// Days until who stopped may claim the next year.
    pub next_year_days: Rule<u16>,
    /// The steps.
    pub step: Vec<YearStep>,
}

/// The payout schedule (rule 4 v0.41, ADR 0036).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issuance {
    /// Verification level needed on the day of a payout.
    pub min_level: Rule<u8>,
    /// Age groups and weights.
    pub age_group: AgeGroupsRules,
    /// GNI per person: the yearly caps.
    pub gni: GniRules,
    /// The distribution baseline.
    pub baseline: BaselineRules,
    /// The payout ceiling.
    pub payout_ceiling: PayoutCeilingRules,
    /// The welcome gift.
    pub welcome: WelcomeRules,
    /// Payout per person and age group: the formula.
    pub payout: PolicyRules,
    /// How many new Capita may come: the formula and its dials.
    pub backing: BackingRules,
    /// Over whom the room is shared: the formula.
    pub distribution: PolicyRules,
    /// The payout ceiling: the formula.
    pub release: PolicyRules,
    /// Days after the first verification before anything is created for
    /// a new member (ADR 0044).
    pub new_member_hold_days: Rule<u16>,
    /// The age ladder and its two use signals.
    pub dose: DoseRules,
    /// One verification per year of life.
    pub years: YearsRules,
    /// An age no document proves.
    pub unproven_age: UnprovenAgeRules,
    /// The money of children.
    pub kids: Kids,
    /// How far back a claim reaches.
    pub claim_window: Rule<Span>,
    /// Delay before issued money is usable.
    pub ripening: Rule<Span>,
    /// The steps, lowest first.
    pub ladder: Vec<Step>,
}

/// A country as the core writes it, from the two letters of a rules file.
fn country_code(place: &str, country: &str) -> Result<CountryCode, Error> {
    let code: [u8; 2] = country.as_bytes().try_into().map_err(|_| {
        Error::at(
            &format!("{place} \"{country}\""),
            "a country is two capital letters, like \"BI\"",
        )
    })?;
    Ok(CountryCode(code))
}

/// The cap of one country.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CountryRule {
    /// Two capital letters (ISO 3166-1).
    pub country: String,
    /// Gross national income per person and year, in guide units.
    pub gni_per_capita: Money,
    /// Share of it issuance may reach.
    pub share: Percent,
    /// How firm the entry is.
    pub status: Status,
    /// Where it comes from.
    pub source: String,
    /// What it means.
    pub note: String,
}

/// Upper limits of issuance.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caps {
    /// The time span the caps refer to.
    pub period: Rule<Span>,
    /// Cap for everybody.
    pub global_cap: Rule<Money>,
    /// Seniority ramp towards the cap of the country of residence.
    pub ramp: Rule<Span>,
    /// Caps per country; none = global cap only.
    #[serde(default)]
    pub country: Vec<CountryRule>,
}

/// Interest-free lending.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lending {
    /// Highest credit line of an account.
    pub max_credit_line: Rule<Money>,
    /// Highest recorded debt of an account.
    pub max_outstanding: Rule<Money>,
    /// Part of each claim withheld for repayment.
    pub repayment_share: Rule<Percent>,
}

/// The holding fee.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Demurrage {
    /// Share of a balance charged per period.
    pub rate: Rule<Percent>,
    /// Period of the charge.
    pub period: Rule<Span>,
    /// Part of a balance never charged.
    pub free_allowance: Rule<Money>,
}

/// What happens to the balance of a closed account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClosedBalanceRule {
    /// It stays.
    Keep,
    /// It is burnt.
    Burn,
}

/// Life cycle of accounts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accounts {
    /// Treatment of the balance of a closed account.
    pub closed_balance: Rule<ClosedBalanceRule>,
    /// Whether an account closes by itself without a verification.
    pub closes: Rule<bool>,
    /// Years without a verification until then.
    pub closes_after_years: Rule<u32>,
    /// Days before in which the app says so.
    pub notice_days: Rule<u32>,
    /// Years after a death that was reported: nothing reports one yet.
    pub after_death_years: Rule<u32>,
}

/// What sponsors may target.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sponsoring {
    /// Numbers of the attributes sponsors may target.
    pub keys: Rule<Vec<u16>>,
}

/// Who is a person, and for how long.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    /// How long a verification holds that names no date of birth.
    pub membership_period: Rule<Span>,
    /// A verification with a date of birth holds until the day after the
    /// next birthday that is at least this far away (ADR 0051).
    pub claim_min: Rule<Span>,
    /// How long before the end of a verification the app asks for the next
    /// one.
    pub renew_window: Rule<Span>,
    /// What the person key – the one identifier a person has – is made
    /// from.
    pub person_key_basis: Rule<PersonKeyBasis>,
    /// Youngest age at which a person is verified, in years; 0 = none.
    pub minimum_age: Rule<u8>,
    /// How long the move of an account to a new key waits, so that the old
    /// key can stop it. Off: at once.
    pub key_move_delay: Rule<Span>,
    /// Face dedup at every document check (diary 33, ADR 0030): the face
    /// print of the chip photo is compared with the people of the same date
    /// of birth, and a match waits for the Verein board. Read by identity
    /// services, not by the ledger.
    pub face_dedup: Rule<bool>,
    /// Face dedup: two chip photos are one person from this likeness
    /// (cosine of their face prints) on – a hold for the board, never a
    /// refusal. A start value to measure (ADR 0030).
    pub face_dedup_same_person: Rule<Percent>,
}

/// What the person key is made from (`docs/adr/0013-person-key.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PersonKeyBasis {
    /// Name and date of birth, as an identity document states them.
    NameBirthdate,
    /// Name and postal address, proven by a letter with a code.
    NameAddress,
    /// Country, kind and number of an identity document.
    Document,
}

impl PersonKeyBasis {
    /// The word a rules file uses for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NameBirthdate => "name-birthdate",
            Self::NameAddress => "name-address",
            Self::Document => "document",
        }
    }
}

/// The verification of a person.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    /// Price of one verification in euro; zero: free for the person.
    pub price_eur: Rule<Money>,
    /// The verification level a document check states (ADR 0051).
    pub document_level: Rule<u8>,
    /// Most document checks of one account a day, counted when a genuine
    /// phone brings one to its end; 0 = no limit.
    pub sessions_per_day: Rule<u32>,
    /// Backup checks at Didit per account in 365 days.
    pub didit_per_year: Rule<u32>,
    /// Whether a state's own electronic identity (German online identity
    /// card, EU wallet) counts as a check (ADR 0103).
    pub state_id: Rule<bool>,
    /// How old the list of the countries' signing certificates may get
    /// before an identity service warns its operator.
    pub trust_list_max_age: Rule<Span>,
    /// How long a sealed check waits at the front desk while the identity
    /// service's own computer is off (ADR 0056).
    pub queue_wait: Rule<Span>,
    /// How long the sealed answer waits there for the person's phone.
    pub queue_answer_kept: Rule<Span>,
    /// Most checks waiting at one front desk.
    pub queue_most: Rule<u32>,
    /// Most checks one internet address leaves at a front desk a day; 0 =
    /// no limit.
    pub queue_per_address: Rule<u32>,
}

/// Children (owner A′ 2026-12-13, ADR 0052): checked by a parent, then by
/// themselves.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Children {
    /// The verification level of a child a parent checked.
    pub level: Rule<u8>,
    /// From this age on a child passes the check itself.
    pub own_check_from_age: Rule<u16>,
    /// Until this age a parent may renew the check of a child already
    /// theirs; from then on nothing is paid without the own check.
    pub parent_check_until_age: Rule<u16>,
    /// Most children one parent may add in 365 days; 0 = no limit.
    pub max_per_year: Rule<u32>,
}

/// `[helpers]`: accredited helpers (rule 41, ADR 0060, ADR 0195).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpersRules {
    /// How long the role lasts unless it is renewed.
    pub term: Rule<Span>,
    /// Most people one helper takes in on a day without a document.
    pub vouched_per_day: Rule<u32>,
}

/// `[vouching]`: people without any document (rule 41, ADR 0195).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VouchingRules {
    /// Whether they are taken in.
    pub on: Rule<bool>,
    /// How many besides the helper must know the person.
    pub vouchers: Rule<u32>,
    /// Most people one member vouches for in 365 days.
    pub per_year: Rule<u32>,
    /// How long a word waits for the others and for the claim.
    pub within: Rule<Span>,
}

/// `[card]`: cards with a PIN for people without a phone (rule 41, ADR
/// 0195).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardRules {
    /// Whether the chain takes what a card signed.
    pub on: Rule<bool>,
    /// Whose phone may pass it on.
    pub carrier: Rule<CardCarrier>,
    /// Most Capita a card pays in a day.
    pub daily_limit: Rule<Money>,
    /// The kind of card the app speaks to.
    pub kind: Rule<String>,
    /// Digits of the PIN.
    pub pin_digits: Rule<u8>,
    /// How long what a card signed may be sent.
    pub signed_for: Rule<Span>,
}

/// Whose phone may pass on what a card signed (`card.carrier`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CardCarrier {
    /// An accredited helper's.
    Helper,
    /// That of everybody verified by a document.
    Member,
}

impl CardCarrier {
    /// The word a rules file uses for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Helper => "helper",
            Self::Member => "member",
        }
    }
}

/// A line of the printed list: a rule and its value.
fn value<T>(path: &str, rule: &Rule<T>, written: String) -> Line {
    Line {
        path: path.to_owned(),
        value: written,
        status: rule.status,
        source: rule.source.clone(),
    }
}

/// The kinds of card there are (`card.kind`); `app/native/card.js` has a
/// module for each.
pub const CARD_KINDS: [&str; 1] = ["openpgp"];

/// `[issuance.unproven_age]`: an age no document proves (ADR 0195).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnprovenAgeRules {
    /// It counts at most so many years; 0 = as stated.
    pub lid: Rule<u16>,
}

/// `[issuance.kids]`: the money of children.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kids {
    /// The money of a child waits until this age; 0: the parent leads it.
    pub hold_until_age: Rule<u16>,
}

/// The euro door: buying Capita with euro (diary 3), read by door services
/// (`services/door`) and by the genesis of a chain, not by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorRules {
    /// Whether Capita can be bought at all (rule 3: they cannot).
    pub open: Rule<bool>,
    /// Capita one euro buys.
    pub capita_per_euro: Rule<Money>,
    /// Most euro one payment may bring in.
    pub max_payment_eur: Rule<Money>,
}

/// The keys of an account's devices (ADR 0020), read by the genesis and
/// the runtime of a chain (`pallet-capita-keys`), not by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeysRules {
    /// Most keys of one account.
    pub max_keys: Rule<u8>,
    /// How long a linked device waits before it becomes the home device.
    pub home_delay: Rule<Span>,
}

/// What keeps the ledger from being filled without a fee (rules diary 32,
/// ADR 0029), read by the runtime of a chain (`pallet-capita-quota`), not
/// by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpamRules {
    /// Transactions a verified person may send per day.
    pub person_per_day: Rule<u32>,
    /// Transactions a key without a person may send per day.
    pub new_key_per_day: Rule<u32>,
    /// Transactions of keys without a person one block takes.
    pub new_keys_per_block: Rule<u32>,
}

/// The verified chat (ADR 0032): daily quota and how long a chat
/// certificate holds. Read by the apps and mailboxes (`capita-chat`), not by
/// the ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatRules {
    /// Chat messages a verified person may send per day.
    pub messages_per_day: Rule<u32>,
    /// Forum posts and comments a verified person may write per day.
    pub posts_per_day: Rule<u32>,
    /// Days a chat certificate holds at most.
    pub cert_days: Rule<u32>,
    /// Days a mailbox keeps a letter nobody fetched (ADR 0039).
    pub mailbox_keep_days: Rule<u32>,
    /// Largest sealed letter a mailbox or a device takes, in bytes.
    pub mailbox_item_bytes: Rule<u32>,
    /// Most bytes one device's box at a mailbox holds.
    pub mailbox_box_bytes: Rule<u32>,
    /// Most boxes one account has at a mailbox.
    pub mailbox_boxes_per_person: Rule<u16>,
    /// Days a forum keeper keeps a post for devices that were offline.
    pub forum_keep_days: Rule<u32>,
    /// Seconds an account read from the chain counts before it is read again (ADR 0070).
    pub chain_fresh_secs: Rule<u32>,
    /// Seconds what was read last counts while the chain cannot be asked.
    pub chain_stale_secs: Rule<u32>,
    /// Seconds a video call rings.
    pub call_ring_secs: Rule<u32>,
    /// Seconds a chat does not ring after a call was not wanted.
    pub call_quiet_secs: Rule<u32>,
    /// Chat messages an unverified account may send per day.
    pub unverified_messages_per_day: Rule<u32>,
    /// Most requests of unverified people that wait on a phone.
    pub unverified_asking: Rule<u16>,
    /// Most boxes an unverified account has at a mailbox.
    pub unverified_boxes_per_person: Rule<u16>,
    /// From this age on a person is no minor in the chat.
    pub adult_age: Rule<u8>,
    /// Most phones in a room.
    pub room_members: Rule<u16>,
}

/// The secret ballot (ADR 0035): census, trustees, polls, ballots and the
/// count. Read by the chain (`pallet-capita-ballot`) and the app's voting
/// feature, not by the core. Every value under `voting.`; the two names
/// pick swappable parts (ADR 0034).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VotingRules {
    /// Name of the membership proof (`capita_ballot::MembershipProof`).
    pub proof_system: Rule<String>,
    /// Name of the count method (`capita_ballot::CountMethod`).
    pub count_method: Rule<String>,
    /// Depth of the census tree: room for 2^depth persons.
    pub census_depth: Rule<u8>,
    /// Time before a person in the census may join anew.
    pub join_again: Rule<Span>,
    /// Trustees of a council.
    pub trustees: Rule<u16>,
    /// Trustees needed to count.
    pub threshold: Rule<u16>,
    /// Most options of a poll.
    pub max_options: Rule<u8>,
    /// Shortest time a poll is open.
    pub min_duration: Rule<Span>,
    /// Longest time a poll is open.
    pub max_duration: Rule<Span>,
    /// Time the trustees have to count after a poll closes.
    pub count_window: Rule<Span>,
    /// Time each step of a council may take (join, deal, check, answer).
    pub council_step: Rule<Span>,
    /// How often a voter may change the ballot.
    pub max_revotes: Rule<u8>,
    /// Ballots one block takes.
    pub ballots_per_block: Rule<u32>,
    /// Ballots a block author re-encrypts per block.
    pub reencrypt_per_block: Rule<u32>,
    /// Most bytes of a poll's question and options together.
    pub max_text: Rule<u32>,
    /// Longest random wait of the app before it sends a ballot.
    pub send_delay: Rule<Span>,
    /// Every ballot needs a fresh look into the camera of the voter's own
    /// checked phone (ADR 0053).
    pub face_check: Rule<bool>,
    /// How long a full document check on the phone opens a vote by itself.
    pub face_fresh: Rule<Span>,
    /// The hint that a vote can be changed unseen comes at a random moment
    /// in this share of the time left; 0 % = no hint.
    pub revote_hint_within: Rule<Percent>,
    /// Every voter has a second, safe PIN: a ballot under it leaves the vote
    /// as it was and looks like any other (ADR 0054).
    pub safe_pin: Rule<bool>,
    /// Digits of a voting PIN.
    pub pin_digits: Rule<u8>,
    /// Wrong PINs in a row before the app waits.
    pub pin_tries: Rule<u8>,
    /// How long it waits then.
    pub pin_wait: Rule<Span>,
}

/// The petition door (rule 22, ADR 0131): how a rule comes up for a vote.
/// Read by the chain (`pallet-capita-petition`) and the app's voting
/// feature, not by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PetitionRules {
    /// Whether the door is there at all.
    pub on: Rule<bool>,
    /// Signatures needed, as a share of the verified members …
    pub signatures: Rule<Percent>,
    /// … and at least so many.
    pub fewest_signatures: Rule<u32>,
    /// How long a topic rests once a petition on it got through.
    pub topic_pause: Rule<Span>,
    /// How often the list of who can sign is frozen anew.
    pub roll_every: Rule<Span>,
    /// How long the petitions of a topic collect.
    pub collect: Rule<Span>,
    /// How long after the first one others may join in.
    pub companions: Rule<Span>,
    /// Shortest discussion.
    pub discussion: Rule<Span>,
    /// How long the report on a core rule is public before the proposal.
    pub report: Rule<Span>,
    /// The same for an ordinary rule.
    pub report_ordinary: Rule<Span>,
    /// How long the proposal is public before the vote.
    pub proposal: Rule<Span>,
    /// How long the authority may take for each of its answers.
    pub answer_max: Rule<Span>,
    /// How long the vote is open.
    pub vote: Rule<Span>,
    /// Votes needed, as a share of the verified members …
    pub quorum: Rule<Percent>,
    /// … and at least so many; a core rule needs twice as many.
    pub fewest_votes: Rule<u32>,
    /// Share of the votes a change of a core rule needs.
    pub core_majority: Rule<Percent>,
    /// Rules of the register that are not core.
    pub ordinary: Rule<Vec<String>>,
    /// Longest title, in bytes.
    pub max_title: Rule<u32>,
    /// Petitions and signatures one block takes.
    pub per_block: Rule<u32>,
}

/// Ratings of what somebody wrote in the chat (ADR 0173). Read by the app
/// (`capita-chat-app`) and the chain (`pallet-capita-ratings`), not by the
/// core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatingsRules {
    /// Whether messages can be rated at all.
    pub on: Rule<bool>,
    /// What a message can be rated as; the place is the number on the chain.
    pub kinds: Rule<Vec<String>>,
    /// Who may rate, one of [`RATERS`].
    pub raters: Rule<String>,
    /// Length of a month of ratings.
    pub period: Rule<Span>,
    /// How long a message can be rated.
    pub open_for: Rule<Span>,
    /// Messages one person may rate a day.
    pub per_day: Rule<u32>,
    /// Messages of one writer in a row of a report.
    pub per_writer: Rule<u16>,
    /// Messages in a row, no more and no fewer.
    pub per_row: Rule<u16>,
    /// Fewest people in the census for reports to be taken.
    pub fewest_people: Rule<u32>,
    /// Reports one block takes.
    pub per_block: Rule<u32>,
}

/// Who decides when two sides do not agree (ADR 0191). Read by the chain
/// (`pallet-capita-deciders`), not by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecidersRules {
    /// Whether cases can be opened at all.
    pub on: Rule<bool>,
    /// Verified members from which a jury decides.
    pub jury_from: Rule<u32>,
    /// Seats of a jury.
    pub jury_seats: Rule<u8>,
    /// How long a member drawn has to answer.
    pub answer_within: Rule<Span>,
    /// How long a free seat waits for a lot.
    pub wait_for_lot: Rule<Span>,
    /// How long the trustees have to open the sum of a jury's answers.
    pub count_within: Rule<Span>,
    /// Rounds in which silent members are replaced.
    pub redraws: Rule<u8>,
    /// Secrets opened in a shift that make a lot.
    pub fewest_secrets: Rule<u32>,
    /// Cases a lot is drawn for in one shift.
    pub draws_per_shift: Rule<u32>,
    /// Open cases one person may have opened.
    pub open_per_person: Rule<u32>,
    /// Who checks stopped key moves beside the board, one of [`SECOND_SERVICES`].
    pub second_service: Rule<String>,
    /// Verified members from which that service is asked.
    pub second_service_from: Rule<u32>,
}

/// Who can check stopped key moves beside the board: nobody is connected.
pub const SECOND_SERVICES: &[&str] = &["none"];
/// Most seats of a jury (`pallet_capita_deciders::MOST_SEATS`).
const MOST_SEATS: u8 = 15;

/// Who may rate, as far as it is built: only people the chain can tell
/// apart without knowing them.
pub const RATERS: &[&str] = &["verified"];
/// Most kinds of ratings (`capita_ratings::MOST_KINDS`).
const MOST_KINDS: usize = 8;

/// The topic of a petition that is about no rule of the register: something
/// new. It counts as core.
pub const TOPIC_NEW: &str = "new";

/// Names of the membership proofs `capita-ballot` implements.
pub const PROOF_SYSTEMS: &[&str] = &["groth16-bn254-poseidon"];
/// Names of the count methods `capita-ballot` implements.
pub const COUNT_METHODS: &[&str] = &["homomorphic-elgamal"];

/// Where the face check of a document verification runs (ADR 0038).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FacePolicy {
    /// In the attested app; the identity service checks the signed result.
    Phone,
    /// In the identity service (ADR 0017): frames and chip photo are sent.
    Server,
}

impl FacePolicy {
    /// The word a rules file uses for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Server => "server",
        }
    }
}

/// The passive liveness check besides the challenge (ADR 0038).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PassiveCheck {
    /// The nose moves against the plane of eyes and mouth corners while
    /// the head turns (parallax): a flat picture shows none.
    Depth,
    /// None.
    Off,
}

impl PassiveCheck {
    /// The word a rules file uses for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Depth => "depth",
            Self::Off => "off",
        }
    }
}

/// The face check and liveness of a document verification (rules diary 35
/// and 43, ADR 0038). Read by identity services and, through their
/// `/v1/info`, by the app; not by the ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OndeviceRules {
    /// Where the face check runs.
    pub policy: Rule<FacePolicy>,
    /// Likeness (cosine of the face prints) from which a face is the
    /// document's.
    pub same_person: Rule<Percent>,
    /// Head movements per challenge.
    pub moves: Rule<u8>,
    /// One "close your eyes" step per challenge.
    pub blink: Rule<bool>,
    /// Eyes count as closed below this share of the person's open-eye
    /// height.
    pub blink_share: Rule<Percent>,
    /// The passive check.
    pub passive: Rule<PassiveCheck>,
    /// Least nose parallax, in eye distances.
    pub depth_min: Rule<Percent>,
    /// Challenges per session before the app offers Didit.
    pub tries: Rule<u8>,
    /// One in this many on-device verifications gets a Didit spot check;
    /// 0 = none.
    pub spot_check_one_in: Rule<u32>,
}

/// The shared secret of the person key (ADR 0013 way c, ADR 0038): share
/// holders and their gate. Read by identity services, the share-holder
/// service and its ceremony; not by the ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyshareRules {
    /// Share holders of the secret.
    pub holders: Rule<u16>,
    /// Holders needed to compute a person key.
    pub threshold: Rule<u16>,
    /// Inputs a holder answers one identity service per day.
    pub per_client_per_day: Rule<u32>,
}

/// Texts the app shows from content packages (rules diary 43, owner O117,
/// ADR 0041): help, rule explanations, translations as signed Markdown,
/// addressed by SHA-256 and fetched from any mirror. Read by the app's
/// content library (`app/content/`) and the packing script; not by the
/// ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentRules {
    /// Ed25519 keys (64 hex digits) whose signature makes a package valid.
    pub publishers: Rule<Vec<String>>,
    /// How many different keys of `publishers` must have signed.
    pub needed: Rule<u32>,
    /// Places that serve packages and pages by name and hash, in the order
    /// asked: a path of the app's own origin or an `https://` address,
    /// each ending in `/`.
    pub mirrors: Rule<Vec<String>>,
    /// SHA-256 (64 hex digits) of pages and packages nobody serves or shows.
    pub blocked: Rule<Vec<String>>,
    /// Largest page the app accepts, in bytes.
    pub page_bytes: Rule<u32>,
}

/// The funnel pattern (owner H3, `verification.md` §9.7, ADR 0046): many
/// accounts passing almost all of each payout to one address. The ledger
/// counts (`pallet-capita-funnel`: `pass_share`, `pass_within`); each
/// sender's app shows a private notice (`notice_from`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunnelRules {
    /// The part of a payout that, sent to one receiver, passes it on.
    pub pass_share: Rule<Percent>,
    /// How long after a payout the payments to that receiver count.
    pub pass_within: Rule<Span>,
    /// From how many such senders (the person included) the app shows the
    /// notice.
    pub notice_from: Rule<u32>,
}

/// The statistics page (task 2.16): read by the app, not by the ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatisticsRules {
    /// Groups of fewer people are not shown.
    pub smallest_group: Rule<u32>,
}

/// Kudos reserved for somebody without an account (rule 38, ADR 0048):
/// held in the giver's account under a one-time key
/// (`pallet-capita-kudos`), free again after `reserve_for`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KudosRules {
    /// How long kudos stay reserved for their receiver.
    pub reserve_for: Rule<Span>,
    /// Most open reservations of one giver.
    pub max_open: Rule<u32>,
}

/// Several people instead of the chain's one master key (rule 43, ADR 0101).
/// Read by the ledger (`pallet-capita-holders`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldersRules {
    /// Fewest people of a circle.
    pub fewest: Rule<u32>,
    /// Time between the last agreement needed and the act.
    pub notice: Rule<Span>,
    /// How long a plan waits for agreement.
    pub plan_open: Rule<Span>,
}

/// New versions of what members run, signed by several people (rule 43, ADR
/// 0102). Read by the hosting kit; the ledger reads who signs, to name the
/// newest version (ADR 0172).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseRules {
    /// Ed25519 keys (64 hex digits) that sign the list of a version.
    pub signers: Rule<Vec<String>>,
    /// How many different ones must have signed.
    pub needed: Rule<u32>,
    /// Places that serve the newest version, each ending in `/`.
    pub places: Rule<Vec<String>>,
}

/// The market (rules 36 and 42, ADR 0057): the hold on every sale and the
/// ladder of sellers. Read by the ledger (`pallet-capita-market`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketRules {
    /// Whether anything can be bought.
    pub open: Rule<bool>,
    /// Whether a paid sale counts for the payout schedule.
    pub count_sales: Rule<bool>,
    /// How long a sale is held.
    pub escrow: EscrowRules,
    /// Sellers of what is not as described.
    pub seller: SellerRules,
    /// The 1-cent corner, and selling without an ID.
    pub corner: CornerRules,
    /// Listening for a time.
    pub tickets: TicketRules,
    /// The offers, which are on no ledger.
    pub offers: OfferRules,
    /// Sending things by post.
    pub postage: PostageRules,
}

/// Files of digital goods, made ready on the seller's device
/// (`[formats]`, ADR 0160).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatsRules {
    /// Kinds of goods that are taken: `sound`, `pictures`, `things`,
    /// `practical`, `video`.
    pub kinds: Rule<Vec<String>>,
    /// Sound.
    pub sound: SoundFormatRules,
    /// Pictures.
    pub pictures: PictureFormatRules,
    /// Patterns, sheet music, 3D prints.
    pub things: ThingFormatRules,
}

/// Personal copies of digital goods (`[marks]`, ADR 0163).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarksRules {
    /// How a personal copy comes to the buyer: `none`, `whole-copy`,
    /// `small-part`.
    pub handover: Rule<String>,
}

/// Safety of files and offers: the check of files, reports, age marks
/// (`[safety]`, ADR 0161).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyRules {
    /// Whether a work must pass the check of files.
    pub check_works: Rule<bool>,
    /// Which list of forbidden files: `none`, `sha256`.
    pub forbidden_list: Rule<String>,
    /// Who is asked whether a new sound is known elsewhere: `none`,
    /// `acoustid` (ADR 0162).
    pub outside_sound: Rule<String>,
    /// The same for pictures: `none`.
    pub outside_pictures: Rule<String>,
    /// The same for texts: `none`.
    pub outside_texts: Rule<String>,
    /// So much alike has to be what is asked about.
    pub outside_alike: Rule<Percent>,
    /// Most questions a second.
    pub outside_per_second: Rule<u32>,
    /// Longest explanation in a report.
    pub report_chars: Rule<u32>,
    /// Reports one person may send a day.
    pub reports_per_day: Rule<u32>,
    /// Reports a host keeps for the board at a time.
    pub reports_waiting: Rule<u32>,
    /// Days a report may be read.
    pub report_days: Rule<u32>,
    /// Age marks there are, in years.
    pub ages: Rule<Vec<u8>>,
    /// Minors do not see an offer without a mark.
    pub unmarked_hidden: Rule<bool>,
    /// Whose age is not known counts as a small child.
    pub unknown_is_minor: Rule<bool>,
}

/// How sound is made ready.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundFormatRules {
    /// Kilobits a second of an MP3 in two channels that is made here.
    pub kbps: Rule<u32>,
    /// The same for a voice in one channel.
    pub speech_kbps: Rule<u32>,
    /// The same for the copy somebody with a listening ticket hears.
    pub listen_kbps: Rule<u32>,
    /// How long the free taste of a sound or a film is.
    pub taste: Rule<Span>,
}

/// How pictures are made ready.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureFormatRules {
    /// Longest sides of the smaller copies a buyer gets as well.
    pub sizes: Rule<Vec<u32>>,
    /// Longest side of the free preview.
    pub preview: Rule<u32>,
}

/// How things to make are made ready.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThingFormatRules {
    /// Millimetres by which the sheets of a pattern lie over each other.
    pub overlap: Rule<u32>,
}

/// The offers of the market (`[market.offers]`, rules 7 and 13, ADR 0090).
/// Read by the hosts and the app, not by the ledger.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferRules {
    /// Days a seller's signed list holds.
    pub days: Rule<u32>,
    /// Offers of one seller.
    pub most: Rule<u32>,
    /// Longest title.
    pub title_chars: Rule<u32>,
    /// Longest description.
    pub text_chars: Rule<u32>,
    /// Photos of one offer.
    pub photos: Rule<u32>,
    /// Largest photo in bytes.
    pub photo_bytes: Rule<u32>,
    /// All photos of one seller together, in bytes.
    pub seller_bytes: Rule<u32>,
    /// Largest file of a digital work in bytes, locked.
    pub file_bytes: Rule<u32>,
    /// Largest free sample in bytes.
    pub sample_bytes: Rule<u32>,
    /// All files of one seller together, in bytes.
    pub seller_file_bytes: Rule<u32>,
    /// Changed lists of one seller a host takes per day.
    pub changes_per_day: Rule<u32>,
    /// Keys whose note takes an offer down (Ed25519, hex).
    pub guards: Rule<Vec<String>>,
    /// Banned goods by their words, `reason/words`.
    pub banned_words: Rule<Vec<String>>,
    /// What the law of one country bans, `country/what` or
    /// `country/what/sell`, `country/what/buy`.
    pub countries: Rule<Vec<String>>,
}

/// The postage (`[market.postage]`, rule 7).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostageRules {
    /// What the seller gets for packing and posting, in Capita.
    pub effort_fee: Rule<Money>,
}

/// The times of a sale (`[market.escrow]`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscrowRules {
    /// From then on the buyer may cancel what was not sent.
    pub send_within: Rule<Span>,
    /// Digital goods: paid this long after the delivery without complaint.
    pub release_digital: Rule<Span>,
    /// Shipped goods: paid this long after "sent" without complaint.
    pub release_shipping: Rule<Span>,
    /// The longest an undecided complaint, or goods nobody sent, are held.
    pub max_hold: Rule<Span>,
    /// How long an ended sale stays readable.
    pub keep_ended: Rule<Span>,
}

/// The ladder of sellers (`[market.seller]`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SellerRules {
    /// Length of one ban, in calendar months.
    pub ban_months: Rule<u8>,
    /// Time without a violation after which the ladder starts again.
    pub reset_after: Rule<Span>,
}

/// The 1-cent corner (`[market.corner]`, rules 36 and 37, ADR 0153).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CornerRules {
    /// Whether somebody without an ID may sell there.
    pub without_id: Rule<bool>,
    /// Places everybody begins with.
    pub places: Rule<u16>,
    /// Places at most.
    pub most: Rule<u16>,
    /// What one place higher adds to the highest price, in Capita.
    pub step: Rule<Money>,
    /// How long earnings wait for the ID.
    pub show_id_within: Rule<Span>,
    /// Whether an e-mail address must be proven to sell without an ID.
    pub needs_email: Rule<bool>,
    /// All files of a seller without an ID, in bytes.
    pub seller_file_bytes: Rule<u32>,
}

impl CornerRules {
    /// The values as the parameters of `capita-goods`, checked.
    pub fn params(&self) -> Result<capita_goods::corner::CornerParams, Error> {
        let params = capita_goods::corner::CornerParams {
            places: self.places.value,
            most: self.most.value,
            step: self.step.value.0,
            show_id_within: self.show_id_within.value.0,
            needs_email: self.needs_email.value,
        };
        params
            .validate()
            .map_err(|e| Error::at("market.corner", e))?;
        Ok(params)
    }
}

/// Listening tickets (`[market.tickets]`, rule 37, ADR 0154). Read by hosts
/// and phones; the ledger sees a ticket as any other purchase.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketRules {
    /// How long the app proposes.
    pub length: Rule<Span>,
    /// What it proposes to ask for that, in Capita.
    pub price: Rule<Money>,
    /// The longest ticket.
    pub longest: Rule<Span>,
    /// How long after its purchase a ticket's price comes off another one.
    pub off_within: Rule<Span>,
}

/// Most people of a circle of holders: a list that is read with every step.
pub const MOST_HOLDERS: u32 = 15;

/// 64 lower-case hex digits: a SHA-256 or an Ed25519 key.
fn is_hex32(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Most share holders of one key (`capita_keyshare::dkg::MAX_HOLDERS`).
pub const MAX_KEY_HOLDERS: u16 = 64;

/// Sold digital goods (rules diary 27 and 28, ADR 0019): the sanction
/// ladder, compensation, the work registry, downloads and gifts. Read by the
/// market service and the chain (`capita-goods`), not by the core.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoodsRules {
    /// Length of one ban, in calendar months.
    pub ban_months: Rule<u8>,
    /// Time without a violation after which the ladder starts again.
    pub reset_after: Rule<Span>,
    /// Compensation for the seller, as a multiple of the price.
    pub compensation_factor: Rule<u8>,
    /// Reward for whoever finds a stolen work, as a multiple of the price.
    pub finder_reward_factor: Rule<u8>,
    /// Downloads one sale gives.
    pub max_downloads: Rule<u8>,
    /// Time an accused member has to answer before the decision.
    pub answer_time: Rule<Span>,
    /// Time the earnings of a newly registered work are held.
    pub earnings_hold: Rule<Span>,
    /// Similarity of the text print from which an upload is the same work.
    pub match_threshold: Rule<Percent>,
    /// Similarity of the picture print from which it is the same picture.
    pub image_threshold: Rule<Percent>,
    /// Time an offered work waits for the copyright check.
    pub check_within: Rule<Span>,
    /// Works of one seller waiting for the check or a decision, at most.
    pub open_offers: Rule<u32>,
    /// Whether a member may report a registered work on the ledger.
    pub reports: Rule<bool>,
    /// Reports of one finder waiting for a decision, at most.
    pub open_reports: Rule<u32>,
    /// From this many wrong reports on, each brings a pause.
    pub wrong_reports: Rule<u8>,
    /// How long a work found to be the seller's cannot be reported.
    pub report_again: Rule<Span>,
    /// How long somebody judged unheard may still object.
    pub late_objection: Rule<Span>,
    /// Packages one seller may register, at most (0: none).
    pub packages: Rule<u32>,
    /// A buyer may give the licence away.
    pub gift: Rule<bool>,
    /// A buyer may sell the licence on.
    pub resale: Rule<bool>,
}

impl GoodsRules {
    /// The values as the parameters of `capita-goods`, checked.
    pub fn params(&self) -> Result<capita_goods::GoodsParams, Error> {
        let params = capita_goods::GoodsParams {
            ban_months: self.ban_months.value,
            reset_after: self.reset_after.value.0,
            compensation_factor: self.compensation_factor.value,
            finder_reward_factor: self.finder_reward_factor.value,
            max_downloads: self.max_downloads.value,
            answer_time: self.answer_time.value.0,
            earnings_hold: self.earnings_hold.value.0,
            match_threshold: self.match_threshold.value.0,
            image_threshold: self.image_threshold.value.0,
            check_within: self.check_within.value.0,
            open_offers: self.open_offers.value,
            reports: self.reports.value,
            open_reports: self.open_reports.value,
            wrong_reports: self.wrong_reports.value,
            report_again: self.report_again.value.0,
            late_objection: self.late_objection.value.0,
            packages: self.packages.value,
            gift: self.gift.value,
            resale: self.resale.value,
        };
        params.validate().map_err(|e| Error::at("goods", e))?;
        Ok(params)
    }
}

/// A rule that is behaviour, with the place it lives in.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterEntry {
    /// Short stable name.
    pub id: String,
    /// The rule, in one or two sentences.
    pub rule: String,
    /// How firm it is.
    pub status: Status,
    /// Where it comes from.
    pub source: String,
    /// Files of this repository that hold the rule.
    #[serde(default)]
    pub code: Vec<String>,
    /// For a rule not built yet: the part that will hold it.
    #[serde(default)]
    pub planned: Option<String>,
}

/// A complete rules file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSet {
    /// Name and version.
    pub set: SetInfo,
    /// How money comes into being.
    pub issuance: Issuance,
    /// Upper limits of issuance.
    pub caps: Caps,
    /// Interest-free lending.
    pub lending: Lending,
    /// The holding fee.
    pub demurrage: Demurrage,
    /// Life cycle of accounts.
    pub accounts: Accounts,
    /// What sponsors may target.
    pub sponsoring: Sponsoring,
    /// Who is a person, and for how long.
    pub identity: Identity,
    /// The verification of a person.
    pub verification: Verification,
    /// Accredited helpers.
    pub helpers: HelpersRules,
    /// People without any document.
    pub vouching: VouchingRules,
    /// Cards with a PIN.
    pub card: CardRules,
    /// Children.
    pub children: Children,
    /// Buying Capita with euro.
    pub door: DoorRules,
    /// The keys of an account's devices.
    pub keys: KeysRules,
    /// The free quota of transactions.
    pub spam: SpamRules,
    /// Sold digital goods.
    pub goods: GoodsRules,
    /// The verified chat.
    pub chat: ChatRules,
    /// The secret ballot.
    pub voting: VotingRules,
    /// The petition door.
    pub petition: PetitionRules,
    /// Ratings in the chat.
    pub ratings: RatingsRules,
    /// Who decides quarrels.
    pub deciders: DecidersRules,
    /// The face check and liveness of a document verification.
    pub ondevice: OndeviceRules,
    /// The shared secret of the person key.
    pub keyshare: KeyshareRules,
    /// Texts as signed Markdown packages.
    pub content: ContentRules,
    /// The funnel notice.
    pub funnel: FunnelRules,
    /// The statistics page.
    pub statistics: StatisticsRules,
    /// Kudos reserved for somebody without an account.
    pub kudos: KudosRules,
    /// Several people instead of the chain's one master key.
    pub holders: HoldersRules,
    /// New versions of what members run, signed by several people.
    pub release: ReleaseRules,
    /// The market: the hold on every sale, the ladder of sellers.
    pub market: MarketRules,
    /// Files of digital goods, made ready on the seller's device.
    pub formats: FormatsRules,
    /// Safety of files and offers (ADR 0161).
    pub safety: SafetyRules,
    /// Personal copies.
    pub marks: MarksRules,
    /// Rules that are behaviour and live in code.
    #[serde(default)]
    pub register: Vec<RegisterEntry>,
    /// The GNI table named by `issuance.gni.table`, once read
    /// ([`RuleSet::with_gni_table`], [`RuleSet::read`]). Empty: every
    /// country has the default.
    #[serde(skip)]
    pub gni_table: Vec<GniRow>,
}

/// One line of the overview of a rule set: any rule, value or behaviour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Where the rule stands in the file, for example `issuance.welcome.seed`.
    pub path: String,
    /// The value as written, or the wording of a rule of the register.
    pub value: String,
    /// How firm it is.
    pub status: Status,
    /// Where it comes from.
    pub source: String,
}

impl RuleSet {
    /// Reads a rules file and checks it ([`RuleSet::check`]). The GNI table
    /// stays empty (every country has the default) until
    /// [`RuleSet::with_gni_table`]; [`RuleSet::read`] does both.
    pub fn from_toml(text: &str) -> Result<Self, Error> {
        let set: Self = toml::from_str(text).map_err(|e| Error(e.to_string()))?;
        set.check()?;
        Ok(set)
    }

    /// Takes over the GNI table (the text of the file
    /// `issuance.gni.table` names) and checks the set again.
    pub fn with_gni_table(mut self, text: &str) -> Result<Self, Error> {
        self.gni_table = parse_gni_table(&self.issuance.gni.table.value, text)?;
        self.check()?;
        Ok(self)
    }

    /// Reads the rules file at `path` and the GNI table next to it.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let shown = path.display();
        let text = std::fs::read_to_string(path).map_err(|e| Error(format!("{shown}: {e}")))?;
        let set = Self::from_toml(&text).map_err(|e| Error(format!("{shown}: {e}")))?;
        let table = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&set.issuance.gni.table.value);
        let csv = std::fs::read_to_string(&table)
            .map_err(|e| Error(format!("{}: {e}", table.display())))?;
        set.with_gni_table(&csv)
    }

    /// The payout schedule as parameters of the core.
    fn issuance_params(&self) -> Result<IssuanceParams, Error> {
        let i = &self.issuance;
        let group = |rules: &AgeGroupRules| AgeGroup {
            group_weight: rules.group_weight.value.0,
            age_lid: rules.age_lid.as_ref().map(|lid| lid.value),
            yearly_cap: match rules.yearly_cap.value {
                CapValue::Gni => YearlyCap::Gni,
                CapValue::Lowered(amount) => YearlyCap::Lowered(amount),
            },
        };
        let by_country = self
            .gni_table
            .iter()
            .map(|row| {
                Ok(CountryGni {
                    country: country_code(&i.gni.table.value, &row.country)?,
                    gni_per_person: row.gni_per_person.0,
                    year: row.year,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(IssuanceParams {
            min_level: VerificationLevel(i.min_level.value),
            age_group: AgeGroups {
                working_from_age: i.age_group.working_from_age.value,
                pension_from_age: i.age_group.pension_from_age.value,
                kids: group(&i.age_group.kids),
                working: group(&i.age_group.working),
                pension: group(&i.age_group.pension),
            },
            gni: GniParams {
                default: i.gni.default.value.0,
                by_country,
            },
            baseline: BaselineParams {
                step: i.baseline.step.value.0,
                backing_target: i.baseline.backing_target.value.0,
            },
            payout_ceiling: PayoutCeilingParams {
                start: i.payout_ceiling.start.value.0,
                max: i.payout_ceiling.max.value.0,
                hold_days: i.payout_ceiling.hold_days.value,
            },
            welcome: WelcomeParams {
                seed: i.welcome.seed.value.0,
            },
            policy: self.policies()?,
            backing: BackingParams {
                money_target_months: i.backing.money_target_months.value,
            },
            new_member_hold_days: i.new_member_hold_days.value,
            dose: DoseParams {
                start: i.dose.start.value.0,
                rise: i.dose.rise.value.0,
                max: i.dose.max.value.0,
                step_month: i.dose.step_date.value.month,
                step_day: i.dose.step_date.value.day,
                window_days: i.dose.window_days.value,
                min_active_members: i.dose.min_active_members.value,
                unspent_hold_above: i.dose.unspent_hold_above.value.0,
                empty_rise_above: i.dose.empty_rise_above.value.0,
                empty_below: i.dose.empty_below.value.0,
                working_age_lid: i.dose.working_age_lid.value,
                elderly_factor: i.dose.elderly_factor.value.0,
                signals: i.dose.signals.value,
            },
            years: self.years()?,
            unproven_age: UnprovenAge {
                lid: Some(i.unproven_age.lid.value).filter(|lid| *lid > 0),
                proven_from: VerificationLevel(self.verification.document_level.value),
            },
        })
    }

    /// One verification per year of life (`issuance.years.*`).
    fn years(&self) -> Result<YearsParams, Error> {
        let y = &self.issuance.years;
        let kind = |path: &str, name: &str| {
            StepKind::from_name(name).ok_or_else(|| {
                let known: Vec<_> = StepKind::ALL
                    .iter()
                    .map(|k| format!("\"{}\"", k.name()))
                    .collect();
                Error::at(
                    path,
                    format!("unknown name \"{name}\"; known: {}", known.join(", ")),
                )
            })
        };
        Ok(YearsParams {
            on: y.on.value,
            steps: y
                .step
                .iter()
                .map(|s| {
                    Ok(StepRule {
                        kind: kind("issuance.years.step", &s.name)?,
                        years: s.years,
                        open: s.open,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?,
            full_from: kind("issuance.years.full_from", &y.full_from.value)?,
            back_pay_days: y.back_pay_days.value,
            next_year_days: y.next_year_days.value,
        })
    }

    /// Helpers, vouching and cards (`helpers.*`, `vouching.*`, `card.*`).
    fn check_helpers(&self) -> Result<(), Error> {
        let (helpers, vouching, card) = (&self.helpers, &self.vouching, &self.card);
        for (path, span) in [
            ("helpers.term", &helpers.term),
            ("vouching.within", &vouching.within),
        ] {
            if span.value.0.secs() == 0 {
                return Err(Error::at(path, "above zero, not \"off\""));
            }
        }
        if !(1..=10).contains(&vouching.vouchers.value) {
            return Err(Error::at("vouching.vouchers", "between 1 and 10"));
        }
        if !(1..=1_000).contains(&vouching.per_year.value) {
            return Err(Error::at("vouching.per_year", "between 1 and 1000"));
        }
        if vouching.on.value && !self.identity.face_dedup.value {
            return Err(Error::at(
                "vouching.on",
                "needs \"identity.face_dedup\": only the face says whether somebody is there already",
            ));
        }
        if !CARD_KINDS.contains(&card.kind.value.as_str()) {
            return Err(Error::at(
                "card.kind",
                format!("unknown; known: {}", CARD_KINDS.join(", ")),
            ));
        }
        if !(6..=8).contains(&card.pin_digits.value) {
            return Err(Error::at("card.pin_digits", "between 6 and 8"));
        }
        if !(60..=3_600).contains(&card.signed_for.value.0.secs()) {
            return Err(Error::at("card.signed_for", "between 1 minute and 1 hour"));
        }
        Ok(())
    }

    /// Helpers, vouching and cards, for the printed list.
    fn helper_lines(&self, lines: &mut Vec<Line>) {
        let (helpers, vouching, card) = (&self.helpers, &self.vouching, &self.card);
        let (term, day) = (&helpers.term, &helpers.vouched_per_day);
        lines.push(value("helpers.term", term, term.value.to_string()));
        lines.push(value("helpers.vouched_per_day", day, day.value.to_string()));
        let on = &vouching.on;
        lines.push(value("vouching.on", on, on.value.to_string()));
        for (path, count) in [
            ("vouching.vouchers", &vouching.vouchers),
            ("vouching.per_year", &vouching.per_year),
        ] {
            lines.push(value(path, count, count.value.to_string()));
        }
        let within = &vouching.within;
        lines.push(value("vouching.within", within, within.value.to_string()));
        let on = &card.on;
        lines.push(value("card.on", on, on.value.to_string()));
        let carrier = &card.carrier;
        lines.push(value(
            "card.carrier",
            carrier,
            carrier.value.as_str().to_owned(),
        ));
        let limit = &card.daily_limit;
        lines.push(value("card.daily_limit", limit, limit.value.to_string()));
        let kind = &card.kind;
        lines.push(value("card.kind", kind, kind.value.clone()));
        let digits = &card.pin_digits;
        lines.push(value("card.pin_digits", digits, digits.value.to_string()));
        let span = &card.signed_for;
        lines.push(value("card.signed_for", span, span.value.to_string()));
    }

    /// The formulas the file names (`issuance.<formula>.policy`).
    pub fn policies(&self) -> Result<Policies, Error> {
        let i = &self.issuance;
        Ok(Policies {
            payout: pick(
                "issuance.payout.policy",
                &i.payout.policy,
                PayoutPolicy::ALL,
                PayoutPolicy::name,
            )?,
            backing: pick(
                "issuance.backing.policy",
                &i.backing.policy,
                BackingPolicy::ALL,
                BackingPolicy::name,
            )?,
            distribution: pick(
                "issuance.distribution.policy",
                &i.distribution.policy,
                DistributionPolicy::ALL,
                DistributionPolicy::name,
            )?,
            release: pick(
                "issuance.release.policy",
                &i.release.policy,
                ReleasePolicy::ALL,
                ReleasePolicy::name,
            )?,
        })
    }

    /// The monetary rules as the parameters of the core, in force from the
    /// start of time. A host that enacts them later sets the start itself.
    pub fn params(&self) -> Result<Params, Error> {
        let ladder = self
            .issuance
            .ladder
            .iter()
            .map(|s| {
                let rate = Rate::new(s.amount.0, s.per.0).map_err(|_| {
                    Error::at(
                        &format!("issuance.ladder, step {}", s.step),
                        "\"per\" must be a span of time, not \"off\"",
                    )
                })?;
                Ok(LadderStep {
                    id: TierId(s.step),
                    min_level: VerificationLevel(s.min_level),
                    rate,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let by_country = self
            .caps
            .country
            .iter()
            .map(|c| {
                Ok(CountryCap {
                    country: country_code("caps.country", &c.country)?,
                    gni_per_capita: c.gni_per_capita.0,
                    pct: c.share.0,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let params = Params {
            version: ParamsVersion(self.set.params_version),
            valid_from: Timestamp::from_secs(0),
            ladder,
            issuance: self.issuance_params()?,
            claim_window: self.issuance.claim_window.value.0,
            caps: CapParams {
                period: self.caps.period.value.0,
                global_cap: self.caps.global_cap.value.0,
                by_country,
                ramp: self.caps.ramp.value.0,
            },
            loans: LoanParams {
                max_credit_line: self.lending.max_credit_line.value.0,
                max_outstanding: self.lending.max_outstanding.value.0,
                repayment_share: self.lending.repayment_share.value.0,
            },
            demurrage: DemurrageParams {
                rate: self.demurrage.rate.value.0,
                period: self.demurrage.period.value.0,
                free_allowance: self.demurrage.free_allowance.value.0,
            },
            ripening: self.issuance.ripening.value.0,
            sponsor_keys: self
                .sponsoring
                .keys
                .value
                .iter()
                .map(|k| AttrKey(*k))
                .collect(),
            closed_balance: match self.accounts.closed_balance.value {
                ClosedBalanceRule::Keep => ClosedBalance::Keep,
                ClosedBalanceRule::Burn => ClosedBalance::Burn,
            },
        };
        params
            .validate()
            .map_err(|e| Error(format!("the rules do not fit together: {e}")))?;
        Ok(params)
    }

    /// The highest verification level the rules ask for: by a step of the
    /// ladder, or for the payout schedule.
    #[must_use]
    pub fn top_level(&self) -> u8 {
        self.issuance
            .ladder
            .iter()
            .map(|s| s.min_level)
            .chain([
                self.issuance.min_level.value,
                self.verification.document_level.value,
            ])
            .max()
            .unwrap_or(0)
    }

    /// The longest a verification can hold: a birthday just closer than
    /// `identity.claim_min` lets the one a year later count, plus the day
    /// after it; or `identity.membership_period`, if that is longer.
    #[must_use]
    pub fn longest_claim(&self) -> capita_core::types::Duration {
        use capita_core::types::Duration;
        let birthday = self
            .identity
            .claim_min
            .value
            .0
            .secs()
            .saturating_add(Duration::DAY.secs().saturating_mul(368));
        Duration::from_secs(birthday.max(self.identity.membership_period.value.0.secs()))
    }

    /// Checks everything a rules file must obey beyond its form: the
    /// monetary rules pass the validation of the core, a new account can
    /// stand on the first step, a verification holds for some time, and
    /// every entry says where it comes from.
    pub fn check(&self) -> Result<(), Error> {
        let name = &self.set.name;
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if !name.starts_with(|c: char| c.is_ascii_lowercase()) || !name.chars().all(plain) {
            return Err(Error::at(
                "set.name",
                "small letters, digits and \"-\" only, starting with a letter",
            ));
        }
        if self.set.params_version == 0 {
            return Err(Error::at("set.params_version", "starts at 1"));
        }
        self.params()?;
        if self.issuance.ladder.first().map(|s| s.min_level) != Some(0) {
            return Err(Error::at(
                "issuance.ladder",
                "the first step must have min_level 0: a new account stands on it",
            ));
        }
        if self.issuance.min_level.value == 0 {
            return Err(Error::at(
                "issuance.min_level",
                "at least 1: only a verified person has an age",
            ));
        }
        if self.issuance.gni.default.value.0.is_zero() {
            return Err(Error::at(
                "issuance.gni.default",
                "must be above zero: else nobody without a proven residence gets anything",
            ));
        }
        let table = &self.issuance.gni.table.value;
        if !table.ends_with(".csv") || table.contains(['/', '\\']) || table.starts_with('.') {
            return Err(Error::at(
                "issuance.gni.table",
                "the name of a .csv file next to the rules file, like \"gni.csv\"",
            ));
        }
        if self.door.capita_per_euro.value.0.is_zero() {
            return Err(Error::at("door.capita_per_euro", "must be above zero"));
        }
        if self.door.max_payment_eur.value.0.is_zero() {
            return Err(Error::at(
                "door.max_payment_eur",
                "must be above zero; to close the door, run no door service",
            ));
        }
        if !(1..=8).contains(&self.keys.max_keys.value) {
            return Err(Error::at("keys.max_keys", "between 1 and 8"));
        }
        if self.spam.person_per_day.value == 0 {
            return Err(Error::at(
                "spam.person_per_day",
                "must be above zero: a person could never pay",
            ));
        }
        if self.spam.new_key_per_day.value < 2 {
            return Err(Error::at(
                "spam.new_key_per_day",
                "at least 2: open an account, present the claim",
            ));
        }
        if self.spam.new_keys_per_block.value == 0 {
            return Err(Error::at(
                "spam.new_keys_per_block",
                "must be above zero: nobody could join",
            ));
        }
        if self.chat.messages_per_day.value == 0 || self.chat.posts_per_day.value == 0 {
            return Err(Error::at(
                "chat",
                "messages_per_day and posts_per_day must be above zero: nobody could write",
            ));
        }
        if !(1..=400).contains(&self.chat.cert_days.value) {
            return Err(Error::at("chat.cert_days", "between 1 and 400"));
        }
        if !(1..=365).contains(&self.chat.mailbox_keep_days.value) {
            return Err(Error::at("chat.mailbox_keep_days", "between 1 and 365"));
        }
        if !(1..=365).contains(&self.chat.forum_keep_days.value) {
            return Err(Error::at("chat.forum_keep_days", "between 1 and 365"));
        }
        if self.chat.chain_stale_secs.value < self.chat.chain_fresh_secs.value
            || self.chat.chain_stale_secs.value > 86_400
        {
            return Err(Error::at(
                "chat.chain_stale_secs",
                "not below chat.chain_fresh_secs, at most a day",
            ));
        }
        if self.chat.mailbox_item_bytes.value < 4096 {
            return Err(Error::at(
                "chat.mailbox_item_bytes",
                "at least 4096: a chat message of the longest text must fit",
            ));
        }
        if !(1..=self.chat.messages_per_day.value)
            .contains(&self.chat.unverified_messages_per_day.value)
        {
            return Err(Error::at(
                "chat.unverified_messages_per_day",
                "above zero, and not more than chat.messages_per_day",
            ));
        }
        if self.chat.unverified_boxes_per_person.value == 0 {
            return Err(Error::at(
                "chat.unverified_boxes_per_person",
                "must be above zero: unverified people could not be reached",
            ));
        }
        if !(16..=30).contains(&self.chat.adult_age.value) {
            return Err(Error::at("chat.adult_age", "between 16 and 30"));
        }
        if !(2..=100).contains(&self.chat.room_members.value) {
            return Err(Error::at("chat.room_members", "between 2 and 100"));
        }
        if !(10..=300).contains(&self.chat.call_ring_secs.value) {
            return Err(Error::at("chat.call_ring_secs", "between 10 and 300"));
        }
        if self.chat.call_quiet_secs.value > 86_400 {
            return Err(Error::at("chat.call_quiet_secs", "at most a day"));
        }
        if self.chat.mailbox_boxes_per_person.value == 0 {
            return Err(Error::at("chat.mailbox_boxes_per_person", "at least 1"));
        }
        if self.chat.mailbox_box_bytes.value < self.chat.mailbox_item_bytes.value {
            return Err(Error::at(
                "chat.mailbox_box_bytes",
                "at least chat.mailbox_item_bytes: one letter must fit",
            ));
        }
        self.check_voting()?;
        self.check_petition()?;
        self.check_ratings()?;
        self.check_deciders()?;
        self.check_accounts()?;
        self.check_ondevice()?;
        self.check_content()?;
        self.check_funnel()?;
        self.check_kudos()?;
        self.check_holders()?;
        self.check_market()?;
        self.goods.params()?;
        if self.identity.membership_period.value.0.is_zero() {
            return Err(Error::at(
                "identity.membership_period",
                "a verification must hold for some time, not \"off\"",
            ));
        }
        if self.identity.claim_min.value.0.secs() > capita_core::types::Duration::YEAR.secs() {
            return Err(Error::at("identity.claim_min", "at most a year"));
        }
        let children = &self.children;
        if children.level.value == 0
            || children.level.value >= self.verification.document_level.value
        {
            return Err(Error::at(
                "children.level",
                "above zero and below \"verification.document_level\"",
            ));
        }
        if children.own_check_from_age.value == 0
            || children.parent_check_until_age.value < children.own_check_from_age.value
        {
            return Err(Error::at(
                "children.parent_check_until_age",
                "not before \"children.own_check_from_age\"",
            ));
        }
        self.check_helpers()?;
        if self.verification.document_level.value == 0 {
            return Err(Error::at(
                "verification.document_level",
                "a document check states a level above zero",
            ));
        }
        for (path, zero) in [
            (
                "verification.queue_wait",
                self.verification.queue_wait.value.0.secs() == 0,
            ),
            (
                "verification.queue_answer_kept",
                self.verification.queue_answer_kept.value.0.secs() == 0,
            ),
            (
                "verification.queue_most",
                self.verification.queue_most.value == 0,
            ),
        ] {
            if zero {
                return Err(Error::at(path, "above zero"));
            }
        }
        for line in self.lines() {
            if line.source.trim().is_empty() {
                return Err(Error::at(&line.path, "\"source\" is empty"));
            }
        }
        for (i, entry) in self.register.iter().enumerate() {
            let place = format!("register \"{}\"", entry.id);
            if entry.id.is_empty() || entry.rule.trim().is_empty() {
                return Err(Error::at(&place, "\"id\" and \"rule\" must not be empty"));
            }
            if self
                .register
                .iter()
                .skip(i.saturating_add(1))
                .any(|e| e.id == entry.id)
            {
                return Err(Error::at(&place, "this id is used twice"));
            }
            if entry.code.is_empty() == entry.planned.is_none() {
                return Err(Error::at(
                    &place,
                    "name either \"code\" (files that hold the rule) or \"planned\" (not built yet)",
                ));
            }
        }
        Ok(())
    }

    fn check_voting(&self) -> Result<(), Error> {
        let v = &self.voting;
        if !PROOF_SYSTEMS.contains(&v.proof_system.value.as_str()) {
            return Err(Error::at(
                "voting.proof_system",
                format!("one of {PROOF_SYSTEMS:?}"),
            ));
        }
        if !COUNT_METHODS.contains(&v.count_method.value.as_str()) {
            return Err(Error::at(
                "voting.count_method",
                format!("one of {COUNT_METHODS:?}"),
            ));
        }
        if !(1..=32).contains(&v.census_depth.value) {
            return Err(Error::at("voting.census_depth", "between 1 and 32"));
        }
        if v.threshold.value < 2 || v.threshold.value > v.trustees.value || v.trustees.value > 32 {
            return Err(Error::at(
                "voting.threshold",
                "at least 2 (nobody counts alone) and at most voting.trustees (at most 32)",
            ));
        }
        if !(2..=16).contains(&v.max_options.value) {
            return Err(Error::at("voting.max_options", "between 2 and 16"));
        }
        if v.min_duration.value.0.is_zero() || v.max_duration.value.0 < v.min_duration.value.0 {
            return Err(Error::at(
                "voting.max_duration",
                "voting.min_duration above zero, voting.max_duration not below it",
            ));
        }
        if v.count_window.value.0.is_zero() {
            return Err(Error::at(
                "voting.count_window",
                "must be above zero: the trustees need time",
            ));
        }
        if v.council_step.value.0.is_zero() {
            return Err(Error::at(
                "voting.council_step",
                "must be above zero: the trustees need time",
            ));
        }
        if v.ballots_per_block.value == 0 {
            return Err(Error::at(
                "voting.ballots_per_block",
                "must be above zero: nobody could vote",
            ));
        }
        if !(1..=4000).contains(&v.max_text.value) {
            return Err(Error::at("voting.max_text", "between 1 and 4000"));
        }
        Ok(())
    }

    /// What a petition may be about, and whether it is a core rule: every
    /// rule of the register, and something new.
    pub fn topics(&self) -> impl Iterator<Item = (&str, bool)> {
        self.register
            .iter()
            .map(|e| {
                let id = e.id.as_str();
                (id, !self.petition.ordinary.value.iter().any(|o| o == id))
            })
            .chain(core::iter::once((TOPIC_NEW, true)))
    }

    fn check_petition(&self) -> Result<(), Error> {
        let p = &self.petition;
        for (path, span) in [
            ("petition.topic_pause", &p.topic_pause),
            ("petition.roll_every", &p.roll_every),
            ("petition.collect", &p.collect),
            ("petition.companions", &p.companions),
            ("petition.discussion", &p.discussion),
            ("petition.report", &p.report),
            ("petition.report_ordinary", &p.report_ordinary),
            ("petition.proposal", &p.proposal),
            ("petition.answer_max", &p.answer_max),
        ] {
            if !(10..=10 * 365 * 86_400).contains(&span.value.0.secs()) {
                return Err(Error::at(path, "between 10 seconds and ten years"));
            }
        }
        for (path, share) in [
            ("petition.signatures", &p.signatures),
            ("petition.quorum", &p.quorum),
        ] {
            if !(1..=500_000).contains(&share.value.0.ppm()) {
                return Err(Error::at(path, "above 0 % and at most 50 %"));
            }
        }
        if !(500_001..=1_000_000).contains(&p.core_majority.value.0.ppm()) {
            return Err(Error::at(
                "petition.core_majority",
                "more than 50 % and at most 100 %",
            ));
        }
        if p.fewest_signatures.value == 0 || p.fewest_votes.value == 0 || p.per_block.value == 0 {
            return Err(Error::at(
                "petition.fewest_signatures",
                "fewest_signatures, fewest_votes and per_block must be above zero",
            ));
        }
        if p.companions.value.0 > p.collect.value.0 {
            return Err(Error::at(
                "petition.companions",
                "not longer than petition.collect",
            ));
        }
        // A roll is kept for its petitions: the ballot has room for 64
        // versions of the census in use, and the polls need most of it.
        let kept = p
            .collect
            .value
            .0
            .secs()
            .div_ceil(p.roll_every.value.0.secs());
        if kept > 8 {
            return Err(Error::at(
                "petition.roll_every",
                "at least one eighth of petition.collect",
            ));
        }
        let vote = p.vote.value.0;
        if vote < self.voting.min_duration.value.0 || vote > self.voting.max_duration.value.0 {
            return Err(Error::at(
                "petition.vote",
                "between voting.min_duration and voting.max_duration",
            ));
        }
        if !(1..=self.voting.max_text.value / 2).contains(&p.max_title.value) {
            return Err(Error::at(
                "petition.max_title",
                "between 1 and half of voting.max_text",
            ));
        }
        if let Some(unknown) = p
            .ordinary
            .value
            .iter()
            .find(|id| !self.register.iter().any(|e| &e.id == *id))
        {
            return Err(Error::at(
                "petition.ordinary",
                format!("\"{unknown}\" is no rule of the register"),
            ));
        }
        if self
            .register
            .iter()
            .any(|e| e.id.len() > 63 || e.id == TOPIC_NEW)
        {
            return Err(Error::at(
                "register",
                "an id has at most 63 letters and is not \"new\": it is a topic of petitions",
            ));
        }
        Ok(())
    }

    fn check_funnel(&self) -> Result<(), Error> {
        let f = &self.funnel;
        if !(500_001..=1_000_000).contains(&f.pass_share.value.0.ppm()) {
            return Err(Error::at(
                "funnel.pass_share",
                "more than 50 % and at most 100 %: one receiver must get most of the payout",
            ));
        }
        let within = f.pass_within.value.0.secs();
        if !(60..=365 * 86_400).contains(&within) {
            return Err(Error::at(
                "funnel.pass_within",
                "between 1 minute and 365 days",
            ));
        }
        if !(2..=1_000_000).contains(&f.notice_from.value) {
            return Err(Error::at(
                "funnel.notice_from",
                "between 2 and 1 000 000: one sender alone is no funnel",
            ));
        }
        if !(2..=1_000_000).contains(&self.statistics.smallest_group.value) {
            return Err(Error::at(
                "statistics.smallest_group",
                "between 2 and 1 000 000: a group of one is a person",
            ));
        }
        Ok(())
    }

    fn check_kudos(&self) -> Result<(), Error> {
        let k = &self.kudos;
        let days = k.reserve_for.value.0.secs();
        if !(60..=365 * 86_400).contains(&days) {
            return Err(Error::at(
                "kudos.reserve_for",
                "between 1 minute and 365 days",
            ));
        }
        if !(1..=100).contains(&k.max_open.value) {
            return Err(Error::at(
                "kudos.max_open",
                "between 1 and 100: the list of a giver is read with every payment",
            ));
        }
        Ok(())
    }

    fn check_ratings(&self) -> Result<(), Error> {
        let r = &self.ratings;
        let kinds = &r.kinds.value;
        let named = |k: &String| {
            !k.is_empty() && k.len() <= 24 && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        };
        let mut once = kinds.clone();
        once.sort();
        once.dedup();
        if !(1..=MOST_KINDS).contains(&kinds.len())
            || once.len() != kinds.len()
            || !kinds.iter().all(named)
        {
            return Err(Error::at(
                "ratings.kinds",
                format!("1 to {MOST_KINDS} different names of small letters and hyphens"),
            ));
        }
        if !RATERS.contains(&r.raters.value.as_str()) {
            return Err(Error::at("ratings.raters", format!("one of {RATERS:?}")));
        }
        let (period, open) = (r.period.value.0.secs(), r.open_for.value.0.secs());
        if !(60..=366 * 86_400).contains(&period) {
            return Err(Error::at("ratings.period", "between a minute and a year"));
        }
        if open == 0 || open > period {
            return Err(Error::at(
                "ratings.open_for",
                "above zero, and not longer than ratings.period",
            ));
        }
        // So a row rests on three different writers at least, and those who
        // are compared with themselves fill it without a rest.
        let (row, one) = (r.per_row.value, r.per_writer.value);
        if row.checked_rem(one) != Some(0) || row.checked_div(one).unwrap_or(0) < 3 {
            return Err(Error::at(
                "ratings.per_row",
                "a multiple of ratings.per_writer, three times as much at least",
            ));
        }
        if r.per_day.value == 0 || r.per_block.value == 0 || r.fewest_people.value == 0 {
            return Err(Error::at(
                "ratings.per_day",
                "per_day, per_block and fewest_people must be above zero",
            ));
        }
        Ok(())
    }

    fn check_deciders(&self) -> Result<(), Error> {
        let d = &self.deciders;
        let seats = d.jury_seats.value;
        if seats.checked_rem(2) != Some(1) || !(3..=MOST_SEATS).contains(&seats) {
            return Err(Error::at(
                "deciders.jury_seats",
                format!("an odd number from 3 to {MOST_SEATS}: never half against half"),
            ));
        }
        // Parties and members who sit on other cases are passed over.
        if d.jury_from.value < u32::from(seats).saturating_mul(4) {
            return Err(Error::at(
                "deciders.jury_from",
                "four times deciders.jury_seats at least",
            ));
        }
        let times = [
            ("deciders.answer_within", d.answer_within.value.0.secs()),
            ("deciders.wait_for_lot", d.wait_for_lot.value.0.secs()),
            ("deciders.count_within", d.count_within.value.0.secs()),
        ];
        for (key, secs) in times {
            if !(6 * 3600..=60 * 86_400).contains(&secs) {
                return Err(Error::at(key, "between six hours and 60 days"));
            }
        }
        // A complaint nobody decided goes back to the buyer: the last round
        // must end before, and leave the board a week.
        // The trustees count once, after the last round.
        let [answer, lot, count] = times.map(|(_, secs)| secs);
        let all = answer
            .saturating_add(lot)
            .saturating_mul(u64::from(d.redraws.value).saturating_add(1))
            .saturating_add(count)
            .saturating_add(7 * 86_400);
        // Also while it is off: a chain looks as far back at every shift.
        if all > 90 * 86_400 {
            return Err(Error::at("deciders.redraws", "all rounds within 90 days"));
        }
        if d.on.value && all > self.market.escrow.max_hold.value.0.secs() {
            return Err(Error::at(
                "deciders.redraws",
                "all rounds and a week for the board must fit into market.escrow.max_hold",
            ));
        }
        if d.fewest_secrets.value < 3 {
            return Err(Error::at(
                "deciders.fewest_secrets",
                "three at least: one node alone is no chance",
            ));
        }
        if !(1..=50).contains(&d.draws_per_shift.value) {
            return Err(Error::at("deciders.draws_per_shift", "from 1 to 50"));
        }
        if d.open_per_person.value == 0 {
            return Err(Error::at("deciders.open_per_person", "above zero"));
        }
        if !SECOND_SERVICES.contains(&d.second_service.value.as_str()) {
            return Err(Error::at(
                "deciders.second_service",
                format!("one of {SECOND_SERVICES:?}: no other is connected"),
            ));
        }
        Ok(())
    }

    /// When an account closes by itself (ADR 0193).
    fn check_accounts(&self) -> Result<(), Error> {
        let a = &self.accounts;
        for (path, years) in [
            ("accounts.closes_after_years", a.closes_after_years.value),
            ("accounts.after_death_years", a.after_death_years.value),
        ] {
            // Shorter than an expired passport may take, it would hit the ill,
            // the imprisoned and refugees (rule 20).
            if !(3..=100).contains(&years) {
                return Err(Error::at(path, "from 3 to 100 years"));
            }
        }
        if !(30..=1_000).contains(&a.notice_days.value) {
            return Err(Error::at("accounts.notice_days", "from 30 to 1000"));
        }
        Ok(())
    }

    /// The circle that decides together, and who signs new versions.
    fn check_holders(&self) -> Result<(), Error> {
        let h = &self.holders;
        if !(3..=MOST_HOLDERS).contains(&h.fewest.value) {
            return Err(Error::at(
                "holders.fewest",
                format!("between 3 and {MOST_HOLDERS}"),
            ));
        }
        let (notice, open) = (h.notice.value.0.secs(), h.plan_open.value.0.secs());
        if !(60..=90 * 86_400).contains(&notice) {
            return Err(Error::at("holders.notice", "between 1 minute and 90 days"));
        }
        if open < notice.saturating_mul(2) || open > 365 * 86_400 {
            return Err(Error::at(
                "holders.plan_open",
                "at least twice holders.notice, at most 365 days",
            ));
        }
        let r = &self.release;
        let mut once = r.signers.value.clone();
        once.sort();
        once.dedup();
        if once.len() != r.signers.value.len() || !once.iter().all(|k| is_hex32(k)) {
            return Err(Error::at(
                "release.signers",
                "each once, 64 lower-case hex digits (an Ed25519 key)",
            ));
        }
        let named = u32::try_from(once.len()).unwrap_or(u32::MAX);
        if named > MOST_HOLDERS {
            return Err(Error::at(
                "release.signers",
                format!("at most {MOST_HOLDERS}"),
            ));
        }
        if r.needed.value == 0 || (named > 0 && r.needed.value > named) {
            return Err(Error::at(
                "release.needed",
                "at least 1, and not more than there are release.signers",
            ));
        }
        for place in &r.places.value {
            if !place.starts_with("https://") || !place.ends_with('/') || place.contains("..") {
                return Err(Error::at(
                    "release.places",
                    format!("\"{place}\": an https:// address ending in /"),
                ));
            }
        }
        Ok(())
    }

    fn check_market(&self) -> Result<(), Error> {
        let e = &self.market.escrow;
        for (path, time) in [
            ("market.escrow.send_within", &e.send_within),
            ("market.escrow.release_digital", &e.release_digital),
            ("market.escrow.release_shipping", &e.release_shipping),
            ("market.escrow.max_hold", &e.max_hold),
            ("market.escrow.keep_ended", &e.keep_ended),
        ] {
            if !(60..=365 * 86_400).contains(&time.value.0.secs()) {
                return Err(Error::at(path, "between 1 minute and 365 days"));
            }
        }
        if e.max_hold.value.0.secs() <= e.send_within.value.0.secs() {
            return Err(Error::at(
                "market.escrow.max_hold",
                "longer than market.escrow.send_within: first the buyer may cancel, then it ends by itself",
            ));
        }
        let s = &self.market.seller;
        if !(1..=12).contains(&s.ban_months.value) {
            return Err(Error::at("market.seller.ban_months", "between 1 and 12"));
        }
        if s.reset_after.value.0.is_zero() {
            return Err(Error::at("market.seller.reset_after", "more than nothing"));
        }
        self.check_offers()?;
        self.check_formats()?;
        self.check_safety()?;
        self.check_corner()?;
        self.check_tickets()
    }

    fn check_tickets(&self) -> Result<(), Error> {
        const MOST: u64 = 31 * 86_400;
        let (t, minute) = (&self.market.tickets, 60);
        let (length, longest) = (t.length.value.0.secs(), t.longest.value.0.secs());
        let whole = |secs: u64| secs.is_multiple_of(minute);
        if !(minute..=MOST).contains(&longest) || !whole(longest) {
            return Err(Error::at(
                "market.tickets.longest",
                "whole minutes, at most 31 days",
            ));
        }
        if !(minute..=longest).contains(&length) || !whole(length) {
            return Err(Error::at(
                "market.tickets.length",
                "whole minutes, at most market.tickets.longest",
            ));
        }
        if t.price.value.0.cents() == 0 {
            return Err(Error::at("market.tickets.price", "above zero"));
        }
        // The ledger knows an order number only until it forgets the sale;
        // after that the same ticket could be taken off once more.
        let off = t.off_within.value.0.secs();
        if off == 0 || off >= self.market.escrow.keep_ended.value.0.secs() {
            return Err(Error::at(
                "market.tickets.off_within",
                "above zero, shorter than market.escrow.keep_ended",
            ));
        }
        Ok(())
    }

    fn check_corner(&self) -> Result<(), Error> {
        let c = &self.market.corner;
        c.params()?;
        // Rule 36 (owner O150): first the comparison with music known
        // elsewhere, then selling without an ID.
        if c.without_id.value && self.safety.outside_sound.value == "none" {
            return Err(Error::at(
                "market.corner.without_id",
                "needs safety.outside_sound: else whoever uploads a known song first counts as its owner",
            ));
        }
        Ok(())
    }

    fn check_safety(&self) -> Result<(), Error> {
        let ways = ["none", "whole-copy", "small-part"];
        if !ways.contains(&self.marks.handover.value.as_str()) {
            return Err(Error::at("marks.handover", ways.join(" or ")));
        }
        let s = &self.safety;
        let names: [(_, _, &[&str]); 4] = [
            (
                "safety.forbidden_list",
                &s.forbidden_list,
                &["none", "sha256"],
            ),
            (
                "safety.outside_sound",
                &s.outside_sound,
                &["none", "acoustid"],
            ),
            ("safety.outside_pictures", &s.outside_pictures, &["none"]),
            ("safety.outside_texts", &s.outside_texts, &["none"]),
        ];
        for (path, name, known) in names {
            if !known.contains(&name.value.as_str()) {
                return Err(Error::at(path, known.join(" or ")));
            }
        }
        // half alike is a chord, not a recording
        if s.outside_alike.value.0.ppm() < 500_000 {
            return Err(Error::at("safety.outside_alike", "at least 50 %"));
        }
        for (path, number, least, most) in [
            ("safety.outside_per_second", &s.outside_per_second, 1, 100),
            ("safety.report_chars", &s.report_chars, 0, 2_000),
            ("safety.reports_per_day", &s.reports_per_day, 1, 1_000),
            ("safety.reports_waiting", &s.reports_waiting, 1, 1_000_000),
            ("safety.report_days", &s.report_days, 7, 365),
        ] {
            if !(least..=most).contains(&number.value) {
                return Err(Error::at(path, format!("between {least} and {most}")));
            }
        }
        let ages = &s.ages.value;
        let grows = ages.windows(2).all(|w| matches!(w, [a, b] if a < b));
        let adult = self.chat.adult_age.value;
        if !grows || ages.first() != Some(&0) || ages.last() != Some(&adult) {
            return Err(Error::at(
                "safety.ages",
                "from 0 upwards to chat.adult_age, each once",
            ));
        }
        if s.forbidden_list.value != "none" && !s.check_works.value {
            return Err(Error::at(
                "safety.check_works",
                "true with a list: else what is packed in a file is not compared with it",
            ));
        }
        Ok(())
    }

    fn check_formats(&self) -> Result<(), Error> {
        let f = &self.formats;
        for kind in &f.kinds.value {
            if !["sound", "pictures", "things", "practical", "video"].contains(&kind.as_str()) {
                return Err(Error::at("formats.kinds", format!("unknown: {kind}")));
            }
        }
        for (path, number, least, most) in [
            // the rates an MP3 has
            ("formats.sound.kbps", f.sound.kbps.value, 96, 320),
            (
                "formats.sound.speech_kbps",
                f.sound.speech_kbps.value,
                32,
                160,
            ),
            (
                "formats.sound.listen_kbps",
                f.sound.listen_kbps.value,
                32,
                160,
            ),
            (
                "formats.pictures.preview",
                f.pictures.preview.value,
                100,
                2_000,
            ),
            ("formats.things.overlap", f.things.overlap.value, 0, 50),
        ] {
            if !(least..=most).contains(&number) {
                return Err(Error::at(path, format!("between {least} and {most}")));
            }
        }
        if !(5..=600).contains(&f.sound.taste.value.0.secs()) {
            return Err(Error::at(
                "formats.sound.taste",
                "between 5 seconds and 10 minutes",
            ));
        }
        let sizes = &f.pictures.sizes.value;
        if sizes.len() > 5 || !sizes.iter().all(|s| (200..=10_000).contains(s)) {
            return Err(Error::at(
                "formats.pictures.sizes",
                "up to five numbers between 200 and 10000",
            ));
        }
        Ok(())
    }

    fn check_offers(&self) -> Result<(), Error> {
        let o = &self.market.offers;
        for (path, number, least, most) in [
            ("market.offers.days", &o.days, 1, 365),
            ("market.offers.most", &o.most, 1, 10_000),
            ("market.offers.title_chars", &o.title_chars, 10, 200),
            ("market.offers.text_chars", &o.text_chars, 100, 10_000),
            ("market.offers.photos", &o.photos, 0, 50),
            (
                "market.offers.photo_bytes",
                &o.photo_bytes,
                10_000,
                5_000_000,
            ),
            (
                "market.offers.seller_bytes",
                &o.seller_bytes,
                10_000,
                1_000_000_000,
            ),
            (
                "market.offers.file_bytes",
                &o.file_bytes,
                1_000_000,
                4_000_000_000,
            ),
            (
                "market.offers.sample_bytes",
                &o.sample_bytes,
                100_000,
                100_000_000,
            ),
            (
                "market.offers.seller_file_bytes",
                &o.seller_file_bytes,
                1_000_000,
                4_000_000_000,
            ),
            (
                "market.offers.changes_per_day",
                &o.changes_per_day,
                1,
                10_000,
            ),
        ] {
            if !(least..=most).contains(&number.value) {
                return Err(Error::at(path, format!("between {least} and {most}")));
            }
        }
        let (file, seller) = (o.file_bytes.value, o.seller_file_bytes.value);
        if o.sample_bytes.value > file || file > seller {
            return Err(Error::at(
                "market.offers.file_bytes",
                "at least sample_bytes, at most seller_file_bytes",
            ));
        }
        if !o.guards.value.iter().all(|k| is_hex32(k)) {
            return Err(Error::at(
                "market.offers.guards",
                "Ed25519 keys as 64 lower-case hex digits",
            ));
        }
        // The names of the categories are known to the market alone.
        let is_line = |l: &String| {
            let parts: Vec<&str> = l.split('/').collect();
            let (country, act) = match parts[..] {
                [country, what] if !what.is_empty() => (country, None),
                [country, what, act] if !what.is_empty() => (country, Some(act)),
                _ => return false,
            };
            country.len() == 2
                && country.bytes().all(|b| b.is_ascii_uppercase())
                && act.is_none_or(|a| a == "sell" || a == "buy")
        };
        if let Some(line) = o.countries.value.iter().find(|l| !is_line(l)) {
            return Err(Error::at(
                "market.offers.countries",
                format!("\"{line}\": country/what, country/what/sell or country/what/buy, the country by its two capital letters"),
            ));
        }
        Ok(())
    }

    fn check_content(&self) -> Result<(), Error> {
        let c = &self.content;
        if c.publishers.value.is_empty() || !c.publishers.value.iter().all(|k| is_hex32(k)) {
            return Err(Error::at(
                "content.publishers",
                "at least one key, each 64 lower-case hex digits (an Ed25519 key)",
            ));
        }
        let mut once = c.publishers.value.clone();
        once.sort();
        once.dedup();
        let named = u32::try_from(once.len()).unwrap_or(u32::MAX);
        if c.needed.value == 0 || c.needed.value > named {
            return Err(Error::at(
                "content.needed",
                "at least 1, and not more than there are different content.publishers",
            ));
        }
        if c.mirrors.value.is_empty() {
            return Err(Error::at(
                "content.mirrors",
                "at least one place: no page could be fetched",
            ));
        }
        for m in &c.mirrors.value {
            let place = m.strip_prefix("https://").unwrap_or(m);
            if !m.ends_with('/')
                || place.len() < 2
                || place.starts_with('/')
                || m.contains("..")
                || (!m.starts_with("https://") && m.contains(':'))
            {
                return Err(Error::at(
                    "content.mirrors",
                    format!("\"{m}\": a path of the app's own origin or an https:// address, ending in /"),
                ));
            }
        }
        if !c.blocked.value.iter().all(|h| is_hex32(h)) {
            return Err(Error::at(
                "content.blocked",
                "each 64 lower-case hex digits (a SHA-256)",
            ));
        }
        if !(1024..=16 * 1024 * 1024).contains(&c.page_bytes.value) {
            return Err(Error::at("content.page_bytes", "between 1 KiB and 16 MiB"));
        }
        Ok(())
    }

    fn check_ondevice(&self) -> Result<(), Error> {
        let o = &self.ondevice;
        let same = o.same_person.value.0.ppm();
        if !(100_000..=900_000).contains(&same) {
            return Err(Error::at(
                "ondevice.same_person",
                "between 10 % and 90 %: below, strangers pass; above, nobody does",
            ));
        }
        if !(1..=4).contains(&o.moves.value) {
            return Err(Error::at(
                "ondevice.moves",
                "between 1 and 4: there are four head movements",
            ));
        }
        if !(100_000..=900_000).contains(&o.blink_share.value.0.ppm()) {
            return Err(Error::at("ondevice.blink_share", "between 10 % and 90 %"));
        }
        if o.depth_min.value.0.ppm() > 500_000 {
            return Err(Error::at(
                "ondevice.depth_min",
                "at most 50 %: a real nose moves less",
            ));
        }
        if !(1..=10).contains(&o.tries.value) {
            return Err(Error::at("ondevice.tries", "between 1 and 10"));
        }
        // Face dedup works on both paths: on the phone path the phone sends
        // the face print of the chip photo, signed with its result.
        if !(100_000..=990_000).contains(&self.identity.face_dedup_same_person.value.0.ppm()) {
            return Err(Error::at(
                "identity.face_dedup_same_person",
                "between 10 % and 99 %: below, everybody is held; above, no double is found",
            ));
        }
        let k = &self.keyshare;
        if k.threshold.value < 2
            || k.threshold.value > k.holders.value
            || k.holders.value > MAX_KEY_HOLDERS
        {
            return Err(Error::at(
                "keyshare.threshold",
                "at least 2 (no holder alone) and at most keyshare.holders (at most 64)",
            ));
        }
        if k.per_client_per_day.value == 0 {
            return Err(Error::at(
                "keyshare.per_client_per_day",
                "must be above zero: nobody could be verified",
            ));
        }
        Ok(())
    }

    /// Every rule of the set as one line, in the order of the file.
    #[must_use]
    pub fn lines(&self) -> Vec<Line> {
        let i = &self.issuance;
        let g = &i.age_group;
        let mut lines = vec![
            value(
                "issuance.min_level",
                &i.min_level,
                i.min_level.value.to_string(),
            ),
            value(
                "issuance.age_group.working_from_age",
                &g.working_from_age,
                g.working_from_age.value.to_string(),
            ),
            value(
                "issuance.age_group.pension_from_age",
                &g.pension_from_age,
                g.pension_from_age.value.to_string(),
            ),
        ];
        for (name, group) in [
            ("kids", &g.kids),
            ("working", &g.working),
            ("pension", &g.pension),
        ] {
            if let Some(lid) = &group.age_lid {
                lines.push(value(
                    &format!("issuance.age_group.{name}.age_lid"),
                    lid,
                    lid.value.to_string(),
                ));
            }
            lines.push(value(
                &format!("issuance.age_group.{name}.group_weight"),
                &group.group_weight,
                group.group_weight.value.to_string(),
            ));
            lines.push(value(
                &format!("issuance.age_group.{name}.yearly_cap"),
                &group.yearly_cap,
                group.yearly_cap.value.to_string(),
            ));
        }
        let years = self.gni_table.iter().map(|row| row.year);
        let table = match (years.clone().min(), years.max()) {
            (Some(first), Some(last)) => format!(
                "{} ({} countries, {first}–{last})",
                i.gni.table.value,
                self.gni_table.len()
            ),
            _ => format!("{} (not read)", i.gni.table.value),
        };
        lines.extend([
            value(
                "issuance.gni.default",
                &i.gni.default,
                i.gni.default.value.to_string(),
            ),
            value("issuance.gni.table", &i.gni.table, table),
            value(
                "issuance.baseline.step",
                &i.baseline.step,
                i.baseline.step.value.to_string(),
            ),
            value(
                "issuance.baseline.backing_target",
                &i.baseline.backing_target,
                i.baseline.backing_target.value.to_string(),
            ),
            value(
                "issuance.payout_ceiling.start",
                &i.payout_ceiling.start,
                i.payout_ceiling.start.value.to_string(),
            ),
            value(
                "issuance.payout_ceiling.max",
                &i.payout_ceiling.max,
                i.payout_ceiling.max.value.to_string(),
            ),
            value(
                "issuance.payout_ceiling.hold_days",
                &i.payout_ceiling.hold_days,
                i.payout_ceiling.hold_days.value.to_string(),
            ),
            value(
                "issuance.welcome.seed",
                &i.welcome.seed,
                i.welcome.seed.value.to_string(),
            ),
            value(
                "issuance.payout.policy",
                &i.payout.policy,
                i.payout.policy.value.clone(),
            ),
            value(
                "issuance.backing.policy",
                &i.backing.policy,
                i.backing.policy.value.clone(),
            ),
            value(
                "issuance.backing.money_target_months",
                &i.backing.money_target_months,
                i.backing.money_target_months.value.to_string(),
            ),
            value(
                "issuance.distribution.policy",
                &i.distribution.policy,
                i.distribution.policy.value.clone(),
            ),
            value(
                "issuance.release.policy",
                &i.release.policy,
                i.release.policy.value.clone(),
            ),
            value(
                "issuance.new_member_hold_days",
                &i.new_member_hold_days,
                i.new_member_hold_days.value.to_string(),
            ),
            value(
                "issuance.dose.start",
                &i.dose.start,
                i.dose.start.value.to_string(),
            ),
            value(
                "issuance.dose.rise",
                &i.dose.rise,
                i.dose.rise.value.to_string(),
            ),
            value(
                "issuance.dose.max",
                &i.dose.max,
                i.dose.max.value.to_string(),
            ),
            value(
                "issuance.dose.step_date",
                &i.dose.step_date,
                i.dose.step_date.value.to_string(),
            ),
            value(
                "issuance.dose.window_days",
                &i.dose.window_days,
                i.dose.window_days.value.to_string(),
            ),
            value(
                "issuance.dose.min_active_members",
                &i.dose.min_active_members,
                i.dose.min_active_members.value.to_string(),
            ),
            value(
                "issuance.dose.unspent_hold_above",
                &i.dose.unspent_hold_above,
                i.dose.unspent_hold_above.value.to_string(),
            ),
            value(
                "issuance.dose.empty_rise_above",
                &i.dose.empty_rise_above,
                i.dose.empty_rise_above.value.to_string(),
            ),
            value(
                "issuance.dose.empty_below",
                &i.dose.empty_below,
                i.dose.empty_below.value.to_string(),
            ),
            value(
                "issuance.dose.working_age_lid",
                &i.dose.working_age_lid,
                i.dose.working_age_lid.value.to_string(),
            ),
            value(
                "issuance.dose.elderly_factor",
                &i.dose.elderly_factor,
                i.dose.elderly_factor.value.to_string(),
            ),
            value(
                "issuance.dose.signals",
                &i.dose.signals,
                i.dose.signals.value.to_string(),
            ),
            value(
                "issuance.years.on",
                &i.years.on,
                i.years.on.value.to_string(),
            ),
            value(
                "issuance.years.full_from",
                &i.years.full_from,
                i.years.full_from.value.clone(),
            ),
            value(
                "issuance.years.back_pay_days",
                &i.years.back_pay_days,
                i.years.back_pay_days.value.to_string(),
            ),
            value(
                "issuance.years.next_year_days",
                &i.years.next_year_days,
                i.years.next_year_days.value.to_string(),
            ),
        ]);
        lines.extend(i.years.step.iter().map(|s| Line {
            path: format!("issuance.years.step, {}", s.name),
            value: format!(
                "claims {} year(s), {}",
                s.years,
                if s.open { "open" } else { "closed" }
            ),
            status: s.status,
            source: s.source.clone(),
        }));
        lines.extend([
            value(
                "issuance.claim_window",
                &i.claim_window,
                i.claim_window.value.to_string(),
            ),
            value(
                "issuance.ripening",
                &i.ripening,
                i.ripening.value.to_string(),
            ),
        ]);
        lines.extend(i.ladder.iter().map(|s| Line {
            path: format!("issuance.ladder, step {} ({})", s.step, s.name),
            value: format!("{} per {}, from level {}", s.amount, s.per, s.min_level),
            status: s.status,
            source: s.source.clone(),
        }));
        let c = &self.caps;
        lines.push(value("caps.period", &c.period, c.period.value.to_string()));
        lines.push(value(
            "caps.global_cap",
            &c.global_cap,
            c.global_cap.value.to_string(),
        ));
        lines.push(value("caps.ramp", &c.ramp, c.ramp.value.to_string()));
        lines.extend(c.country.iter().map(|k| Line {
            path: format!("caps.country {}", k.country),
            value: format!("{} of {} per year", k.share, k.gni_per_capita),
            status: k.status,
            source: k.source.clone(),
        }));
        let l = &self.lending;
        lines.push(value(
            "lending.max_credit_line",
            &l.max_credit_line,
            l.max_credit_line.value.to_string(),
        ));
        lines.push(value(
            "lending.max_outstanding",
            &l.max_outstanding,
            l.max_outstanding.value.to_string(),
        ));
        lines.push(value(
            "lending.repayment_share",
            &l.repayment_share,
            l.repayment_share.value.to_string(),
        ));
        let d = &self.demurrage;
        lines.push(value("demurrage.rate", &d.rate, d.rate.value.to_string()));
        lines.push(value(
            "demurrage.period",
            &d.period,
            d.period.value.to_string(),
        ));
        lines.push(value(
            "demurrage.free_allowance",
            &d.free_allowance,
            d.free_allowance.value.to_string(),
        ));
        let closed = &self.accounts.closed_balance;
        let written = match closed.value {
            ClosedBalanceRule::Keep => "keep",
            ClosedBalanceRule::Burn => "burn",
        };
        lines.push(value("accounts.closed_balance", closed, written.to_owned()));
        let a = &self.accounts;
        lines.push(value(
            "accounts.closes",
            &a.closes,
            a.closes.value.to_string(),
        ));
        for (path, rule) in [
            ("accounts.closes_after_years", &a.closes_after_years),
            ("accounts.notice_days", &a.notice_days),
            ("accounts.after_death_years", &a.after_death_years),
        ] {
            lines.push(value(path, rule, rule.value.to_string()));
        }
        let keys = &self.sponsoring.keys;
        lines.push(value("sponsoring.keys", keys, format!("{:?}", keys.value)));
        let period = &self.identity.membership_period;
        lines.push(value(
            "identity.membership_period",
            period,
            period.value.to_string(),
        ));
        let least = &self.identity.claim_min;
        lines.push(value("identity.claim_min", least, least.value.to_string()));
        let window = &self.identity.renew_window;
        lines.push(value(
            "identity.renew_window",
            window,
            window.value.to_string(),
        ));
        let basis = &self.identity.person_key_basis;
        lines.push(value(
            "identity.person_key_basis",
            basis,
            basis.value.as_str().to_owned(),
        ));
        let age = &self.identity.minimum_age;
        lines.push(value("identity.minimum_age", age, age.value.to_string()));
        let delay = &self.identity.key_move_delay;
        lines.push(value(
            "identity.key_move_delay",
            delay,
            delay.value.to_string(),
        ));
        let dedup = &self.identity.face_dedup;
        lines.push(value("identity.face_dedup", dedup, dedup.value.to_string()));
        let same = &self.identity.face_dedup_same_person;
        lines.push(value(
            "identity.face_dedup_same_person",
            same,
            same.value.to_string(),
        ));
        let price = &self.verification.price_eur;
        lines.push(value(
            "verification.price_eur",
            price,
            price.value.to_string(),
        ));
        let level = &self.verification.document_level;
        lines.push(value(
            "verification.document_level",
            level,
            level.value.to_string(),
        ));
        let sessions = &self.verification.sessions_per_day;
        lines.push(value(
            "verification.sessions_per_day",
            sessions,
            sessions.value.to_string(),
        ));
        let didit = &self.verification.didit_per_year;
        lines.push(value(
            "verification.didit_per_year",
            didit,
            didit.value.to_string(),
        ));
        let state = &self.verification.state_id;
        lines.push(value(
            "verification.state_id",
            state,
            state.value.to_string(),
        ));
        let age = &self.verification.trust_list_max_age;
        lines.push(value(
            "verification.trust_list_max_age",
            age,
            age.value.to_string(),
        ));
        for (path, span) in [
            ("verification.queue_wait", &self.verification.queue_wait),
            (
                "verification.queue_answer_kept",
                &self.verification.queue_answer_kept,
            ),
        ] {
            lines.push(value(path, span, span.value.to_string()));
        }
        for (path, count) in [
            ("verification.queue_most", &self.verification.queue_most),
            (
                "verification.queue_per_address",
                &self.verification.queue_per_address,
            ),
        ] {
            lines.push(value(path, count, count.value.to_string()));
        }
        self.helper_lines(&mut lines);
        let children = &self.children;
        let level = &children.level;
        lines.push(value("children.level", level, level.value.to_string()));
        let own = &children.own_check_from_age;
        lines.push(value(
            "children.own_check_from_age",
            own,
            own.value.to_string(),
        ));
        let until = &children.parent_check_until_age;
        lines.push(value(
            "children.parent_check_until_age",
            until,
            until.value.to_string(),
        ));
        let most = &children.max_per_year;
        lines.push(value("children.max_per_year", most, most.value.to_string()));
        let lid = &self.issuance.unproven_age.lid;
        lines.push(value(
            "issuance.unproven_age.lid",
            lid,
            lid.value.to_string(),
        ));
        let hold = &self.issuance.kids.hold_until_age;
        lines.push(value(
            "issuance.kids.hold_until_age",
            hold,
            hold.value.to_string(),
        ));
        let open = &self.door.open;
        lines.push(value("door.open", open, open.value.to_string()));
        let rate = &self.door.capita_per_euro;
        lines.push(value("door.capita_per_euro", rate, rate.value.to_string()));
        let max = &self.door.max_payment_eur;
        lines.push(value("door.max_payment_eur", max, max.value.to_string()));
        let keys = &self.keys.max_keys;
        lines.push(value("keys.max_keys", keys, keys.value.to_string()));
        let home = &self.keys.home_delay;
        lines.push(value("keys.home_delay", home, home.value.to_string()));
        let spam = &self.spam;
        lines.push(value(
            "spam.person_per_day",
            &spam.person_per_day,
            spam.person_per_day.value.to_string(),
        ));
        lines.push(value(
            "spam.new_key_per_day",
            &spam.new_key_per_day,
            spam.new_key_per_day.value.to_string(),
        ));
        lines.push(value(
            "spam.new_keys_per_block",
            &spam.new_keys_per_block,
            spam.new_keys_per_block.value.to_string(),
        ));
        let chat = &self.chat;
        lines.extend([
            value(
                "chat.messages_per_day",
                &chat.messages_per_day,
                chat.messages_per_day.value.to_string(),
            ),
            value(
                "chat.posts_per_day",
                &chat.posts_per_day,
                chat.posts_per_day.value.to_string(),
            ),
            value(
                "chat.cert_days",
                &chat.cert_days,
                chat.cert_days.value.to_string(),
            ),
            value(
                "chat.mailbox_keep_days",
                &chat.mailbox_keep_days,
                chat.mailbox_keep_days.value.to_string(),
            ),
            value(
                "chat.mailbox_item_bytes",
                &chat.mailbox_item_bytes,
                chat.mailbox_item_bytes.value.to_string(),
            ),
            value(
                "chat.mailbox_box_bytes",
                &chat.mailbox_box_bytes,
                chat.mailbox_box_bytes.value.to_string(),
            ),
            value(
                "chat.mailbox_boxes_per_person",
                &chat.mailbox_boxes_per_person,
                chat.mailbox_boxes_per_person.value.to_string(),
            ),
            value(
                "chat.forum_keep_days",
                &chat.forum_keep_days,
                chat.forum_keep_days.value.to_string(),
            ),
            value(
                "chat.chain_fresh_secs",
                &chat.chain_fresh_secs,
                chat.chain_fresh_secs.value.to_string(),
            ),
            value(
                "chat.chain_stale_secs",
                &chat.chain_stale_secs,
                chat.chain_stale_secs.value.to_string(),
            ),
            value(
                "chat.call_ring_secs",
                &chat.call_ring_secs,
                chat.call_ring_secs.value.to_string(),
            ),
            value(
                "chat.call_quiet_secs",
                &chat.call_quiet_secs,
                chat.call_quiet_secs.value.to_string(),
            ),
            value(
                "chat.unverified_messages_per_day",
                &chat.unverified_messages_per_day,
                chat.unverified_messages_per_day.value.to_string(),
            ),
            value(
                "chat.unverified_asking",
                &chat.unverified_asking,
                chat.unverified_asking.value.to_string(),
            ),
            value(
                "chat.unverified_boxes_per_person",
                &chat.unverified_boxes_per_person,
                chat.unverified_boxes_per_person.value.to_string(),
            ),
            value(
                "chat.adult_age",
                &chat.adult_age,
                chat.adult_age.value.to_string(),
            ),
            value(
                "chat.room_members",
                &chat.room_members,
                chat.room_members.value.to_string(),
            ),
        ]);
        let g = &self.goods;
        lines.extend([
            value(
                "goods.ban_months",
                &g.ban_months,
                g.ban_months.value.to_string(),
            ),
            value(
                "goods.reset_after",
                &g.reset_after,
                g.reset_after.value.to_string(),
            ),
            value(
                "goods.compensation_factor",
                &g.compensation_factor,
                g.compensation_factor.value.to_string(),
            ),
            value(
                "goods.finder_reward_factor",
                &g.finder_reward_factor,
                g.finder_reward_factor.value.to_string(),
            ),
            value(
                "goods.max_downloads",
                &g.max_downloads,
                g.max_downloads.value.to_string(),
            ),
            value(
                "goods.answer_time",
                &g.answer_time,
                g.answer_time.value.to_string(),
            ),
            value(
                "goods.earnings_hold",
                &g.earnings_hold,
                g.earnings_hold.value.to_string(),
            ),
            value(
                "goods.match_threshold",
                &g.match_threshold,
                g.match_threshold.value.to_string(),
            ),
            value(
                "goods.image_threshold",
                &g.image_threshold,
                g.image_threshold.value.to_string(),
            ),
            value(
                "goods.check_within",
                &g.check_within,
                g.check_within.value.to_string(),
            ),
            value(
                "goods.open_offers",
                &g.open_offers,
                g.open_offers.value.to_string(),
            ),
            value("goods.reports", &g.reports, g.reports.value.to_string()),
            value(
                "goods.open_reports",
                &g.open_reports,
                g.open_reports.value.to_string(),
            ),
            value(
                "goods.wrong_reports",
                &g.wrong_reports,
                g.wrong_reports.value.to_string(),
            ),
            value(
                "goods.report_again",
                &g.report_again,
                g.report_again.value.to_string(),
            ),
            value(
                "goods.late_objection",
                &g.late_objection,
                g.late_objection.value.to_string(),
            ),
            value("goods.packages", &g.packages, g.packages.value.to_string()),
            value("goods.gift", &g.gift, g.gift.value.to_string()),
            value("goods.resale", &g.resale, g.resale.value.to_string()),
        ]);
        let v = &self.voting;
        lines.extend([
            value(
                "voting.proof_system",
                &v.proof_system,
                v.proof_system.value.clone(),
            ),
            value(
                "voting.count_method",
                &v.count_method,
                v.count_method.value.clone(),
            ),
            value(
                "voting.census_depth",
                &v.census_depth,
                v.census_depth.value.to_string(),
            ),
            value(
                "voting.join_again",
                &v.join_again,
                v.join_again.value.to_string(),
            ),
            value("voting.trustees", &v.trustees, v.trustees.value.to_string()),
            value(
                "voting.threshold",
                &v.threshold,
                v.threshold.value.to_string(),
            ),
            value(
                "voting.max_options",
                &v.max_options,
                v.max_options.value.to_string(),
            ),
            value(
                "voting.min_duration",
                &v.min_duration,
                v.min_duration.value.to_string(),
            ),
            value(
                "voting.max_duration",
                &v.max_duration,
                v.max_duration.value.to_string(),
            ),
            value(
                "voting.count_window",
                &v.count_window,
                v.count_window.value.to_string(),
            ),
            value(
                "voting.council_step",
                &v.council_step,
                v.council_step.value.to_string(),
            ),
            value(
                "voting.max_revotes",
                &v.max_revotes,
                v.max_revotes.value.to_string(),
            ),
            value(
                "voting.ballots_per_block",
                &v.ballots_per_block,
                v.ballots_per_block.value.to_string(),
            ),
            value(
                "voting.reencrypt_per_block",
                &v.reencrypt_per_block,
                v.reencrypt_per_block.value.to_string(),
            ),
            value("voting.max_text", &v.max_text, v.max_text.value.to_string()),
            value(
                "voting.send_delay",
                &v.send_delay,
                v.send_delay.value.to_string(),
            ),
            value(
                "voting.face_check",
                &v.face_check,
                v.face_check.value.to_string(),
            ),
            value(
                "voting.face_fresh",
                &v.face_fresh,
                v.face_fresh.value.to_string(),
            ),
            value(
                "voting.revote_hint_within",
                &v.revote_hint_within,
                v.revote_hint_within.value.to_string(),
            ),
            value("voting.safe_pin", &v.safe_pin, v.safe_pin.value.to_string()),
            value(
                "voting.pin_digits",
                &v.pin_digits,
                v.pin_digits.value.to_string(),
            ),
            value(
                "voting.pin_tries",
                &v.pin_tries,
                v.pin_tries.value.to_string(),
            ),
            value("voting.pin_wait", &v.pin_wait, v.pin_wait.value.to_string()),
        ]);
        let p = &self.petition;
        lines.extend([
            value("petition.on", &p.on, p.on.value.to_string()),
            value(
                "petition.signatures",
                &p.signatures,
                p.signatures.value.to_string(),
            ),
            value(
                "petition.fewest_signatures",
                &p.fewest_signatures,
                p.fewest_signatures.value.to_string(),
            ),
            value(
                "petition.topic_pause",
                &p.topic_pause,
                p.topic_pause.value.to_string(),
            ),
            value(
                "petition.roll_every",
                &p.roll_every,
                p.roll_every.value.to_string(),
            ),
            value("petition.collect", &p.collect, p.collect.value.to_string()),
            value(
                "petition.companions",
                &p.companions,
                p.companions.value.to_string(),
            ),
            value(
                "petition.discussion",
                &p.discussion,
                p.discussion.value.to_string(),
            ),
            value("petition.report", &p.report, p.report.value.to_string()),
            value(
                "petition.report_ordinary",
                &p.report_ordinary,
                p.report_ordinary.value.to_string(),
            ),
            value(
                "petition.proposal",
                &p.proposal,
                p.proposal.value.to_string(),
            ),
            value(
                "petition.answer_max",
                &p.answer_max,
                p.answer_max.value.to_string(),
            ),
            value("petition.vote", &p.vote, p.vote.value.to_string()),
            value("petition.quorum", &p.quorum, p.quorum.value.to_string()),
            value(
                "petition.fewest_votes",
                &p.fewest_votes,
                p.fewest_votes.value.to_string(),
            ),
            value(
                "petition.core_majority",
                &p.core_majority,
                p.core_majority.value.to_string(),
            ),
            value(
                "petition.ordinary",
                &p.ordinary,
                format!("{:?}", p.ordinary.value),
            ),
            value(
                "petition.max_title",
                &p.max_title,
                p.max_title.value.to_string(),
            ),
            value(
                "petition.per_block",
                &p.per_block,
                p.per_block.value.to_string(),
            ),
        ]);
        let o = &self.ondevice;
        lines.extend([
            value(
                "ondevice.policy",
                &o.policy,
                o.policy.value.as_str().to_owned(),
            ),
            value(
                "ondevice.same_person",
                &o.same_person,
                o.same_person.value.to_string(),
            ),
            value("ondevice.moves", &o.moves, o.moves.value.to_string()),
            value("ondevice.blink", &o.blink, o.blink.value.to_string()),
            value(
                "ondevice.blink_share",
                &o.blink_share,
                o.blink_share.value.to_string(),
            ),
            value(
                "ondevice.passive",
                &o.passive,
                o.passive.value.as_str().to_owned(),
            ),
            value(
                "ondevice.depth_min",
                &o.depth_min,
                o.depth_min.value.to_string(),
            ),
            value("ondevice.tries", &o.tries, o.tries.value.to_string()),
            value(
                "ondevice.spot_check_one_in",
                &o.spot_check_one_in,
                o.spot_check_one_in.value.to_string(),
            ),
        ]);
        let k = &self.keyshare;
        lines.extend([
            value("keyshare.holders", &k.holders, k.holders.value.to_string()),
            value(
                "keyshare.threshold",
                &k.threshold,
                k.threshold.value.to_string(),
            ),
            value(
                "keyshare.per_client_per_day",
                &k.per_client_per_day,
                k.per_client_per_day.value.to_string(),
            ),
        ]);
        let c = &self.content;
        lines.extend([
            value(
                "content.publishers",
                &c.publishers,
                format!("{:?}", c.publishers.value),
            ),
            value("content.needed", &c.needed, c.needed.value.to_string()),
            value(
                "content.mirrors",
                &c.mirrors,
                format!("{:?}", c.mirrors.value),
            ),
            value(
                "content.blocked",
                &c.blocked,
                format!("{:?}", c.blocked.value),
            ),
            value(
                "content.page_bytes",
                &c.page_bytes,
                c.page_bytes.value.to_string(),
            ),
        ]);
        let f = &self.funnel;
        lines.extend([
            value(
                "funnel.pass_share",
                &f.pass_share,
                f.pass_share.value.to_string(),
            ),
            value(
                "funnel.pass_within",
                &f.pass_within,
                f.pass_within.value.to_string(),
            ),
            value(
                "funnel.notice_from",
                &f.notice_from,
                f.notice_from.value.to_string(),
            ),
            value(
                "statistics.smallest_group",
                &self.statistics.smallest_group,
                self.statistics.smallest_group.value.to_string(),
            ),
        ]);
        let k = &self.kudos;
        lines.extend([
            value(
                "kudos.reserve_for",
                &k.reserve_for,
                k.reserve_for.value.to_string(),
            ),
            value("kudos.max_open", &k.max_open, k.max_open.value.to_string()),
        ]);
        let d = &self.deciders;
        lines.extend([
            value("deciders.on", &d.on, d.on.value.to_string()),
            value(
                "deciders.jury_from",
                &d.jury_from,
                d.jury_from.value.to_string(),
            ),
            value(
                "deciders.jury_seats",
                &d.jury_seats,
                d.jury_seats.value.to_string(),
            ),
            value(
                "deciders.answer_within",
                &d.answer_within,
                d.answer_within.value.to_string(),
            ),
            value(
                "deciders.wait_for_lot",
                &d.wait_for_lot,
                d.wait_for_lot.value.to_string(),
            ),
            value(
                "deciders.count_within",
                &d.count_within,
                d.count_within.value.to_string(),
            ),
            value("deciders.redraws", &d.redraws, d.redraws.value.to_string()),
            value(
                "deciders.fewest_secrets",
                &d.fewest_secrets,
                d.fewest_secrets.value.to_string(),
            ),
            value(
                "deciders.draws_per_shift",
                &d.draws_per_shift,
                d.draws_per_shift.value.to_string(),
            ),
            value(
                "deciders.open_per_person",
                &d.open_per_person,
                d.open_per_person.value.to_string(),
            ),
            value(
                "deciders.second_service",
                &d.second_service,
                d.second_service.value.clone(),
            ),
            value(
                "deciders.second_service_from",
                &d.second_service_from,
                d.second_service_from.value.to_string(),
            ),
        ]);
        let r = &self.ratings;
        lines.extend([
            value("ratings.on", &r.on, r.on.value.to_string()),
            value("ratings.kinds", &r.kinds, format!("{:?}", r.kinds.value)),
            value("ratings.raters", &r.raters, r.raters.value.clone()),
            value("ratings.period", &r.period, r.period.value.to_string()),
            value(
                "ratings.open_for",
                &r.open_for,
                r.open_for.value.to_string(),
            ),
            value("ratings.per_day", &r.per_day, r.per_day.value.to_string()),
            value(
                "ratings.per_writer",
                &r.per_writer,
                r.per_writer.value.to_string(),
            ),
            value("ratings.per_row", &r.per_row, r.per_row.value.to_string()),
            value(
                "ratings.fewest_people",
                &r.fewest_people,
                r.fewest_people.value.to_string(),
            ),
            value(
                "ratings.per_block",
                &r.per_block,
                r.per_block.value.to_string(),
            ),
        ]);
        let (h, r) = (&self.holders, &self.release);
        lines.extend([
            value("holders.fewest", &h.fewest, h.fewest.value.to_string()),
            value("holders.notice", &h.notice, h.notice.value.to_string()),
            value(
                "holders.plan_open",
                &h.plan_open,
                h.plan_open.value.to_string(),
            ),
            value(
                "release.signers",
                &r.signers,
                format!("{:?}", r.signers.value),
            ),
            value("release.needed", &r.needed, r.needed.value.to_string()),
            value("release.places", &r.places, format!("{:?}", r.places.value)),
        ]);
        let m = &self.market;
        lines.extend([
            value("market.open", &m.open, m.open.value.to_string()),
            value(
                "market.count_sales",
                &m.count_sales,
                m.count_sales.value.to_string(),
            ),
        ]);
        let e = &m.escrow;
        for (path, time) in [
            ("market.escrow.send_within", &e.send_within),
            ("market.escrow.release_digital", &e.release_digital),
            ("market.escrow.release_shipping", &e.release_shipping),
            ("market.escrow.max_hold", &e.max_hold),
            ("market.escrow.keep_ended", &e.keep_ended),
            ("market.seller.reset_after", &m.seller.reset_after),
            ("market.corner.show_id_within", &m.corner.show_id_within),
            ("market.tickets.length", &m.tickets.length),
            ("market.tickets.longest", &m.tickets.longest),
            ("market.tickets.off_within", &m.tickets.off_within),
        ] {
            lines.push(value(path, time, time.value.to_string()));
        }
        let c = &m.corner;
        for (path, on) in [
            ("market.corner.without_id", &c.without_id),
            ("market.corner.needs_email", &c.needs_email),
        ] {
            lines.push(value(path, on, on.value.to_string()));
        }
        for (path, number) in [
            ("market.corner.places", &c.places),
            ("market.corner.most", &c.most),
        ] {
            lines.push(value(path, number, number.value.to_string()));
        }
        lines.push(value(
            "market.corner.seller_file_bytes",
            &c.seller_file_bytes,
            c.seller_file_bytes.value.to_string(),
        ));
        lines.push(value(
            "market.tickets.price",
            &m.tickets.price,
            m.tickets.price.value.to_string(),
        ));
        lines.push(value(
            "market.corner.step",
            &c.step,
            c.step.value.to_string(),
        ));
        lines.push(value(
            "market.seller.ban_months",
            &m.seller.ban_months,
            m.seller.ban_months.value.to_string(),
        ));
        let o = &m.offers;
        for (path, number) in [
            ("market.offers.days", &o.days),
            ("market.offers.most", &o.most),
            ("market.offers.title_chars", &o.title_chars),
            ("market.offers.text_chars", &o.text_chars),
            ("market.offers.photos", &o.photos),
            ("market.offers.photo_bytes", &o.photo_bytes),
            ("market.offers.seller_bytes", &o.seller_bytes),
            ("market.offers.file_bytes", &o.file_bytes),
            ("market.offers.sample_bytes", &o.sample_bytes),
            ("market.offers.seller_file_bytes", &o.seller_file_bytes),
            ("market.offers.changes_per_day", &o.changes_per_day),
        ] {
            lines.push(value(path, number, number.value.to_string()));
        }
        let f = &self.formats;
        lines.extend([
            value("formats.kinds", &f.kinds, f.kinds.value.join(", ")),
            value(
                "formats.sound.taste",
                &f.sound.taste,
                f.sound.taste.value.to_string(),
            ),
            value(
                "formats.pictures.sizes",
                &f.pictures.sizes,
                format!("{:?}", f.pictures.sizes.value),
            ),
        ]);
        let s = &self.safety;
        for (path, switch) in [
            ("safety.check_works", &s.check_works),
            ("safety.unmarked_hidden", &s.unmarked_hidden),
            ("safety.unknown_is_minor", &s.unknown_is_minor),
        ] {
            lines.push(value(path, switch, switch.value.to_string()));
        }
        for (path, name) in [
            ("marks.handover", &self.marks.handover),
            ("safety.forbidden_list", &s.forbidden_list),
            ("safety.outside_sound", &s.outside_sound),
            ("safety.outside_pictures", &s.outside_pictures),
            ("safety.outside_texts", &s.outside_texts),
        ] {
            lines.push(value(path, name, name.value.clone()));
        }
        lines.push(value(
            "safety.outside_alike",
            &s.outside_alike,
            s.outside_alike.value.to_string(),
        ));
        lines.push(value("safety.ages", &s.ages, format!("{:?}", s.ages.value)));
        for (path, number) in [
            ("formats.sound.kbps", &f.sound.kbps),
            ("formats.sound.speech_kbps", &f.sound.speech_kbps),
            ("formats.sound.listen_kbps", &f.sound.listen_kbps),
            ("formats.pictures.preview", &f.pictures.preview),
            ("formats.things.overlap", &f.things.overlap),
            ("safety.outside_per_second", &s.outside_per_second),
            ("safety.report_chars", &s.report_chars),
            ("safety.reports_per_day", &s.reports_per_day),
            ("safety.reports_waiting", &s.reports_waiting),
            ("safety.report_days", &s.report_days),
        ] {
            lines.push(value(path, number, number.value.to_string()));
        }
        lines.extend([
            value(
                "market.offers.guards",
                &o.guards,
                format!("{:?}", o.guards.value),
            ),
            value(
                "market.offers.banned_words",
                &o.banned_words,
                o.banned_words.value.join(" · "),
            ),
            value(
                "market.offers.countries",
                &o.countries,
                o.countries.value.join(" · "),
            ),
            value(
                "market.postage.effort_fee",
                &m.postage.effort_fee,
                m.postage.effort_fee.value.to_string(),
            ),
        ]);
        lines.extend(self.register.iter().map(|e| Line {
            path: format!("register {}", e.id),
            value: e.rule.clone(),
            status: e.status,
            source: e.source.clone(),
        }));
        lines
    }
}
