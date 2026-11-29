# Rule check: the payout formulas compared

What the named versions of the open payout formulas ([ADR 0037](adr/0037-swappable-formulas.md)) do at 100, 1 000 and 100 000 members over 5 years. Produced by `tools/rule-check` with the rules file and the same core code the chain runs:

```bash
cargo run --release -p capita-rule-check -- compare > out.md
```

Each version changes one formula against the rules file, everything else stays. The members, sales and the drought are the same for all versions and named assumptions (guesses, listed in the output below; `tools/rule-check/src/lib.rs`, `Assumptions`). Expected values, no randomness. Change the rules file or an assumption and run again; the tables below are the unedited output of 2026-11-29.

## What the tables show (Claude, with these assumptions)

- **The rules file (O33 uncovered room, O34 ceiling):** in year 1 a weighted year pays about 0.32 (a 40-year-old 5.76–6.30 on the birthday); once the members stop joining (assumption: all join in year 1, sales per member stay flat) the payouts and welcome gifts have used the room, and a weighted year pays 0.02–0.05. Backing stays at or above 100 % all the time. Meaning: with the uncovered room, all Capita ever issued stay below one year of sales; new Capita come about as fast as yearly sales **grow**. A flat market pays almost nothing. The ceiling (1.00) never binds here: the market never paid more than 1.00.
- **payout = `flat-per-person` (O30):** everyone weighs one year, so the same room gives each person far more per weighted year; the ceiling rises to its maximum 4.00 by year 3, and the rest stays unissued. Everybody gets the same 4.00 a year, a 90-year-old as a baby.
- **backing = `full-revenue` (O32 as written):** the same sales pay again every year; Capita in circulation grow to ≈ 3.6 × a year's sales by year 5, backing falls to 27 %.
- **backing = `money-target` (C12, 2 months):** Capita may reach only 2 months of sales; the seeds alone fill that, so nearly nothing is paid.
- **distribution = `verified-only`:** a little more in year 1 (nothing kept for those about to join), the same later.
- **distribution = `digi-pot`:** no digi-pot here – the room never rises above the reserve.
- **release = `straight-baseline` / `never-falling`:** the same as the rules file here, because the baseline never rose above 1.00. They differ only once the market pays more than the ceiling.
- **recruit commission `flat` (O38):** ≈ 1 Capita for every second member in the join year, out of the same room: birthdays in year 1 ≈ 7 % lower. `weighted-year` (O36) costs less, because a weighted year pays only ≈ 0.32 then.

Vermutung (Claude, ungeprüft): with a market that keeps growing (more members, more sales per member) every version pays more; the ranking above stays. To check: run with other assumptions.

## Output

Rules file `alpha.toml` (set `alpha`, params_version 2).

Formulas of the rules file:

- `issuance.payout.policy` = `age-weight`
- `issuance.backing.policy` = `uncovered-room`
- `issuance.distribution.policy` = `members-and-expected`
- `issuance.release.policy` = `lowest-of-hold-days`
- `issuance.recruit_commission.policy` = `none`

Assumptions (guesses): members join evenly over 365 days and verify 30 days after joining; paid sales 30.00 Capita per verified member and year; drought from day 820 for 120 days at 30 % of the sales; 10 % buy 20.00 Capita once at the euro door; 50 % are brought by a member; 15 % kids, 12 % of pension age; residence unknown (yearly cap = `issuance.gni.default`); every member claims the digi-pot.

Columns: year; Capita in circulation; issued by the schedule (birthdays, welcome gifts, recruit commissions, digi-pot); of it by birthdays; backing % (revenue of the last 365 days ÷ circulation); distribution baseline, payout ceiling and paid per weighted year on the last day; a 40-year-old's birthday on the last day; days of the year on which a weighted year paid less than the day before.

### 100 members

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 419.55 | 239.55 | 147.55 | 303 | 0.35 | 1.00 | 0.35 | 6.30 | 11 |
| rules file | 3 | 2 244.39 | 2 044.39 | 1 944.39 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 48 |
| rules file | 5 | 2 835.00 | 2 635.00 | 2 535.00 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 311.56 | 131.56 | 39.56 | 408 | 9.61 | 1.00 | 1.00 | 1.00 | 1 |
| payout = `flat-per-person` | 3 | 963.46 | 763.46 | 663.46 | 239 | 13.46 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 1 763.46 | 1 563.46 | 1 463.46 | 170 | 12.36 | 4.00 | 4.00 | 4.00 | 0 |
| backing = `full-revenue` | 1 | 529.70 | 349.70 | 257.70 | 240 | 0.52 | 1.00 | 0.52 | 9.36 | 29 |
| backing = `full-revenue` | 3 | 5 261.15 | 5 061.15 | 4 961.15 | 43 | 0.86 | 1.00 | 0.86 | 15.48 | 13 |
| backing = `full-revenue` | 5 | 10 793.24 | 10 593.24 | 10 493.24 | 27 | 1.04 | 1.04 | 1.04 | 18.72 | 0 |
| backing = `money-target` | 1 | 272.00 | 92.00 | 0.00 | 468 | 0.00 | 1.00 | 0.00 | 0.00 | 0 |
| backing = `money-target` | 3 | 408.92 | 208.92 | 108.92 | 564 | 0.00 | 1.00 | 0.00 | 0.00 | 5 |
| backing = `money-target` | 5 | 469.66 | 269.66 | 169.66 | 638 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 436.01 | 256.01 | 164.01 | 292 | 0.37 | 1.00 | 0.37 | 6.66 | 19 |
| distribution = `verified-only` | 3 | 2 246.99 | 2 046.99 | 1 946.99 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 45 |
| distribution = `verified-only` | 5 | 2 835.29 | 2 635.29 | 2 535.29 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| distribution = `digi-pot` | 1 | 419.55 | 239.55 | 147.55 | 303 | 0.35 | 1.00 | 0.35 | 6.30 | 11 |
| distribution = `digi-pot` | 3 | 2 244.39 | 2 044.39 | 1 944.39 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 48 |
| distribution = `digi-pot` | 5 | 2 835.00 | 2 635.00 | 2 535.00 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 419.55 | 239.55 | 147.55 | 303 | 0.35 | 4.00 | 0.35 | 6.30 | 11 |
| release = `straight-baseline` | 3 | 2 244.39 | 2 044.39 | 1 944.39 | 102 | 0.02 | 4.00 | 0.02 | 0.36 | 48 |
| release = `straight-baseline` | 5 | 2 835.00 | 2 635.00 | 2 535.00 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 419.55 | 239.55 | 147.55 | 303 | 0.35 | 1.00 | 0.35 | 6.30 | 11 |
| release = `never-falling` | 3 | 2 244.39 | 2 044.39 | 1 944.39 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 48 |
| release = `never-falling` | 5 | 2 835.00 | 2 635.00 | 2 535.00 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `flat` | 1 | 453.09 | 273.09 | 136.09 | 281 | 0.33 | 1.00 | 0.33 | 5.94 | 13 |
| recruit_commission = `flat` | 3 | 2 248.24 | 2 048.24 | 1 899.24 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 47 |
| recruit_commission = `flat` | 5 | 2 835.20 | 2 635.20 | 2 486.20 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `weighted-year` | 1 | 424.49 | 244.49 | 146.47 | 299 | 0.35 | 1.00 | 0.35 | 6.30 | 10 |
| recruit_commission = `weighted-year` | 3 | 2 244.90 | 2 044.90 | 1 937.39 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| recruit_commission = `weighted-year` | 5 | 2 834.97 | 2 634.97 | 2 527.46 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |

### 1 000 members

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 4 725.56 | 2 896.20 | 1 978.20 | 266 | 0.32 | 1.00 | 0.32 | 5.76 | 1 |
| rules file | 3 | 22 401.94 | 20 402.88 | 19 402.88 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| rules file | 5 | 28 427.70 | 26 430.15 | 25 430.15 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 3 143.47 | 1 307.47 | 389.47 | 401 | 9.46 | 1.00 | 1.00 | 1.00 | 10 |
| payout = `flat-per-person` | 3 | 9 626.46 | 7 638.46 | 6 638.46 | 239 | 13.46 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 17 626.46 | 15 638.46 | 14 638.46 | 170 | 12.37 | 4.00 | 4.00 | 4.00 | 0 |
| backing = `full-revenue` | 1 | 6 170.92 | 4 346.96 | 3 428.96 | 204 | 0.52 | 1.00 | 0.52 | 9.36 | 0 |
| backing = `full-revenue` | 3 | 53 570.96 | 51 612.32 | 50 612.32 | 43 | 0.88 | 1.00 | 0.88 | 15.84 | 12 |
| backing = `full-revenue` | 5 | 108 662.33 | 106 714.27 | 105 714.27 | 27 | 1.06 | 1.06 | 1.06 | 19.08 | 1 |
| backing = `money-target` | 1 | 2 756.00 | 918.00 | 0.00 | 457 | 0.00 | 1.00 | 0.00 | 0.00 | 0 |
| backing = `money-target` | 3 | 4 078.76 | 2 078.76 | 1 078.76 | 566 | 0.00 | 1.00 | 0.00 | 0.00 | 4 |
| backing = `money-target` | 5 | 4 712.16 | 2 712.65 | 1 712.65 | 636 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 4 926.43 | 3 097.61 | 2 179.61 | 255 | 0.34 | 1.00 | 0.34 | 6.12 | 1 |
| distribution = `verified-only` | 3 | 22 435.85 | 20 436.79 | 19 436.79 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 45 |
| distribution = `verified-only` | 5 | 28 433.62 | 26 436.07 | 25 436.07 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| distribution = `digi-pot` | 1 | 4 725.56 | 2 896.20 | 1 978.20 | 266 | 0.32 | 1.00 | 0.32 | 5.76 | 1 |
| distribution = `digi-pot` | 3 | 22 401.94 | 20 402.88 | 19 402.88 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| distribution = `digi-pot` | 5 | 28 427.70 | 26 430.15 | 25 430.15 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 4 725.56 | 2 896.20 | 1 978.20 | 266 | 0.32 | 4.00 | 0.32 | 5.76 | 1 |
| release = `straight-baseline` | 3 | 22 401.94 | 20 402.88 | 19 402.88 | 103 | 0.02 | 4.00 | 0.02 | 0.36 | 46 |
| release = `straight-baseline` | 5 | 28 427.70 | 26 430.15 | 25 430.15 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 4 725.56 | 2 896.20 | 1 978.20 | 266 | 0.32 | 1.00 | 0.32 | 5.76 | 1 |
| release = `never-falling` | 3 | 22 401.94 | 20 402.88 | 19 402.88 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| release = `never-falling` | 5 | 28 427.70 | 26 430.15 | 25 430.15 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `flat` | 1 | 5 042.91 | 3 215.28 | 1 838.28 | 250 | 0.31 | 1.00 | 0.31 | 5.58 | 1 |
| recruit_commission = `flat` | 3 | 22 451.12 | 20 452.06 | 18 953.06 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 45 |
| recruit_commission = `flat` | 5 | 28 435.30 | 26 437.75 | 24 938.75 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `weighted-year` | 1 | 4 776.48 | 2 947.76 | 1 969.64 | 264 | 0.32 | 1.00 | 0.32 | 5.76 | 1 |
| recruit_commission = `weighted-year` | 3 | 22 412.91 | 20 413.85 | 19 339.69 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| recruit_commission = `weighted-year` | 5 | 28 431.35 | 26 433.80 | 25 359.64 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |

### 100 000 members

| version | year | circulation | issued | birthdays | backing % | baseline | ceiling | paid | at 40 | falling days |
|---|---|---|---|---|---|---|---|---|---|---|
| rules file | 1 | 468 531.75 | 287 848.15 | 196 067.15 | 268 | 0.32 | 1.00 | 0.32 | 5.76 | 0 |
| rules file | 3 | 2 239 707.06 | 2 039 859.00 | 1 939 859.00 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| rules file | 5 | 2 840 817.62 | 2 641 227.27 | 2 541 227.27 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| payout = `flat-per-person` | 1 | 313 283.53 | 130 788.53 | 39 007.53 | 402 | 9.46 | 1.00 | 1.00 | 1.00 | 0 |
| payout = `flat-per-person` | 3 | 962 609.78 | 763 705.78 | 663 705.78 | 239 | 13.46 | 4.00 | 4.00 | 4.00 | 0 |
| payout = `flat-per-person` | 5 | 1 762 609.78 | 1 563 705.78 | 1 463 705.78 | 170 | 12.37 | 4.00 | 4.00 | 4.00 | 0 |
| backing = `full-revenue` | 1 | 610 641.08 | 431 246.48 | 339 465.48 | 206 | 0.52 | 1.00 | 0.52 | 9.36 | 0 |
| backing = `full-revenue` | 3 | 5 336 044.77 | 5 142 730.13 | 5 042 730.13 | 43 | 0.88 | 1.00 | 0.88 | 15.84 | 12 |
| backing = `full-revenue` | 5 | 10 833 291.64 | 10 641 976.22 | 10 541 976.22 | 27 | 1.06 | 1.06 | 1.06 | 19.08 | 2 |
| backing = `money-target` | 1 | 274 527.00 | 91 781.00 | 0.00 | 458 | 0.00 | 1.00 | 0.00 | 0.00 | 0 |
| backing = `money-target` | 3 | 408 553.97 | 208 553.97 | 108 553.97 | 565 | 0.00 | 1.00 | 0.00 | 0.00 | 4 |
| backing = `money-target` | 5 | 471 289.50 | 271 371.43 | 171 371.43 | 636 | 0.01 | 1.00 | 0.01 | 0.18 | 1 |
| distribution = `verified-only` | 1 | 488 398.56 | 307 908.31 | 216 127.31 | 257 | 0.35 | 1.00 | 0.35 | 6.30 | 0 |
| distribution = `verified-only` | 3 | 2 242 935.12 | 2 043 087.06 | 1 943 087.06 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| distribution = `verified-only` | 5 | 2 841 255.41 | 2 641 665.06 | 2 541 665.06 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| distribution = `digi-pot` | 1 | 468 531.75 | 287 848.15 | 196 067.15 | 268 | 0.32 | 1.00 | 0.32 | 5.76 | 0 |
| distribution = `digi-pot` | 3 | 2 239 707.06 | 2 039 859.00 | 1 939 859.00 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| distribution = `digi-pot` | 5 | 2 840 817.62 | 2 641 227.27 | 2 541 227.27 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| release = `straight-baseline` | 1 | 468 531.75 | 287 848.15 | 196 067.15 | 268 | 0.32 | 4.00 | 0.32 | 5.76 | 0 |
| release = `straight-baseline` | 3 | 2 239 707.06 | 2 039 859.00 | 1 939 859.00 | 103 | 0.02 | 4.00 | 0.02 | 0.36 | 46 |
| release = `straight-baseline` | 5 | 2 840 817.62 | 2 641 227.27 | 2 541 227.27 | 105 | 0.05 | 4.00 | 0.05 | 0.90 | 10 |
| release = `never-falling` | 1 | 468 531.75 | 287 848.15 | 196 067.15 | 268 | 0.32 | 1.00 | 0.32 | 5.76 | 0 |
| release = `never-falling` | 3 | 2 239 707.06 | 2 039 859.00 | 1 939 859.00 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| release = `never-falling` | 5 | 2 840 817.62 | 2 641 227.27 | 2 541 227.27 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `flat` | 1 | 500 462.12 | 319 851.07 | 182 180.07 | 251 | 0.31 | 1.00 | 0.31 | 5.58 | 0 |
| recruit_commission = `flat` | 3 | 2 244 537.48 | 2 044 689.42 | 1 894 690.42 | 102 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| recruit_commission = `flat` | 5 | 2 841 512.90 | 2 641 922.55 | 2 491 923.55 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
| recruit_commission = `weighted-year` | 1 | 473 353.14 | 292 713.38 | 194 954.35 | 266 | 0.32 | 1.00 | 0.32 | 5.76 | 0 |
| recruit_commission = `weighted-year` | 3 | 2 240 787.09 | 2 040 939.03 | 1 933 516.04 | 103 | 0.02 | 1.00 | 0.02 | 0.36 | 46 |
| recruit_commission = `weighted-year` | 5 | 2 840 931.17 | 2 641 340.82 | 2 533 917.83 | 105 | 0.05 | 1.00 | 0.05 | 0.90 | 10 |
