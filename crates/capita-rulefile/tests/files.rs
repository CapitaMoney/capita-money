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

//! What the reader makes of good and bad input, and whether the rules files
//! of this repository are valid.
//!
//! Values are expected only from `tests/fixture.toml`, a file with fixed
//! numbers: a change of the rules must not break a test.

#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};

use capita_core::params::YearlyCap;
use capita_core::types::{Amount, CountryCode, Duration, Factor, Share};
use capita_rulefile::units::{CapValue, Money, Multiplier, Percent, Ratio, Span};
use capita_rulefile::{codegen, RuleSet, Status};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn file(name: &str) -> String {
    std::fs::read_to_string(root().join("rules").join(name)).unwrap()
}

fn alpha() -> RuleSet {
    RuleSet::from_toml(&file("alpha.toml")).unwrap()
}

const FIXTURE: &str = include_str!("fixture.toml");

fn fixture() -> RuleSet {
    RuleSet::from_toml(FIXTURE).unwrap()
}

/// The fixture with `from` replaced by `to` (which must occur).
fn fixture_with(from: &str, to: &str) -> Result<RuleSet, String> {
    assert!(FIXTURE.contains(from), "the fixture has no {from:?}");
    RuleSet::from_toml(&FIXTURE.replacen(from, to, 1)).map_err(|e| e.0)
}

#[test]
fn money_is_read_to_the_cent() {
    let cents = |text: &str| text.parse::<Money>().map(|m| m.0.cents());
    assert_eq!(cents("1.00"), Ok(100));
    assert_eq!(cents("10"), Ok(1_000));
    assert_eq!(cents("0.5"), Ok(50));
    assert_eq!(cents("1_000_000.00"), Ok(100_000_000));
    for wrong in [
        "", "1.005", "-1.00", "1,00", "1.", ".5", "_1", "1 Capita", "ten",
    ] {
        assert!(cents(wrong).is_err(), "{wrong:?} was read as money");
    }
    assert_eq!(Money(Amount::from_cents(1_005)).to_string(), "10.05");
}

#[test]
fn time_is_read_in_the_units_of_the_core() {
    let secs = |text: &str| text.parse::<Span>().map(|s| s.0.secs());
    assert_eq!(secs("off"), Ok(0));
    assert_eq!(secs("90 seconds"), Ok(90));
    assert_eq!(secs("1 minute"), Ok(60));
    assert_eq!(secs("14 days"), Ok(14 * 86_400));
    assert_eq!(secs("1 month"), Ok(Duration::MONTH.secs()));
    assert_eq!(secs("2 years"), Ok(2 * Duration::YEAR.secs()));
    for wrong in [
        "",
        "14",
        "days",
        "1.5 days",
        "14 days ago",
        "3 fortnights",
        "0",
    ] {
        assert!(secs(wrong).is_err(), "{wrong:?} was read as time");
    }
    assert!(secs("999999999999999 years").is_err());
    for text in [
        "off",
        "90 seconds",
        "1 minute",
        "3 days",
        "2 weeks",
        "365 days",
        "1 month",
        "2 years",
    ] {
        assert_eq!(text.parse::<Span>().unwrap().to_string(), text);
    }
}

#[test]
fn shares_are_read_to_parts_per_million() {
    let ppm = |text: &str| text.parse::<Percent>().map(|p| p.0.ppm());
    assert_eq!(ppm("off"), Ok(0));
    assert_eq!(ppm("50 %"), Ok(500_000));
    assert_eq!(ppm("50%"), Ok(500_000));
    assert_eq!(ppm("0.5 %"), Ok(5_000));
    assert_eq!(ppm("0.0001 %"), Ok(1));
    assert_eq!(ppm("100 %"), Ok(Share::ONE.ppm()));
    for wrong in ["", "50", "101 %", "0.00001 %", "-5 %", "half"] {
        assert!(ppm(wrong).is_err(), "{wrong:?} was read as a share");
    }
    for text in ["off", "50 %", "0.5 %", "0.0001 %", "100 %"] {
        assert_eq!(text.parse::<Percent>().unwrap().to_string(), text);
    }
}

#[test]
fn every_rules_file_of_the_repository_is_valid_and_named_after_its_set() {
    let mut seen = 0;
    for entry in std::fs::read_dir(root().join("rules")).unwrap() {
        let path = entry.unwrap().path();
        // app.toml is no rule set: it says how the app is laid out (ADR 0180).
        if path.extension().is_some_and(|ext| ext == "toml") && !path.ends_with("app.toml") {
            let set = RuleSet::from_toml(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(
                path.file_stem().unwrap().to_str(),
                Some(set.set.name.as_str())
            );
            set.params().unwrap().validate().unwrap();
            seen += 1;
        }
    }
    assert!(seen >= 2);
}

#[test]
fn a_file_becomes_the_parameters_of_the_core() {
    let set = fixture();
    let p = set.params().unwrap();
    assert_eq!(p.version.0, 1);
    assert_eq!(p.ladder.len(), 2);
    assert!(p.ladder[0].rate.is_zero());
    assert_eq!(p.ladder[1].rate.amount(), Amount::from_cents(1_000));
    assert_eq!(p.ladder[1].rate.per(), Duration::MONTH);
    let i = &p.issuance;
    assert_eq!(i.min_level.0, 1);
    assert_eq!(i.age_group.working_from_age, 18);
    assert_eq!(i.age_group.pension_from_age, 67);
    assert_eq!(i.age_group.kids.group_weight, Factor::from_ppm(500_000));
    assert_eq!(i.age_group.kids.age_lid, None);
    assert_eq!(i.age_group.kids.yearly_cap, YearlyCap::Gni);
    assert_eq!(i.age_group.working.age_lid, Some(15));
    assert_eq!(i.age_group.working.group_weight, Factor::ONE);
    assert_eq!(
        i.age_group.working.yearly_cap,
        YearlyCap::Lowered(Amount::from_cents(12_000))
    );
    assert_eq!(
        i.age_group.pension.group_weight,
        Factor::from_ppm(2_000_000)
    );
    assert_eq!(i.gni.default, Amount::from_cents(30_000));
    // The table is read only with the file (`RuleSet::read`).
    assert!(i.gni.by_country.is_empty());
    assert_eq!(i.baseline.step, Amount::from_cents(5));
    assert_eq!(i.baseline.backing_target, Factor::from_ppm(2_000_000));
    assert_eq!(i.payout_ceiling.start, Amount::from_cents(100));
    assert_eq!(i.payout_ceiling.max, Amount::from_cents(300));
    assert_eq!(i.payout_ceiling.hold_days, 365);
    assert_eq!(i.welcome.seed, Amount::from_cents(200));
    assert_eq!(p.claim_window.secs(), 14 * 86_400);
    assert_eq!(p.caps.global_cap, Amount::from_cents(100_000_000));
    assert_eq!(p.loans.repayment_share.ppm(), 500_000);
    assert!(p.demurrage.rate.is_zero() && p.ripening.is_zero() && p.caps.ramp.is_zero());
    assert!(p.caps.by_country.is_empty() && p.sponsor_keys.is_empty());
    assert_eq!(set.top_level(), 2);
    assert_eq!(set.identity.membership_period.value.0.secs(), 365 * 86_400);
    assert_eq!(set.verification.price_eur.value.0.cents(), 100);
    assert_eq!(
        set.identity.person_key_basis.value,
        capita_rulefile::PersonKeyBasis::NameBirthdate
    );
    assert_eq!(set.identity.minimum_age.value, 0);
    assert_eq!(set.identity.key_move_delay.value.0.secs(), 7 * 86_400);
    assert!(!set.identity.face_dedup.value);
    assert_eq!(set.issuance.welcome.seed.status, Status::Example);
}

#[test]
fn caps_per_country_are_read() {
    let with_country = "[[caps.country]]\ncountry = \"BI\"\ngni_per_capita = \"230.00\"\n\
        share = \"20 %\"\nstatus = \"example\"\nsource = \"A3\"\nnote = \"n\"\n\n[lending.max_credit_line]";
    let set = fixture_with("[lending.max_credit_line]", with_country).unwrap();
    let p = set.params().unwrap();
    assert_eq!(p.caps.by_country.len(), 1);
    assert_eq!(p.caps.by_country[0].country.0, *b"BI");
    assert_eq!(p.caps.by_country[0].pct.ppm(), 200_000);
    let source = codegen::module(&set).unwrap();
    assert!(source.contains("CountryCode([66, 73])"));
    let problem = fixture_with(
        "[lending.max_credit_line]",
        &with_country.replace("BI", "Burundi"),
    );
    assert!(problem.unwrap_err().contains("two capital letters"));
}

const TABLE: &str = "# a comment\ncountry,gni_per_person,year,name\n\
    IN,2760,2025,India\nBI,240,2025,Burundi\n\nKR,36000,2024,\"Korea, Rep.\"\n";

#[test]
fn the_gni_table_is_read() {
    let set = fixture().with_gni_table(TABLE).unwrap();
    let p = set.params().unwrap();
    let gni = &p.issuance.gni;
    assert_eq!(gni.by_country.len(), 3);
    assert_eq!(gni.by_country[0].country.0, *b"IN");
    assert_eq!(
        gni.by_country[0].gni_per_person,
        Amount::from_cents(276_000)
    );
    assert_eq!(gni.by_country[2].year, 2024);
    assert_eq!(set.gni_table[2].name, "\"Korea, Rep.\"");
    assert_eq!(
        gni.of(Some(CountryCode(*b"BI"))),
        Amount::from_cents(24_000)
    );
    assert_eq!(gni.of(None), Amount::from_cents(30_000));
    let source = codegen::module(&set).unwrap();
    assert!(source.contains("CountryGni"));
    assert!(source.contains("CountryCode([73, 78])"));
    assert!(set
        .lines()
        .iter()
        .any(|l| l.path == "issuance.gni.table" && l.value == "gni.csv (3 countries, 2024–2025)"));
    let wrong = |table: &str| fixture().with_gni_table(table).unwrap_err().0;
    assert!(wrong("IN,2760,2025,India\n").contains("the first line must be"));
    let header = "country,gni_per_person,year,name\n";
    assert!(wrong(&format!("{header}India,2760,2025,India\n")).contains("two capital letters"));
    assert!(
        wrong(&format!("{header}IN,2760,2025,a\nIN,1,2025,b\n")).contains("country listed twice")
    );
    assert!(wrong(&format!("{header}IN,2760,last year,a\n")).contains("line 2"));
    assert!(wrong(&format!("{header}IN,2760\n")).contains("four fields"));
    assert!(wrong(&format!("{header}IN,lots,2025,a\n")).contains("not an amount"));
}

#[test]
fn the_gni_table_of_the_repository_is_read_with_its_rules() {
    let set = RuleSet::read(&root().join("rules").join("alpha.toml")).unwrap();
    let gni = set.params().unwrap().issuance.gni;
    assert!(gni.by_country.len() > 150, "{}", gni.by_country.len());
    // The lowest in the world is the default (owner O32).
    let lowest = gni
        .by_country
        .iter()
        .map(|c| c.gni_per_person)
        .min()
        .unwrap();
    assert_eq!(lowest, gni.default);
    assert_eq!(gni.of(Some(CountryCode(*b"BI"))), gni.default);
    // A table the file does not name in the form asked for.
    let problem = fixture_with("value = \"gni.csv\"", "value = \"../gni.csv\"").unwrap_err();
    assert!(problem.contains("issuance.gni.table"), "{problem}");
}

#[test]
fn schedule_units_are_read_as_written() {
    for text in ["1", "0.5", "2", "1.2345"] {
        assert_eq!(text.parse::<Multiplier>().unwrap().to_string(), text);
    }
    assert_eq!(
        "1.5".parse::<Multiplier>().unwrap().0,
        Factor::from_ppm(1_500_000)
    );
    assert!("1.23456".parse::<Multiplier>().is_err());
    assert!("x2".parse::<Multiplier>().is_err());
    for text in ["100 %", "50 %", "200 %", "0.5 %"] {
        assert_eq!(text.parse::<Ratio>().unwrap().to_string(), text);
    }
    assert_eq!("100 %".parse::<Ratio>().unwrap().0, Factor::ONE);
    assert!("100".parse::<Ratio>().is_err());
    assert_eq!("gni".parse::<CapValue>().unwrap(), CapValue::Gni);
    assert_eq!(
        "120.00".parse::<CapValue>().unwrap(),
        CapValue::Lowered(Amount::from_cents(12_000))
    );
    assert_eq!(CapValue::Gni.to_string(), "gni");
    assert!("lots".parse::<CapValue>().is_err());
}

#[test]
fn a_formula_is_picked_by_name() {
    use capita_core::issuance::policy::ReleasePolicy;
    // The names of the file reach the chain parameters.
    let set = fixture_with(
        "[issuance.release.policy]\nvalue = \"lowest-of-hold-days\"",
        "[issuance.release.policy]\nvalue = \"straight-baseline\"",
    )
    .unwrap();
    let p = set.params().unwrap().issuance.policy;
    assert_eq!(p.release, ReleasePolicy::StraightBaseline);
    let line = set
        .lines()
        .into_iter()
        .find(|l| l.path == "issuance.release.policy")
        .unwrap();
    assert_eq!(line.value, "straight-baseline");
    // An unknown name says which names there are.
    let problem = fixture_with(
        "[issuance.payout.policy]\nvalue = \"age-weight\"",
        "[issuance.payout.policy]\nvalue = \"age-wieght\"",
    )
    .unwrap_err();
    assert!(problem.contains("issuance.payout.policy"), "{problem}");
    assert!(problem.contains("\"flat-per-person\""), "{problem}");
    // Formulas the owner dropped are no names any more: the digi-pot
    // (O56) is an unknown distribution, the recruit commission (O93) an
    // unknown entry.
    let problem = fixture_with(
        "[issuance.distribution.policy]\nvalue = \"members-and-expected\"",
        "[issuance.distribution.policy]\nvalue = \"digi-pot\"",
    )
    .unwrap_err();
    assert!(problem.contains("\"verified-only\""), "{problem}");
    let problem = fixture_with(
        "[issuance.release.policy]\nvalue = \"lowest-of-hold-days\"",
        "[issuance.recruit_commission.policy]\nvalue = \"none\"\nstatus = \"example\"\n\
         source = \"fixture\"\nnote = \"Fixture.\"\n\n\
         [issuance.release.policy]\nvalue = \"lowest-of-hold-days\"",
    )
    .unwrap_err();
    assert!(problem.contains("recruit_commission"), "{problem}");
    // The step date of the age ladder: a day every year has.
    for bad in ["02-29", "13-01", "1-1", "new year"] {
        fixture_with(
            "[issuance.dose.step_date]\nvalue = \"01-01\"",
            &format!("[issuance.dose.step_date]\nvalue = \"{bad}\""),
        )
        .unwrap_err();
    }
    // money_target_months: 1 to 12.
    let problem = fixture_with(
        "[issuance.backing.money_target_months]\nvalue = 2",
        "[issuance.backing.money_target_months]\nvalue = 13",
    )
    .unwrap_err();
    assert!(problem.contains("money target months"), "{problem}");
}

#[test]
fn the_payout_schedule_needs_a_verified_person() {
    let problem = fixture_with(
        "value = 1\nstatus = \"example\"\nsource = \"fixture\"\nnote = \"Level needed",
        "value = 0\nstatus = \"example\"\nsource = \"fixture\"\nnote = \"Level needed",
    )
    .unwrap_err();
    assert!(problem.contains("issuance.min_level"), "{problem}");
    // The level of the payout schedule counts for the highest level of the set.
    let set = fixture_with(
        "value = 1\nstatus = \"example\"\nsource = \"fixture\"\nnote = \"Level needed",
        "value = 3\nstatus = \"example\"\nsource = \"fixture\"\nnote = \"Level needed",
    )
    .unwrap();
    assert_eq!(set.top_level(), 3);
}

#[test]
fn the_register_names_files_that_exist() {
    let set = alpha();
    assert!(!set.register.is_empty());
    for entry in &set.register {
        for path in &entry.code {
            assert!(
                root().join(path).is_file(),
                "register \"{}\" names {path}, which is no file",
                entry.id
            );
        }
    }
}

/// The rules of a file: every table with a `status`.
fn rules_in(value: &toml::Value) -> usize {
    match value {
        toml::Value::Table(table) => {
            let own = usize::from(table.contains_key("status"));
            table.values().map(rules_in).chain([own]).sum()
        }
        toml::Value::Array(list) => list.iter().map(rules_in).sum(),
        _ => 0,
    }
}

#[test]
fn the_overview_lists_every_rule_with_its_status() {
    let set = fixture();
    let lines = set.lines();
    // Counted in the file, not by hand: two changes that each raised a
    // number written here fitted together and were wrong.
    let file: toml::Table = FIXTURE.parse().unwrap();
    assert_eq!(lines.len(), rules_in(&toml::Value::Table(file)));
    let line = |path: &str| lines.iter().find(|l| l.path == path).unwrap();
    assert_eq!(line("chat.messages_per_day").value, "500");
    assert_eq!(line("issuance.claim_window").value, "2 weeks");
    assert_eq!(line("issuance.min_level").value, "1");
    assert_eq!(line("issuance.new_member_hold_days").value, "7");
    assert_eq!(line("issuance.dose.step_date").value, "01-01");
    assert_eq!(line("issuance.dose.empty_rise_above").value, "33.3333 %");
    assert_eq!(line("issuance.age_group.kids.group_weight").value, "0.5");
    assert_eq!(line("issuance.age_group.working.age_lid").value, "15");
    assert_eq!(
        line("issuance.age_group.working.yearly_cap").value,
        "120.00"
    );
    assert_eq!(line("issuance.age_group.pension.yearly_cap").value, "gni");
    assert_eq!(line("issuance.gni.table").value, "gni.csv (not read)");
    assert_eq!(line("issuance.baseline.backing_target").value, "200 %");
    assert_eq!(line("issuance.payout_ceiling.hold_days").value, "365");
    assert_eq!(line("issuance.welcome.seed").value, "2.00");
    assert_eq!(line("identity.membership_period").value, "365 days");
    assert_eq!(line("identity.claim_min").value, "90 days");
    assert_eq!(line("identity.renew_window").value, "30 days");
    assert_eq!(line("verification.price_eur").value, "1.00");
    assert_eq!(line("verification.document_level").value, "2");
    assert_eq!(line("children.level").value, "1");
    assert_eq!(line("children.own_check_from_age").value, "14");
    assert_eq!(line("children.parent_check_until_age").value, "18");
    assert_eq!(line("children.max_per_year").value, "10");
    assert_eq!(line("issuance.kids.hold_until_age").value, "0");
    assert_eq!(line("verification.sessions_per_day").value, "5");
    assert_eq!(line("verification.trust_list_max_age").value, "5 weeks");
    assert_eq!(line("verification.queue_wait").value, "1 week");
    assert_eq!(line("verification.queue_most").value, "500");
    assert_eq!(set.longest_claim().secs(), (90 + 368) * 86_400);
    assert_eq!(line("identity.face_dedup").value, "false");
    assert_eq!(line("identity.face_dedup_same_person").value, "50 %");
    assert_eq!(line("demurrage.rate").value, "off");
    assert_eq!(line("door.max_payment_eur").value, "100.00");
    assert_eq!(line("spam.person_per_day").value, "100");
    assert_eq!(line("spam.new_key_per_day").value, "5");
    assert_eq!(line("spam.new_keys_per_block").value, "10");
    assert_eq!(line("lending.repayment_share").status, Status::Example);
    assert_eq!(line("goods.ban_months").value, "1");
    assert_eq!(line("goods.reset_after").value, "2 years");
    assert_eq!(line("goods.match_threshold").value, "50 %");
    assert_eq!(line("goods.gift").value, "false");
    assert_eq!(line("voting.proof_system").value, "groth16-bn254-poseidon");
    assert_eq!(line("voting.threshold").value, "3");
    assert_eq!(line("voting.send_delay").value, "10 minutes");
    assert_eq!(line("voting.face_check").value, "true");
    assert_eq!(line("voting.face_fresh").value, "15 minutes");
    assert_eq!(line("voting.revote_hint_within").value, "50 %");
    assert_eq!(line("voting.safe_pin").value, "true");
    assert_eq!(line("voting.pin_digits").value, "4");
    assert_eq!(line("voting.pin_tries").value, "5");
    assert_eq!(line("voting.pin_wait").value, "15 minutes");
    assert_eq!(line("voting.council_step").value, "3 days");
    assert_eq!(line("voting.join_again").value, "1 day");
    assert_eq!(line("petition.on").value, "false");
    assert_eq!(line("petition.signatures").value, "2 %");
    assert_eq!(line("petition.fewest_signatures").value, "20");
    assert_eq!(line("petition.core_majority").value, "75 %");
    assert_eq!(line("ratings.on").value, "false");
    assert_eq!(line("ratings.period").value, "30 days");
    assert_eq!(line("ratings.per_row").value, "20");
    let topics: Vec<_> = set.topics().collect();
    assert!(topics.contains(&("digital-goods-first", false)));
    assert!(topics.contains(&("residence-proof", true)));
    assert_eq!(topics.last(), Some(&("new", true)));
    assert_eq!(line("ondevice.policy").value, "phone");
    assert_eq!(line("ondevice.same_person").value, "36.3 %");
    assert_eq!(line("ondevice.blink").value, "true");
    assert_eq!(line("ondevice.passive").value, "depth");
    assert_eq!(line("ondevice.spot_check_one_in").value, "50");
    assert_eq!(line("keyshare.threshold").value, "3");
    assert_eq!(line("keyshare.per_client_per_day").value, "2000");
    assert_eq!(line("content.page_bytes").value, "65536");
    assert!(line("content.mirrors").value.contains("\"content/\""));
    assert_eq!(line("funnel.pass_share").value, "90 %");
    assert_eq!(line("funnel.notice_from").value, "10");
    assert_eq!(line("kudos.reserve_for").value, "90 days");
    assert_eq!(line("kudos.max_open").value, "20");
    assert_eq!(line("market.open").value, "false");
    assert_eq!(line("market.escrow.max_hold").value, "60 days");
    assert_eq!(line("market.seller.ban_months").value, "3");
    assert_eq!(line("market.corner.without_id").value, "false");
    assert_eq!(line("market.corner.show_id_within").value, "60 days");
    assert_eq!(line("market.corner.seller_file_bytes").value, "500000000");
    assert_eq!(line("market.tickets.off_within").value, "2 weeks");
    assert_eq!(line("market.tickets.price").value, "0.10");
    assert_eq!(line("formats.sound.listen_kbps").value, "96");
}

#[test]
fn the_on_device_check_and_the_shared_key_are_read() {
    let set = alpha();
    let o = &set.ondevice;
    assert_eq!(o.policy.value, capita_rulefile::FacePolicy::Phone);
    assert_eq!(o.same_person.value.0.ppm(), 363_000);
    assert_eq!(o.moves.value, 2);
    assert!(o.blink.value);
    assert_eq!(o.blink_share.value.0.ppm(), 600_000);
    assert_eq!(o.passive.value, capita_rulefile::PassiveCheck::Depth);
    assert_eq!(o.depth_min.value.0.ppm(), 40_000);
    assert_eq!(o.tries.value, 3);
    assert_eq!(o.spot_check_one_in.value, 0);
    assert_eq!(set.keyshare.holders.value, 5);
    assert_eq!(set.keyshare.threshold.value, 3);
    assert_eq!(set.keyshare.per_client_per_day.value, 2000);
}

#[test]
fn the_goods_rules_become_the_parameters_of_capita_goods() {
    let g = alpha().goods.params().unwrap();
    assert_eq!(g.ban_months, 1);
    assert_eq!(g.compensation_factor, 1);
    assert_eq!(g.max_downloads, 8);
    assert_eq!(g.match_threshold.ppm(), 500_000);
    assert!(!g.gift && !g.resale);
    for (from, to, why) in [
        (
            "[goods.ban_months]\nvalue = 1",
            "[goods.ban_months]\nvalue = 0",
            "ban_months",
        ),
        (
            "[goods.max_downloads]\nvalue = 8",
            "[goods.max_downloads]\nvalue = 0",
            "max_downloads",
        ),
        (
            "[goods.resale]\nvalue = false",
            "[goods.resale]\nvalue = true",
            "resale needs gift",
        ),
        (
            "[goods.reset_after]\nvalue = \"2 years\"",
            "[goods.reset_after]\nvalue = \"off\"",
            "reset_after",
        ),
    ] {
        let e = fixture_with(from, to).unwrap_err();
        assert!(e.contains("goods") && e.contains(why), "{e}");
    }
}

#[test]
fn a_wrong_value_is_refused_with_the_name_of_the_rule() {
    let problem = fixture_with("value = \"14 days\"", "value = \"14 dys\"").unwrap_err();
    assert!(problem.contains("not a span of time"), "{problem}");
    assert!(problem.contains("14 dys"), "{problem}");

    let problem = fixture_with("value = \"50 %\"", "value = \"150 %\"").unwrap_err();
    assert!(problem.contains("not a share"), "{problem}");

    let problem = fixture_with("status = \"decided\"", "status = \"maybe\"").unwrap_err();
    assert!(problem.contains("maybe"), "{problem}");

    // a key the reader does not know: a typing error must not pass silently
    let problem = fixture_with("[issuance.ripening]", "[issuance.ripning]").unwrap_err();
    assert!(problem.contains("ripning"), "{problem}");
}

#[test]
fn rules_that_do_not_fit_together_are_refused() {
    // the secret ballot: nobody counts alone, an unknown part is refused
    let problem = fixture_with(
        "[voting.threshold]\nvalue = 3",
        "[voting.threshold]\nvalue = 1",
    )
    .unwrap_err();
    assert!(problem.contains("voting.threshold"), "{problem}");
    let problem = fixture_with(
        "[voting.threshold]\nvalue = 3",
        "[voting.threshold]\nvalue = 6",
    )
    .unwrap_err();
    assert!(problem.contains("voting.threshold"), "{problem}");
    let problem = fixture_with("\"homomorphic-elgamal\"", "\"mixnet\"").unwrap_err();
    assert!(problem.contains("voting.count_method"), "{problem}");

    // the on-device check: face dedup works on the phone (A9) and on the
    // server; its threshold in range; no holder alone; numbers in their
    // ranges; an unknown place is refused
    fixture_with(
        "[identity.face_dedup]\nvalue = false",
        "[identity.face_dedup]\nvalue = true",
    )
    .unwrap();
    for wrong in ["5 %", "99.5 %"] {
        let problem = fixture_with(
            "[identity.face_dedup_same_person]\nvalue = \"50 %\"",
            &format!("[identity.face_dedup_same_person]\nvalue = \"{wrong}\""),
        )
        .unwrap_err();
        assert!(
            problem.contains("identity.face_dedup_same_person"),
            "{problem}"
        );
    }
    let both = FIXTURE
        .replace(
            "[identity.face_dedup]\nvalue = false",
            "[identity.face_dedup]\nvalue = true",
        )
        .replace(
            "[ondevice.policy]\nvalue = \"phone\"",
            "[ondevice.policy]\nvalue = \"server\"",
        );
    RuleSet::from_toml(&both).unwrap();
    for (from, to, rule) in [
        (
            "[funnel.pass_share]\nvalue = \"90 %\"",
            "[funnel.pass_share]\nvalue = \"50 %\"",
            "funnel.pass_share",
        ),
        (
            "[petition.companions]\nvalue = \"45 days\"",
            "[petition.companions]\nvalue = \"100 days\"",
            "petition.companions",
        ),
        (
            "[petition.roll_every]\nvalue = \"30 days\"",
            "[petition.roll_every]\nvalue = \"1 day\"",
            "petition.roll_every",
        ),
        (
            "[ratings.kinds]\nvalue = [\"helpful\"",
            "[ratings.kinds]\nvalue = [\"Helpful!\"",
            "ratings.kinds",
        ),
        (
            "[ratings.kinds]\nvalue = [\"helpful\"",
            "[ratings.kinds]\nvalue = [\"spam\"",
            "ratings.kinds",
        ),
        (
            "[ratings.raters]\nvalue = \"verified\"",
            "[ratings.raters]\nvalue = \"all\"",
            "ratings.raters",
        ),
        (
            "[ratings.open_for]\nvalue = \"7 days\"",
            "[ratings.open_for]\nvalue = \"31 days\"",
            "ratings.open_for",
        ),
        (
            "[ratings.per_row]\nvalue = 20",
            "[ratings.per_row]\nvalue = 19",
            "ratings.per_row",
        ),
        (
            "[ratings.fewest_people]\nvalue = 20",
            "[ratings.fewest_people]\nvalue = 0",
            "ratings.per_day",
        ),
        (
            "[petition.core_majority]\nvalue = \"75 %\"",
            "[petition.core_majority]\nvalue = \"50 %\"",
            "petition.core_majority",
        ),
        (
            "[petition.vote]\nvalue = \"30 days\"",
            "[petition.vote]\nvalue = \"91 days\"",
            "petition.vote",
        ),
        (
            "[petition.ordinary]\nvalue = [\"digital-goods-first\"]",
            "[petition.ordinary]\nvalue = [\"no-such-rule\"]",
            "petition.ordinary",
        ),
        (
            "[funnel.pass_within]\nvalue = \"30 days\"",
            "[funnel.pass_within]\nvalue = \"2 years\"",
            "funnel.pass_within",
        ),
        (
            "[kudos.reserve_for]\nvalue = \"90 days\"",
            "[kudos.reserve_for]\nvalue = \"2 years\"",
            "kudos.reserve_for",
        ),
        (
            "[market.escrow.max_hold]\nvalue = \"60 days\"",
            "[market.escrow.max_hold]\nvalue = \"7 days\"",
            "market.escrow.max_hold",
        ),
        (
            "[market.corner.without_id]\nvalue = false",
            "[market.corner.without_id]\nvalue = true",
            "market.corner.without_id",
        ),
        (
            "[market.corner.most]\nvalue = 100",
            "[market.corner.most]\nvalue = 129",
            "market.corner",
        ),
        (
            "[market.tickets.off_within]\nvalue = \"14 days\"",
            "[market.tickets.off_within]\nvalue = \"30 days\"",
            "market.tickets.off_within",
        ),
        (
            "[market.tickets.length]\nvalue = \"60 minutes\"",
            "[market.tickets.length]\nvalue = \"25 hours\"",
            "market.tickets.length",
        ),
        (
            "[formats.sound.listen_kbps]\nvalue = 96",
            "[formats.sound.listen_kbps]\nvalue = 200",
            "formats.sound.listen_kbps",
        ),
        (
            "[kudos.max_open]\nvalue = 20",
            "[kudos.max_open]\nvalue = 0",
            "kudos.max_open",
        ),
        (
            "[funnel.notice_from]\nvalue = 10",
            "[funnel.notice_from]\nvalue = 1",
            "funnel.notice_from",
        ),
        (
            "[statistics.smallest_group]\nvalue = 10",
            "[statistics.smallest_group]\nvalue = 1",
            "statistics.smallest_group",
        ),
        (
            "[content.page_bytes]\nvalue = 65536",
            "[content.page_bytes]\nvalue = 100",
            "content.page_bytes",
        ),
        (
            "[content.mirrors]\nvalue = [\"content/\"",
            "[content.mirrors]\nvalue = [\"http://plain.example/\"",
            "content.mirrors",
        ),
        (
            "[content.mirrors]\nvalue = [\"content/\"",
            "[content.mirrors]\nvalue = [\"../up/\"",
            "content.mirrors",
        ),
        (
            "[content.mirrors]\nvalue = [\"content/\"",
            "[content.mirrors]\nvalue = [\"content\"",
            "content.mirrors",
        ),
        (
            "[content.publishers]\nvalue = [\"2c9e",
            "[content.publishers]\nvalue = [\"2C9E",
            "content.publishers",
        ),
        (
            "[content.blocked]\nvalue = []",
            "[content.blocked]\nvalue = [\"abc\"]",
            "content.blocked",
        ),
        (
            "[keyshare.threshold]\nvalue = 3",
            "[keyshare.threshold]\nvalue = 1",
            "keyshare.threshold",
        ),
        (
            "[keyshare.threshold]\nvalue = 3",
            "[keyshare.threshold]\nvalue = 6",
            "keyshare.threshold",
        ),
        (
            "[keyshare.holders]\nvalue = 5",
            "[keyshare.holders]\nvalue = 65",
            "keyshare.threshold",
        ),
        (
            "[keyshare.per_client_per_day]\nvalue = 2000",
            "[keyshare.per_client_per_day]\nvalue = 0",
            "keyshare.per_client_per_day",
        ),
        (
            "[ondevice.same_person]\nvalue = \"36.3 %\"",
            "[ondevice.same_person]\nvalue = \"5 %\"",
            "ondevice.same_person",
        ),
        (
            "[ondevice.moves]\nvalue = 2",
            "[ondevice.moves]\nvalue = 5",
            "ondevice.moves",
        ),
        (
            "[ondevice.moves]\nvalue = 2",
            "[ondevice.moves]\nvalue = 0",
            "ondevice.moves",
        ),
        (
            "[ondevice.blink_share]\nvalue = \"60 %\"",
            "[ondevice.blink_share]\nvalue = \"95 %\"",
            "ondevice.blink_share",
        ),
        (
            "[ondevice.depth_min]\nvalue = \"4 %\"",
            "[ondevice.depth_min]\nvalue = \"60 %\"",
            "ondevice.depth_min",
        ),
        (
            "[ondevice.tries]\nvalue = 3",
            "[ondevice.tries]\nvalue = 0",
            "ondevice.tries",
        ),
    ] {
        let problem = fixture_with(from, to).unwrap_err();
        assert!(problem.contains(rule), "{from} → {to}: {problem}");
    }
    let problem = fixture_with("value = \"phone\"", "value = \"cloud\"").unwrap_err();
    assert!(problem.contains("cloud"), "{problem}");

    // "off" is no claim window, not a broken one
    fixture_with("value = \"14 days\"", "value = \"off\"").unwrap();

    // a step issued "every no time"
    let problem = fixture_with("per = \"1 month\"", "per = \"off\"").unwrap_err();
    assert!(problem.contains("issuance.ladder, step 0"), "{problem}");

    // a new account must be able to stand on the first step
    let problem = fixture_with("min_level = 0", "min_level = 1").unwrap_err();
    assert!(problem.contains("first step"), "{problem}");

    // a verification that holds for no time
    let problem = fixture_with("value = \"365 days\"", "value = \"off\"").unwrap_err();
    assert!(problem.contains("identity.membership_period"), "{problem}");

    // a child as well proven as somebody with a document of their own
    let problem =
        fixture_with("[children.level]\nvalue = 1", "[children.level]\nvalue = 2").unwrap_err();
    assert!(problem.contains("children.level"), "{problem}");

    // a document check that is not enough for a birthday
    let problem = fixture_with(
        "[verification.document_level]\nvalue = 2",
        "[verification.document_level]\nvalue = 0",
    )
    .unwrap_err();
    assert!(problem.contains("verification.document_level"), "{problem}");

    // a rule of the register without a place
    let problem = fixture_with("planned = \"market (M5)\"", "").unwrap_err();
    assert!(problem.contains("digital-goods-first"), "{problem}");

    // a free quota that lets nobody pay, verify or join
    let spam = |number: &str, note: &str| {
        format!("value = {number}\nstatus = \"default\"\nsource = \"ADR 0029\"\nnote = \"{note}")
    };
    for (from, to, rule) in [
        (
            spam("100", "Transactions a verified person"),
            spam("0", "Transactions a verified person"),
            "spam.person_per_day",
        ),
        (
            spam("5", "Transactions a key without"),
            spam("1", "Transactions a key without"),
            "spam.new_key_per_day",
        ),
        (
            spam("10", "Transactions of keys without"),
            spam("0", "Transactions of keys without"),
            "spam.new_keys_per_block",
        ),
    ] {
        let problem = fixture_with(&from, &to).unwrap_err();
        assert!(problem.contains(rule), "{problem}");
    }
}

#[test]
fn the_source_of_a_rule_set_names_its_values() {
    let set = fixture();
    assert_eq!(codegen::module_name("dev-fast"), "dev_fast");
    let source = codegen::module(&set).unwrap();
    assert!(source.contains("pub mod fixture {"));
    assert!(source.contains("Duration::from_secs(31536000)"));
    assert!(source.contains("VERIFICATION_PRICE_EUR_CENTS: u64 = 100"));
    assert!(source.contains("PERSON_KEY_BASIS: &str = \"name-birthdate\""));
    assert!(source.contains("Duration::from_secs(604800)"));
    assert!(source.contains("SPAM_PERSON_PER_DAY: u32 = 100"));
    assert!(source.contains("SPAM_NEW_KEY_PER_DAY: u32 = 5"));
    assert!(source.contains("SPAM_NEW_KEYS_PER_BLOCK: u32 = 10"));
    assert!(source.contains("pub fn goods() -> Option<capita_goods::GoodsParams>"));
    assert!(source.contains("ban_months: 1,"));
    assert!(source.contains("VOTING_PROOF_SYSTEM: &str = \"groth16-bn254-poseidon\""));
    assert!(source.contains("VOTING_THRESHOLD: u16 = 3"));
    assert!(source.contains("VOTING_CENSUS_DEPTH: u8 = 20"));
    let both = codegen::library(&[set.clone(), set]).unwrap_err();
    assert!(both.0.contains("two rule sets"), "{}", both.0);
}

/// ADR 0194: the table of countries holds lines and nothing else.
#[test]
fn a_line_of_the_table_of_countries_has_its_form() {
    let of = |lines: &str| {
        fixture_with(
            "[market.offers.countries]\nvalue = []",
            &format!("[market.offers.countries]\nvalue = {lines}"),
        )
    };
    of("[\"DE/media\", \"FR/*/buy\", \"US/works/sell\"]").unwrap();
    for wrong in [
        "DE",
        "de/media",
        "DEU/media",
        "DE/",
        "DE/media/",
        "DE/media/give",
        "DE/a/sell/b",
    ] {
        let problem = of(&format!("[\"{wrong}\"]")).unwrap_err();
        assert!(problem.contains("market.offers.countries"), "{problem}");
    }
}

/// ADR 0161: what looks switched on must be able to work.
#[test]
fn safety_rules_fit_together() {
    let of = |rule: &str, from: &str, to: &str| {
        fixture_with(
            &format!("[safety.{rule}]\nvalue = {from}"),
            &format!("[safety.{rule}]\nvalue = {to}"),
        )
    };
    for (rule, from, to) in [
        ("ages", "[0, 6, 12, 16, 18]", "[0]"),
        ("ages", "[0, 6, 12, 16, 18]", "[0, 21]"),
        ("ages", "[0, 6, 12, 16, 18]", "[6, 18]"),
        ("ages", "[0, 6, 12, 16, 18]", "[0, 12, 12, 18]"),
        ("deciders", "\"none\"", "\"guards\""),
        ("deciders", "\"none\"", "\"everybody\""),
        ("forbidden_list", "\"none\"", "\"some\""),
        ("reports_per_day", "5", "0"),
    ] {
        let problem = of(rule, from, to).unwrap_err();
        assert!(problem.contains(&format!("safety.{rule}")), "{problem}");
    }
    let problem = fixture_with("\"small-part\"", "\"by-post\"").unwrap_err();
    assert!(problem.contains("marks.handover"), "{problem}");
    of("ages", "[0, 6, 12, 16, 18]", "[0, 18]").unwrap();
    of("check_works", "true", "false").unwrap();
    let both = FIXTURE
        .replace(
            "[safety.check_works]\nvalue = true",
            "[safety.check_works]\nvalue = false",
        )
        .replace(
            "[safety.forbidden_list]\nvalue = \"none\"",
            "[safety.forbidden_list]\nvalue = \"sha256\"",
        );
    let problem = RuleSet::from_toml(&both).unwrap_err().0;
    assert!(problem.contains("safety.check_works"), "{problem}");
}
