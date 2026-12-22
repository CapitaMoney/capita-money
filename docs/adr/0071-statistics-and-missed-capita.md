# ADR 0071 – Statistics read from the chain, and what one could have been given

Status: built 2026-12-22 (engine half of task 2.16; counter of task 2.14), test data only. The look of the page, the guided tour and the report button wait for the concepts 2.1 and 2.3.

## Decision
1. **The ledger counts, the app reads.** The page shows the live numbers of the last closed day (`Capita::DayRecords`) and the sums over all events (`Capita::PublicTotals`), read like a balance – through the light client or the test network's node. No indexer, no server that counts, nothing to trust.
2. **Members by age** come from `Capita::AgeCounts`, one read per age, only when somebody taps for them: kids, working age, pension age as in `issuance.age_group.*`.
3. **Small groups are not shown** (`statistics.smallest_group`, 10, owner O18). The total is public, so hiding one group alone would hide nothing: the next smallest go too, until at least two are hidden and together they are no small group either.
4. **The missed-Capita counter** (rule 5): on the home screen of somebody who is not verified, one calm line. After a verification ran out: what the birthdays since then would have paid, each at the numbers of its own day. Before the first verification: the welcome gift that waits. No deadline, no push (owner O142).
5. **The demo shows no figure:** there is no ledger to count, and invented ones would be false.

## Limits
- Hiding small groups is manners, not secrecy: the numbers by age lie open on the chain, and whoever reads it directly sees every group.
- Before the first verification the app knows no date of birth, so it cannot count birthdays.
- Whether features stay visible but greyed out until verified is not built here.

## Tests
`runtime/src/tests.rs` writes the bytes (`the_app_reads_the_statistics_as_the_runtime_wrote_it`), `app/tests/statistics.test.mjs` reads them; `app/tests/money.test.mjs`, `logic.test.mjs` for the counter.
