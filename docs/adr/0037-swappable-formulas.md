# ADR 0037 – Swappable payout formulas: one trait per open formula, named versions picked in the rules file

Status: built 2026-11-29 under [ADR 0034](0034-modular-build.md) point 2 (owner 2026-11-28: "exchangable modules", factors must stay tweakable while the make-capita-real rules are not settled); brought onto main 2026-12-10 with the owner's later answers: recruit commission dropped (O93), digi-pot dropped (O56), earn only (rule 3, O86). Builds on the payout schedule v3 ([ADR 0036](0036-payout-schedule.md)), whose formulas are the first named version of each. Needs no owner answer: it changes nothing on the chain until the rules file says so.

## Context
Formulas of rule 4 stay open in the whole-concept talk (value and dose of Capita, owner O120): the payout per person and age group, the backing measure, the distribution of the room, the release rate (payout ceiling). Each owner answer so far replaced one of them (O28 → O30 → O32 → O33 → O34). Built as fixed code, each answer meant a rebuild.

Two formulas were open when this was first built and are closed now, so they are not swappable: the recruit commission (owner O93 2026-12-07: dropped – no Capita for recruiting) and the digi-pot (owner O56 2026-11-30: dropped – room above the ceiling or the cap stays unissued).

## Decision
- **Core** (`capita_core::issuance::policy`, `no_std`, no I/O, no state of its own): one trait per open formula – `PayoutAmount` (age weight, birthday payout, welcome gift), `BackingMeasure` (uncovered room), `PotDistribution` (total age weight, baseline), `ReleaseRate` (payout ceiling) – plus `PolicyInfo` (name, origin). Each version is a unit struct; an enum per formula (`PayoutPolicy`, `BackingPolicy`, `DistributionPolicy`, `ReleasePolicy`) names them, with a fixed SCALE index per name (append only from now on), `ALL`, `name`, `from_name`, `implementation() -> &'static dyn Trait`. One macro writes the enums; no plugin framework.
- **Named versions** (first = the chain before this ADR):

  | Formula (rules file) | Names | Origin |
  |---|---|---|
  | `issuance.payout.policy` | `age-weight` · `flat-per-person` · `age-ladder` ([ADR 0050](0050-age-ladder.md)) | O32–O34 · O30 · O-V5 |
  | `issuance.backing.policy` | `uncovered-room` · `full-revenue` · `money-target` | O33 · O32 as written (C31 a) · C12/O14 |
  | `issuance.distribution.policy` | `members-and-expected` · `verified-only` | O30/O32 · O32 as written |
  | `issuance.release.policy` | `lowest-of-hold-days` · `straight-baseline` · `never-falling` | O34/C33 · O33 · C32 |

  New dial, namespaced: `issuance.backing.money_target_months` (2, example, only for `money-target`).
- **Contract kept by every release rate** (not by `age-ladder`, which pays its own step): paid per weighted year = min(baseline, ceiling). No version pays more than the room of the day (test over every combination). The app relies on it.
- **Chain parameters:** `IssuanceParams` gains `policy: Policies` and `backing` (appended), so the formula names are stamped with `params_version`: a running chain switches a formula only by enacting a new parameter version – an edit of the rules file plus `params_version` + 1, never a code change. `params_version` of `rules/alpha.toml` stays 2: no value changes, the names are those of the chain before. Weights are recounted under a new version already (ADR 0036), so a new payout formula takes effect for everyone on its first day.
- **Hosts call the dispatch only:** `schedule::live_numbers(rules, counts, earlier_baselines, ceiling_before)` (new argument: yesterday's ceiling, for `never-falling`), `IssuanceParams::{weight_of_age, birthday_payout, welcome_gift}`. The free functions of `schedule` stay as the formulas of the first versions.
- **Every version runs on the chain.** A rules file naming a dropped formula is refused: `digi-pot` is an unknown distribution, `issuance.recruit_commission.*` an unknown entry.
- **Rules file** (`capita-rulefile`): `issuance.<formula>.policy` with status, source, note like every value; an unknown name lists the known ones; the overview (`lines`) shows them; codegen writes them into `capita-rules`. Register entry `recruit-commission` now says: dropped (O93).
- **Rule check** (`tools/rule-check`, crate `capita-rule-check`): `cargo run --release -p capita-rule-check -- compare [--rules FILE] [--members 100,1000,100000] [--years 5]` runs the rules file's formulas and each other version, one change at a time, through a host in memory that closes days like `pallet-capita` (same core code), on deterministic members with named assumptions; output Markdown, kept in [`docs/rule-check-formulas.md`](../rule-check-formulas.md). Earn only (rule 3): nobody buys Capita, so the simulation has no euro door; a **money-limit table** caps a year's sales at the Capita in circulation × how often a Capita changes hands ("turns"), for every backing measure. `simulate.py` stays for the other checks (verification costs, disputes, chain load); its rule 4 numbers are older than ADR 0036.
- **Tests:** `crates/capita-core/tests/policies.rs` runs every version of every formula against the same cases; the expectations are exhaustive `match`es, so a new name does not compile without its cases. Pallet: a new parameter version switches the release rate from its first day, earlier days keep what they paid. Runtime: the app's list of names (`app/chain/calls.js` `POLICY_NAMES`) is the core's, in order; the state vectors carry the names. Rule check: below one turn a year the uncovered room pays no birthday.
- **App:** decodes the names and the dial; `money.js` weighs by the payout formula (`flat-per-person`: one weighted year each). Release, backing and distribution reach the app as the chain's live numbers.
- `enact_params` takes `Box<Params>` (the call enum stays small).

## Consequences
+ Open whole-concept answers become rules-file edits: payout schedule changes of rule 4 that fit a named version need no build; a new idea is one struct, one enum line, its test cases, one app list entry.
+ Versions can be compared on 100, 1 000 and 100 000 members, and at several money turnovers, before the owner decides (`docs/rule-check-formulas.md`).
− **Storage layout changed** (Params): test chains start fresh (`spec_version` 13, `transaction_version` 5: the argument of `enact_params` changed). No migration – only test data exists (C22).
− Old versions stay in the code as long as any chain history names them.
- Offene Frage: `money-target` takes the monthly average over the 365 days the chain counts (C12 named 3 months).
- Follows from `uncovered-room` with earn only (Claude): sales are paid with existing Capita, so the revenue of 365 days is at most the Capita in circulation × turns; the room opens only while a Capita changes hands more often a year than `issuance.baseline.backing_target` (100 %: more than once). Makers who keep their Capita stop all birthday payouts (C120 point 1). Numbers: money-limit table; for the value session (O120).
