// SPDX-License-Identifier: AGPL-3.0-only
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use capita_credential::types::Signature;
use frame_support::dispatch::DispatchResult;
use frame_support::{assert_noop, assert_ok};
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{child_account, Children, Error, FamilyOf};

const SIGNATURE: Signature = Signature::Ed25519([0; 64]);
/// Six years old in January 2027.
const SIX: (u16, u8, u8) = (2020, 6, 1);

fn acct(n: u8) -> AccountId32 {
    AccountId32::new([n; 32])
}
fn origin(who: &AccountId32) -> RuntimeOrigin {
    RuntimeOrigin::signed(who.clone())
}
/// A verified parent.
fn parent(n: u8) -> AccountId32 {
    with(|s| s.levels.insert(acct(n), 2));
    acct(n)
}
/// Child `m` of the family named after account `n`.
fn child(n: u8, m: u8) -> AccountId32 {
    AccountId32::new(child_account(&[n; 32], &[m; 16]))
}
fn add_with(who: &AccountId32, child: &AccountId32, m: u8, born: (u16, u8, u8)) -> DispatchResult {
    let offer = claim(child, 1, Some(born));
    Family::add_child(origin(who), [m; 16], offer, SIGNATURE, false)
}
/// Child 0 of whatever family.
fn add(who: &AccountId32, child: &AccountId32, born: (u16, u8, u8)) -> DispatchResult {
    add_with(who, child, 0, born)
}
fn claiming() -> Box<RuntimeCall> {
    Box::new(frame_system::Call::remark { remark: vec![] }.into())
}
fn paying() -> Box<RuntimeCall> {
    Box::new(frame_system::Call::remark_with_event { remark: vec![] }.into())
}

#[test]
fn a_child_account_is_the_one_the_other_programs_compute() {
    // The same bytes as `services/issuer/tests/children.rs` and the app.
    assert_eq!(
        sp_core::hexdisplay::HexDisplay::from(&child_account(&[7; 32], &[1; 16])).to_string(),
        CHILD_7_1
    );
}
const CHILD_7_1: &str = "6bdfc57407e8dbd69a7ab2c6b95861a5abcc7fd1ea30873107156ae58c8c8d7d";

#[test]
fn a_verified_parent_opens_and_leads_the_account_of_a_child() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, SIX));
        assert!(with(|s| s.open.contains(&kid)));
        assert_eq!(Children::<Test>::get(&kid).unwrap().0, mum);
        assert_ok!(Family::act_for(origin(&mum), kid.clone(), claiming()));
        assert_ok!(Family::act_for(origin(&mum), kid.clone(), paying()));
        // not what is not for children, and not a call inside a call
        let kill = Box::new(
            frame_system::Call::kill_prefix {
                prefix: vec![],
                subkeys: 0,
            }
            .into(),
        );
        assert_noop!(
            Family::act_for(origin(&mum), kid.clone(), kill),
            Error::<Test>::NotForChildren
        );
        let nested = crate::Call::act_for {
            child: kid.clone(),
            call: claiming(),
        };
        assert_noop!(
            Family::act_for(origin(&mum), kid.clone(), Box::new(nested.into())),
            Error::<Test>::NotForChildren
        );
        // nobody else, verified or not
        let other = parent(2);
        assert_ok!(add(&other, &child(2, 0), SIX));
        for stranger in [other, acct(3)] {
            assert_noop!(
                Family::act_for(origin(&stranger), kid.clone(), claiming()),
                Error::<Test>::NotYourChild
            );
        }
        // an account that is no child's
        assert_noop!(
            Family::act_for(origin(&mum), acct(2), claiming()),
            Error::<Test>::NotYourChild
        );
    });
}

#[test]
fn only_a_verified_parent_and_only_with_a_childs_claim() {
    new_test_ext().execute_with(|| {
        assert_noop!(
            add(&acct(1), &child(1, 0), SIX),
            Error::<Test>::ParentNotVerified
        );
        // level 1 – vouched for, or a child itself – is not enough
        with(|s| s.levels.insert(acct(1), 1));
        assert_noop!(
            add(&acct(1), &child(1, 0), SIX),
            Error::<Test>::ParentNotVerified
        );
        let mum = parent(1);
        // a claim for another family's child, for another mark, for an
        // ordinary account
        for foreign in [child(2, 0), child(1, 1), acct(5), mum.clone()] {
            assert_noop!(add(&mum, &foreign, SIX), Error::<Test>::NotThisFamily);
        }
        let kid = child(1, 0);
        let mut offer = claim(&kid, 2, Some(SIX));
        assert_noop!(
            Family::add_child(origin(&mum), [0; 16], offer, SIGNATURE, false),
            Error::<Test>::LevelTooHigh
        );
        offer = claim(&kid, 1, None);
        assert_noop!(
            Family::add_child(origin(&mum), [0; 16], offer, SIGNATURE, false),
            Error::<Test>::BornUnknown
        );
        // fourteen today: the own check
        assert_noop!(
            add(&mum, &kid, (2013, 1, 15)),
            Error::<Test>::OwnCheckNeeded
        );
        // what the ledger refuses leaves nothing behind
        with(|s| s.refuse = true);
        assert!(frame_support::storage::with_storage_layer(|| add(&mum, &kid, SIX)).is_err());
        assert!(!Children::<Test>::contains_key(&kid));
        with(|s| s.refuse = false);
        assert_ok!(add(&mum, &kid, (2013, 1, 16)));
    });
}

#[test]
fn the_check_is_renewed_until_eighteen_and_no_longer() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        let born = (2013, 1, 16);
        assert_ok!(add(&mum, &kid, born));
        // at fifteen the parent may still renew a child already theirs
        with(|s| s.now = day(2028, 12, 1));
        assert_ok!(add(&mum, &kid, born));
        assert_eq!(with(|s| s.presented.len()), 2);
        with(|s| s.now = day(2031, 1, 15));
        assert_ok!(add(&mum, &kid, born));
        with(|s| s.now = day(2031, 1, 16));
        assert_noop!(add(&mum, &kid, born), Error::<Test>::OwnCheckNeeded);
        // and nobody renews somebody else's child
        with(|s| s.now = day(2028, 12, 1));
        assert_noop!(add(&parent(2), &kid, born), Error::<Test>::NotThisFamily);
    });
}

#[test]
fn so_many_new_children_a_year_and_renewals_do_not_count() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        for number in 0..3 {
            assert_ok!(add_with(&mum, &child(1, number), number, SIX));
        }
        assert_ok!(add(&mum, &child(1, 0), SIX));
        assert_noop!(
            add_with(&mum, &child(1, 3), 3, SIX),
            Error::<Test>::TooManyThisYear
        );
        with(|s| s.now += 364 * 86_400);
        assert_noop!(
            add_with(&mum, &child(1, 3), 3, SIX),
            Error::<Test>::TooManyThisYear
        );
        with(|s| s.now += 86_400);
        assert_ok!(add_with(&mum, &child(1, 3), 3, SIX));
    });
}

/// The accreditor names helpers (rule 41, ADR 0060); the brake on children
/// is not for them (verification table C6).
#[test]
fn an_accredited_helper_is_not_braked_and_keeps_the_role_on_a_new_phone() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let root = RuntimeOrigin::root;
        assert_noop!(
            Family::accredit(origin(&mum), mum.clone(), true),
            frame_support::sp_runtime::DispatchError::BadOrigin
        );
        // only somebody verified by a document of their own
        assert_noop!(
            Family::accredit(root(), child(1, 7), true),
            Error::<Test>::ParentNotVerified
        );
        assert_ok!(Family::accredit(root(), mum.clone(), true));
        assert!(Family::is_helper(&mum) && !Family::is_helper(&parent(2)));
        assert!(!Family::leads(&mum), "the role is no child");
        for number in 0..5 {
            assert_ok!(add_with(&mum, &child(1, number), number, SIX));
        }
        let new = parent(9);
        Family::moved(&mum, &new);
        assert!(Family::is_helper(&new) && !Family::is_helper(&mum));
        // over, under the key of today: the brake counts from now on
        assert_ok!(Family::accredit(root(), new.clone(), false));
        assert!(!Family::is_helper(&new));
        for number in 5..8 {
            assert_ok!(add_with(&new, &child(1, number), number, SIX));
        }
        assert_noop!(
            add_with(&new, &child(1, 8), 8, SIX),
            Error::<Test>::TooManyThisYear
        );
    });
}

#[test]
fn a_family_follows_the_parent_to_a_new_key() {
    new_test_ext().execute_with(|| {
        let old = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&old, &kid, SIX));
        let new = parent(9);
        Family::moved(&old, &new);
        assert_eq!(FamilyOf::<Test>::get(&new), Some(old.clone()));
        assert_ok!(Family::act_for(origin(&new), kid.clone(), claiming()));
        // the lost key leads nobody any more, and starts no family of the
        // same name over
        assert_noop!(
            Family::act_for(origin(&old), kid.clone(), claiming()),
            Error::<Test>::NotYourChild
        );
        // new children join the same family
        assert_noop!(add(&new, &child(9, 0), SIX), Error::<Test>::NotThisFamily);
        assert_ok!(add_with(&new, &child(1, 1), 1, SIX));
        assert_ok!(add(&new, &kid, SIX));
    });
}

#[test]
fn a_locked_parent_does_not_get_at_the_childs_money() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, SIX));
        with(|s| s.locked.insert(mum.clone()));
        assert_noop!(
            Family::act_for(origin(&mum), kid.clone(), paying()),
            Error::<Test>::ParentLocked
        );
        // objecting to a move of the child stays possible, as for the
        // parent's own account
        let stop = || {
            Box::new(RuntimeCall::from(frame_system::Call::remark {
                remark: b"stop".to_vec(),
            }))
        };
        assert_ok!(Family::act_for(origin(&mum), kid.clone(), stop()));
        with(|s| s.closed.insert(mum.clone()));
        assert_noop!(
            Family::act_for(origin(&mum), kid.clone(), stop()),
            Error::<Test>::ParentLocked
        );
        with(|s| {
            s.locked.clear();
            s.closed.clear();
        });
        assert_ok!(Family::act_for(origin(&mum), kid, paying()));
    });
}

#[test]
fn a_child_with_its_own_check_leaves_home() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, SIX));
        assert!(Family::leads(&mum));
        let own = acct(7);
        // not at six, whatever a claim says
        assert!(!Family::leaves_home(&kid, &claim(&own, 2, Some(SIX))));
        with(|s| s.now = day(2034, 6, 1));
        assert!(Family::leaves_home(&kid, &claim(&own, 2, Some(SIX))));
        // not somebody with another date of birth, or none
        for born in [None, Some((2015, 1, 1))] {
            assert!(!Family::leaves_home(&kid, &claim(&own, 2, born)));
        }
        // a parent's claim never does that, nor is anybody else a child
        assert!(!Family::leaves_home(&kid, &claim(&own, 1, Some(SIX))));
        assert!(!Family::leaves_home(&mum, &claim(&own, 2, Some(SIX))));
        Family::moved(&kid, &own);
        assert!(!Family::leads(&mum));
        for child in [kid, own] {
            assert_noop!(
                Family::act_for(origin(&mum), child, claiming()),
                Error::<Test>::NotYourChild
            );
        }
    });
}

#[test]
fn the_other_parent_asks_for_the_account_and_does_not_take_it() {
    new_test_ext().execute_with(|| {
        let dad = parent(2);
        let kid = child(2, 0);
        let offer = claim(&kid, 1, Some(SIX));
        assert_ok!(Family::add_child(
            origin(&dad),
            [0; 16],
            offer,
            SIGNATURE,
            true
        ));
        assert_eq!(with(|s| s.moves.clone()), vec![kid.clone()]);
        assert!(with(|s| s.presented.is_empty()));
    });
}

#[test]
fn a_claim_without_a_face_check_asks_only_for_the_accounts_of_children() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, SIX));
        let to = child(2, 0);
        let (small, grown) = (Some(SIX), Some((1990, 1, 1)));
        assert!(Family::may_ask(&kid, &claim(&to, 1, small)));
        // one of six who was verified on a phone of their own before
        assert!(Family::may_ask(&acct(5), &claim(&to, 1, small)));
        assert!(!Family::may_ask(&acct(5), &claim(&to, 1, grown)));
        assert!(!Family::may_ask(&acct(5), &claim(&to, 1, None)));
        assert!(Family::may_ask(&acct(5), &claim(&acct(6), 2, grown)));
    });
}

#[test]
fn the_money_of_a_child_can_wait_for_an_age() {
    new_test_ext().execute_with(|| {
        HoldUntilAge::set(&15);
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, (2013, 1, 16)));
        assert_ok!(Family::act_for(origin(&mum), kid.clone(), claiming()));
        assert_noop!(
            Family::act_for(origin(&mum), kid.clone(), paying()),
            Error::<Test>::HeldForChild
        );
        with(|s| s.now = day(2028, 1, 16));
        assert_ok!(Family::act_for(origin(&mum), kid, paying()));
    });
}

/// A child whose account was closed, or that never came because the other
/// parent kept it, does not hold the parent's account open for ever.
#[test]
fn a_child_that_is_gone_or_never_came_holds_nobody_back() {
    new_test_ext().execute_with(|| {
        let mum = parent(1);
        let kid = child(1, 0);
        assert_ok!(add(&mum, &kid, SIX));
        assert!(Family::leads(&mum));
        with(|s| s.closed.insert(kid.clone()));
        assert!(!Family::leads(&mum));
        with(|s| {
            s.closed.clear();
            s.levels.remove(&kid);
        });
        assert!(!Family::leads(&mum));
    });
}
