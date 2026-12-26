# ADR 0191 – Who decides: a board, later a jury drawn by chance

Status: DRAFT 2026-12-26 (task 7.7), being built. Rules 15, 27, 28, 42. Builds on [ADR 0028](0028-stopped-moves-and-locks.md), [ADR 0033](0033-layered-node-network.md), [ADR 0057](0057-escrow.md), [ADR 0058](0058-registry-of-works.md), [ADR 0161](0161-safety-of-files.md), [ADR 0184](0184-tour-statistics-report.md).

## Context
Four doors wait for somebody who decides: a complaint on a sale (`Market.decide/forgive/sanction`), an objection or report about a work (`Works.decide/take_down/sanction/forgive`), a stopped key move (`Credential.decide_move`), a reported offer (`safety.deciders`, a signed notice). On the ledger all of them are the chain's root. Rule 27: a board until 1,000 verified members, then a jury of 5 drawn by chance, majority, no reward, decisions public without names. Rule 15: key moves stay with the board, from 10,000 members a second identity service.

## Decision (design)
1. **One pallet, `pallet-capita-deciders`,** holds cases: subject (sale, work case, taken work, key move, reported offer), parties, hash of the file on it, deadline, who decides, votes. It knows none of the four pallets: a trait `Subjects` (runtime) says whether a subject is open, who its parties are, and carries the verdict out with an origin of its own (`Origin::Decided`). The four `DeciderOrigin`/`BoardOrigin` become „root or Decided“.
2. **Board:** a list of accounts set by root (empty = root alone, as today). Majority of the list.
3. **Jury from `deciders.jury_from` (1,000) verified members on:** 5 drawn out of an index of verified members (list with places, a leaver's place is filled by the last: every member the same chance), parties left out, nobody in more than one open case. Who does not answer within `answer_within` is replaced by the next draw, at most `redraws` times; then the board. Majority of 5 ends it early (3 equal votes).
4. **Chance that no writer of blocks steers.** The ledger has none today; a block's hash can be tried out by its writer. So: each heartbeat of a writer's node carries the hash of a secret for the next shift and opens the one of the shift before (commit, then reveal). The chance of a shift = hash over the opened secrets. A case is drawn with the chance of a shift whose secrets were all committed before the case was opened. What stays: whoever opens last can keep silent, one bit, at the price of counting as absent. Fewer than `min_secrets` opened: no draw in that shift, the next one.
5. **All numbers are values** (`deciders.*` in `rules/alpha.toml`), `deciders.on = false`: with it off everything is as today.
6. **Public without names:** the event says subject, verdict, hash of the reasons, how many of how many; the votes are cleared away at the end. Votes stand in old blocks under the accounts' keys: say so under limits.
7. **Key moves:** always the board; `deciders.second_service_from` (10,000) a port for a second identity service, none connected.

## Left to do in the app
Report notes signed anew when sent, cases for a juror (what the case needs, nothing else), outcomes in News.
