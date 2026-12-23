# ADR 0080 – Economy simulator on the real rules

Status: built 2026-12-22 (task 2.68). A tool, no chain change.

## Context
Task 1.12 asks for the values of the payout ladder ([ADR 0050](0050-age-ladder.md)). The rule check has no wallets, so it cannot show the ladder at work. And fourteen large pieces came together in one day; the money rules had not yet been lived through as a whole.

## Decision
- **`tools/economy`**: invented members (births, deaths, children, savers, sellers, sleepers, fake accounts, plotters, waves of newcomers) live many years, day by day, on the plan functions of `capita-core` and the values of `rules/alpha.toml`. No formula is copied.
- **One trait `Host`, two ledgers.** `Memory` is fast (100 000 members × 15 years in about a minute, a million × 10 years in about ten). `runtime/src/economy.rs` is the chain. The same world on both must end with the same wallets, counts and decisions, compared every 30 days; so what the fast one says about a million members holds for the chain.
- **Checked against separate books.** The simulation keeps its own reading of rule 4 (birthday × step, cap, lapsed checks) and compares every payout, the supply every day, and the sum of all wallets every 30 days. A test with a ledger that loses one cent proves that this is noticed.
- **No floats, own dice** (SplitMix64): the same seed gives the same world everywhere.
- **People are guesses**, each in one named field of `World`; the page shows what happens when they are wrong.

## Alternatives
- Extending `tools/rule-check`: expected values without wallets; it answers another question.
- Only the chain's own runtime: right, but about a hundred times slower.
- An agent framework (Python, Mesa): a second copy of the formulas.

## Consequences
+ [`payout-ladder-values.md`](../payout-ladder-values.md) can be produced again after every rule change.
+ A change that breaks the books fails in CI, on small worlds.
− `Memory` mirrors the bookkeeping of two pallets; when these change, the comparison test fails until the mirror follows.
- Correction to ADR 0050: parking Capita with *one* collector empties many wallets while the collector's unused part counts only up to one payout. It takes about a fifth of the members, not a third.
- Offene Frage: measure each member when the next payout arrives, not on the step date? Recommended (table "after a whole year"); needs a change in `pallet-capita`.
