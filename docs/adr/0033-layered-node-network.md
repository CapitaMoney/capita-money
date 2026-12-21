# ADR 0033 – Layered node network: light clients, full nodes, writers in shifts, archives

Status: stages 1 and 2 built (`pallets/writers`, `runtime/src/writers.rs`; `app/chain/light.js`), test data only; stage 3 built in part – equivocation reports, stall recovery, node profiles: [ADR 0049](0049-node-network-stage-3.md); BABE randomness and the desktop shell open. Direction decided by the owner on 2026-11-25 (rules diary 31: "Yes, adopt it"); the design and the numbers are Claude's defaults under full automation, the owner's open choices marked `Offene Frage`. Concept with the security discussion: `P04.7_technical-building-details/node-network.md` of the project. Builds on [ADR 0010](0010-test-chain.md) and [ADR 0031](0031-own-copies-of-duniter-code.md).

## Context
Rule 31 wants a chain without central servers: (1) every app is a light client and checks the chain itself; (2) desktops and always-on devices run a lightweight full node, opt-in, pruned with warp sync, and the next present device takes over; (3) block writers rotate in shifts among verified persons whose devices are online (heartbeat; one person, one node; absent ones drop out; GRANDPA needs more than 2/3 online); (4) a few archive nodes keep the whole history. Until it is built, the alpha/beta plan stands: own servers, before public beta at least 4 nodes at 3 independent operators.

The chain had Aura + GRANDPA with a list of writers fixed in the genesis block: no session pallet, no way to change writers without an upgrade. The node already serves warp-sync proofs and runs offchain workers. The app reads the chain over JSON-RPC from one node it trusts.

Duniter, our parent chain, chooses its writers with `pallet-authority-members` (members go online and offline; a session manager turns them into the next session's validators), a web of trust of "smiths", `im-online` heartbeats, offences and BABE.

## Decision
### Stage 1 – writers in shifts (built)
- **`pallet-session`** turns the writer list into Aura and GRANDPA authorities, one **shift = one session = 1 hour** (600 blocks). Its historical part notes a root of each shift's keys (kept four weeks), the base for equivocation proofs. Session keys need no deposit: a zero currency (`runtime/src/writers.rs` `NoDeposit`), there are no fees (diary 12, 32).
- **`pallet-capita-writers`** (new, after Duniter's `authority-members` and the SDK's `im-online`):
  - **Candidates** = verified persons (a member of Duniter's identities; not the creator of identities) who registered a node with `writers.join(keys, proof)`. `keys` = Aura + GRANDPA session keys made on the node (`author_rotateKeysWithOwner`), `proof` = each key's signature of the person's account: nobody registers keys they do not hold. Kept under the identity index: **one person, one seat**; a second `join` replaces the keys. At most 1 000 candidates.
  - **Anchors** = the rule 31 alpha/beta nodes, a list of at most 8 kept by root (governance later, E1). They write in every shift. Genesis: the test chains' authorities (Alice; Alice and Bob) are the anchors.
  - **Heartbeat:** each candidate node's offchain worker sends one transaction without signer per shift, signed with its Aura key over `"capita/writers/heartbeat" ‖ (person, shift)`. The pool takes it only from a registered candidate, for the shift now, once. Resent after 10 blocks if it did not arrive.
  - **Choice:** at the start of shift *n − 1* the runtime plans shift *n* from the heartbeats of shift *n − 2* (and *n − 3*, grace): all anchors with keys + the next **21** online candidates along a fixed ring, `blake2_128("capita/writers" ‖ identity index)`, after the cursor. Everybody online serves in turn; nobody chooses their place; no block writer can steer it (a seed from a block hash could be ground by its writer, and Aura gives no unbiased randomness).
  - **Too few online:** fewer than **4** online candidates → anchors only (the rule 31 plan). No anchors and too few candidates → the list stays; never an empty list. More than 1/3 drop out during a shift → blocks go on, finality waits; root calls `grandpa.note_stalled` for a forced change at the next shift.
  - **Absent** ones are simply not chosen; they stay candidates. Candidates who are no persons any more (claim lapsed or taken back, account moved) are taken off at the next shift change, keys removed.
  - **Blacklist** by root (`writers.blacklist`): for a node that signed twice for the same place; the person cannot join until root lifts it.
- **Key handling:** session keys stay in the node's keystore; the person key never goes to the node, it only signs `join` and `leave`. `pallet-session`'s own `set_keys` and `purge_keys` are closed by the call filter, so keys change only through `writers.join` and `writers.leave`.
- `spec_version` 9. Calls and storage of the existing pallets are unchanged (pallet indices 5 Writers, 6 Session, 7 Historical are new).

### Stage 2 – light client in the app (built)
- **smoldot 3.9.0** (the Polkadot light client, Rust compiled to WebAssembly; GPL-3.0-or-later with Classpath exception, combinable with our AGPL-3) inside the app – browser and the Capacitor shells – as a second way of `app/device.js` `rpc()` beside the trusted node. The app's three methods (`chain_getBlockHash`, `state_getStorage`, `author_submitExtrinsic`) go to smoldot, which checks headers, GRANDPA justifications (following the writer shifts) and storage proofs on the device.
- Chosen by the chain address: a chain description (`….json`, raw chain spec with reachable `bootNodes`) = light client; `http://…:9944` = trusted node as before. No new screen (UI principle: nothing technical shown).
- `npm run web` copies smoldot's browser build to `vendor/smoldot/` (3.3 MB, loaded only in light mode); the pages workflow runs `npm ci` first.
- Nodes for light clients also listen on WebSocket (`--listen-addr …/tcp/30334/ws`); browsers on `https` need `wss` (TLS in front).
- CI (`node` job): smoldot joins a `--dev` node over WebSocket, sees final blocks and reads values whose proofs it checked; they equal the node's answers.
- Not yet: chain descriptions shipped with the app per network, a release checkpoint in them (long-range defence), the default switched to light (Offene Frage 5 of the concept).

### Stage 3 (reports, stall recovery, profiles built: ADR 0049; the rest open)
- Automatic equivocation reports (GRANDPA and Aura) → offences → blacklist, over the historical roots of stage 1.
- Node profiles "full" (`--state-pruning 256 --blocks-pruning 256 --sync warp`), "writer" (+ `--validator`), "archive" (`--state-pruning archive --blocks-pruning archive`); a desktop shell that runs the node in the background.
- Unbiased randomness (BABE's VRF, as Duniter) to reshuffle the ring, before the candidates grow large; automatic stall recovery before the anchors are retired.

## Consequences
+ Writers can change on a running chain, every hour, without an upgrade; verified persons can write, one seat each, and drop out without harm when their device is off.
+ The anchors keep the rule 31 alpha/beta plan as the floor: with few persons online the chain runs exactly as before.
+ The chain stays without stake, fees and deposits: verification is the barrier against fake writers (diary 17, 18, 33).
− A shift change after a mid-shift loss of more than 1/3 needs root (`note_stalled`) until automatic recovery exists.
− The ring is fixed: someone who controls many verified identities could try to verify them at chosen moments to get indices that hash close together. Costly (each needs a passing document check); BABE randomness is the remedy (stage 3).
− "One person, one node" is "one person, one seat": who physically runs a seat is not provable; lending a seat is a matter of the rules.
− No automatic punishment yet for equivocation (stage 3); blacklist by root.
− Heartbeats: up to one transaction per candidate and hour (1 000 candidates: a few per block).
