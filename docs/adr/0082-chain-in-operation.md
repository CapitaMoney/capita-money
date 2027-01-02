# ADR 0082 – The chain in operation: updates, a crowd, honest weights

Status: built 2026-12-23 (task 2.70).

## Context
Until now every test chain started afresh. A chain with members cannot: its runtime is updated while it runs. And most weights – how much of a block a call may use – were raised by hand as the pieces grew.

## Decision
### Updates
- **Records of older runtimes are converted.** `pallets/capita/src/migrations.rs` holds one step per change of a stored record's form, each run once, guarded by the storage version of the pallet. Each step converts everything in the one block of the update; that fits some 10 000 accounts (step 2) or 5 000 members (step 3). (Since ADR 0170 both take as many blocks as they need.) A record that has the new form already stays as it is, for the test chains started since.
- **The rehearsal** (`runtime/src/upgrade.rs`): whole states an older runtime wrote (`runtime/states/<spec_version>/`) are taken over by the runtime of today. Every record must decode, every pallet's books must hold, a second update must change nothing, and the chain must live on for a year. It runs in CI.
- **Found by it:** today's runtime could read none of 70 states from before PR 79. The rule versions had grown by the age ladder and the daily numbers by its step (ADR 0050), without a conversion. On such a chain nobody could have been paid, and no call that reads the rules would have worked. The first step converts both.
- **Rule for every later change:** whoever changes the form of a stored record adds a step and, before that, saves states of the runtime of the day.

### A crowd on a small network
- `tools/network/rehearsal.sh` starts writers and further nodes on this computer, lets invented people open accounts, verify and pay as fast as the nodes take it (`load.mjs`), and can put a new runtime on the running chain in the middle (`runtime/examples/upgrade.rs`).
- **What came out** (this computer, 4 nodes, the weights below): 400 people sent 3 265 transactions as fast as they were taken, none was refused. The blocks were full – up to 1 498 of the 1 500 ms that calls may claim, 107 to 154 transactions each. Building one took 0.2 s at most (1.1 s in an earlier run), a block came every 6 s, and all nodes agreed. A runtime 22 chain with 40 people was updated to 32 while it ran: the same 40 went on, nothing refused.
- So a full block holds about 110 payments, 18 a second. What the payments claim fills it, not what they take.

### The storm, livelier
- The storm of ADR 0081 said less than it seemed to: not one sale had ever gone through. Too many of its people had no account, no money or had left. Now new people keep coming, whoever can do a thing mostly tries it, and the test fails if one of 25 calls never works in twelve storms. (No loan is made: the rules allow no credit line.)
- **Found on the way:** a move of an account ended in a refusal when somebody had taken the wanted name meanwhile. The old account stayed locked. A taken name no longer holds a move up: the chain derives one.
- **Looked at and left as it is:** a move whose target account the authority freezes waits until the freeze ends. Only root can cause it, and root can end it.

### Honest weights
- A weight says how much of a block a call may use. One that is too small lets somebody fill a block with more work than the nodes can do in time.
- **All calls measured again** (`scripts/benchmark-pallet.sh`), on a computer faster than the reference machine of ADR 0035, a small server. Calls whose code did not change since they were measured there took it 0.32 to 0.43 of the time. So `scripts/scale-weights.py` takes the measured times by 3. It never claims less than before – no time, no read, no write –, for a benchmark need not meet every case.
- **What had grown unseen:** on the reference machine the calls of the ledger and of the identity checks may take up to 2.8 times the time they claimed, `close`, `set_status` and `close_day` most. A move of an account read three times as many entries as claimed.
- **Market, works, kudos, family, holders** say by hand what a call costs. `runtime/src/costs.rs` measures them on the real runtime, for accounts that slept 400 days and with full lists. `runtime/src/measured.rs` holds the numbers, and a test fails if one of the estimates is below them. Whoever makes such a call dearer measures again. The factor is found anew each time: the same laptop needed 2 instead of 3 when its processor ran slower (ADR 0196).
- Not measured then, and since in ADR 0171: what a writer's misbehaviour costs, and the 15 further versions of the rules an account may have slept through.

## Consequences
- A block now takes fewer of the dear calls. 18 payments a second are far more than the test chains need.
- The storms are the net under this: they compare every call's time with its claim and print the table.
- An account that moved many times costs one more read for each move, up to 64. Claimed is one that moved a few times; the rest is less than half a millisecond, and every move takes days.
- Measure once more on the reference machine before the pilot. Then the factor 3 can go.
