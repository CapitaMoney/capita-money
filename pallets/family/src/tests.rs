// SPDX-License-Identifier: AGPL-3.0-only
#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use capita_credential::types::Signature;
use frame_support::dispatch::DispatchResult;
use frame_support::{assert_noop, assert_ok};
use sp_runtime::AccountId32;

use crate::mock::*;
use crate::{child_account, Children, Error, FamilyOf, Helpers};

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
        let six = capita_core::types::Date::new(SIX.0, SIX.1, SIX.2).unwrap();
        Children::<Test>::insert(&to, (parent(2), six));
        assert!(Family::may_ask(&kid, &claim(&to, 1, small)));
        // one of six who was verified on a phone of their own before
        assert!(Family::may_ask(&acct(5), &claim(&to, 1, small)));
        assert!(!Family::may_ask(&acct(5), &claim(&to, 1, grown)));
        assert!(!Family::may_ask(&acct(5), &claim(&to, 1, None)));
        // and only into the account of a child: nobody would stand for them
        assert!(!Family::may_ask(&kid, &claim(&acct(6), 1, small)));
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

// --------------------------------------------- helpers' terms and vouching

const DAY: u64 = 86_400;

fn root() -> RuntimeOrigin {
    RuntimeOrigin::root()
}

/// A helper in office.
fn helper(n: u8) -> AccountId32 {
    let who = parent(n);
    assert_ok!(Family::accredit(root(), who.clone(), true));
    who
}

fn vouch(by: &AccountId32, who: &AccountId32) -> DispatchResult {
    Family::vouch(origin(by), who.clone())
}

/// Whether the chain would take a claim without a document for `who`.
fn admits(who: &AccountId32) -> bool {
    Family::admit(who, &claim(who, 1, Some((1950, 1, 1))))
}

#[test]
fn the_role_of_a_helper_ends_unless_it_is_renewed() {
    new_test_ext().execute_with(|| {
        let who = helper(1);
        with(|s| s.now += 364 * DAY);
        assert!(Family::is_helper(&who));
        assert_ok!(Family::accredit(root(), who.clone(), true));
        with(|s| s.now += 364 * DAY);
        assert!(Family::is_helper(&who));
        with(|s| s.now += DAY);
        assert!(!Family::is_helper(&who));
    });
}

#[test]
fn a_helper_of_before_the_update_has_a_full_term() {
    use frame_support::traits::{GetStorageVersion, OnRuntimeUpgrade, StorageVersion};
    new_test_ext().execute_with(|| {
        let who = helper(1);
        let other = helper(2);
        // As the runtime before wrote it: no value, and no version.
        for who in [&who, &other] {
            frame_support::storage::unhashed::put_raw(&Helpers::<Test>::hashed_key_for(who), &[]);
        }
        StorageVersion::new(0).put::<Family>();
        assert!(!Family::is_helper(&who));
        crate::migrations::Migrations::<Test>::on_runtime_upgrade();
        assert_eq!(Family::on_chain_storage_version(), 1);
        assert!(Family::is_helper(&who) && Family::is_helper(&other));
        with(|s| s.now += 365 * DAY);
        assert!(!Family::is_helper(&who));
        // Once.
        crate::migrations::Migrations::<Test>::on_runtime_upgrade();
        assert!(!Family::is_helper(&who));
    });
}

#[test]
fn a_helper_and_two_others_open_the_door_for_somebody_without_a_document() {
    new_test_ext().execute_with(|| {
        let (help, ann, ben, old) = (helper(1), parent(2), parent(3), acct(50));
        assert!(!admits(&old));
        assert_ok!(vouch(&ann, &old));
        assert_ok!(vouch(&ben, &old));
        // Two who know the person, but no helper.
        assert!(!admits(&old));
        assert_ok!(vouch(&help, &old));
        assert!(admits(&old));
        // They stand for the person from now on, at every renewal.
        let words = crate::Vouched::<Test>::get(&old).unwrap();
        assert_eq!(words.len(), 3);
        assert_eq!(words.iter().filter(|w| w.helper).count(), 1);
        assert!(crate::Words::<Test>::get(&old).is_empty());
        with(|s| s.now += 300 * DAY);
        assert!(admits(&old));
        // A lost card: a helper and two others give their word for the new
        // one; then the person moves, and those who stood for them too.
        let (new, cat) = (acct(51), parent(4));
        let ask = claim(&new, 1, Some((1950, 1, 1)));
        assert!(Family::may_go(&old, &ask) && !Family::may_ask(&old, &ask));
        for by in [&help, &ben, &cat] {
            assert!(!Family::may_ask(&old, &ask));
            assert_ok!(vouch(by, &new));
        }
        assert!(Family::may_ask(&old, &ask));
        Family::moved(&old, &new);
        assert!(admits(&new) && !admits(&old));
        assert_eq!(crate::Vouched::<Test>::get(&new).unwrap().len(), 4);
        // A document frees them, if it says when the person was born.
        assert!(!Family::admit(&new, &claim(&new, 2, None)));
        assert!(Family::admit(&new, &claim(&new, 2, Some((1951, 1, 1)))));
        assert!(crate::Vouched::<Test>::get(&new).is_none());
    });
}

/// Every other age would be one more year of life to be paid.
#[test]
fn without_a_document_the_date_of_birth_stays() {
    use capita_core::types::Date;
    new_test_ext().execute_with(|| {
        let (old, new) = (acct(50), acct(51));
        let by = [helper(1), parent(2), parent(3)];
        for by in &by {
            assert_ok!(vouch(by, &old));
        }
        assert!(admits(&old));
        with(|s| s.born.insert(old.clone(), Date::new(1950, 1, 1).unwrap()));
        assert!(admits(&old));
        for born in [None, Some((1949, 1, 1)), Some((1950, 1, 2))] {
            assert!(!Family::admit(&old, &claim(&old, 1, born)), "{born:?}");
        }
        for by in &by {
            assert_ok!(vouch(by, &new));
        }
        assert!(!Family::may_ask(&old, &claim(&new, 1, Some((1949, 1, 1)))));
        assert!(Family::may_ask(&old, &claim(&new, 1, Some((1950, 1, 1)))));
        // A passport corrects it.
        assert!(Family::may_ask(&old, &claim(&new, 2, Some((1953, 1, 1)))));
        // Whoever was born on a proven day is not vouched for as older.
        with(|s| s.born.insert(new.clone(), Date::new(1953, 1, 1).unwrap()));
        assert!(!admits(&new));
    });
}

#[test]
fn a_word_ends_with_the_trust_in_who_gave_it() {
    new_test_ext().execute_with(|| {
        let (help, ann, ben, old) = (helper(1), parent(2), parent(3), acct(50));
        for by in [&help, &ann, &ben] {
            assert_ok!(vouch(by, &old));
        }
        // Barred, and back again: each word counts as its giver does.
        assert_ok!(Family::bar(root(), ann.clone(), true));
        assert!(!admits(&old));
        assert_ok!(Family::bar(root(), ann, false));
        assert_ok!(Family::accredit(root(), help.clone(), false));
        assert!(!admits(&old));
        // No role for somebody barred.
        assert_ok!(Family::bar(root(), help.clone(), true));
        assert_noop!(
            Family::accredit(root(), help.clone(), true),
            Error::<Test>::Barred
        );
        assert_ok!(Family::bar(root(), help.clone(), false));
        assert_ok!(Family::accredit(root(), help, true));
        assert!(admits(&old));
    });
}

#[test]
fn the_word_of_a_helper_whose_role_ended_makes_room_for_another_helper() {
    new_test_ext().execute_with(|| {
        let (was, help, ann, ben) = (helper(1), helper(2), parent(3), parent(4));
        let old = acct(50);
        for by in [&was, &ann, &ben] {
            assert_ok!(vouch(by, &old));
        }
        assert_ok!(Family::accredit(root(), was, false));
        assert!(!admits(&old));
        assert_ok!(vouch(&help, &old));
        assert!(crate::Words::<Test>::get(&old)
            .iter()
            .any(|word| word.by == help && word.helper));
        assert!(admits(&old));
    });
}

/// The board reads the account somebody had then, not the one of today.
#[test]
fn whoever_moved_on_is_barred_by_any_of_their_accounts() {
    new_test_ext().execute_with(|| {
        let (first, second, third) = (helper(1), parent(2), parent(3));
        for (from, to) in [(&first, &second), (&second, &third)] {
            Family::moved(from, to);
            with(|s| s.went.insert(from.clone(), to.clone()));
        }
        assert!(Family::is_helper(&third));
        assert_ok!(Family::accredit(root(), first.clone(), false));
        assert!(!Family::is_helper(&third));
        assert_ok!(Family::accredit(root(), first, true));
        assert!(Family::is_helper(&third));
        assert_ok!(Family::bar(root(), second, true));
        assert!(!Family::is_helper(&third));
        assert_noop!(vouch(&third, &acct(50)), Error::<Test>::Barred);
    });
}

#[test]
fn two_helpers_are_a_helper_and_somebody_who_knows_the_person() {
    new_test_ext().execute_with(|| {
        let (one, two, ann, old) = (helper(1), helper(2), parent(3), acct(50));
        assert_ok!(vouch(&one, &old));
        assert_ok!(vouch(&two, &old));
        assert!(!admits(&old));
        assert_ok!(vouch(&ann, &old));
        assert!(admits(&old));
        // The second counted as a member: with their own number of the year.
        assert_eq!(crate::VouchDays::<Test>::get(&two).len(), 1);
        assert_eq!(crate::TakenIn::<Test>::get(&one).1, 1);
    });
}

#[test]
fn a_word_counts_once_and_not_for_ever() {
    new_test_ext().execute_with(|| {
        let (help, ann, ben, old) = (helper(1), parent(2), parent(3), acct(50));
        assert_ok!(vouch(&ann, &old));
        assert_noop!(vouch(&ann, &old), Error::<Test>::AlreadyVouched);
        // Nor from a new phone of the same person.
        let new = parent(4);
        Family::moved(&ann, &new);
        assert_noop!(vouch(&new, &old), Error::<Test>::AlreadyVouched);
        with(|s| s.now += DAY);
        assert_ok!(vouch(&ben, &old));
        assert_ok!(vouch(&help, &old));
        assert!(!admits(&old));
        assert_ok!(vouch(&new, &old));
        assert!(admits(&old));
    });
}

#[test]
fn who_may_vouch_and_for_whom() {
    new_test_ext().execute_with(|| {
        let (ann, old) = (parent(2), acct(50));
        // Not verified by a document: nobody, or vouched for themselves.
        assert_noop!(vouch(&acct(60), &old), Error::<Test>::ParentNotVerified);
        with(|s| s.levels.insert(acct(61), 1));
        assert_noop!(vouch(&acct(61), &old), Error::<Test>::ParentNotVerified);
        // Not for oneself, a child, or somebody verified.
        assert_noop!(vouch(&ann, &ann), Error::<Test>::NothingToVouch);
        assert_noop!(vouch(&ann, &parent(3)), Error::<Test>::NothingToVouch);
        assert_ok!(add(&ann, &child(2, 0), (2020, 1, 1)));
        with(|s| s.levels.remove(&child(2, 0)));
        assert_noop!(vouch(&ann, &child(2, 0)), Error::<Test>::NothingToVouch);
        // A child needs nobody's word but the parent's.
        assert!(admits(&child(2, 0)));
        VouchingOn::set(&false);
        assert_noop!(vouch(&ann, &old), Error::<Test>::VouchingOff);
    });
}

#[test]
fn so_many_a_year_and_a_helper_so_many_a_day() {
    new_test_ext().execute_with(|| {
        let (help, ann) = (helper(1), parent(2));
        for n in 50..53 {
            assert_ok!(vouch(&ann, &acct(n)));
        }
        assert_noop!(vouch(&ann, &acct(53)), Error::<Test>::TooManyVouched);
        assert_ok!(vouch(&help, &acct(50)));
        assert_ok!(vouch(&help, &acct(51)));
        assert_noop!(vouch(&help, &acct(52)), Error::<Test>::TooManyVouched);
        with(|s| s.now += DAY);
        assert_ok!(vouch(&help, &acct(52)));
        assert_noop!(vouch(&ann, &acct(53)), Error::<Test>::TooManyVouched);
        with(|s| s.now += 364 * DAY);
        assert_ok!(vouch(&ann, &acct(53)));
    });
}

#[test]
fn who_lied_never_vouches_again_nor_helps() {
    new_test_ext().execute_with(|| {
        let who = helper(1);
        assert_noop!(
            Family::bar(origin(&who), who.clone(), true),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_ok!(Family::bar(root(), who.clone(), true));
        assert!(!Family::is_helper(&who));
        assert_noop!(vouch(&who, &acct(50)), Error::<Test>::Barred);
        // Not from a new phone either.
        let new = parent(4);
        Family::moved(&who, &new);
        assert_noop!(vouch(&new, &acct(50)), Error::<Test>::Barred);
        assert_ok!(Family::bar(root(), new.clone(), false));
        assert_ok!(vouch(&new, &acct(50)));
    });
}
