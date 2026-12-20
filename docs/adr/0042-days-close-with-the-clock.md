# ADR 0042 – Days close when the clock moves, members are counted by age

Status: accepted (2026-12-20). Built: `pallets/capita/src/days.rs` (`OnTimestampSet`, `close_due_days`, `AgeCounts`), runtime `pallet_timestamp::Config::OnTimestampSet = (Aura, Capita)`, spec_version 17. Task 2.45.

## Context
- ADR 0036: the live numbers of a day are counted once, when the day closes; birthdays and welcome gifts are paid with the numbers of their own day, so a call must find its day closed.
- Until now the first call of a day closed it (and every day missed before it). The benchmarks of task 2.35 (PR 50) found three gaps: after a halt of several days one call closed all of them; the first day under new rules counted the age weights of all members anew (every birthday cohort, 366 × 130 entries and growing with the members); neither was in any weight. And the euro door and the credential pallet call into Capita (`do_purchase`, `do_attest`, `do_move`, `do_set_status`) with weights of their own, so they could close a day unweighed.

## Options
- **Keep closing in calls, weigh every call with the worst case.** Every call would pay for many days and a recount: wrong by orders of magnitude, and still unbounded.
- **`on_initialize`.** Runs before the block's timestamp is set: it sees the time of the block before, so the first block of a new day would still have calls before the close.
- **`on_idle` with a cursor.** Only leftover weight, after the calls: calls of a new day would run before their day closes.
- **The timestamp hook (`OnTimestampSet`).** The time inherent is the first transaction of every block; the hook runs inside it, after the new time is stored and before any call.
- For the recount: **spread it over blocks** (the tip of the task) – calls would wait for it on the first day of new rules; or **count members by age** as well as by birthday, so a sum over ages (at most some 130 entries) replaces the recount.

Naive second opinions (Haiku, Sonnet; root `CLAUDE.md` Work 9): both proposed a cursor with a fixed number of days per block and a counter kept as members come and go; Sonnet proposed `on_initialize` for the day that just began (not taken: it sees the time of the block before). Taken: a bounded number of days per block; the counter by age.

## Decision
1. **The clock closes the days.** `pallet-capita` implements `OnTimestampSet`; the runtime names it after Aura. Setting the time closes the days not closed yet, in order, at most `DAYS_PER_BLOCK` (8) in one block, and registers their weight in the block (mandatory class). A day closes as a whole or not at all (a storage layer per day); one that cannot close stays open and is tried with the next block.
2. **No call closes a day.** A call whose day is not closed yet (only in the blocks right after a halt) fails with `DayNotClosed` and can be sent again a few blocks later. The calls are weighed alone: the share for closing a day and its refund are gone, and so is the gap of the door and credential calls.
3. **Members by age.** `AgeCounts` (age → how many, on the last closed day) grows and shrinks with `BirthdayCohorts`. A close moves the cohort of its date one year up and sums the weights of all ages under the rules of its day: new rules need no recount, `WeightsCountedWith` is gone. `WeightOfVerifiedMembers` is the sum at the last close; a member who joins during the day counts from the next close – the live numbers are the same as before, since they were only counted at the close.
4. **Weight.** `close_day` is benchmarked with two full cohorts and 131 ages. The value in `weights.rs` is an estimate on top of the last measurement until `scripts/benchmark-pallet.sh --host capita-mini` measures it again.

## Not decided here
- **The history of the rules** stays one stored list read by every call (weights hold 16 versions). Bounding it needs a way for accounts that did not claim for many versions to catch up, since nothing lapses (claim window off): task 2.66, ADR 0043.

## Consequences
- After a halt of a year the chain catches up within 46 blocks (under 5 minutes); until then calls wait.
- Tests and benchmarks that jump the clock close the days in between with `catch_up_days()`, as the blocks they leave out would.
- No storage migration: no chain with state of an older version runs; a test chain starts afresh.
