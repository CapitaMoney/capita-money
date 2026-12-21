# ADR 0049 – Node network stage 3: equivocation reports, node profiles, stall recovery

Status: accepted (2026-12-21). Built: `pallet-capita-writers` calls `report_block_equivocation` (7, without signer, from the node's own pool only) and `note_finality` (8, an inherent), storage `ShiftStarts`, `ShiftBegan`, `FinalityReports`, `FinalityNoted`, events `Equivocated`, `StallNoted`, module `equivocation` (block equivocation proof check, offence, report system, `stalled`), runtime API `BlockEquivocationApi`, handler of `pallet-offences`; runtime: `pallet-offences` (index 8), `pallet-authorship` (index 9), GRANDPA's report system with `pallet-session`'s historical proofs, `GrandpaStall`, `AuraSlot`; node: `equivocation.rs` (watcher of every imported block, finality inherent), `--profile full|writer|archive` (`profile.rs`, `docs/node-profiles.md`); spec_version 22. Task 7.4. Builds on [ADR 0033](0033-layered-node-network.md) (stages 1 and 2).

## Context
ADR 0033 left three things to the authority (root) or to the operator's memory:
- A writer that signs two blocks for its slot (Aura) or two votes in one GRANDPA round splits the chain or attacks finality. Stage 1 kept the historical roots of every shift's keys for proofs, but the bar was root's call `writers.blacklist`.
- When more than a third of a shift's writers drop out mid-shift, blocks go on but nothing becomes final; the next shift change waits for a finality that never comes. Recovery was root's `grandpa.note_stalled`. The concept (`node-network.md`, Offene Frage 8) wants automatic recovery before the anchors are retired.
- Each kind of node needs its own set of flags (pruning, warp sync, `--validator`, WebSocket for light clients).

## Decision
### 1. Equivocation reports → offence → bar
- **GRANDPA votes signed twice:** the SDK's way, switched on. `KeyOwnerProof` = `pallet-session`'s historical `MembershipProof`, report system = `pallet_grandpa::EquivocationReportSystem` with `pallet-offences`, set ids kept for `KEEP_SHIFTS` (four weeks). The node's GRANDPA voter already detects such votes and calls the runtime API, which now answers (`generate_key_ownership_proof`, `submit_report_equivocation_unsigned_extrinsic`). `pallet-authorship` names the block writer as reporter.
- **Two blocks for one slot (Aura):** Aura has no report of its own (its import only logs a warning). New: every full node watches *every* imported block, forks included (`every_import_notification_stream`), remembers per slot who wrote which block (two shifts back) and, when a writer's second, different block for the same slot arrives, makes the proof that the key wrote then (at the parent of the first block) and puts the report into its own pool. The chain checks it in full before the pool takes it: both headers carry the slot in their Aura pre-digest and an Aura seal by the offender over the header without seal; they differ; the key's proof is of the shift the slot lies in (`ShiftStarts`: the first slot each shift owns, kept as long as its proofs). Reports never travel over the network (as BABE's and GRANDPA's): a report lands in a block only through a node that writes blocks itself and saw both; `pallet-offences` counts an offence once. The Aura proof does not name the chain: whoever runs the same writer keys on another chain with 6-second slots (a test chain) can be reported here – keys are per chain (`docs/node-profiles.md`).
- **The handler** (writers pallet as `OnOffenceHandler`): `pallet-offences` passes every offender of the same kind and time, earlier ones first; both kinds here have one offender each, so only the last – the new one – is punished (an earlier one whose bar was lifted meanwhile is not barred again). The writer's person is **barred** (`Blacklist`, as root's `writers.blacklist`), the node taken off, the node's keys removed. An **anchor** is no person: its keys are removed; it stays an anchor and writes again once its operator sets new keys (`writers.join`) – the usual cause is the same keys running on two machines, not malice. There is no stake: the share an offence would take is zero (`slash_fraction`), the bar is the punishment (concept: no money penalty, X3 unpaid).
- A barred person stays barred until the authority lifts it (`unblacklist`; concept Offene Frage 3, default unchanged).

### 2. Automatic stall recovery
- The runtime cannot see finality; nodes can. So each block's writer puts in an **inherent**: the last block its node saw final (`note_finality`, once per block – a second one makes the block invalid). The chain keeps, per writer of the shift, its last report (block, final block seen).
- At each shift change, before GRANDPA hears of the new writers, the writers pallet asks: of the writers that reported in the shift's last **10 minutes** (`StallAfter`, 100 blocks), did **more than half** see no final block for more than 10 minutes? If so, it notes a stall in GRANDPA (`Stalled` = what root's `note_stalled` writes). GRANDPA then makes the change to the new writers a **forced** one: it takes effect **1 minute** (`StallDelay`) after the shift start without waiting for the old writers to finalize it, and the new writers vote on from a base block:
  - the **lowest** final block the reporting writers saw (not the median: a liar can only push it down, which makes the new writers vote again over blocks already final – harmless, the nodes take the lower of their own final block and the base);
  - and always **below the block that changed the writers at the start of the shift that ended**: GRANDPA's nodes refuse a forced change whose base is at or above a change they still wait for – a chain no node would import any more (found by the review below).
  - GRANDPA's nodes drop that waiting change and count one set on; the runtime had counted it already. When the base lies below that block and a change happened there, the runtime takes its count back (`GrandpaStall`), so set numbers of runtime and nodes stay equal and reports of votes signed twice keep working.
- Why it is safe enough: a lying writer only says what its own node saw; a false stall takes more than half of the writers that were still writing – who then also hold more than a third of the shift and could stall finality anyway. The forced change goes to the writers the ring planned (stage 1), never to a list the reporters choose. GRANDPA allows a forced change at most once per twice the delay. Left: if some node did see the shift's change final while most reporters did not (a justification on its way), nodes may count sets differently until the next forced change; Vermutung (Claude, ungeprüft): rare, as finality is one gossip round.
- Writers that went quiet early in the shift do not count either way (only the last 10 minutes): they are the cause, and their old „all fine“ must not hide the stall.
- A writer whose node goes off mid-shift still counts as online for the next planning rounds (heartbeat grace, stage 1); in the worst case a forced change goes to a list still including dead nodes, finality stays stalled, and the next shift forces again – until the heartbeats age out (up to about four shifts). Root's `note_stalled` stays available.

### 3. Node profiles
`capita-node --profile <name>` adds the flags of a kind of node – only those not given by hand, so every flag can still be set:
| Profile | Flags |
|---|---|
| `full` | `--state-pruning 256 --blocks-pruning 256 --sync warp` |
| `writer` | as `full` + `--validator` |
| `archive` | `--state-pruning archive --blocks-pruning archive` |
All three listen on TCP 30333 and WebSocket 30334 (IPv4 + IPv6), so that browsers' and apps' light clients can join them. A system service for Linux and the steps for a writer: `docs/node-profiles.md`. A desktop shell (tray icon) stays open (concept Offene Frage 6: service first).

### 4. What does not change
- `transaction_version` stays 6: no call anyone could send changed its form. GRANDPA's `report_equivocation` takes a `MembershipProof` now instead of `Void` – a call that could never be built before.
- Pallet indices of existing pallets, their calls and storage: unchanged. New: indices 8 (Offences) and 9 (Authorship), writers calls 7 and 8, storage without migration (empty at start).

## Consequences
+ No root needed for the two things a writer can do wrong alone, nor for a lost shift: a step towards retiring the anchors (rule 31).
+ Operators start a node with one word for its role.
+ Fresh-context review (subagent, root `CLAUDE.md` Work 8) before the PR: found the inherent without a per-block limit, the forced change at or above a waiting change (chain halt), the set-number drift, earlier offenders punished again, the shift-0 fallback – all fixed here (tests in `pallets/writers/src/tests.rs`, `runtime/src/tests.rs`).
− **Warp sync stops at a forced change** (the SDK's warp proofs need a standard handoff at every set change): a node that warp-syncs after a stall syncs the rest block by block; light clients need a release checkpoint after it (ADR 0033 stage 2, not shipped yet). Stalls should be rare; the trade is deliberate.
− An anchor whose keys run twice loses them automatically; with a single anchor and no persons the list stays as it is (never empty) until the operator sets new keys.
− Weights of the two new calls and of the handler are estimated by hand; re-measure on capita-mini.
− On the running test chain the upgrade starts without shift starts: Aura reports work from the next shift on. The node part (watcher, inherent, profiles) is checked by CI only (no `protoc` on the build machine).
− Not built from stage 3: BABE's randomness for the ring (before the candidates grow large; concept Offene Frage 8), the desktop shell. A minimum time verified before writing stays open (Offene Frage 4).
