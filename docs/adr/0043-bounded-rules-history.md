# ADR 0043 – The history of the rules: one entry per version, each call loads only what it needs

Status: accepted (2026-12-20). Built: `crates/capita-core/src/history.rs` (`reaches_back_to`, `plan_catch_up`), `pallets/capita/src/history.rs` (`Versions`, `context`, `do_catch_up`), call `capita.catch_up` (index 11), storage `ParamsCount` + `ParamsVersions` + `DayRules` in place of `ParamsHistory`, app `chain/calls.js` + `core/device.js`; spec_version 18. Task 2.66.

## Context
- Every version of the rules was one stored list (`ParamsHistory`), read whole by every call; the weights held 16 versions, nothing bounded the list (ADR 0042, "Not decided here").
- Old versions cannot be dropped: the claim window is off (owner 2026-11-16), so nothing lapses and a claim may reach back across any number of versions – birthdays, the rate of the ladder and demurrage are each counted under the version in force at their time.
- A call only needs the versions in force from the moment its accounts stand at – where their entitlement was accounted (`paid_until`) and, while demurrage is charged, where it was settled – up to now. An account that slept for long may stand before many versions.

## Options
- **Keep the list, weigh it at its length.** Every call pays for the whole history; unbounded.
- **Prune old versions.** Would take what sleeping accounts are entitled to: against the decision on the claim window.
- **One entry per version, load from the newest back** as far as the accounts of the call reach, at most a fixed number; an account that reaches back further catches up stepwise first. Chosen.
- For the catch-up: **binary search** of the version in force at the account's moment (log n reads of 3 KB entries), or **the caller names the position** and the chain checks it with two reads. The position is chosen: the app reads the versions anyway.
- For the day close: **walk back from the newest** (could exceed the bound if many versions begin within one day, and a mandatory hook must never be stuck), or **a pointer** to the version the last close found, moved forward. The pointer is chosen.

Naive second opinions (Haiku, Sonnet; root `CLAUDE.md` Work 9): both proposed stepwise catch-up in bounded chunks by a permissionless call, and a pointer or a day → position map for the daily close; one also a per-account cursor. That is what was built (the position is named by the caller instead of kept per account: no new account field).

## Decision
1. **Storage.** `ParamsCount` and `ParamsVersions` (position → version, the first 0). Genesis writes position 0; `enact_params` reads the count, the last version and those not in force yet.
2. **A call loads what its accounts need.** `context(accounted, settled)`: the versions from the newest back to the one in force at the earliest moment the accounts reach back to (`capita_core::history::reaches_back_to`) – `paid_until` for an account whose entitlement the call accounts (claim, verification, step, status, move), `demurrage_settled_at` for every account it settles while the rules of now charge demurrage. A payment only settles: it never reaches back to what the payee has not claimed. More than `MAX_VERSIONS_PER_CALL` (16) → `TooManyVersions`.
3. **Catch-up, rule-neutral.** `catch_up(account, from)`, signed by anyone: `from` must be the position of the version in force at the account's moment (else `NotTheVersionThen`); the chain loads 16 versions from there and plans `plan_catch_up` up to the start of the last of them (or now): demurrage settled version by version exactly as one settlement now would (the remainder dropped at the version start, as a settlement across it does), entitlement accrued up to that start – not later than now minus the ripening of today's rules – and set aside, ripe one ripening later, so the next claim mints it. With a claim window on, what any claim from now on would let lapse is accounted as lapsed. Accruing in two pieces gives the same as at once (segments break at the same moments, the rate accrues from its anchor): the core test `history.rs` checks it over 60 versions with ripening 0, 1 and 25 days.
4. **Not too many in waiting.** Every call reads the versions not in force yet on its way back: at most `MAX_PENDING_VERSIONS` (4) may wait (`TooManyPendingVersions`).
5. **The day close** keeps `DayRules`, the position of the version in force at the start of the last closed day, and moves it forward over the versions that began since – each read once, at most 16 per block; the rest waits for the next block (never stuck).
6. **The app** reads the count and the versions from the newest back to where the account stands (`rulesFor`), and before a claim or a payment sends the catch-ups needed (`fit`). The vectors carry the versions one by one, `demurragePpm` and `demurrageSettledAt`.
7. **Weights** of every call that reads the rules (pallets capita, credential, door): 16 single reads instead of one list; `catch_up` and `enact_params` estimated. Measure again with `scripts/benchmark-pallet.sh --host capita-mini` (needs a node build). The benchmarks now spread the 16 versions between the opening of the accounts and now, so every call loads 16.

## Consequences
- The cost of a call no longer grows with the number of versions; old versions stay for good.
- Governance can no longer queue more than four versions ahead.
- An account that slept across more than 16 versions needs one transaction per 15 versions before its next claim (the app sends them); with versions monthly that is after more than a year.
- No storage migration: no chain with state of an older version runs; a test chain starts afresh.
