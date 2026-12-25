# ADR 0171 – What a writer's misbehaviour costs the chain

Status: built 2026-12-25 (task 2.89 b). Completes the „honest weights" of [ADR 0082](0082-chain-in-operation.md), which left these as estimates.

## Context
Every call says how much of a block it may use. If it says too little, somebody can fill a block with more work than the nodes manage in time. Five numbers were still guessed, because measuring them needs real signatures and a real proof that a key belonged to a shift:
- a report about a writer who made two blocks for one slot,
- a report about a writer who voted twice about what is final,
- the punishment that follows from either,
- the note in every block about the last final one,
- the 15 further versions of the rules an account may have slept through.

## Decision
Measured in `runtime/src/costs.rs` on the real runtime: a full shift of 32 writers, blocks and votes signed twice with real keys, the proof taken from the chain's own history of shifts. Times taken by 3 for the reference machine, as in ADR 0082.

| | claimed before | measured | claimed now |
|---|---|---|---|
| two blocks for one slot | 0.7 ms | 3.7 ms | 3.8 ms |
| two votes in one round | 1.8 ms | 3.5 ms | 3.5 ms |
| the punishment | 0.4 ms | 0.7 ms | 0.7 ms |
| the note about finality, in every block | 0.08 ms | 0.24 ms | 0.24 ms |
| 15 more versions of the rules | 0.37 ms | 0.42 ms | 0.44 ms |

(Milliseconds of a block with its 2 seconds, reading and writing included.)

- **Why so much more:** to check whose key it was, the chain reads the keys of every writer of that shift, 40 entries instead of 6. The number the Polkadot SDK brings for the second report did not fit either.
- **It was no danger.** A report counts once for each misdeed, so nobody could fill blocks with it. But the claim was wrong, and with more writers it would have been more so.
- Calls that meet a sleeping account in the identity checks, the door and the ledger claim 70 µs more for each such account (`scripts/scale-weights.py --versions` adds 320 µs instead of 250).
- Converting one record during an update (ADR 0170) was held against the same measurement: an account costs 0.11 ms (assumed: 0.08), a member at most 0.44 ms (assumed: 0.64).

A test (`what_was_estimated_by_hand_is_enough`) fails if a claim is below its measurement.

## Limits
- Measured with 32 writers, the most the chain allows (`MaxWriters`). Whoever raises that measures again.
- On a laptop, times 3. As in ADR 0082: once more on the reference machine before the pilot, then the factor can go.
- The report itself comes from the node that saw it. That such a report reaches the chain is tested in ADR 0049 and in the storms.
