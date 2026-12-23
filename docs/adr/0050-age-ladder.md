# ADR 0050 – Age ladder: every birthday pays step × age, two use signals raise the step

Status: built 2026-12-22, **not in force** (`issuance.payout.policy` stays `age-weight`). Rule 4, owner O-V4/O-V5 (2026-12-15): ladder 1 → 2 → 3 → 4 Capita per year of age, two signals decide, at most one step a year, never down, birthdays always pay; it replaces the sales gate (uncovered room). The values of the signals are Claude's defaults (C-V5, owner O-V6: "good", to be discussed further) – task 1.12. Extends [ADR 0036](0036-payout-schedule.md) and [ADR 0037](0037-swappable-formulas.md).

## Context
With earn only (rule 3) the uncovered room is a trap: at one turn a year no birthday is ever paid ([`rule-check-formulas.md`](../rule-check-formulas.md)). The owner's concern is not backing but the dose: too many Capita and nobody takes them seriously, too few and people get bored. Both can be seen in what members do with the Capita they already got.

## Decision
- **Payout formula `age-ladder`** (`capita_core::issuance::dose`, third name of `issuance.payout.policy`): a weighted year pays the **step** of the ladder, not min(baseline, ceiling). A birthday pays step × full age × group weight, at most the yearly cap (`issuance.gni`, unchanged: 240 while the residence is unknown, so step 4 pays everybody above 60 the cap). The welcome gift is the seed or the step, whichever is more, as before. The uncovered room is still counted and shown; it decides nothing.
- **What is counted.** For each member one record of the last birthday payout (`UseOf`), and the sums by the day of that payout (`UseOn`):
  - *unspent* = what is left in the wallet, at most the payout. Handing the same Capita around in a circle leaves the sum as it is, so friends cannot fake use this way;
  - *buyer* = paid somebody (a purchase or kudos) since the payout before the last;
  - *empty* = a buyer with less than `empty_below` of the last payout left.
  - The first payout carries the welcome gift and only opens the record: one Capita spent on the first day says nothing about a year's dose.
- **Active** = fetched a birthday payout within the window: a sign of life by the own key. Who stays away drops out by itself, without a sweep over all accounts.
- **Decision**, once a year on `step_date`, from the sums of the last `window_days` days: too few active members → hold · more than `unspent_hold_above` unused → hold, whatever the other signal says · more than `empty_rise_above` of the buyers empty → one `rise` up, at most `max` · else hold. Event `DoseDecided` with the counts, so everybody can check it.
- **Only after a full window at the same step.** Else the first decision after a rise would be about payouts of the step before. With a window of 365 days this is one decision a year.
- **Counted at all times**, whatever formula is in force: the signals can be watched during the alphas before the ladder is switched on. Cost: at most four reads and four writes per payment.
- **Dials** (`issuance.dose.*`): `start` 1.00, `rise` 1.00, `max` 4.00 decided; `step_date` 01-01, `window_days` 365, `min_active_members` 1 000, `unspent_hold_above` 50 %, `empty_rise_above` 33.3333 %, `empty_below` 10 %, `working_age_lid` off, `elderly_factor` 1 are defaults.
- **Switching it on** is an edit of the rules file plus `params_version` + 1.

## Consequences
+ The owner can set every open number of task 1.12 without a code change.
+ With one step per window the ladder reaches 4 after three rises at the earliest: at least four years from the day it comes into force.
− `Params` and `LiveNumbers` grew: test chains start fresh (`spec_version` 23); since ADR 0082 older records are converted. Weights are estimates until the next measurement on capita-mini.
− Members can still park Capita with somebody else to look empty; it takes about a fifth of all members to move the step (simulated, [ADR 0080](0080-economy-simulator.md): one collector can empty many wallets), and `min_active_members` keeps small groups from deciding.
− A changed `empty_below` reaches a member with the next payment, not at once.
− The rule check has no wallets, so it shows the ladder on its first step only.
- Offene Frage (task 1.12): the values above; the lid per country instead of one switch for all; whether the yearly cap stays once the ladder is in force (C-V6 proposes one "food switch" per country for lid and cap).
