# ADR 0170 – An update that takes many blocks

Status: built 2026-12-25 (task 2.89 a). Changes [ADR 0082](0082-chain-in-operation.md): updates no longer have to fit into one block.

## Context
When the form of a stored record changes, an update of the chain's program converts the records. Until now it did so in the one block of the update. That held for some 10 000 accounts or 5 000 members. A chain with more would have made a block no node finishes in time, and stopped.

## Decision
1. **Few records at once, many records in steps.** What the chain cannot run without and there is little of – the versions of the rules, the numbers of each day – is converted in the first block. Records there is one of for each member are converted step by step, each block as many as fit (`pallets/capita/src/walk.rs`, driven by the Polkadot SDK's `pallet-migrations`, index 11 `Updates`).
2. **The chain notes how far it got** (the key of the last record). A node that stops, a block that is thrown away, a writer that fails: the next block goes on from there. Nothing is converted twice, nothing is left out.
3. **Meanwhile the chain stands still for the members.** An account that is not converted yet reads as if it did not exist. Rather than guess, the chain takes nothing from members until the last record is done. New transactions are refused with a number of their own (34); the app says „The network is being updated. Try again in a few minutes." Ones signed before the update would be void in any case: each is bound to the version of the program.
4. **What goes on:** blocks, the clock and the shifts of the writers. Everything else waits in the pool of the nodes, the authority's calls and the writers' signs of life too: a block that converts holds nothing but its own entries. An update that runs can therefore not be stopped; it ends, or it fails.
5. **What falls due waits:** days are closed, polls counted and works decided after the update, in order, as after a halt.
6. **When a conversion fails,** the chain must neither lock the authority out nor let anybody at half converted records. It makes ordinary blocks again and takes the writers' calls, reports about writers who cheat, and the authority's (master key, or circle of holders with the program it named), but stays closed for members (`Failed`) until the authority has brought a repaired program. Its update goes on with what is not converted yet.

## How long it takes
Rehearsed with 100 000 made-up members (`runtime/src/upgrade.rs`, `a_crowd_is_converted_over_many_blocks`), from the form of runtime 32: the conversion took 53 blocks, a little over five minutes, about 1 900 members in each block. Then came 26 ordinary blocks in which nobody could pay yet, because the day that ended meanwhile closes only when those whose verification ran out are off its counts, as after a halt. Together about eight minutes. Each block claims 1.5 of its 2 seconds; a test build without optimisation needed less than one second for most of them.

The time grows with the number of members. If one day it is too long, records can be converted when they are first touched, with the walk only for the rest. Not built: it makes every later change of a record harder to get right, and minutes once in a while are bearable for a small network.

## Rules for whoever changes a record
- One of for each member → a step in `OverBlocks` (`pallets/capita/src/migrations.rs`), with its cost, held against a measurement (`runtime/src/costs.rs`).
- Records the chain needs to write blocks – writers, sessions, persons and their memberships – go on being read meanwhile. Convert them in the first block or so that both forms can be read.
- Save states of the runtime of the day first, as in ADR 0082.

## Limits
- Writers give no signs of life while records are converted. One who gives none for two shifts (two hours) counts as gone. By the declared costs that takes more than a million members; then only the anchors would write until the others are back. Before that size, let signs of life through first.
- The two old conversions of the ballot still happen in one block: only small test chains have that form.
- Memberships that end during an update end in the register of persons at once; the ledger ends the verification by its own date.
- An update that converts nothing also costs one block without transactions.
- Whoever can only read the chain sees records in two forms for some minutes. A wallet should wait for the end of the update before it shows a balance as gone.

## What a screen has to call
Storage `Updates.Cursor` is there while an update converts records, `Updates.Failed` when a conversion failed and the repair is not there yet. While either is there, a screen should show no account as missing and no balance as gone. Refused transactions carry „Custom error: 34" (`refusalWords` in `app/chain/calls.js` has the words, English and German).

## Tests
`runtime/src/upgrade.rs`: 100 000 members with midnight, a restart and a thrown-away block in the middle; no block over its limit; a payment refused meanwhile and taken afterwards; books in order; a failed conversion that waits for its repair, brought by the master key or by the circle. All states of older runtimes go through the same way. `CAPITA_PEOPLE=300000 CAPITA_SHOW=1` tries other numbers and prints every block.
