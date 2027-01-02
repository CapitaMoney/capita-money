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

//! Rule sets as Rust source: what the build of `capita-rules` compiles.
//!
//! One module per rule set, named after it, with the values as constants and
//! the monetary rules as a function that builds the parameters of the core.
//! The source uses full paths and no arithmetic, so it compiles `no_std`
//! and under the lints of this workspace.

use core::fmt::Write as _;

use capita_core::issuance::years::YearsParams;
use capita_core::params::{AgeGroup, ClosedBalance, DoseParams, IssuanceParams, Params, YearlyCap};
use capita_core::types::{Amount, Share};

use crate::{CardCarrier, Error, RuleSet};

/// Name of the module of a rule set: its name with `_` for `-`.
#[must_use]
pub fn module_name(set_name: &str) -> String {
    set_name.replace('-', "_")
}

fn group_source(g: &AgeGroup) -> String {
    let lid = g
        .age_lid
        .map_or_else(|| String::from("None"), |lid| format!("Some({lid})"));
    let cap = match g.yearly_cap {
        YearlyCap::Gni => String::from("capita_core::params::YearlyCap::Gni"),
        YearlyCap::Lowered(amount) => format!(
            "capita_core::params::YearlyCap::Lowered(capita_core::types::Amount::from_cents({}))",
            amount.cents()
        ),
    };
    format!(
        "capita_core::params::AgeGroup {{\n\
         \x20                   group_weight: capita_core::types::Factor::from_ppm({}),\n\
         \x20                   age_lid: {lid},\n\
         \x20                   yearly_cap: {cap},\n\
         \x20               }}",
        g.group_weight.ppm(),
    )
}

fn issuance_source(i: &IssuanceParams) -> String {
    let amount = |cents: u64| format!("capita_core::types::Amount::from_cents({cents})");
    let countries: String = i
        .gni
        .by_country
        .iter()
        .map(|c| {
            let [first, second] = c.country.0;
            format!(
                "                    capita_core::params::CountryGni {{ \
                 country: capita_core::types::CountryCode([{first}, {second}]), \
                 gni_per_person: {}, year: {} }},\n",
                amount(c.gni_per_person.cents()),
                c.year,
            )
        })
        .collect();
    let by_country = if countries.is_empty() {
        String::from("alloc::vec::Vec::new()")
    } else {
        format!("alloc::vec![\n{countries}                ]")
    };
    format!(
        "capita_core::params::IssuanceParams {{\n\
         \x20               min_level: capita_core::attributes::VerificationLevel({min_level}),\n\
         \x20               age_group: capita_core::params::AgeGroups {{\n\
         \x20                   working_from_age: {working_from_age},\n\
         \x20                   pension_from_age: {pension_from_age},\n\
         \x20                   kids: {kids},\n\
         \x20                   working: {working},\n\
         \x20                   pension: {pension},\n\
         \x20               }},\n\
         \x20               gni: capita_core::params::GniParams {{\n\
         \x20                   default: {gni_default},\n\
         \x20                   by_country: {by_country},\n\
         \x20               }},\n\
         \x20               baseline: capita_core::params::BaselineParams {{\n\
         \x20                   step: {step},\n\
         \x20                   backing_target: capita_core::types::Factor::from_ppm({target}),\n\
         \x20               }},\n\
         \x20               payout_ceiling: capita_core::params::PayoutCeilingParams {{\n\
         \x20                   start: {start},\n\
         \x20                   max: {max},\n\
         \x20                   hold_days: {hold_days},\n\
         \x20               }},\n\
         \x20               welcome: capita_core::params::WelcomeParams {{ seed: {seed} }},\n\
         \x20               policy: capita_core::issuance::policy::Policies {{\n\
         \x20                   payout: capita_core::issuance::policy::PayoutPolicy::{payout:?},\n\
         \x20                   backing: capita_core::issuance::policy::BackingPolicy::{backing:?},\n\
         \x20                   distribution: capita_core::issuance::policy::DistributionPolicy::{distribution:?},\n\
         \x20                   release: capita_core::issuance::policy::ReleasePolicy::{release:?},\n\
         \x20               }},\n\
         \x20               backing: capita_core::params::BackingParams {{ money_target_months: {months} }},\n\
         \x20               new_member_hold_days: {new_member_hold_days},\n\
         \x20               dose: {dose},\n\
         \x20               years: {years},\n\
         \x20               unproven_age: capita_core::params::UnprovenAge {{\n\
         \x20                   lid: {lid:?},\n\
         \x20                   proven_from: capita_core::attributes::VerificationLevel({proven_from}),\n\
         \x20               }},\n\
         \x20           }}",
        min_level = i.min_level.0,
        working_from_age = i.age_group.working_from_age,
        pension_from_age = i.age_group.pension_from_age,
        kids = group_source(&i.age_group.kids),
        working = group_source(&i.age_group.working),
        pension = group_source(&i.age_group.pension),
        gni_default = amount(i.gni.default.cents()),
        step = amount(i.baseline.step.cents()),
        target = i.baseline.backing_target.ppm(),
        start = amount(i.payout_ceiling.start.cents()),
        max = amount(i.payout_ceiling.max.cents()),
        hold_days = i.payout_ceiling.hold_days,
        seed = amount(i.welcome.seed.cents()),
        payout = i.policy.payout,
        backing = i.policy.backing,
        distribution = i.policy.distribution,
        release = i.policy.release,
        months = i.backing.money_target_months,
        new_member_hold_days = i.new_member_hold_days,
        dose = dose_source(&i.dose),
        years = years_source(&i.years),
        lid = i.unproven_age.lid,
        proven_from = i.unproven_age.proven_from.0,
    )
}

fn years_source(y: &YearsParams) -> String {
    let module = "capita_core::issuance::years";
    let steps: String = y
        .steps
        .iter()
        .map(|s| {
            format!(
                "                    {module}::StepRule {{ kind: {module}::StepKind::{:?}, \
                 years: {}, open: {} }},\n",
                s.kind, s.years, s.open
            )
        })
        .collect();
    format!(
        "{module}::YearsParams {{\n\
         \x20                   on: {},\n\
         \x20                   steps: alloc::vec![\n{steps}                    ],\n\
         \x20                   full_from: {module}::StepKind::{:?},\n\
         \x20                   back_pay_days: {},\n\
         \x20                   next_year_days: {},\n\
         \x20               }}",
        y.on, y.full_from, y.back_pay_days, y.next_year_days
    )
}

fn dose_source(d: &DoseParams) -> String {
    let amount = |a: Amount| format!("capita_core::types::Amount::from_cents({})", a.cents());
    let share = |s: Share| format!("capita_core::types::Share::from_ppm({}).ok()?", s.ppm());
    format!(
        "capita_core::params::DoseParams {{\n\
         \x20                   start: {start},\n\
         \x20                   rise: {rise},\n\
         \x20                   max: {max},\n\
         \x20                   step_month: {month},\n\
         \x20                   step_day: {day},\n\
         \x20                   window_days: {window},\n\
         \x20                   min_active_members: {members},\n\
         \x20                   unspent_hold_above: {unspent},\n\
         \x20                   empty_rise_above: {empty},\n\
         \x20                   empty_below: {below},\n\
         \x20                   working_age_lid: {lid},\n\
         \x20                   elderly_factor: capita_core::types::Factor::from_ppm({elderly}),\n\
         \x20                   signals: {signals},\n\
         \x20               }}",
        start = amount(d.start),
        rise = amount(d.rise),
        max = amount(d.max),
        month = d.step_month,
        day = d.step_day,
        window = d.window_days,
        members = d.min_active_members,
        unspent = share(d.unspent_hold_above),
        empty = share(d.empty_rise_above),
        below = share(d.empty_below),
        lid = d.working_age_lid,
        elderly = d.elderly_factor.ppm(),
        signals = d.signals,
    )
}

fn params_source(p: &Params) -> String {
    let amount = |cents: u64| format!("capita_core::types::Amount::from_cents({cents})");
    let span = |secs: u64| format!("capita_core::types::Duration::from_secs({secs})");
    let share = |ppm: u32| format!("capita_core::types::Share::from_ppm({ppm}).ok()?");
    let list = |items: Vec<String>| {
        if items.is_empty() {
            String::from("alloc::vec::Vec::new()")
        } else {
            format!("alloc::vec![\n{}            ]", items.concat())
        }
    };
    let ladder = list(
        p.ladder
            .iter()
            .map(|s| {
                format!(
                    "                capita_core::params::LadderStep {{\n\
                     \x20                   id: capita_core::types::TierId({}),\n\
                     \x20                   min_level: capita_core::attributes::VerificationLevel({}),\n\
                     \x20                   rate: capita_core::types::Rate::new({}, {}).ok()?,\n\
                     \x20               }},\n",
                    s.id.0,
                    s.min_level.0,
                    amount(s.rate.amount().cents()),
                    span(s.rate.per().secs()),
                )
            })
            .collect(),
    );
    let by_country = list(
        p.caps
            .by_country
            .iter()
            .map(|c| {
                let [first, second] = c.country.0;
                format!(
                    "                capita_core::params::CountryCap {{\n\
                     \x20                   country: capita_core::types::CountryCode([{}, {}]),\n\
                     \x20                   gni_per_capita: {},\n\
                     \x20                   pct: {},\n\
                     \x20               }},\n",
                    first,
                    second,
                    amount(c.gni_per_capita.cents()),
                    share(c.pct.ppm()),
                )
            })
            .collect(),
    );
    let sponsor_keys = list(
        p.sponsor_keys
            .iter()
            .map(|k| {
                format!(
                    "                capita_core::attributes::AttrKey({}),\n",
                    k.0
                )
            })
            .collect(),
    );
    let closed_balance = match p.closed_balance {
        ClosedBalance::Keep => "Keep",
        ClosedBalance::Burn => "Burn",
    };
    format!(
        "        Some(capita_core::params::Params {{\n\
         \x20           version: capita_core::types::ParamsVersion({version}),\n\
         \x20           valid_from: capita_core::types::Timestamp::from_secs({valid_from}),\n\
         \x20           ladder: {ladder},\n\
         \x20           issuance: {issuance},\n\
         \x20           claim_window: {claim_window},\n\
         \x20           caps: capita_core::params::CapParams {{\n\
         \x20               period: {cap_period},\n\
         \x20               global_cap: {global_cap},\n\
         \x20               by_country: {by_country},\n\
         \x20               ramp: {ramp},\n\
         \x20           }},\n\
         \x20           loans: capita_core::params::LoanParams {{\n\
         \x20               max_credit_line: {max_credit_line},\n\
         \x20               max_outstanding: {max_outstanding},\n\
         \x20               repayment_share: {repayment_share},\n\
         \x20           }},\n\
         \x20           demurrage: capita_core::params::DemurrageParams {{\n\
         \x20               rate: {demurrage_rate},\n\
         \x20               period: {demurrage_period},\n\
         \x20               free_allowance: {free_allowance},\n\
         \x20           }},\n\
         \x20           ripening: {ripening},\n\
         \x20           sponsor_keys: {sponsor_keys},\n\
         \x20           closed_balance: capita_core::params::ClosedBalance::{closed_balance},\n\
         \x20       }})\n",
        version = p.version.0,
        valid_from = p.valid_from.secs(),
        issuance = issuance_source(&p.issuance),
        claim_window = span(p.claim_window.secs()),
        cap_period = span(p.caps.period.secs()),
        global_cap = amount(p.caps.global_cap.cents()),
        ramp = span(p.caps.ramp.secs()),
        max_credit_line = amount(p.loans.max_credit_line.cents()),
        max_outstanding = amount(p.loans.max_outstanding.cents()),
        repayment_share = share(p.loans.repayment_share.ppm()),
        demurrage_rate = share(p.demurrage.rate.ppm()),
        demurrage_period = span(p.demurrage.period.secs()),
        free_allowance = amount(p.demurrage.free_allowance.cents()),
        ripening = span(p.ripening.secs()),
    )
}

/// The module of one rule set.
pub fn module(set: &RuleSet) -> Result<String, Error> {
    set.check()?;
    let params = set.params()?;
    let goods = set.goods.params()?;
    let mut out = String::new();
    let written = write!(
        out,
        "/// Rule set `{name}` – {title}. Mirrors: {diary}.\n\
         pub mod {module} {{\n\
         \x20   /// Name of the rule set.\n\
         \x20   pub const NAME: &str = {name:?};\n\
         \x20   /// Name of the rule set for people.\n\
         \x20   pub const TITLE: &str = {title:?};\n\
         \x20   /// The version of the owner's rules diary the set mirrors.\n\
         \x20   pub const DIARY: &str = {diary:?};\n\
         \x20   /// How long a verification without a date of birth holds\n\
         \x20   /// (`identity.membership_period`).\n\
         \x20   pub const MEMBERSHIP_PERIOD: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({membership});\n\
         \x20   /// The longest a verification can hold (`identity.claim_min`,\n\
         \x20   /// ADR 0051).\n\
         \x20   pub const LONGEST_CLAIM: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({longest});\n\
         \x20   /// How long before its end the app asks for the next\n\
         \x20   /// verification (`identity.renew_window`).\n\
         \x20   pub const RENEW_WINDOW: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({renew});\n\
         \x20   /// What the person key is made from (`identity.person_key_basis`).\n\
         \x20   pub const PERSON_KEY_BASIS: &str = {basis:?};\n\
         \x20   /// Youngest age at which a person is verified, in years; 0 = none\n\
         \x20   /// (`identity.minimum_age`).\n\
         \x20   pub const MINIMUM_AGE_YEARS: u8 = {age};\n\
         \x20   /// How long the move of an account to a new key waits\n\
         \x20   /// (`identity.key_move_delay`).\n\
         \x20   pub const KEY_MOVE_DELAY: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({delay});\n\
         \x20   /// The highest verification level the rules ask for.\n\
         \x20   pub const TOP_LEVEL: capita_core::attributes::VerificationLevel =\n\
         \x20       capita_core::attributes::VerificationLevel({top_level});\n\
         \x20   /// Price of one verification in euro cents (`verification.price_eur`).\n\
         \x20   pub const VERIFICATION_PRICE_EUR_CENTS: u64 = {price};\n\
         \x20   /// The level a document check states\n\
         \x20   /// (`verification.document_level`).\n\
         \x20   pub const DOCUMENT_LEVEL: u8 = {document_level};\n\
         \x20   /// From this age on a child passes the check itself\n\
         \x20   /// (`children.own_check_from_age`).\n\
         \x20   pub const OWN_CHECK_FROM_AGE: u16 = {own_check};\n\
         \x20   /// Until this age a parent may renew the check of a child\n\
         \x20   /// (`children.parent_check_until_age`).\n\
         \x20   pub const PARENT_CHECK_UNTIL_AGE: u16 = {parent_check};\n\
         \x20   /// Most children one parent may add in 365 days\n\
         \x20   /// (`children.max_per_year`).\n\
         \x20   pub const CHILDREN_PER_YEAR: u32 = {children};\n\
         \x20   /// The money of a child waits until this age\n\
         \x20   /// (`issuance.kids.hold_until_age`).\n\
         \x20   pub const KIDS_HOLD_UNTIL_AGE: u16 = {kids_hold};\n\
         \x20   /// How long the role of a helper lasts (`helpers.term`).\n\
         \x20   pub const HELPER_TERM: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({helper_term});\n\
         \x20   /// Most people a helper takes in on a day without a document\n\
         \x20   /// (`helpers.vouched_per_day`).\n\
         \x20   pub const VOUCHED_PER_DAY: u32 = {vouched_per_day};\n\
         \x20   /// Whether people without a document are taken in (`vouching.on`).\n\
         \x20   pub const VOUCHING_ON: bool = {vouching_on};\n\
         \x20   /// How many besides the helper must know them\n\
         \x20   /// (`vouching.vouchers`).\n\
         \x20   pub const VOUCHERS: u32 = {vouchers};\n\
         \x20   /// Most people one member vouches for in 365 days\n\
         \x20   /// (`vouching.per_year`).\n\
         \x20   pub const VOUCH_PER_YEAR: u32 = {vouch_per_year};\n\
         \x20   /// How long a word waits (`vouching.within`).\n\
         \x20   pub const VOUCH_WITHIN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({vouch_within});\n\
         \x20   /// Whether cards with a PIN count (`card.on`).\n\
         \x20   pub const CARD_ON: bool = {card_on};\n\
         \x20   /// Whether every verified member may pass on what a card\n\
         \x20   /// signed, not only helpers (`card.carrier`).\n\
         \x20   pub const CARD_MEMBERS_CARRY: bool = {card_members};\n\
         \x20   /// Most Capita cents a card pays in a day (`card.daily_limit`).\n\
         \x20   pub const CARD_DAILY_LIMIT_CENTS: u64 = {card_limit};\n\
         \x20   /// How long what a card signed may be sent\n\
         \x20   /// (`card.signed_for`).\n\
         \x20   pub const CARD_SIGNED_FOR: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({card_signed});\n\
         \x20   /// Whether Capita can be bought at the euro door (`door.open`).\n\
         \x20   pub const DOOR_OPEN: bool = {door_open};\n\
         \x20   /// Capita cents one euro buys at the door (`door.capita_per_euro`).\n\
         \x20   pub const DOOR_CAPITA_CENTS_PER_EURO: u64 = {rate};\n\
         \x20   /// Most euro cents one payment at the door may bring in\n\
         \x20   /// (`door.max_payment_eur`).\n\
         \x20   pub const DOOR_MAX_PAYMENT_EUR_CENTS: u64 = {max_payment};\n\
         \x20   /// Most keys of one account (`keys.max_keys`).\n\
         \x20   pub const KEYS_MAX_KEYS: u32 = {max_keys};\n\
         \x20   /// How long a linked device waits before it becomes the home\n\
         \x20   /// device (`keys.home_delay`).\n\
         \x20   pub const KEYS_HOME_DELAY: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({home_delay});\n\
         \x20   /// Transactions a verified person may send per day\n\
         \x20   /// (`spam.person_per_day`).\n\
         \x20   pub const SPAM_PERSON_PER_DAY: u32 = {person_per_day};\n\
         \x20   /// Transactions a key without a person may send per day\n\
         \x20   /// (`spam.new_key_per_day`).\n\
         \x20   pub const SPAM_NEW_KEY_PER_DAY: u32 = {new_key_per_day};\n\
         \x20   /// Transactions of keys without a person one block takes\n\
         \x20   /// (`spam.new_keys_per_block`).\n\
         \x20   pub const SPAM_NEW_KEYS_PER_BLOCK: u32 = {new_keys_per_block};\n\
         \x20   /// Membership proof of the secret ballot (`voting.proof_system`).\n\
         \x20   pub const VOTING_PROOF_SYSTEM: &str = {v_proof:?};\n\
         \x20   /// Count method of the secret ballot (`voting.count_method`).\n\
         \x20   pub const VOTING_COUNT_METHOD: &str = {v_count:?};\n\
         \x20   /// Depth of the census tree (`voting.census_depth`).\n\
         \x20   pub const VOTING_CENSUS_DEPTH: u8 = {v_depth};\n\
         \x20   /// Time before a person in the census may join anew\n\
         \x20   /// (`voting.join_again`).\n\
         \x20   pub const VOTING_JOIN_AGAIN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_again});\n\
         \x20   /// Trustees of a council (`voting.trustees`).\n\
         \x20   pub const VOTING_TRUSTEES: u16 = {v_trustees};\n\
         \x20   /// Trustees needed to count (`voting.threshold`).\n\
         \x20   pub const VOTING_THRESHOLD: u16 = {v_threshold};\n\
         \x20   /// Most options of a poll (`voting.max_options`).\n\
         \x20   pub const VOTING_MAX_OPTIONS: u8 = {v_options};\n\
         \x20   /// Shortest time a poll is open (`voting.min_duration`).\n\
         \x20   pub const VOTING_MIN_DURATION: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_min});\n\
         \x20   /// Longest time a poll is open (`voting.max_duration`).\n\
         \x20   pub const VOTING_MAX_DURATION: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_max});\n\
         \x20   /// Time to count after a poll closes (`voting.count_window`).\n\
         \x20   pub const VOTING_COUNT_WINDOW: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_window});\n\
         \x20   /// Time each step of a council may take (`voting.council_step`).\n\
         \x20   pub const VOTING_COUNCIL_STEP: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_step});\n\
         \x20   /// How often a voter may change the ballot (`voting.max_revotes`).\n\
         \x20   pub const VOTING_MAX_REVOTES: u8 = {v_revotes};\n\
         \x20   /// Ballots one block takes (`voting.ballots_per_block`).\n\
         \x20   pub const VOTING_BALLOTS_PER_BLOCK: u32 = {v_per_block};\n\
         \x20   /// Ballots a block author re-encrypts per block\n\
         \x20   /// (`voting.reencrypt_per_block`).\n\
         \x20   pub const VOTING_REENCRYPT_PER_BLOCK: u32 = {v_reencrypt};\n\
         \x20   /// Most bytes of a poll's question and options (`voting.max_text`).\n\
         \x20   pub const VOTING_MAX_TEXT: u32 = {v_text};\n\
         \x20   /// Longest random wait of the app before it sends a ballot\n\
         \x20   /// (`voting.send_delay`).\n\
         \x20   pub const VOTING_SEND_DELAY: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({v_delay});\n\
         \x20   /// Whether the petition door is there\n\
         \x20   /// (`petition.on`).\n\
         \x20   pub const PETITION_ON: bool = {p_on};\n\
         \x20   /// Signatures needed, in parts per million of the members\n\
         \x20   /// (`petition.signatures`).\n\
         \x20   pub const PETITION_SHARE_PPM: u32 = {p_share};\n\
         \x20   /// And at least so many\n\
         \x20   /// (`petition.fewest_signatures`).\n\
         \x20   pub const PETITION_FEWEST: u32 = {p_fewest};\n\
         \x20   /// How long a topic rests\n\
         \x20   /// (`petition.topic_pause`).\n\
         \x20   pub const PETITION_TOPIC_PAUSE: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_pause});\n\
         \x20   /// How often who can sign is frozen anew\n\
         \x20   /// (`petition.roll_every`).\n\
         \x20   pub const PETITION_ROLL_EVERY: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_roll});\n\
         \x20   /// How long petitions collect\n\
         \x20   /// (`petition.collect`).\n\
         \x20   pub const PETITION_COLLECT: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_collect});\n\
         \x20   /// How long others may join in\n\
         \x20   /// (`petition.companions`).\n\
         \x20   pub const PETITION_COMPANIONS: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_companions});\n\
         \x20   /// Shortest discussion\n\
         \x20   /// (`petition.discussion`).\n\
         \x20   pub const PETITION_DISCUSSION: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_discussion});\n\
         \x20   /// How long a core rule's report is public\n\
         \x20   /// (`petition.report`).\n\
         \x20   pub const PETITION_REPORT: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_report});\n\
         \x20   /// The same for an ordinary rule\n\
         \x20   /// (`petition.report_ordinary`).\n\
         \x20   pub const PETITION_REPORT_ORDINARY: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_ordinary_report});\n\
         \x20   /// How long the proposal is public\n\
         \x20   /// (`petition.proposal`).\n\
         \x20   pub const PETITION_PROPOSAL: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_proposal});\n\
         \x20   /// How long the authority may take\n\
         \x20   /// (`petition.answer_max`).\n\
         \x20   pub const PETITION_ANSWER_MAX: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_answer});\n\
         \x20   /// How long the vote is open\n\
         \x20   /// (`petition.vote`).\n\
         \x20   pub const PETITION_VOTE: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({p_vote});\n\
         \x20   /// Votes needed, in parts per million of the members\n\
         \x20   /// (`petition.quorum`).\n\
         \x20   pub const PETITION_QUORUM_PPM: u32 = {p_quorum};\n\
         \x20   /// And at least so many\n\
         \x20   /// (`petition.fewest_votes`).\n\
         \x20   pub const PETITION_FEWEST_VOTES: u32 = {p_votes};\n\
         \x20   /// Share of the votes for a core rule, in parts per million\n\
         \x20   /// (`petition.core_majority`).\n\
         \x20   pub const PETITION_CORE_MAJORITY_PPM: u32 = {p_majority};\n\
         \x20   /// Longest title, in bytes\n\
         \x20   /// (`petition.max_title`).\n\
         \x20   pub const PETITION_MAX_TITLE: u32 = {p_title};\n\
         \x20   /// Petitions and signatures one block takes\n\
         \x20   /// (`petition.per_block`).\n\
         \x20   pub const PETITION_PER_BLOCK: u32 = {p_per_block};\n\
         \x20   /// What a petition may be about, and whether it is a core rule.\n\
         \x20   pub const PETITION_TOPICS: &[(&str, bool)] = &[{p_topics}];\n\
         \x20   /// The part of a payout that, sent to one receiver, passes it\n\
         \x20   /// on (`funnel.pass_share`), in parts per million.\n\
         \x20   pub const FUNNEL_PASS_SHARE_PPM: u32 = {f_share};\n\
         \x20   /// How long after a payout the payments count\n\
         \x20   /// (`funnel.pass_within`).\n\
         \x20   pub const FUNNEL_PASS_WITHIN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({f_within});\n\
         \x20   /// From how many senders the app shows the funnel notice\n\
         \x20   /// (`funnel.notice_from`).\n\
         \x20   pub const FUNNEL_NOTICE_FROM: u32 = {f_notice};\n\
         \x20   /// How long kudos stay reserved for their receiver\n\
         \x20   /// (`kudos.reserve_for`).\n\
         \x20   pub const KUDOS_RESERVE_FOR: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({k_for});\n\
         \x20   /// Most open reservations of one giver (`kudos.max_open`).\n\
         \x20   pub const KUDOS_MAX_OPEN: u32 = {k_open};\n\
         \x20   /// Fewest people of a circle of holders (`holders.fewest`).\n\
         \x20   pub const HOLDERS_FEWEST: u32 = {h_fewest};\n\
         \x20   /// Time between agreement and act (`holders.notice`).\n\
         \x20   pub const HOLDERS_NOTICE: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({h_notice});\n\
         \x20   /// How long a plan stays open (`holders.plan_open`).\n\
         \x20   pub const HOLDERS_PLAN_OPEN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({h_open});\n\
         \x20   /// Whether messages can be rated (`ratings.on`).\n\
         \x20   pub const RATINGS_ON: bool = {ra_on};\n\
         \x20   /// How many kinds of ratings there are (`ratings.kinds`).\n\
         \x20   pub const RATINGS_KINDS: u8 = {ra_kinds};\n\
         \x20   /// Length of a month of ratings (`ratings.period`).\n\
         \x20   pub const RATINGS_PERIOD: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({ra_period});\n\
         \x20   /// Messages in a row of a report, no more and no fewer (`ratings.per_row`).\n\
         \x20   pub const RATINGS_PER_ROW: u16 = {ra_row};\n\
         \x20   /// Fewest people in the census (`ratings.fewest_people`).\n\
         \x20   pub const RATINGS_FEWEST_PEOPLE: u32 = {ra_people};\n\
         \x20   /// Reports one block takes (`ratings.per_block`).\n\
         \x20   pub const RATINGS_PER_BLOCK: u32 = {ra_block};\n\
         \x20   /// Days without a verification after which an account closes by itself;\n\
         \x20   /// 0: never (`accounts.closes`, `accounts.closes_after_years`).\n\
         \x20   pub const ACCOUNTS_CLOSE_AFTER_DAYS: u32 = {close_after};\n\
         \x20   /// Whether cases can be opened at all (`deciders.on`).\n\
         \x20   pub const DECIDERS_ON: bool = {de_on};\n\
         \x20   /// Verified members from which a jury decides (`deciders.jury_from`).\n\
         \x20   pub const DECIDERS_JURY_FROM: u32 = {de_from};\n\
         \x20   /// Seats of a jury (`deciders.jury_seats`).\n\
         \x20   pub const DECIDERS_JURY_SEATS: u8 = {de_seats};\n\
         \x20   /// How long a member drawn has to answer (`deciders.answer_within`).\n\
         \x20   pub const DECIDERS_ANSWER_WITHIN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({de_answer});\n\
         \x20   /// How long a free seat waits for a lot (`deciders.wait_for_lot`).\n\
         \x20   pub const DECIDERS_WAIT_FOR_LOT: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({de_wait});\n\
         \x20   /// How long the trustees have to open a jury's sum (`deciders.count_within`).\n\
         \x20   pub const DECIDERS_COUNT_WITHIN: capita_core::types::Duration =\n\
         \x20       capita_core::types::Duration::from_secs({de_count});\n\
         \x20   /// Rounds in which silent members are replaced (`deciders.redraws`).\n\
         \x20   pub const DECIDERS_REDRAWS: u8 = {de_redraws};\n\
         \x20   /// Secrets opened in a shift that make a lot (`deciders.fewest_secrets`).\n\
         \x20   pub const DECIDERS_FEWEST_SECRETS: u32 = {de_secrets};\n\
         \x20   /// Cases a lot is drawn for in one shift (`deciders.draws_per_shift`).\n\
         \x20   pub const DECIDERS_DRAWS_PER_SHIFT: u32 = {de_draws};\n\
         \x20   /// Open cases one person may have opened (`deciders.open_per_person`).\n\
         \x20   pub const DECIDERS_OPEN_PER_PERSON: u32 = {de_open};\n\
         \x20   /// Who signs new versions (`release.signers`): Ed25519 keys.\n\
         \x20   pub const RELEASE_SIGNERS: &[[u8; 32]] = &[{r_signers}];\n\
         \x20   /// How many of them must have signed (`release.needed`).\n\
         \x20   pub const RELEASE_NEEDED: u32 = {r_needed};\n\
         \x20   /// Whether anything can be bought (`market.open`).\n\
         \x20   pub const MARKET_OPEN: bool = {m_open};\n\
         \x20   /// Whether a paid sale counts for the payout schedule\n\
         \x20   /// (`market.count_sales`).\n\
         \x20   pub const MARKET_COUNT_SALES: bool = {m_count};\n\
         \x20   /// How long a sale is held (`market.escrow.*`).\n\
         \x20   pub const MARKET_ESCROW: capita_core::escrow::EscrowRules =\n\
         \x20       capita_core::escrow::EscrowRules {{\n\
         \x20           send_within: capita_core::types::Duration::from_secs({m_send}),\n\
         \x20           release_digital: capita_core::types::Duration::from_secs({m_digital}),\n\
         \x20           release_shipping: capita_core::types::Duration::from_secs({m_shipping}),\n\
         \x20           max_hold: capita_core::types::Duration::from_secs({m_hold}),\n\
         \x20           keep_ended: capita_core::types::Duration::from_secs({m_keep}),\n\
         \x20       }};\n\
         \x20   /// The ladder of sellers (`market.seller.*`).\n\
         \x20   pub const MARKET_SELLER: capita_goods::sanction::Ladder =\n\
         \x20       capita_goods::sanction::Ladder {{\n\
         \x20           ban_months: {m_months},\n\
         \x20           reset_after: capita_core::types::Duration::from_secs({m_reset}),\n\
         \x20       }};\n\
         \x20   /// Whether somebody without an ID may sell in the 1-cent corner\n\
         \x20   /// (`market.corner.without_id`).\n\
         \x20   pub const MARKET_CORNER_WITHOUT_ID: bool = {c_without};\n\
         \x20   /// The 1-cent corner (`market.corner.*`).\n\
         \x20   pub const MARKET_CORNER: capita_goods::corner::CornerParams =\n\
         \x20       capita_goods::corner::CornerParams {{\n\
         \x20           places: {c_places},\n\
         \x20           most: {c_most},\n\
         \x20           step: capita_core::types::Amount::from_cents({c_step}),\n\
         \x20           show_id_within: capita_core::types::Duration::from_secs({c_within}),\n\
         \x20           needs_email: {c_email},\n\
         \x20       }};\n\
         \n\
         \x20   /// The goods rules (`[goods]`) as parameters of `capita-goods`.\n\
         \x20   /// Checked when this crate was built: never `None`.\n\
         \x20   #[must_use]\n\
         \x20   pub fn goods() -> Option<capita_goods::GoodsParams> {{\n\
         \x20       Some(capita_goods::GoodsParams {{\n\
         \x20           ban_months: {g_ban},\n\
         \x20           reset_after: capita_core::types::Duration::from_secs({g_reset}),\n\
         \x20           compensation_factor: {g_comp},\n\
         \x20           finder_reward_factor: {g_finder},\n\
         \x20           max_downloads: {g_dl},\n\
         \x20           answer_time: capita_core::types::Duration::from_secs({g_answer}),\n\
         \x20           earnings_hold: capita_core::types::Duration::from_secs({g_hold}),\n\
         \x20           match_threshold: capita_core::types::Share::from_ppm({g_match}).ok()?,\n\
         \x20           image_threshold: capita_core::types::Share::from_ppm({g_image}).ok()?,\n\
         \x20           check_within: capita_core::types::Duration::from_secs({g_check}),\n\
         \x20           open_offers: {g_offers},\n\
         \x20           reports: {g_reports},\n\
         \x20           open_reports: {g_open_reports},\n\
         \x20           wrong_reports: {g_wrong_reports},\n\
         \x20           report_again: capita_core::types::Duration::from_secs({g_report_again}),\n\
         \x20           late_objection: capita_core::types::Duration::from_secs({g_late_objection}),\n\
         \x20           packages: {g_packages},\n\
         \x20           gift: {g_gift},\n\
         \x20           resale: {g_resale},\n\
         \x20       }})\n\
         \x20   }}\n\
         \n\
         \x20   /// The monetary rules as parameters of the core, in force from the\n\
         \x20   /// start of time. Checked when this crate was built: never `None`.\n\
         \x20   #[must_use]\n\
         \x20   pub fn params() -> Option<capita_core::params::Params> {{\n\
         {params}\
         \x20   }}\n\
         }}\n",
        name = set.set.name,
        title = set.set.title,
        diary = set.set.diary,
        module = module_name(&set.set.name),
        membership = set.identity.membership_period.value.0.secs(),
        longest = set.longest_claim().secs(),
        renew = set.identity.renew_window.value.0.secs(),
        basis = set.identity.person_key_basis.value.as_str(),
        age = set.identity.minimum_age.value,
        delay = set.identity.key_move_delay.value.0.secs(),
        top_level = set.top_level(),
        price = set.verification.price_eur.value.0.cents(),
        document_level = set.verification.document_level.value,
        own_check = set.children.own_check_from_age.value,
        parent_check = set.children.parent_check_until_age.value,
        children = set.children.max_per_year.value,
        kids_hold = set.issuance.kids.hold_until_age.value,
        helper_term = set.helpers.term.value.0.secs(),
        vouched_per_day = set.helpers.vouched_per_day.value,
        vouching_on = set.vouching.on.value,
        vouchers = set.vouching.vouchers.value,
        vouch_per_year = set.vouching.per_year.value,
        vouch_within = set.vouching.within.value.0.secs(),
        card_on = set.card.on.value,
        card_members = set.card.carrier.value == CardCarrier::Member,
        card_limit = set.card.daily_limit.value.0.cents(),
        card_signed = set.card.signed_for.value.0.secs(),
        door_open = set.door.open.value,
        rate = set.door.capita_per_euro.value.0.cents(),
        max_payment = set.door.max_payment_eur.value.0.cents(),
        max_keys = u32::from(set.keys.max_keys.value),
        home_delay = set.keys.home_delay.value.0.secs(),
        person_per_day = set.spam.person_per_day.value,
        new_key_per_day = set.spam.new_key_per_day.value,
        new_keys_per_block = set.spam.new_keys_per_block.value,
        params = params_source(&params),
        g_ban = goods.ban_months,
        g_reset = goods.reset_after.secs(),
        g_comp = goods.compensation_factor,
        g_finder = goods.finder_reward_factor,
        g_dl = goods.max_downloads,
        g_answer = goods.answer_time.secs(),
        g_hold = goods.earnings_hold.secs(),
        g_match = goods.match_threshold.ppm(),
        g_image = goods.image_threshold.ppm(),
        g_check = goods.check_within.secs(),
        g_offers = goods.open_offers,
        g_reports = goods.reports,
        g_open_reports = goods.open_reports,
        g_wrong_reports = goods.wrong_reports,
        g_report_again = goods.report_again.secs(),
        g_late_objection = goods.late_objection.secs(),
        g_packages = goods.packages,
        g_gift = goods.gift,
        g_resale = goods.resale,
        v_proof = set.voting.proof_system.value,
        v_count = set.voting.count_method.value,
        v_depth = set.voting.census_depth.value,
        v_again = set.voting.join_again.value.0.secs(),
        v_trustees = set.voting.trustees.value,
        v_threshold = set.voting.threshold.value,
        v_options = set.voting.max_options.value,
        v_min = set.voting.min_duration.value.0.secs(),
        v_max = set.voting.max_duration.value.0.secs(),
        v_window = set.voting.count_window.value.0.secs(),
        v_step = set.voting.council_step.value.0.secs(),
        v_revotes = set.voting.max_revotes.value,
        v_per_block = set.voting.ballots_per_block.value,
        v_reencrypt = set.voting.reencrypt_per_block.value,
        v_text = set.voting.max_text.value,
        v_delay = set.voting.send_delay.value.0.secs(),
        p_on = set.petition.on.value,
        p_share = set.petition.signatures.value.0.ppm(),
        p_fewest = set.petition.fewest_signatures.value,
        p_pause = set.petition.topic_pause.value.0.secs(),
        p_roll = set.petition.roll_every.value.0.secs(),
        p_collect = set.petition.collect.value.0.secs(),
        p_companions = set.petition.companions.value.0.secs(),
        p_discussion = set.petition.discussion.value.0.secs(),
        p_report = set.petition.report.value.0.secs(),
        p_ordinary_report = set.petition.report_ordinary.value.0.secs(),
        p_proposal = set.petition.proposal.value.0.secs(),
        p_answer = set.petition.answer_max.value.0.secs(),
        p_vote = set.petition.vote.value.0.secs(),
        p_quorum = set.petition.quorum.value.0.ppm(),
        p_votes = set.petition.fewest_votes.value,
        p_majority = set.petition.core_majority.value.0.ppm(),
        p_title = set.petition.max_title.value,
        p_per_block = set.petition.per_block.value,
        p_topics = set
            .topics()
            .map(|(id, core)| format!("({id:?}, {core})"))
            .collect::<Vec<_>>()
            .join(", "),
        f_share = set.funnel.pass_share.value.0.ppm(),
        f_within = set.funnel.pass_within.value.0.secs(),
        f_notice = set.funnel.notice_from.value,
        k_for = set.kudos.reserve_for.value.0.secs(),
        k_open = set.kudos.max_open.value,
        h_fewest = set.holders.fewest.value,
        h_notice = set.holders.notice.value.0.secs(),
        h_open = set.holders.plan_open.value.0.secs(),
        ra_on = set.ratings.on.value,
        ra_kinds = set.ratings.kinds.value.len(),
        ra_period = set.ratings.period.value.0.secs(),
        ra_row = set.ratings.per_row.value,
        ra_people = set.ratings.fewest_people.value,
        ra_block = set.ratings.per_block.value,
        // Four years are 1461 days.
        close_after = if set.accounts.closes.value {
            set.accounts.closes_after_years.value.saturating_mul(1_461) / 4
        } else {
            0
        },
        de_on = set.deciders.on.value,
        de_from = set.deciders.jury_from.value,
        de_seats = set.deciders.jury_seats.value,
        de_answer = set.deciders.answer_within.value.0.secs(),
        de_wait = set.deciders.wait_for_lot.value.0.secs(),
        de_count = set.deciders.count_within.value.0.secs(),
        de_redraws = set.deciders.redraws.value,
        de_secrets = set.deciders.fewest_secrets.value,
        de_draws = set.deciders.draws_per_shift.value,
        de_open = set.deciders.open_per_person.value,
        r_signers = set
            .release
            .signers
            .value
            .iter()
            .map(|key| {
                // Checked with the rules: 64 hexadecimal digits.
                let bytes: Vec<String> = key
                    .as_bytes()
                    .chunks(2)
                    .map(|b| format!("0x{}", String::from_utf8_lossy(b)))
                    .collect();
                format!("[{}]", bytes.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", "),
        r_needed = set.release.needed.value,
        m_open = set.market.open.value,
        m_count = set.market.count_sales.value,
        m_send = set.market.escrow.send_within.value.0.secs(),
        m_digital = set.market.escrow.release_digital.value.0.secs(),
        m_shipping = set.market.escrow.release_shipping.value.0.secs(),
        m_hold = set.market.escrow.max_hold.value.0.secs(),
        m_keep = set.market.escrow.keep_ended.value.0.secs(),
        c_without = set.market.corner.without_id.value,
        c_places = set.market.corner.places.value,
        c_most = set.market.corner.most.value,
        c_step = set.market.corner.step.value.0.cents(),
        c_within = set.market.corner.show_id_within.value.0.secs(),
        c_email = set.market.corner.needs_email.value,
        m_months = set.market.seller.ban_months.value,
        m_reset = set.market.seller.reset_after.value.0.secs(),
    );
    written.map_err(|e| Error(e.to_string()))?;
    Ok(out)
}

/// All rule sets as one source file: a module each, the list of their
/// names, and the parameters by name.
pub fn library(sets: &[RuleSet]) -> Result<String, Error> {
    let mut out =
        String::from("// Generated from the files of `rules/`. Do not edit: edit those.\n\n");
    let mut names = String::new();
    let mut arms = String::new();
    for (i, set) in sets.iter().enumerate() {
        let name = &set.set.name;
        if sets
            .iter()
            .skip(i.saturating_add(1))
            .any(|s| &s.set.name == name)
        {
            return Err(Error(format!("two rule sets are named \"{name}\"")));
        }
        out.push_str(&module(set)?);
        out.push('\n');
        names.push_str(&format!("{name:?}, "));
        arms.push_str(&format!(
            "        {name:?} => {}::params(),\n",
            module_name(name)
        ));
    }
    out.push_str(&format!(
        "/// Names of all rule sets.\n\
         pub const SETS: &[&str] = &[{names}];\n\
         \n\
         /// The monetary rules of the rule set `name`.\n\
         #[must_use]\n\
         pub fn params_of(name: &str) -> Option<capita_core::params::Params> {{\n\
         \x20   match name {{\n\
         {arms}\
         \x20       _ => None,\n\
         \x20   }}\n\
         }}\n"
    ));
    Ok(out)
}
