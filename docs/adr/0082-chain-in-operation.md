# ADR 0082 – The chain in operation: updates, a crowd, honest weights

Status: built 2026-12-23 (task 2.70).

## Context
Until now every test chain started afresh. A chain with members cannot: its runtime is updated while it runs. And most weights – how much of a block a call may use – were raised by hand as the pieces grew.

## Decision
### Updates
- **Records of older runtimes are converted.** `pallets/capita/src/migrations.rs` holds one step per change of a stored record's form, each run once, guarded by the storage version of the pallet (now 1). A record that has the new form already stays as it is, for the test chains started since.
- **The rehearsal** (`runtime/src/upgrade.rs`): whole states an older runtime wrote (`runtime/states/<spec_version>/`) are taken over by the runtime of today. Every record must decode, every pallet's books must hold, a second update must change nothing, and the chain must live on for a year. It runs in CI.
- **Found by it:** today's runtime could read none of 70 states from before PR 79. The rule versions had grown by the age ladder and the daily numbers by its step (ADR 0050), without a conversion. On such a chain nobody could have been paid, and no call that reads the rules would have worked. The first step converts both.
- **Rule for every later change:** whoever changes the form of a stored record adds a step and, before that, saves states of the runtime of the day.

### A crowd on a small network
- `tools/network/rehearsal.sh` starts writers and further nodes on this computer, lets invented people open accounts, verify and pay as fast as the nodes take it (`load.mjs`), and can put a new runtime on the running chain in the middle (`runtime/examples/upgrade.rs`).
