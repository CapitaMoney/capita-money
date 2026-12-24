// Capita Money – pallet-capita-petition
// Copyright (C) 2026 Capita Money contributors
// SPDX-License-Identifier: AGPL-3.0-only

use frame_support::{assert_noop, assert_ok};
use sp_runtime::traits::Dispatchable;
use sp_runtime::traits::ValidateUnsigned;
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionSource};

use crate::mock::*;
use crate::*;

type Error = crate::Error<Test>;

/// As the pool and then a block take it.
fn send(call: Call<Test>) -> Result<(), sp_runtime::DispatchError> {
    let in_pool = Door::validate_unsigned(TransactionSource::External, &call).is_ok();
    let run = RuntimeCall::Door(call)
        .dispatch(RuntimeOrigin::none())
        .map(|_| ())
        .map_err(|e| e.error);
    assert_eq!(in_pool, run.is_ok(), "pool and block agree: {run:?}");
    run
}

fn root(call: Call<Test>) -> Result<(), sp_runtime::DispatchError> {
    RuntimeCall::Door(call)
        .dispatch(RuntimeOrigin::root())
        .map(|_| ())
        .map_err(|e| e.error)
}

fn stage(id: u32) -> Stage {
    Petitions::<Test>::get(id).unwrap().stage
}

fn signed(id: u32) -> u32 {
    Petitions::<Test>::get(id).unwrap().signatures
}

fn sign(who: core::ops::Range<u64>, id: u32) {
    for n in who {
        assert_ok!(send(signature(n, id)));
    }
}

fn report(id: u32, lawful: bool, supported: bool) -> Result<(), sp_runtime::DispatchError> {
    root(Call::report {
        petition: id,
        lawful,
        supported,
        core: false,
        text: b"What we found.".to_vec(),
        basis: b"https://systr.app/research/1".to_vec(),
    })
}

fn propose(id: u32) -> Result<(), sp_runtime::DispatchError> {
    root(Call::propose {
        petition: id,
        text: b"The new words.".to_vec(),
    })
}

/// Opens a petition, signs it 20 times and lets it come to the vote.
fn up_to_the_vote(topic: &[u8]) -> (u32, u32) {
    let id = NextPetition::<Test>::get();
    assert_ok!(send(opening(1, topic, b"Change it")));
    sign(1..21, id);
    pass(90 * DAY);
    assert_eq!(stage(id), Stage::Discussion);
    pass(30 * DAY);
    assert_ok!(report(id, true, true));
    pass(30 * DAY);
    assert_ok!(propose(id));
    pass(14 * DAY);
    let Stage::Vote { poll } = stage(id) else {
        panic!("no vote: {:?}", stage(id));
    };
    (id, poll)
}

fn count(poll: u32, yes: u64, no: u64) {
    POLLS.with(|p| p.borrow_mut()[poll as usize].counts = Some((yes, no)));
}

#[test]
fn every_stage_has_its_time_and_the_vote_changes_no_rule_by_itself() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"Allow loans")));
        assert_eq!(signed(0), 0);
        sign(1..21, 0);
        // The authority cannot cut a stage short.
        assert_noop!(report(0, true, true), Error::WrongStage);
        pass(90 * DAY - 1);
        assert_eq!(stage(0), Stage::Collecting);
        pass(1);
        assert_eq!(stage(0), Stage::Discussion);
        pass(30 * DAY - 1);
        assert_noop!(report(0, true, true), Error::WrongStage);
        pass(1);
        assert_eq!(stage(0), Stage::Research);
        assert_ok!(report(0, true, true));
        assert_noop!(report(0, true, true), Error::WrongStage);
        pass(30 * DAY - 1);
        assert_noop!(propose(0), Error::WrongStage);
        pass(1);
        assert_ok!(propose(0));
        pass(14 * DAY - 1);
        assert_eq!(stage(0), Stage::Proposal);
        assert!(ASKED.with(|a| a.borrow().is_empty()));
        pass(1);
        assert_eq!(stage(0), Stage::Vote { poll: 0 });
        let asked = ASKED.with(|a| a.borrow()[0].clone());
        assert_eq!(asked.0, b"Allow loans");
        assert_eq!(asked.1, b"The new words.");
        assert_eq!(asked.2, b"https://systr.app/research/1");
        // Twice the quorum for a core rule: 10 % of 100, twice.
        assert_eq!(Petitions::<Test>::get(0).unwrap().quorum, 20);
        pass(30 * DAY);
        assert_eq!(stage(0), Stage::Vote { poll: 0 }, "not counted yet");
        count(0, 15, 5);
        pass(DAY);
        let p = Petitions::<Test>::get(0).unwrap();
        assert_eq!(p.stage, Stage::Accepted);
        assert_eq!(p.counts, Some((15, 5)));
        // The whole way is written down, with its times.
        let steps: Vec<_> = p.steps.iter().map(|(s, _)| *s).collect();
        assert_eq!(
            steps,
            vec![
                Stage::Collecting,
                Stage::Discussion,
                Stage::Research,
                Stage::Report,
                Stage::Writing,
                Stage::Proposal,
                Stage::Vote { poll: 0 },
                Stage::Accepted
            ]
        );
        assert!(p.steps.windows(2).all(|w| w[0].1 <= w[1].1));
    });
}

#[test]
fn hurdles_of_core_and_ordinary_rules() {
    let ends = |topic: &'static [u8], yes, no| {
        let mut end = Stage::Collecting;
        with_people(100, || {
            let (id, poll) = up_to_the_vote(topic);
            count(poll, yes, no);
            pass(31 * DAY);
            end = stage(id);
        });
        end
    };
    // ordinary: 10 votes, more yes than no
    assert_eq!(ends(b"promo-league", 6, 4), Stage::Accepted);
    assert_eq!(ends(b"promo-league", 5, 5), Stage::Rejected);
    assert_eq!(ends(b"promo-league", 9, 0), Stage::NoQuorum);
    // core: 20 votes, three quarters
    assert_eq!(ends(b"no-debt", 15, 5), Stage::Accepted);
    assert_eq!(ends(b"no-debt", 14, 6), Stage::Rejected);
    assert_eq!(ends(b"no-debt", 19, 0), Stage::NoQuorum);
}

#[test]
fn what_research_does_not_support_stops_a_core_rule_only() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_ok!(send(opening(2, b"promo-league", b"B")));
        assert_ok!(send(opening(3, b"spam-quota", b"C")));
        for id in 0..3 {
            sign(1..21, id);
        }
        pass(120 * DAY);
        assert_ok!(report(0, true, false));
        assert_eq!(stage(0), Stage::NotSupported);
        assert_ok!(report(1, true, false));
        assert_eq!(stage(1), Stage::Report);
        assert_ok!(report(2, false, true));
        assert_eq!(stage(2), Stage::NotSupported);
        // an ordinary rule's report is public for a shorter time
        pass(14 * DAY);
        assert_eq!(stage(1), Stage::Writing);
    });
}

// ------------------------------------------------------------------ attacks

#[test]
fn nobody_signs_twice_not_even_from_two_phones() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_ok!(send(signature(5, 0)));
        assert_noop!(send(signature(5, 0)), Error::SignedAlready);
        // A new phone is a new secret in the census, and the same person: it
        // is not on the roll this petition rests on.
        anew(5, 1_005);
        pass(DAY);
        assert_noop!(send(signature(1_005, 0)), Error::Proof);
        // The next roll knows the new phone only; the petition keeps its own.
        pass(30 * DAY);
        assert_eq!(Door::roll().unwrap().0, 1);
        assert_noop!(send(signature(1_005, 0)), Error::Proof);
        assert_noop!(send(signature(5, 0)), Error::SignedAlready);
        assert_eq!(signed(0), 1);
        // On a petition of the new roll it signs, once, and the old does not.
        assert_ok!(send(opening(2, b"no-debt", b"B")));
        assert_ok!(send(signature(1_005, 1)));
        assert_noop!(send(signature(5, 1)), Error::Proof);
    });
}

#[test]
fn nobody_off_the_roll_opens_or_signs_and_no_proof_is_used_elsewhere() {
    with_people(50, || {
        assert_noop!(send(opening(51, b"no-debt", b"A")), Error::Proof);
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_ok!(send(opening(2, b"promo-league", b"B")));
        assert_noop!(send(signature(51, 0)), Error::Proof);
        // Somebody else's proof under another petition, other words, another
        // tag.
        let Call::sign {
            nullifier, proof, ..
        } = signature(3, 0)
        else {
            unreachable!()
        };
        assert_noop!(
            send(Call::sign {
                petition: 1,
                nullifier,
                proof: proof.clone()
            }),
            Error::Proof
        );
        assert_noop!(
            send(Call::sign {
                petition: 0,
                nullifier: capita_ballot::Field32([1; 32]),
                proof
            }),
            Error::Proof
        );
        let mut other = opening(3, b"spam-quota", b"Mine");
        if let Call::open { title, .. } = &mut other {
            *title = b"Not mine".to_vec();
        }
        assert_noop!(send(other), Error::Proof);
        // Joined after the roll was made: with the next one.
        join(51, 1);
        assert_noop!(send(opening(51, b"spam-quota", b"C")), Error::Proof);
        pass(30 * DAY);
        assert_ok!(send(opening(51, b"spam-quota", b"C")));
    });
}

#[test]
fn a_flood_of_petitions_is_one_per_person_and_roll() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"1")));
        for topic in [&b"no-debt"[..], b"promo-league", b"new"] {
            assert_noop!(send(opening(1, topic, b"2")), Error::OpenedAlready);
        }
        // Thirty people make thirty petitions on one topic. The one members
        // sign goes on; the others keep nobody from it.
        for n in 2..31 {
            assert_ok!(send(opening(n, b"no-debt", b"noise")));
            assert_ok!(send(signature(n, u32::try_from(n - 1).unwrap())));
        }
        sign(1..26, 0);
        pass(90 * DAY);
        assert_eq!(stage(0), Stage::Discussion);
        assert!((1..30).all(|id| stage(id) == Stage::Collecting));
        assert_noop!(send(signature(90, 1)), Error::WrongStage);
        assert_eq!(Dues::<Test>::iter().count(), 1);
        // A new roll, a new petition – but this topic is taken.
        assert_noop!(send(opening(1, b"no-debt", b"3")), Error::TopicBusy);
        assert_ok!(send(opening(1, b"promo-league", b"3")));
    });
}

#[test]
fn a_block_takes_only_so_many() {
    with_people(100, || {
        RULES.with(|r| r.borrow_mut().per_block = 3);
        block();
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        sign(1..3, 0);
        let more = signature(3, 0);
        assert_eq!(
            Door::pre_dispatch(&more),
            Err(InvalidTransaction::ExhaustsResources.into())
        );
        assert!(RuntimeCall::Door(more.clone())
            .dispatch(RuntimeOrigin::none())
            .is_err());
        block();
        assert_ok!(Door::pre_dispatch(&more));
        assert_ok!(send(more));
    });
}

#[test]
fn a_topic_reworded_is_the_same_topic() {
    with_people(100, || {
        let (id, poll) = up_to_the_vote(b"no-debt");
        assert_noop!(
            send(opening(30, b"no-debt", b"Other words")),
            Error::TopicBusy
        );
        // An own topic for it does not exist.
        assert_noop!(
            send(opening(30, b"no-debts", b"Other words")),
            Error::UnknownTopic
        );
        count(poll, 0, 50);
        pass(31 * DAY);
        assert_eq!(stage(id), Stage::Rejected);
        assert_noop!(
            send(opening(30, b"no-debt", b"Other words")),
            Error::TopicRests
        );
        // A year after it got through (194 days and more are gone).
        pass(365 * DAY - 105 * DAY - 1);
        assert_noop!(
            send(opening(30, b"no-debt", b"Other words")),
            Error::TopicRests
        );
        pass(DAY);
        assert_ok!(send(opening(30, b"no-debt", b"Other words")));
    });
}

#[test]
fn a_small_group_does_not_use_up_the_topics_year() {
    with_people(2_000, || {
        // Twenty friends are enough for nothing: 2 % of 2 000 are 40.
        assert_ok!(send(opening(1, b"no-debt", b"weak")));
        sign(1..21, 0);
        // Others join in with a better one, in the first half of the round.
        pass(40 * DAY);
        assert_ok!(send(opening(500, b"no-debt", b"strong")));
        sign(500..545, 1);
        pass(5 * DAY);
        assert_noop!(send(opening(600, b"no-debt", b"late")), Error::TopicBusy);
        pass(45 * DAY);
        assert_eq!(stage(0), Stage::Collecting);
        assert_eq!(stage(1), Stage::Discussion);
    });
    with_people(2_000, || {
        // Alone, the weak one fails, and the topic does not rest.
        assert_ok!(send(opening(1, b"no-debt", b"weak")));
        sign(1..21, 0);
        pass(90 * DAY);
        assert_eq!(stage(0), Stage::Collecting);
        assert_ok!(send(opening(500, b"no-debt", b"strong")));
    });
}

#[test]
fn members_leaving_do_not_make_a_petition_easier() {
    with_people(5_000, || {
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_eq!(Petitions::<Test>::get(0).unwrap().needed, 100);
        sign(1..61, 0);
        MEMBERS.with(|m| *m.borrow_mut() = 1_000);
        pass(31 * DAY);
        assert_eq!(Door::roll().unwrap().1.members, 1_000);
        assert_eq!(Petitions::<Test>::get(0).unwrap().needed, 100);
        pass(60 * DAY);
        assert_eq!(stage(0), Stage::Collecting, "60 of 100, though 2 % are 20");
        // Neither does the quorum sink once the vote is open.
        let (id, poll) = up_to_the_vote(b"promo-league");
        assert_eq!(Petitions::<Test>::get(id).unwrap().quorum, 100);
        MEMBERS.with(|m| *m.borrow_mut() = 10);
        count(poll, 99, 0);
        pass(31 * DAY);
        assert_eq!(stage(id), Stage::NoQuorum);
    });
}

#[test]
fn few_members_need_twenty() {
    with_people(19, || {
        // Nothing could come of it, and a tag would hide nobody: no roll yet.
        assert_eq!(NextRoll::<Test>::get(), 0);
        assert_noop!(send(opening(1, b"no-debt", b"A")), Error::Roll);
        join(20, 1);
        block();
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_ok!(send(opening(2, b"spam-quota", b"B")));
        sign(1..20, 0);
        sign(1..21, 1);
        pass(90 * DAY);
        assert_eq!(stage(0), Stage::Collecting);
        assert_eq!(stage(1), Stage::Discussion);
    });
}

#[test]
fn a_core_change_under_an_ordinary_topic_gets_the_hurdles_of_a_core_rule() {
    with_people(100, || {
        for (id, topic) in [(0, &b"spam-quota"[..]), (1, b"promo-league")] {
            assert_ok!(send(opening(1 + id, topic, b"Two accounts for everybody")));
            sign(1..21, u32::try_from(id).unwrap());
        }
        pass(120 * DAY);
        let report = |petition, supported| {
            root(Call::report {
                petition,
                lawful: true,
                supported,
                core: true,
                text: b"It is about one person, one account.".to_vec(),
                basis: b"-".to_vec(),
            })
        };
        assert_ok!(report(0, false));
        assert_eq!(stage(0), Stage::NotSupported);
        assert_ok!(report(1, true));
        pass(30 * DAY);
        assert_ok!(propose(1));
        pass(14 * DAY);
        let p = Petitions::<Test>::get(1).unwrap();
        assert!(p.core);
        assert_eq!(p.quorum, 20);
        // The other way round nothing gets easier.
        assert_ok!(send(opening(3, b"no-debt", b"A")));
        sign(1..21, 2);
        pass(120 * DAY);
        assert_ok!(crate::tests::report(2, true, true));
        assert!(Petitions::<Test>::get(2).unwrap().core);
    });
}

#[test]
fn the_only_petition_taken_down_ends_the_round() {
    with_people(100, || {
        let down = |petition| {
            root(Call::take_down {
                petition,
                reason: Reason::Law,
            })
        };
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        sign(1..21, 0);
        pass(50 * DAY);
        assert_noop!(send(opening(2, b"no-debt", b"B")), Error::TopicBusy);
        assert_ok!(down(0));
        assert_ok!(send(opening(2, b"no-debt", b"B")));
        // One of a round long over does not touch the round of now.
        pass(90 * DAY);
        assert_eq!(stage(1), Stage::Collecting);
        assert_ok!(send(opening(3, b"no-debt", b"C")));
        assert_ok!(down(1));
        sign(1..21, 2);
        pass(90 * DAY);
        assert_eq!(stage(2), Stage::Discussion);
    });
}

#[test]
fn no_petition_collects_longer_than_its_roll_is_kept() {
    with_people(100, || {
        let kept = Door::roll().unwrap().1.kept_until;
        RULES.with(|r| r.borrow_mut().collect = 180 * DAY);
        pass(20 * DAY);
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        assert_eq!(Petitions::<Test>::get(0).unwrap().until, kept);
        // Nor does one that joins a round: its own roll has to last as well.
        pass(11 * DAY);
        assert_ok!(send(opening(1, b"promo-league", b"B")));
        RULES.with(|r| r.borrow_mut().collect = DAY);
        pass(30 * DAY);
        assert_noop!(send(opening(1, b"promo-league", b"C")), Error::TopicBusy);
    });
}

#[test]
fn the_authority_that_stays_silent_frees_the_topic_and_everybody_sees_it() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        sign(1..21, 0);
        pass((90 + 30 + 180) * DAY - 1);
        assert_eq!(stage(0), Stage::Research);
        pass(1);
        assert_eq!(stage(0), Stage::Unanswered);
        assert_noop!(report(0, true, true), Error::WrongStage);
        assert_ok!(send(opening(1, b"no-debt", b"Again")));
    });
}

#[test]
fn without_a_council_the_vote_waits_and_an_uncounted_one_frees_the_topic() {
    with_people(100, || {
        COUNCIL.with(|c| *c.borrow_mut() = false);
        assert_ok!(send(opening(1, b"no-debt", b"A")));
        sign(1..21, 0);
        pass(120 * DAY);
        assert_ok!(report(0, true, true));
        pass(30 * DAY);
        assert_ok!(propose(0));
        pass(20 * DAY);
        assert_eq!(stage(0), Stage::Proposal);
        COUNCIL.with(|c| *c.borrow_mut() = true);
        pass(DAY);
        assert_eq!(stage(0), Stage::Vote { poll: 0 });
        pass((30 + 14) * DAY + TRY_AGAIN);
        assert_eq!(stage(0), Stage::Uncounted);
        assert_ok!(send(opening(1, b"no-debt", b"Again")));
    });
}

#[test]
fn unlawful_words_go_the_record_stays_and_the_next_one_takes_the_place() {
    with_people(100, || {
        assert_ok!(send(opening(1, b"no-debt", b"names a neighbour")));
        assert_ok!(send(opening(2, b"no-debt", b"fine")));
        sign(1..41, 0);
        sign(1..26, 1);
        let down = |id| {
            root(Call::take_down {
                petition: id,
                reason: Reason::PrivatePerson,
            })
        };
        assert_ok!(down(0));
        assert_noop!(down(0), Error::WrongStage);
        assert_noop!(down(9), Error::UnknownPetition);
        assert_eq!(stage(0), Stage::TakenDown);
        assert!(WordsOf::<Test>::get(0).is_none());
        assert_eq!(Removed::<Test>::get(0).unwrap().0, Reason::PrivatePerson);
        assert_noop!(send(signature(50, 0)), Error::WrongStage);
        pass(90 * DAY);
        assert_eq!(stage(1), Stage::Discussion);
        // On its way: it ends, and the topic is free.
        assert_ok!(down(1));
        assert_ok!(send(opening(3, b"no-debt", b"new one")));
        // During the vote the words of the petition go, the vote goes on.
        let (id, poll) = up_to_the_vote(b"promo-league");
        assert_ok!(down(id));
        assert!(ASKED.with(|a| a.borrow()[poll as usize].0.is_empty()));
        assert_eq!(stage(id), Stage::Vote { poll });
        count(poll, 30, 0);
        pass(31 * DAY);
        assert_eq!(stage(id), Stage::Accepted);
    });
}

#[test]
fn switched_off_nothing_happens_and_nobody_gets_in() {
    with_people(100, || {
        RULES.with(|r| r.borrow_mut().on = false);
        assert_noop!(send(opening(1, b"no-debt", b"A")), Error::Shut);
        let kept = KEPT.with(|k| k.borrow().len());
        pass(100 * DAY);
        assert_eq!(KEPT.with(|k| k.borrow().len()), kept);
        assert_eq!(NextRoll::<Test>::get(), 1);
        // Phones see it: the roll has ended.
        assert!(Door::roll().unwrap().1.until < Door::now());
    });
}

#[test]
fn no_words_no_petition_and_only_the_authority_answers() {
    with_people(100, || {
        for title in [&b""[..], b"   ", &[0xff, 0xfe], &[b'a'; 121]] {
            assert_noop!(send(opening(1, b"no-debt", title)), Error::Words);
        }
        for call in [
            Call::take_down {
                petition: 0,
                reason: Reason::Law,
            },
            Call::propose {
                petition: 0,
                text: vec![],
            },
        ] {
            assert!(Door::validate_unsigned(TransactionSource::External, &call).is_err());
            assert!(RuntimeCall::Door(call)
                .dispatch(RuntimeOrigin::signed(1))
                .is_err());
        }
        // Nor does an account open or sign: nobody shall see who.
        assert!(RuntimeCall::Door(opening(1, b"no-debt", b"A"))
            .dispatch(RuntimeOrigin::signed(1))
            .is_err());
    });
}

#[test]
fn a_roll_is_kept_as_long_as_its_petitions_and_waits_for_room() {
    with_people(100, || {
        let (_, roll) = Door::roll().unwrap();
        assert_eq!(
            KEPT.with(|k| k.borrow()[0]),
            (roll.census_version, roll.until + 90 * DAY)
        );
        ROOM.with(|r| *r.borrow_mut() = 1);
        pass(31 * DAY);
        assert_eq!(NextRoll::<Test>::get(), 1);
        // The old one has ended: nobody opens on it.
        assert_noop!(send(opening(1, b"no-debt", b"A")), Error::Roll);
        ROOM.with(|r| *r.borrow_mut() = 2);
        block();
        assert_ok!(send(opening(1, b"no-debt", b"A")));
    });
}

#[test]
fn the_leaders_keep_their_order() {
    with_people(100, || {
        RULES.with(|r| r.borrow_mut().fewest = 1);
        for n in 1..8 {
            assert_ok!(send(opening(n, b"no-debt", b"A")));
        }
        for (id, votes) in [(0, 3), (1, 5), (2, 5), (3, 1), (4, 2), (5, 4), (6, 6)] {
            sign(1..votes + 1, id);
        }
        let round = TopicStates::<Test>::get(Topic::try_from(b"no-debt".to_vec()).unwrap())
            .round
            .unwrap();
        assert_eq!(
            round.leaders.into_inner(),
            vec![(6, 6), (1, 5), (2, 5), (5, 4), (0, 3)]
        );
    });
}
