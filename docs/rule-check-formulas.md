# Rule check: the payout formulas compared

What the named versions of the open payout formulas ([ADR 0037](adr/0037-swappable-formulas.md)) do at 100, 1 000 and 100 000 members over 5 years, and what the backing measures do when sales are limited by the Capita that exist. Produced by `tools/rule-check` with the rules file and the same core code the chain runs:

```bash
cargo run --release -p capita-rule-check -- compare > out.md
```

Each version changes one formula against the rules file, everything else stays. The members, sales and the drought are the same for all versions and named assumptions (guesses, listed in the output below; `tools/rule-check/src/lib.rs`, `Assumptions`). Expected values, no randomness. Nobody buys Capita (rule 3, earn only, owner O86): the euro door of the first comparison (2026-11-29) is gone, and so are the recruit commission (dropped, O93) and the digi-pot (dropped, O56). Change the rules file or an assumption and run again; the tables below are the unedited output of 2026-12-22.

## What the tables show (Claude, with these assumptions)

**First tables – sales as the members want them, whatever circulates.** This compares the formulas with each other; it overstates every payout, because members pay with Capita that may not exist yet (see the money limit below).

- **The rules file (O33 uncovered room, O34 ceiling):** in year 1 a weighted year pays about 0.38–0.40 (a 40-year-old 6.84–7.20 on the birthday); once the members stop joining (assumption: all join in year 1, sales per member stay flat) the payouts and welcome gifts have used the room, and a weighted year pays 0.03–0.05. Backing stays at or above 100 % all the time.
- **payout = `flat-per-person` (O30):** everyone weighs one year, so the same room gives each person far more per weighted year; the ceiling rises to its maximum 4.00 by year 3, and the rest stays unissued. Everybody gets the same 4.00 a year, a 90-year-old as a baby. Vermutung (Claude, ungeprüft): this is the version that reads „Jeder bekommt das Gleiche“ (O85) and „so oder gar nicht“ (O91) literally; nothing decided.
- **payout = `age-ladder` (O-V5, [ADR 0050](adr/0050-age-ladder.md), built, not in force):** every birthday pays 1.00 per year of age from the first day, a 40-year-old 40, without falling days. The simulation has no wallets, so the two use signals say nothing and the ladder stays on its first step; circulation outgrows sales, which is the point of the formula: use decides, not backing.
- **backing = `full-revenue` (O32 as written):** the same sales pay again every year; Capita in circulation grow to ≈ 3.6 × a year's sales by year 5, backing falls to 28 %.
- **backing = `money-target` (C12, 2 months):** Capita may reach only 2 months of sales; the seeds alone fill that, so nearly nothing is paid.
- **distribution = `verified-only`:** a little more in year 1 (nothing kept for those about to join), the same later.
- **release = `straight-baseline` / `never-falling`:** the same payouts as the rules file here, because the baseline never rose above the ceiling's start 1.00. They differ only once the market pays more than the ceiling.

**Money limit – sales at most the Capita in circulation × turns a year** (1 000 members, each backing measure):

- **`uncovered-room` (rules file): at 0.5 and 1 turn a year no birthday is ever paid.** Circulation stays at the seeds (1 Capita per member), and 97–98 % of the wanted sales cannot be paid (year 5: 29 000 of 30 000 missed). At 1.5 turns the first birthdays come, but in year 5 a weighted year pays 0.02 and 90 % of the sales are still missed. At 3 turns the sales are paid in full by year 5. The reason is in the formula: the room is the revenue of 365 days − the Capita in circulation, and with earn only the revenue is at most circulation × turns, so **the room opens only while a Capita changes hands more often a year than `issuance.baseline.backing_target` (100 %: more than once)**. Makers who keep their Capita stop all payouts – C120 point 1, in numbers. A trap: little money → few sales → no room → no new money.
- **`full-revenue`** gets out of the trap even at 0.5 turns (slowly) and pays nearly the wanted sales at 1.5 turns by year 5 – with the backing falling as above.
- **`money-target`** pays nothing up to 3 turns.
- The dial is enough to move the threshold: with `issuance.baseline.backing_target` = 50 % (a rules-file edit, run by hand on a copy of `alpha.toml`, not in the tables below) 1 turn a year opens the room (year 5: circulation 6 948, a weighted year 0.13), 1.5 turns pay nearly all wanted sales (missed 1 451 of 30 000), 0.5 turns still nothing.

For the value session (owner O120, nothing decided): under earn only the open question is less which formula than whether Capita are spent at all (C121: the shelf). Levers the code already has, each a rules-file edit: backing target below 100 %, a larger seed, `full-revenue`. Real turnover of a new community currency: unknown; Offene Frage.

## Output

Rules file `alpha.toml` (set `alpha`, params_version 5).

Formulas of the rules file:

- `issuance.payout.policy` = `age-weight`
- `issuance.backing.policy` = `uncovered-room`
- `issuance.distribution.policy` = `members-and-expected`
- `issuance.release.policy` = `lowest-of-hold-days`

Assumptions (guesses): members join evenly over 365 days and verify 30 days after joining; members want paid sales of 30.00 Capita per verified member and year; drought from day 820 for 120 days at 30 % of the sales; 15 % kids, 12 % of pension age; residence unknown (yearly cap = `issuance.gni.default`). Nobody buys Capita (rule 3, earn only).

Columns: year; Capita in circulation; issued by the schedule (birthdays and welcome gifts); of it by birthdays; backing % (revenue of the last 365 days ÷ circulation); distribution baseline, payout ceiling and paid per weighted year on the last day; a 40-year-old's birthday on the last day; days of the year on which a weighted year paid less than the day before.

### 100 members, sales not limited by the money

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 288.68 | 288.68 | 196.68 | 441 | 0.40 | 1.00 | 0.40 | 7.20 | 26 |
| rules file | 3 | 2 224.94 | 2 224.94 | 2 124.94 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 49 |
| rules file | 5 | 2 831.83 | 2 831.83 | 2 731.83 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 134.00 | 134.00 | 42.00 | 950 | 11.39 | 1.00 | 1.00 | 1.00 | 4 |
| payout = `flat-per-person` | 3 | 800.62 | 800.62 | 700.62 | 288 | 15.08 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 1 600.62 | 1 600.62 | 1 500.62 | 187 | 13.99 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `age-ladder` | 1 | 1 725.00 | 1 725.00 | 1 633.00 | 73 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 3 | 10 069.00 | 10 069.00 | 9 969.00 | 22 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 5 | 18 869.00 | 18 869.00 | 18 769.00 | 15 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| backing = `full-revenue` | 1 | 349.70 | 349.70 | 257.70 | 364 | 0.52 | 1.00 | 0.52 | 9.36 | 29 |
| backing = `full-revenue` | 3 | 5 061.15 | 5 061.15 | 4 961.15 | 45 | 0.86 | 1.00 | 0.86 | 15.48 | 13 |
| backing = `full-revenue` | 5 | 10 593.24 | 10 593.24 | 10 493.24 | 28 | 1.04 | 1.04 | 1.04 | 18.72 | 0 |
| backing = `money-target` | 1 | 103.84 | 103.84 | 11.84 | 1226 | 0.04 | 1.00 | 0.04 | 0.72 | 1 |
| backing = `money-target` | 3 | 368.93 | 368.93 | 268.93 | 626 | 0.00 | 1.00 | 0.00 | 0.00 | 8 |
| backing = `money-target` | 5 | 460.10 | 460.10 | 360.10 | 652 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 311.11 | 311.11 | 219.11 | 409 | 0.43 | 1.00 | 0.43 | 7.74 | 24 |
| distribution = `verified-only` | 3 | 2 229.64 | 2 229.64 | 2 129.64 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 48 |
| distribution = `verified-only` | 5 | 2 832.30 | 2 832.30 | 2 732.30 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 288.68 | 288.68 | 196.68 | 441 | 0.40 | 4.00 | 0.40 | 7.20 | 26 |
| release = `straight-baseline` | 3 | 2 224.94 | 2 224.94 | 2 124.94 | 103 | 0.03 | 4.00 | 0.03 | 0.54 | 49 |
| release = `straight-baseline` | 5 | 2 831.83 | 2 831.83 | 2 731.83 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 288.68 | 288.68 | 196.68 | 441 | 0.40 | 1.00 | 0.40 | 7.20 | 26 |
| release = `never-falling` | 3 | 2 224.94 | 2 224.94 | 2 124.94 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 49 |
| release = `never-falling` | 5 | 2 831.83 | 2 831.83 | 2 731.83 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |

### 1 000 members, sales not limited by the money

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 3 455.78 | 3 468.04 | 2 550.04 | 364 | 0.38 | 1.00 | 0.38 | 6.84 | 0 |
| rules file | 3 | 22 215.14 | 22 216.55 | 21 216.55 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 47 |
| rules file | 5 | 28 401.59 | 28 404.04 | 27 404.04 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 1 326.10 | 1 330.10 | 412.10 | 951 | 11.28 | 1.00 | 1.00 | 1.00 | 0 |
| payout = `flat-per-person` | 3 | 8 008.76 | 8 020.76 | 7 020.76 | 288 | 15.08 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 16 008.76 | 16 020.76 | 15 020.76 | 187 | 13.99 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `age-ladder` | 1 | 17 904.00 | 17 952.00 | 17 034.00 | 70 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 3 | 102 531.00 | 102 640.00 | 101 640.00 | 22 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 5 | 191 253.00 | 191 368.00 | 190 368.00 | 15 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| backing = `full-revenue` | 1 | 4 330.92 | 4 346.96 | 3 428.96 | 291 | 0.52 | 1.00 | 0.52 | 9.36 | 0 |
| backing = `full-revenue` | 3 | 51 570.96 | 51 612.32 | 50 612.32 | 44 | 0.88 | 1.00 | 0.88 | 15.84 | 12 |
| backing = `full-revenue` | 5 | 106 662.33 | 106 714.27 | 105 714.27 | 28 | 1.06 | 1.06 | 1.06 | 19.08 | 1 |
| backing = `money-target` | 1 | 1 083.58 | 1 086.66 | 168.66 | 1163 | 0.04 | 1.00 | 0.04 | 0.72 | 0 |
| backing = `money-target` | 3 | 3 664.87 | 3 664.87 | 2 664.87 | 630 | 0.00 | 1.00 | 0.00 | 0.00 | 7 |
| backing = `money-target` | 5 | 4 615.24 | 4 615.73 | 3 615.73 | 650 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 3 725.16 | 3 737.96 | 2 819.96 | 338 | 0.40 | 1.00 | 0.40 | 7.20 | 1 |
| distribution = `verified-only` | 3 | 22 261.99 | 22 263.40 | 21 263.40 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 46 |
| distribution = `verified-only` | 5 | 28 409.27 | 28 411.72 | 27 411.72 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 3 455.78 | 3 468.04 | 2 550.04 | 364 | 0.38 | 4.00 | 0.38 | 6.84 | 0 |
| release = `straight-baseline` | 3 | 22 215.14 | 22 216.55 | 21 216.55 | 103 | 0.03 | 4.00 | 0.03 | 0.54 | 47 |
| release = `straight-baseline` | 5 | 28 401.59 | 28 404.04 | 27 404.04 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 3 455.78 | 3 468.04 | 2 550.04 | 364 | 0.38 | 1.00 | 0.38 | 6.84 | 0 |
| release = `never-falling` | 3 | 22 215.14 | 22 216.55 | 21 216.55 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 47 |
| release = `never-falling` | 5 | 28 401.59 | 28 404.04 | 27 404.04 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |

### 100 000 members, sales not limited by the money

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 341 750.20 | 344 473.30 | 252 692.30 | 368 | 0.38 | 1.00 | 0.38 | 6.84 | 0 |
| rules file | 3 | 2 220 727.62 | 2 220 955.53 | 2 120 955.53 | 104 | 0.03 | 1.00 | 0.03 | 0.54 | 47 |
| rules file | 5 | 2 838 291.38 | 2 838 701.03 | 2 738 701.03 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 132 486.89 | 133 011.89 | 41 230.89 | 950 | 11.27 | 1.00 | 1.00 | 1.00 | 0 |
| payout = `flat-per-person` | 3 | 800 808.32 | 801 904.32 | 701 904.32 | 288 | 15.08 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 1 600 808.32 | 1 601 904.32 | 1 501 904.32 | 187 | 13.99 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `age-ladder` | 1 | 1 795 965.00 | 1 806 815.00 | 1 715 034.00 | 70 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 3 | 10 260 424.00 | 10 272 464.00 | 10 172 464.00 | 22 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| payout = `age-ladder` | 5 | 19 131 860.00 | 19 144 448.00 | 19 044 448.00 | 15 | 0.00 | 1.00 | 1.00 | 40.00 | 0 |
| backing = `full-revenue` | 1 | 427 621.08 | 431 246.48 | 339 465.48 | 294 | 0.52 | 1.00 | 0.52 | 9.36 | 0 |
| backing = `full-revenue` | 3 | 5 136 044.77 | 5 142 730.13 | 5 042 730.13 | 44 | 0.88 | 1.00 | 0.88 | 15.84 | 12 |
| backing = `full-revenue` | 5 | 10 633 291.64 | 10 641 976.22 | 10 541 976.22 | 28 | 1.06 | 1.06 | 1.06 | 19.08 | 2 |
| backing = `money-target` | 1 | 107 886.28 | 108 418.08 | 16 637.08 | 1167 | 0.04 | 1.00 | 0.04 | 0.72 | 0 |
| backing = `money-target` | 3 | 366 494.66 | 366 494.66 | 266 494.66 | 630 | 0.00 | 1.00 | 0.00 | 0.00 | 7 |
| backing = `money-target` | 5 | 461 021.64 | 461 103.57 | 361 103.57 | 650 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 368 115.04 | 370 967.04 | 279 186.04 | 342 | 0.40 | 1.00 | 0.40 | 7.20 | 0 |
| distribution = `verified-only` | 3 | 2 225 562.69 | 2 225 790.60 | 2 125 790.60 | 103 | 0.03 | 1.00 | 0.03 | 0.54 | 47 |
| distribution = `verified-only` | 5 | 2 838 742.29 | 2 839 151.94 | 2 739 151.94 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 341 750.20 | 344 473.30 | 252 692.30 | 368 | 0.38 | 4.00 | 0.38 | 6.84 | 0 |
| release = `straight-baseline` | 3 | 2 220 727.62 | 2 220 955.53 | 2 120 955.53 | 104 | 0.03 | 4.00 | 0.03 | 0.54 | 47 |
| release = `straight-baseline` | 5 | 2 838 291.38 | 2 838 701.03 | 2 738 701.03 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 341 750.20 | 344 473.30 | 252 692.30 | 368 | 0.38 | 1.00 | 0.38 | 6.84 | 0 |
| release = `never-falling` | 3 | 2 220 727.62 | 2 220 955.53 | 2 120 955.53 | 104 | 0.03 | 1.00 | 0.03 | 0.54 | 47 |
| release = `never-falling` | 5 | 2 838 291.38 | 2 838 701.03 | 2 738 701.03 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |

### Money limit: 1 000 members, each backing measure

Members pay with Capita they have (rule 3), so a year's sales are at most the Capita in circulation × how often a Capita changes hands in a year ("turns"); "–" = not limited, as above. Sales missed: wanted but not payable that year.

| turns | backing | year | circulation | birthdays | sales | sales missed | paid | at 40 |
|---|---|---|---|---|---|---|---|---|
| 0.5× | `uncovered-room` | 1 | 916.00 | 0.00 | 210.19 | 12 401.23 | 0.00 | 0.00 |
| 0.5× | `uncovered-room` | 5 | 1 000.00 | 0.00 | 500.00 | 29 500.00 | 0.00 | 0.00 |
| 0.5× | `full-revenue` | 1 | 916.00 | 0.00 | 210.19 | 12 401.23 | 0.00 | 0.00 |
| 0.5× | `full-revenue` | 5 | 3 905.79 | 2 908.24 | 1 621.24 | 28 378.76 | 0.05 | 0.90 |
| 0.5× | `money-target` | 1 | 916.00 | 0.00 | 210.19 | 12 401.23 | 0.00 | 0.00 |
| 0.5× | `money-target` | 5 | 1 000.00 | 0.00 | 500.00 | 29 500.00 | 0.00 | 0.00 |
| 1× | `uncovered-room` | 1 | 916.00 | 0.00 | 420.38 | 12 191.04 | 0.00 | 0.00 |
| 1× | `uncovered-room` | 5 | 1 000.00 | 0.00 | 1 000.00 | 29 000.00 | 0.00 | 0.00 |
| 1× | `full-revenue` | 1 | 980.83 | 65.10 | 431.15 | 12 180.27 | 0.01 | 0.18 |
| 1× | `full-revenue` | 5 | 15 661.43 | 14 680.54 | 11 126.53 | 18 873.47 | 0.39 | 7.02 |
| 1× | `money-target` | 1 | 916.00 | 0.00 | 420.38 | 12 191.04 | 0.00 | 0.00 |
| 1× | `money-target` | 5 | 1 000.00 | 0.00 | 1 000.00 | 29 000.00 | 0.00 | 0.00 |
| 1.5× | `uncovered-room` | 1 | 916.00 | 0.00 | 630.57 | 11 980.85 | 0.00 | 0.00 |
| 1.5× | `uncovered-room` | 5 | 2 368.27 | 1 369.25 | 3 123.09 | 26 876.91 | 0.02 | 0.36 |
| 1.5× | `full-revenue` | 1 | 1 044.08 | 128.62 | 666.92 | 11 944.50 | 0.02 | 0.36 |
| 1.5× | `full-revenue` | 5 | 42 676.78 | 41 725.78 | 29 828.56 | 171.44 | 1.00 | 18.00 |
| 1.5× | `money-target` | 1 | 916.00 | 0.00 | 630.57 | 11 980.85 | 0.00 | 0.00 |
| 1.5× | `money-target` | 5 | 1 000.00 | 0.00 | 1 500.00 | 28 500.00 | 0.00 | 0.00 |
| 3× | `uncovered-room` | 1 | 933.23 | 17.50 | 1 263.14 | 11 348.28 | 0.01 | 0.18 |
| 3× | `uncovered-room` | 5 | 23 676.65 | 22 687.43 | 30 000.00 | 0.00 | 0.22 | 3.96 |
| 3× | `full-revenue` | 1 | 1 242.95 | 328.57 | 1 460.20 | 11 151.22 | 0.06 | 1.08 |
| 3× | `full-revenue` | 5 | 74 881.60 | 73 933.54 | 30 000.00 | 0.00 | 1.06 | 19.08 |
| 3× | `money-target` | 1 | 916.00 | 0.00 | 1 261.14 | 11 350.28 | 0.00 | 0.00 |
| 3× | `money-target` | 5 | 1 000.00 | 0.00 | 3 000.00 | 27 000.00 | 0.00 | 0.00 |
| 12× | `uncovered-room` | 1 | 2 042.60 | 1 132.54 | 7 485.29 | 5 126.13 | 0.22 | 3.96 |
| 12× | `uncovered-room` | 5 | 28 303.88 | 27 306.82 | 30 000.00 | 0.00 | 0.06 | 1.08 |
| 12× | `full-revenue` | 1 | 2 936.50 | 2 030.76 | 9 301.73 | 3 309.69 | 0.38 | 6.84 |
| 12× | `full-revenue` | 5 | 103 727.95 | 102 779.89 | 30 000.00 | 0.00 | 1.06 | 19.08 |
| 12× | `money-target` | 1 | 916.00 | 0.00 | 5 044.56 | 7 566.86 | 0.00 | 0.00 |
| 12× | `money-target` | 5 | 4 261.91 | 3 262.89 | 30 000.00 | 0.00 | 0.02 | 0.36 |
| – | `uncovered-room` | 1 | 3 455.78 | 2 550.04 | 12 611.42 | 0.00 | 0.38 | 6.84 |
| – | `uncovered-room` | 5 | 28 401.59 | 27 404.04 | 30 000.00 | 0.00 | 0.05 | 0.90 |
| – | `full-revenue` | 1 | 4 330.92 | 3 428.96 | 12 611.42 | 0.00 | 0.52 | 9.36 |
| – | `full-revenue` | 5 | 106 662.33 | 105 714.27 | 30 000.00 | 0.00 | 1.06 | 19.08 |
| – | `money-target` | 1 | 1 083.58 | 168.66 | 12 611.42 | 0.00 | 0.04 | 0.72 |
| – | `money-target` | 5 | 4 615.24 | 3 615.73 | 30 000.00 | 0.00 | 0.01 | 0.18 |
