// Capita Money – pallet-capita-versions
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

use crate as pallet_capita_versions;
use crate::{Call, Current, Error, Newest, Signatures, MOST};
use capita_signers::release::{List, SignedList};
use capita_signers::unhex;
use core::cell::RefCell;
use core::time::Duration;
use frame_support::pallet_prelude::*;
use frame_support::traits::{ConstU64, UnixTime};
use frame_support::{assert_noop, assert_ok, derive_impl};
use sp_runtime::BuildStorage as _;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
    pub enum Test {
        System: frame_system,
        Versions: pallet_capita_versions,
    }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

thread_local! {
    static SIGNERS: RefCell<&'static [[u8; 32]]> = const { RefCell::new(&[]) };
}

pub struct Signers;
impl Get<&'static [[u8; 32]]> for Signers {
    fn get() -> &'static [[u8; 32]] {
        SIGNERS.with(|s| *s.borrow())
    }
}
pub struct Clock;
impl UnixTime for Clock {
    fn now() -> Duration {
        Duration::from_secs(1_800_000_000)
    }
}

impl pallet_capita_versions::Config for Test {
    type Signers = Signers;
    type Needed = ConstU32<2>;
    type Time = Clock;
    type UnsignedPriority = ConstU64<7>;
}

/// The chain, with the people 1, 2 and 3 as signers.
fn chain(on: bool, then: impl FnOnce()) {
    let keys: Vec<[u8; 32]> = (1..=3)
        .map(|n| unhex(&capita_signers::public(&[n; 32])).unwrap())
        .collect();
    SIGNERS.with(|s| *s.borrow_mut() = if on { keys.leak() } else { &[] });
    let storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    let mut ext = sp_io::TestExternalities::new(storage);
    ext.execute_with(|| {
        System::set_block_number(1);
        then();
    });
}

/// Version `number`, signed the way `capita-holder sign` does it.
fn signed(number: u64, people: &[u8]) -> SignedList {
    let list = List {
        v: 1,
        version: format!("0.1.0-{number}"),
        number,
        commit: "c".into(),
        files: [("a".to_owned(), "b".to_owned())].into(),
    };
    let mut signed = SignedList {
        list: serde_json::to_string(&list).unwrap(),
        signatures: vec![],
        newest: vec![],
    };
    people.iter().for_each(|n| signed.add(&[*n; 32]).unwrap());
    signed
}

fn of(list: &SignedList) -> (u64, [u8; 32], Signatures) {
    let mut signatures: Vec<_> = list
        .newest
        .iter()
        .map(|s| (unhex(&s.key).unwrap(), unhex(&s.sig).unwrap()))
        .collect();
    signatures.sort();
    (
        list.unproven().unwrap().number,
        list.hash(),
        signatures.try_into().unwrap(),
    )
}

fn announce((number, list, signatures): (u64, [u8; 32], Signatures)) -> DispatchResult {
    let call = Call::<Test>::announce {
        number,
        list,
        signatures: signatures.clone(),
    };
    let pool = Versions::validate_unsigned(TransactionSource::External, &call);
    let done = Versions::announce(RuntimeOrigin::none(), number, list, signatures);
    // The pool lets in exactly what counts.
    assert_eq!(pool.is_ok(), done.is_ok());
    done
}

#[test]
fn the_same_text_is_signed_and_checked() {
    let list = signed(12, &[1]);
    assert_eq!(
        capita_signers::release::newest_text(12, &list.hash()),
        Newest::text(12, &list.hash())
    );
}

#[test]
fn enough_people_name_the_newest_version_and_it_never_goes_back() {
    chain(true, || {
        assert_ok!(announce(of(&signed(5, &[3, 1]))));
        let now = Current::<Test>::get().unwrap();
        assert_eq!((now.number, now.since), (5, 1_800_000_000));
        assert_eq!(now.list, signed(5, &[1]).hash());
        for number in [4, 5] {
            assert_noop!(
                announce(of(&signed(number, &[1, 2, 3]))),
                Error::<Test>::NotNewer
            );
        }
        assert_ok!(announce(of(&signed(6, &[1, 2, 3]))));
        // A mistake can be taken back, by root alone.
        assert_noop!(
            Versions::forget(RuntimeOrigin::signed(1)),
            DispatchError::BadOrigin
        );
        assert_ok!(Versions::forget(RuntimeOrigin::root()));
        // The old signatures are public: nobody can bring them again.
        for signers in [&[1, 2, 3][..], &[1, 2]] {
            assert_noop!(announce(of(&signed(6, signers))), Error::<Test>::TakenBack);
        }
        assert_ok!(announce(of(&signed(2, &[1, 2]))));
    });
}

#[test]
fn what_too_few_or_others_signed_does_not_count() {
    chain(true, || {
        // one; one and a stranger
        assert_noop!(announce(of(&signed(5, &[1]))), Error::<Test>::BadSignatures);
        assert_noop!(
            announce(of(&signed(5, &[1, 9]))),
            Error::<Test>::BadSignatures
        );
        let (number, list, signatures) = of(&signed(5, &[1, 2]));
        // the same one twice; not in order
        let twice = vec![signatures[0], signatures[0]].try_into().unwrap();
        assert_noop!(
            announce((number, list, twice)),
            Error::<Test>::BadSignatures
        );
        let turned = vec![signatures[1], signatures[0]].try_into().unwrap();
        assert_noop!(
            announce((number, list, turned)),
            Error::<Test>::BadSignatures
        );
        // another number, another list
        assert_noop!(
            announce((6, list, signatures.clone())),
            Error::<Test>::BadSignatures
        );
        assert_noop!(
            announce((5, [0; 32], signatures.clone())),
            Error::<Test>::BadSignatures
        );
        // two good ones and a bad one: whoever added it meant harm
        let mut more = of(&signed(5, &[1, 2, 3])).2;
        more[2].1[0] ^= 1;
        assert_noop!(announce((number, list, more)), Error::<Test>::BadSignatures);
        // signatures on the list itself are no announcement
        let mut wrong = signed(5, &[1, 2]);
        wrong.newest = wrong.signatures.clone();
        assert_noop!(announce(of(&wrong)), Error::<Test>::BadSignatures);
        assert_eq!(Current::<Test>::get(), None);
        // nobody can bring it as an account
        let (number, list, signatures) = of(&signed(5, &[1, 2]));
        assert_noop!(
            Versions::announce(RuntimeOrigin::signed(1), number, list, signatures),
            DispatchError::BadOrigin
        );
    });
}

#[test]
fn off_while_nobody_signs_versions() {
    chain(false, || {
        assert_noop!(announce(of(&signed(5, &[1, 2]))), Error::<Test>::Off);
    });
}

#[test]
fn the_rules_name_no_more_signers_than_fit() {
    assert_eq!(MOST, capita_rulefile::MOST_HOLDERS);
}
