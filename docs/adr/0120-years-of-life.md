# ADR 0120 – One verification per year of life

Status: built 2026-12-24 (task 2.74), **not in force**: `issuance.years.on = false` and `issuance.payout.policy` stays `age-weight`, so no running or new chain pays anything more than before (one case less, see Consequences). Rules 4 and 5, owner O149 and O150 (both 2026-12-24). Builds on [ADR 0050](0050-age-ladder.md) (payout step × age) and [ADR 0044](0044-new-member-hold.md) (seven days).

## Context
The owner first (O149) wanted a stair: e-mail = newborn, 0 Givens; each further verification claims the next year of life at once, year k = k Givens; who stops gets the next year when it is over. Later the same day (O150): e-mail, then the ID; no Givens before it, for a selfie alone lets one person have a hundred accounts; then the past years flow in, for example one a week (18 years = 171 Givens); full yearly payout from the ID on; bank account and address only where a feature needs them.

Both are one engine with other rule values. The rules file holds O150; every step of O149 is in the table, those not in use closed.

## Decision
- **One bit per year and account** (`capita_core::issuance::years`): which years of life were paid, whoever paid them – a step, the flow of the past, a birthday, the welcome gift (year 1). Nothing pays a year whose bit is set. So no year pays twice, in whatever order steps, documents and new rules come, and no year is lost for another one. Beside it stands where the past ends (`until`): up to there years flow in, above it birthdays pay.
- **What a year pays** = what its birthday would pay. With the age ladder on its first step that is 1 Given per year of age; with the use signals off (`issuance.dose.signals = false`) the step stays where it is, on a new chain the first. While the years are on there is no separate welcome gift.
- **Ways to a past year:** a step of the table that is open (each once, `credential.prove`) · the flow after the step `full_from`, one year every `back_pay_days`, only while the verification holds · for who stopped before `full_from`, one year every `next_year_days`, each with a face check.
- **What stays:** seven days before new Givens can be used; before `full_from` nothing leaves the account (paid, given, lent, moved away). What is still locked when an account closes is gone.
- **The document begins the hold anew.** Only now can it show that this person has another account.
- **Payday = the birthday**, once a document proves the date. Nothing before it is paid by date.
- **A corrected date of birth** sets the end of the past anew: the age of today, less the birthdays that passed unpaid because the check had run out. Years paid stay paid, whatever date they were paid under; all others still come.
- **A step is a claim** of an identity service with one attribute (number 1000 + step), without name and date of birth. Its reference is the keyed hash of what was proven (a bank account, an address). The chain gives each reference to one person per step. When an account moves, its steps go along. What the new key proved before is given back with its year; the person may prove it again. The document is never such a claim: it makes a member.
- **Bank cent and address letter:** an interface with stand-ins in the tests (`services/issuer/src/steps.rs`). No bank, no post, no way to reach it from outside, and both steps are closed in the rules.
- **App:** plain cards on the home screen, one at a time, German and English: the document, the next step ("to claim your 3rd year …"), how much of the past has come and when the next year does. A card for a step appears only when the rules offer it and the app has a screen for it; today that is the document.

| value (`issuance.years.*`) | start | status |
|---|---|---|
| `on` | false | default |
| `full_from` | document | default, Offene Frage |
| `back_pay_days` | 7 (0 = no past) | default, Offene Frage |
| `next_year_days` | 365 | decided |
| `step` | e-mail 0, document 0; closed: selfie 1, bank cent 1, letter 1, face check 1 | default |

## Members of a running chain
Accounts and rule versions carry new fields. `ToV2` (`pallets/capita/src/migrations.rs`) converts them in the block of the update; the rehearsal runs it on states of runtime 32 (`runtime/states/32/`). Nobody's balance changes. When the years are switched on later, members get what everybody gets: the years they were paid as birthdays do not come again, the past before them flows in, less the welcome gift.
- **Limit:** one block converts about 10 000 accounts. More need a migration over several blocks, before such a chain exists.
- App and chain go together: the new app reads the new form only. `transaction_version` rises to 7, for the form of the rules in `enact_params` changed.
- The old records do not say which birthdays were paid. Those between the opening of the account and today count as paid, also one missed because the check had run out: it matters only if the date of birth is corrected later. Whose date was corrected before this update may get one birthday again.

**Switching it on:** at the beginning of a day (UTC; anything else is refused, for the numbers of a day follow the rules at its beginning), with no rate on the ladder: `on = true`, `payout.policy = "age-ladder"`, `params_version` + 1, `enact_params`; and `update_issuer` with the step attributes if steps besides the document are opened.

## Simulator (ADR 0080)
`cargo run --release -p capita-economy --bin economy -- past`: 10 000 people, 15 years, amounts in Givens.

| the crowd joins over ten years | year 1 | year 2 | year 3 | year 15 | exist at the end | per living member |
|---|---|---|---|---|---|---|
| welcome gift, birthdays only (without this ADR) | 28 879 | 101 605 | 121 150 | 410 639 | 3 423 255 | 332 |
| years, no past | 26 632 | 102 667 | 119 592 | 417 953 | 3 404 560 | 328 |
| a past year a day | 1 928 765 | 760 839 | 688 707 | 1 000 506 | 12 433 551 | 1 206 |
| **a past year a week** (rules file) | 646 695 | 1 560 987 | 783 652 | 989 810 | 12 260 981 | 1 188 |
| a past year a month | 92 082 | 352 131 | 595 714 | 933 889 | 10 268 042 | 985 |

| everybody joins in year 1 | year 1 | year 2 | year 3 | year 15 | exist at the end | per living member |
|---|---|---|---|---|---|---|
| welcome gift, birthdays only | 145 548 | 466 484 | 411 818 | 438 548 | 5 800 500 | 535 |
| years, no past | 137 433 | 467 509 | 414 898 | 443 709 | 5 854 030 | 536 |
| a past year a day | 9 943 784 | 1 045 349 | 408 750 | 437 851 | 14 347 594 | 1 327 |
| **a past year a week** | 3 327 686 | 6 845 952 | 907 944 | 436 430 | 14 064 652 | 1 305 |
| a past year a month | 459 121 | 1 627 250 | 2 382 198 | 442 256 | 13 968 337 | 1 294 |

- Run before members were counted only while verified ([ADR 0036](0036-payout-schedule.md), 2026-12-24); since then the numbers differ by up to two percent, which changes nothing below.
- With the past there is 2.4 to 3.6 times as much money as without. How fast it flows hardly changes the sum, only when it comes.
- Weekly, a crowd that joins at once gets three quarters of all fifteen years' new money in the first two. There has to be something to buy by then.
- A year a week is not even: a sixty-year-old gets 1 in the first week and 60 in the last.

## Attack cases
| attack | what happens | test |
|---|---|---|
| the same step twice | refused, on the same account and for another person's bank account | `a_step_counts_once`; credential pallet |
| steps on two devices (two keys) | the account moves to the new key; the year is given back, the step stays used | `steps_under_a_second_key_are_given_back_when_the_account_moves` |
| a thousand accounts that stop at the selfie | nothing they hold can be spent, given or moved | `a_thousand_selfies_bring_nothing_that_can_be_spent` |
| mass baby accounts led by a parent | a newborn has no past; a child of 5 brings 15 | `a_baby_brings_nothing_and_a_child_its_few_years` |
| wrong date of birth, corrected later | no year comes twice, the same birthday neither | `a_date_of_birth_corrected_later_pays_no_year_twice` and the property test |
| leave before the document, come back | what was locked is gone | `who_leaves_before_the_document_leaves_nothing_behind` |

`no_year_of_life_pays_twice` mixes steps, documents with two dates and claims at random. The storms ([ADR 0081](0081-red-team.md)) run with the years on in two of three.

## Consequences
- **With the years off one thing changes:** after a corrected date of birth a birthday that was paid already does not pay again. Before, it did. (And nobody is paid for a year of life above 127.) One small loss: whoever got the welcome gift as an adult and is then corrected to a newborn, or a baby misread as older and corrected back, gets no Given for the first birthday, for the gift counted as year 1. For members from before the update see also above: birthdays missed then.
- Weights of all calls that account an account rise by 70 reads, on or off.
- If more than 70 past years are due in one call (only with a year a day), or `min_level` falls while an account sleeps, the rest comes later than for somebody who claims often. Nothing is lost.

## Review
Two rounds with fresh eyes before the merge (2026-12-24) found no way to be paid twice or to spend what is locked under the rules in the file, but faults that would show once rules change on a running chain: a birthday paid while the years were off flowed in again; the welcome gift came on top of a claimed first year; a date corrected by a check too weak to count was forgotten; switching on in the middle of a day priced the first year by the old formula; a lender or the holding fee could reach locked Givens; the app did not offer the past to members from before; uncounted work; the call version; a step held by a key that no longer counts. Repaired, the money faults each with a test. Left as it is, for it only delays: the third point of the consequences.

The random test `no_change_of_the_rules_pays_a_year_twice` now changes the rules as well and compares to the cent what was created with the years marked as paid. It ran once with 200 000 histories; in the checks it runs with 4 000.

## Alternatives
- *A counter from below and the highest birthday paid from above* instead of a bit per year, as built first: 12 bytes less per account. The review showed that a misread date of birth then costs years that were never paid, and that every change of rules needs its own special case.
- *The whole past at once with the document:* one stolen document would bring up to 1 830 Givens on one day; the flow stops when the account does.
- *A pot from which the past is paid:* would need a stock; every Given is made for one person (rule 4).

## Offene Fragen
- Offene Frage (2discuss AU): how exactly the past is released – the simulator's numbers above are for that talk. Weekly is the owner's example, not a decision.
- Offene Frage: is the document the step from which the full yearly amount counts? O150 says "from the ID on"; `full_from` stays provisional until the owner confirms it.
- Offene Frage (AH): people without a passport or identity card with a chip; the German identity card, whose photo the own check cannot read.
- Offene Frage: a parent opens the account of a child and gets its past as holder of the account; rule 5 names no limit besides the child's few years.
