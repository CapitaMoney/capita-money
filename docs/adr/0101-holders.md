# ADR 0101 – Several holders instead of one master key

Status: built 2026-12-23 (task 2.33, technical half), switched off: no circle is appointed on any chain. Rule 43 (the community can run everything without the founder). Who the holders are and how they are chosen is not decided. All other powers: `docs/powers.md`.

## Decision
1. **`pallet-capita-holders`:** a circle of people, `needed` of whom decide together what root may do. A plan stands on the chain in full; holders agree by its number **and the hash of the call**; once enough agree the notice runs (`holders.notice`); then any holder runs it.
2. **All holders together: no notice.** A repair of a stopped or attacked chain cannot wait a week.
3. **More than half, never all, needed.** Half or fewer could split into two circles that both decide; all needed would mean that one lost key stops everything.
4. **A circle counts once everybody in it has accepted** with their own key. A key written down wrong would otherwise lock the chain for good. The same holds when a circle changes itself. Accepting names the circle by its hash: nobody accepts other people than those they read. With a new circle in office, open plans and a program that was let in but not brought are void.
5. **The master key goes by an act of its own** (`hand_over`), possible only while a circle counts. Until then both work, so the circle can be tried out.
6. **An upgrade is proposed by the hash of the program**, not the program. Holders build it themselves (ADR 0100) and compare. Anybody can bring the program afterwards.
7. **`capita-holder`**, a small tool, shows every plan in words, as far as it can read the call, and says so where it cannot. What a holder signs – a plan, a circle – is named by the hash of what they read: a lying node cannot swap it. It can still hide a plan, or lie about who agreed; for what matters ask a second node. Transactions are void after 64 blocks, so a node cannot keep one back for later.
8. **No plan holds a call of the sudo pallet**, and a plan is void once the chain has a new program: the same bytes could mean another call.
9. **A holder's key is no pass.** It opens the five calls of this duty, counted like those of a person; nothing else. One stolen key can neither act nor flood the chain.

| value | start | status |
|---|---|---|
| `holders.fewest` | 5 | default |
| `holders.notice` | 7 days | default |
| `holders.plan_open` | 30 days | default |

## Why not …
- **`pallet-multisig`:** shows only a hash on the chain, has no notice, and its address changes with every person who comes or goes.
- **`pallet-collective` + `pallet-democracy`:** three pallets for one circle; votes of everybody have a design of their own here (ADR 0035).
- **one key cut into shares (threshold signature):** nobody could see who agreed; every change of people needs a ceremony.

## Limits
- With more than `people − needed` keys lost, nobody can change the chain any more; it runs on as it is.
- `needed` holders acting together can do anything after the notice. The notice makes it visible; it does not stop it.
- The keys of holders lie unencrypted in a file only they can read. Hardware keys: not built.
- Everyday decisions (disputes, accounts) are not for this circle.

## Review
Fresh-context review (2026-12-23): no way for fewer than the needed number to act, to run a plan twice or to skip the notice. Eleven findings, all fixed with tests or named above.

## Offene Frage
- Who the holders are, how many, who chooses and replaces them, and how the circle stands to the stewards and to votes of everybody (rule 22). Recommendation: start with five people who do not live or work together, three needed; later named by a vote.
