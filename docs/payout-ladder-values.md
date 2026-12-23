# Payout ladder: which numbers are calm

For the owner, to decide by reading (task 1.12, `issuance.dose.*`). State 2026-12-22. Nothing has been changed: the ladder is built but not switched on, and the rules file still holds the old provisional numbers.

## In short

A birthday pays *step × age*. The step starts at 1 and may climb to 4, one per year, never down. Once a year two questions decide:

1. **Do the Capita lie around?** If too large a part of the last payouts is still in the wallets, the step stays.
2. **Are the wallets empty?** If enough of the members who buy have almost nothing left, the step goes up by one.

We let invented members live 12 years on the real rule code, in several hundred different worlds. The result:

- **With the present numbers the ladder is stuck.** The step stays at 1 even where people would like to spend two and a half times what they get. The reason: savers, sellers and older members (who get the most) always have something left, and somebody whose birthday was in November has hardly had time to spend. So more than half always "lies around", and question 1 always says stop.
- **No numbers made it jump wildly.** One step a year and "never down" keep it calm. The danger is only being stuck, or being pushed.
- **A better pair is 80 % and 30 %.**

## Recommendation

| Value | now | recommended | Why |
|---|---|---|---|
| `unspent_hold_above` – step stays if more than this lies around | 50 % | **80 %** | At 50 % the ladder is stuck in 14 of 30 worlds, at 80 % / 30 % in 5 |
| `empty_rise_above` – step climbs if more than this share of buyers is empty | 33.3 % | **30 %** | 25 % finds the right step more often (28 of 30 worlds instead of 25), but a group of 8 % of the members could push it; at 30 % it takes about 15 %. A step up can never be taken back, so we prefer a little too slow |
| `empty_below` – "empty" = less than this left of the last payout | 10 % | **10 %** (keep) | It matters little: at 5 % or 20 % the result differs in one world of ten. "A tenth left" is easy to explain |
| `min_active_members` – no decision with fewer members | 1 000 | **5 000** | Chance alone stops mattering from 300 members on. The reason is groups: 15 % of 1 000 are 150 people, 15 % of 5 000 are 750 |
| `window_days` – how far back we look | 365 | **365** (keep) | Shorter looks only at fresh payouts: everything seems to lie around |
| `step_date` – day of the decision | 1 January | **1 January** (keep) | Hardly matters: 18 to 22 % empty on any date, even if December is four times as busy |
| `working_age_lid` – ages 18 to 64 count as 18 | off | **off** (keep) | On, 40 % less is paid out. That is a question of fairness and of work, not of calm |
| `elderly_factor` – extra for older members | 1 | **1** (keep) | 1.5 pays out 14 % more, 2 pays 30 % more, and mostly to those who already have the most left over. It makes the ladder a little slower |

`start` 1, `rise` 1 and `max` 4 are decided and were not questioned. Good to know: the first step up doubles every birthday payout, and the yearly cap of 240 Capita trims step 4 for everybody above 60 and step 3 for everybody above 80.

## The strongest objection

**The people in these worlds are invented.** How much they want to spend, how many only save, how many sell: all guesses. The code, the money and the counting are real; the behaviour is not. If 60 % of the members only save, even 80 % / 30 % is stuck in 6 of 10 worlds. So:

- Take 80 % / 30 % as the numbers to *watch* during the alphas. The chain counts both signals already, although the ladder is off.
- Switch the ladder on only after one full year of real counts, and compare them with the first table below.

## Can a group push it?

Yes, more easily than we thought. All members of a group hand their Capita to one of them on 31 December and get them back on 2 January. Their wallets look empty, and only one looks full. [ADR 0050](adr/0050-age-ladder.md) assumed this needs more than a third of all buyers; it needs about a fifth at the present 33 %, and about 15 % of all members at 30 %.

Holding the ladder *down* is harder: 40 % of the members would have to stop spending for years.

**A better way to measure, for later:** look at each member not on 1 January, but when the next own payout arrives. Then everybody has had a whole year, and it no longer helps to hide Capita for one night. In the same 30 worlds 70 % / 40 % then finds the right step every time. That needs a small change in the code and your yes; it is noted as an open question.

## How far to trust it

- Rules, payouts, payments, purchases with money held by the market, closed accounts and the yearly decision are the functions the chain itself runs. Two small worlds were lived on the real chain code and in the simulator side by side: every wallet and every count agreed.
- Every simulated day the total of all Capita is compared with a second, separately written reading of rule 4, every payout too, and every 30 days all wallets are added up. Not one cent appeared or vanished, in worlds of up to 1.1 million people over 10 years (223 million Capita).
- Not simulated: prices, euros, credit, lost keys, people changing their habits because of the step.

## The tables

Produced by `cargo run --release -p capita-economy -- ladder` (1 to 3 minutes; `--part groups` for one part). Same numbers on every computer.

### What the ledger sees

A quarter savers; the ladder held on one step for 12 years. "Need": what buyers would like to spend in a year, against what step 1 pays them. Each cell: Capita unused / wallets empty on 1 January.

| Need | step 1 | step 2 | step 3 | step 4 | after a whole year, step 1 |
|---|---|---|---|---|---|
| 45 % | 95 % / 8 % | 98 % / 3 % | 99 % / 1 % | 99 % / 1 % | 91 % / 16 % |
| 76 % | 88 % / 14 % | 96 % / 7 % | 98 % / 3 % | 98 % / 3 % | 78 % / 28 % |
| 101 % | 82 % / 19 % | 94 % / 9 % | 97 % / 5 % | 97 % / 4 % | 69 % / 37 % |
| 130 % | 78 % / 23 % | 91 % / 12 % | 95 % / 7 % | 97 % / 5 % | 63 % / 45 % |
| 179 % | 70 % / 29 % | 85 % / 17 % | 92 % / 11 % | 95 % / 7 % | 53 % / 53 % |
| 222 % | 64 % / 35 % | 82 % / 21 % | 88 % / 14 % | 93 % / 10 % | 49 % / 56 % |
| 265 % | 59 % / 40 % | 78 % / 23 % | 84 % / 17 % | 90 % / 11 % | 43 % / 61 % |
| 324 % | 56 % / 44 % | 71 % / 29 % | 81 % / 21 % | 86 % / 15 % | 40 % / 65 % |
| 407 % | 51 % / 48 % | 67 % / 33 % | 75 % / 25 % | 82 % / 20 % | 36 % / 68 % |
| 542 % | 49 % / 50 % | 60 % / 38 % | 68 % / 30 % | 75 % / 25 % | 36 % / 70 % |

### Which values find the step people need

30 worlds: need 40 % to 550 %, savers 10, 25 and 40 %. Too low / too high: one whole step or more beside the need after 12 years.

| hold above / rise above / empty below | too low | fits | too high |
|---|---|---|---|
| 50 / 33 / 10 | 14 | 16 | 0 |
| 70 / 33 / 10 | 8 | 22 | 0 |
| 80 / 33 / 10 | 8 | 22 | 0 |
| 80 / 30 / 10 | 5 | 25 | 0 |
| 80 / 25 / 10 | 2 | 28 | 0 |
| 90 / 20 / 10 | 0 | 29 | 1 |
| 60 / 20 / 10 | 11 | 19 | 0 |
| 60 / 25 / 10 | 11 | 19 | 0 |
| 60 / 30 / 10 | 11 | 19 | 0 |
| 60 / 40 / 10 | 12 | 18 | 0 |
| 70 / 20 / 10 | 4 | 26 | 0 |
| 70 / 25 / 10 | 4 | 26 | 0 |
| 70 / 30 / 10 | 5 | 25 | 0 |
| 70 / 40 / 10 | 12 | 18 | 0 |
| 80 / 20 / 10 | 0 | 29 | 1 |
| 80 / 40 / 10 | 12 | 18 | 0 |
| 90 / 25 / 10 | 2 | 28 | 0 |
| 90 / 30 / 10 | 5 | 25 | 0 |
| 90 / 40 / 10 | 12 | 18 | 0 |

Measured after a whole year instead (each member when the next payout arrives):

| hold above / rise above / empty below | too low | fits | too high |
|---|---|---|---|
| 60 / 50 / 10 | 4 | 26 | 0 |
| 70 / 40 / 10 | 0 | 30 | 0 |
| 70 / 45 / 10 | 2 | 28 | 0 |
| 70 / 50 / 10 | 4 | 26 | 0 |
| 80 / 45 / 10 | 2 | 28 | 0 |
| 80 / 50 / 10 | 4 | 26 | 0 |

### What counts as empty

The ten needs with a quarter savers, hold above 80 %, rise above 30 %. Too low / fits / too high out of ten.

| Empty = less left than | wallets empty, need about 100 % | too low / fits / too high |
|---|---|---|
| 5 % of the last payout | 18 % | 3 / 7 / 0 |
| 10 % of the last payout | 19 % | 2 / 8 / 0 |
| 20 % of the last payout | 20 % | 1 / 9 / 0 |
| 30 % of the last payout | 23 % | 0 / 10 / 0 |

### How big a group must be to move the ladder

Push: all hand their Capita to one of them on 31 December and get them back on 2 January; the world is content with step 1. Hold back: a group that spends nothing for years, in a world that needs step 3.

| hold above / rise above / empty below | pushes a step up | keeps the ladder on step 1 |
|---|---|---|
| 50 / 33 / 10 | more than 40 % | happens without a group |
| 70 / 33 / 10 | 20 % of the members | 25 % of the members |
| 80 / 33 / 10 | 20 % of the members | 40 % of the members |
| 80 / 30 / 10 | 15 % of the members | 40 % of the members |
| 80 / 25 / 10 | 8 % of the members | 40 % of the members |
| 90 / 20 / 10 | 2 % of the members | more than 40 % |

The pushing group, what each way of measuring sees (step 1, need about 100 %):

| Group | wallets empty on 1 January | wallets empty after a whole year |
|---|---|---|
| 0 % | 19 % | 37 % |
| 2 % | 20 % | 37 % |
| 4 % | 21 % | 39 % |
| 6 % | 23 % | 41 % |
| 8 % | 25 % | 43 % |
| 10 % | 25 % | 42 % |
| 12 % | 27 % | 42 % |
| 15 % | 29 % | 46 % |
| 20 % | 33 % | 50 % |
| 25 % | 36 % | 51 % |
| 30 % | 42 % | 56 % |
| 35 % | 43 % | 57 % |
| 40 % | 47 % | 60 % |

### How many members must be active

The same world (content with step 1), 12 times with other dice, 7 decisions each. False alarms: decisions in which chance alone lifts the empty wallets above the line.

| Active members | wallets empty, lowest … highest | false alarms at 25 % | at 20 % |
|---|---|---|---|
| 100 | 3 % … 28 % | 11 of 84 | 49 of 84 |
| 300 | 14 % … 24 % | 0 of 84 | 25 of 84 |
| 1000 | 15 % … 22 % | 0 of 84 | 15 of 84 |
| 3000 | 16 % … 22 % | 0 of 84 | 26 of 84 |
| 10000 | 16 % … 20 % | 0 of 84 | 17 of 84 |
| 30000 | 17 % … 20 % | 0 of 84 | 16 of 84 |

### The day of the decision

Wallets empty on that day (need about 100 %), when people spend in December as always, twice or four times as much.

| Step date | as always | twice | four times |
|---|---|---|---|
| 01-01 | 19 % | 19 % | 22 % |
| 02-01 | 18 % | 20 % | 22 % |
| 04-01 | 19 % | 19 % | 21 % |
| 07-01 | 19 % | 19 % | 20 % |
| 10-01 | 19 % | 19 % | 20 % |

### The window

Unused / empty on 1 January, counting only members paid within the window.

| Window | content with step 1 | needs step 3 |
|---|---|---|
| 90 days | 94 % / 5 % | 80 % / 16 % |
| 180 days | 89 % / 9 % | 70 % / 27 % |
| 270 days | 86 % / 14 % | 63 % / 35 % |
| 365 days | 82 % / 19 % | 59 % / 40 % |

### Year by year, with waves and fake accounts

The step on each 1 January from year 2 on; 3 000 people, at least 1 000 active.

| World | 50 / 33 / 10 (now) | 80 / 30 / 10 |
|---|---|---|
| content with step 1, steady growth | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| content with step 1, four fifths join within 3 months of year 5 | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| needs step 2, the same wave | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 2 2 2 2 2 2 |
| needs step 3, steady growth | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 2 2 2 2 2 2 2 2 2 |
| needs step 4, steady growth | 1 1 1 1 2 2 2 2 2 2 2 2 | 1 1 1 2 3 3 3 3 3 3 3 3 |
| content with step 1, 2 % fake accounts that pass every payout on | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| content with step 1, 5 % fake accounts | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| content with step 1, 10 % fake accounts | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| content with step 1, half of all sales held by the market | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |
| content with step 1, nobody sells but neighbours | 1 1 1 1 1 1 1 1 1 1 1 1 | 1 1 1 1 1 1 1 1 1 1 1 1 |

### If the guesses about people are wrong

The same ten needs, one guess changed at a time. Too low / fits / too high out of ten.

| World | 50 / 33 / 10 (now) | 80 / 30 / 10 | 80 / 25 / 10 |
|---|---|---|---|
| as above, 2 000 people | 5 / 5 / 0 | 2 / 8 / 0 | 0 / 10 / 0 |
| only 2 of 100 sell | 5 / 5 / 0 | 2 / 8 / 0 | 0 / 10 / 0 |
| 15 of 100 sell | 5 / 5 / 0 | 3 / 7 / 0 | 1 / 9 / 0 |
| 20 of 100 fetch months late | 5 / 5 / 0 | 3 / 7 / 0 | 1 / 9 / 0 |
| 60 of 100 only save | 6 / 4 / 0 | 6 / 4 / 0 | 5 / 5 / 0 |
| nobody only saves | 3 / 7 / 0 | 1 / 9 / 0 | 0 / 10 / 0 |
| everybody joins in year 1 | 5 / 5 / 0 | 2 / 8 / 0 | 0 / 10 / 0 |
| every sale held by the market | 5 / 5 / 0 | 4 / 6 / 0 | 3 / 7 / 0 |

### Lid and elderly factor

The same world on step 1.

| Switch | created in the last year | need | unused / empty |
|---|---|---|---|
| as now: full age, no extra | 122338 Capita | 179 % | 70 % / 29 % |
| working-age lid on (18 to 64 count as 18) | 73898 Capita | 290 % | 62 % / 42 % |
| elderly × 1.5 | 139494 Capita | 155 % | 75 % / 28 % |
| elderly × 2 | 159599 Capita | 140 % | 75 % / 30 % |
