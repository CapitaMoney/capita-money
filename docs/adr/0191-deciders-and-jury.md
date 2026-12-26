# ADR 0191 – Who decides: a board, later a jury drawn by chance

Status: built 2026-12-26 (task 7.7), engine only and switched off (`deciders.on = false`). Rules 15, 27, 28, 42. Builds on [ADR 0028](0028-stopped-moves-and-locks.md), [ADR 0033](0033-layered-node-network.md), [ADR 0057](0057-escrow.md), [ADR 0058](0058-registry-of-works.md), [ADR 0161](0161-safety-of-files.md), [ADR 0170](0170-updates-over-many-blocks.md), [ADR 0184](0184-tour-statistics-report.md).

## Context
Four doors waited for somebody who decides: a complaint about a sale, an objection about a work, a stopped key move, a reported offer. On the ledger all of them were the chain's root. The owner's rules: a board until 1,000 verified members, then a jury of five drawn by chance, majority, no reward, decisions public without names (rule 27); key moves stay with the board, from 10,000 members a second identity service (rule 15).

A lot needs a chance nobody can steer. The ledger had none: whoever writes a block can try out blocks until the hash suits them.

## Decision
1. **One engine, `pallet-capita-deciders`.** A case has a subject, its parties, the hash of what was written, a time, and answers. The engine knows nothing of sales or works. The runtime says what waits for a decision and who is party to it, and carries the outcome out through the calls that were there before (`runtime/src/deciders.rs`). Those four stay as they were.
2. **Who opens a case:** a party to it, or a member of the board. The ledger knows no offers, so only the board brings a reported offer and says whose it is. What is plainly forbidden the board takes down itself: nobody drawn by chance should have to look at it.
3. **The board** is a list the authority names. More than half of those who are not party to the case must go along with the decision, or, for the mildest answer, have answered.
4. **The jury,** from `deciders.jury_from` members on: five places drawn. Never a party, never somebody locked or banned from selling, nobody on two cases at once. People are told apart by the first key their account ever had, so a new key gets nobody onto their own case or a second voice. Who declines or says nothing for seven days makes room for the next one drawn; after two such rounds, or 27 days after the opening however often somebody declined, the board decides. All of it fits into the 60 days after which the Capita go back to the buyer; the rule file refuses other values.
5. **The middle answer counts.** Answers stand on a scale (the seller is paid – the buyer gets it back – and it goes on the seller's record). The strictest answer more than half go along with is the decision. With two answers that is the majority; with three there is always one. It ends as soon as no missing answer can change it.
6. **The chance** comes from the writers' nodes. Their hourly sign of life carries the seal (hash) of a random number and opens the number sealed an hour before. All opened numbers together are the chance of the hour. Nobody can choose theirs after seeing the others', since it was sealed before; registering anew within the hour does not help, since a seal is opened in exactly the next hour or never.
7. **A lot is drawn with the chance of an hour that began after the seat became free,** in the first moment after that hour. Neither who opens a case nor who gives a seat up can choose the moment. Fewer than five opened numbers: no lot in that hour; after two days without one the board decides.
8. **Every verified member has one place** (`PlaceAt`, `PlaceOf` in `pallet-capita`), without gaps, so each place is as likely as any other. The number of places is noted when the case opens. The seat that has been free longest is filled first. A running chain gets the places with the update (`ToV4`, over as many blocks as it takes).
9. **Key moves go to the board, whatever the number of members.** The second identity service is a name in the rules (`deciders.second_service`); only "none" exists.
10. **One quarrel, one case.** If the thing is settled in another way, or somebody else becomes party to it (a stopped move to another new key), the case lapses and its answers count for nothing. One person has at most three open cases, so that a few cannot keep all members busy.
11. **Public without names:** the outcome says what was decided and how many of how many went along with it. The case with its votes leaves the ledger's state.

## Numbers
`deciders.*` in `rules/alpha.toml`: 1,000 members, 5 seats, 7 days to answer, 2 days for a lot, 2 rounds, 5 opened numbers, 10 cases an hour, 3 open cases a person. The owner's: 1,000, 5, 10,000. The others are Claude's defaults.

## Limits
- **Whoever opens last can stay silent.** That gives one other outcome per node. One person can hardly use it. But people who act together double their tries with every node: ten nodes have about 1,000, twenty about a million, and then they can wait for a jury with three of their own in it. A penalty would not help: a node that was off for an hour looks the same, and only honest ones would suffer. What helps: many nodes of people who do not know each other, or a chance made by a circle whose shares nobody can hold back (as for the count of the ballot, ADR 0035). To be done before the first jury decides about more than small sums.
- **Old blocks remember.** Who was drawn and what they answered stands in the blocks under the account's key. "Without names" holds for what the ledger shows, not for somebody who reads every block. A secret vote (as in the ballot, ADR 0035) would hide the answer.
- **The words do not reach the jury yet.** The ledger has only their hash. Sending the parties' words to those drawn, the screen on which they answer, the reports waiting on phones and the hosts obeying a decision about an offer are the next task (2.97). Until then the switch must stay off.
- **The authority can still decide everything itself** on the test chains, also while a case is open; the case then ends without a decision.
- The board has no deadline for a stopped key move (ADR 0028).
- The weight of the calls, of a sealed heartbeat and of the update step that hands out the places is counted by hand. To be measured (`runtime/src/costs.rs`, ADR 0082, 0170) before the switch is turned on (2.97).
- **Nothing in the ledger limits the sums a jury decides about.** A limit belongs to the circle-made chance, see the first point.

## Offene Fragen
- Should answers of a jury be secret for good? Recommendation: yes, before the first jury sits; until 1,000 members the board decides anyway.
- Who is on the board, and may its members see who reported? Recommendation: the board of the Verein, at least three; reporters stay unnamed also to the board unless they agree.
- May the chance come from the writers' nodes alone? Recommendation: yes for the start; before juries decide about large sums, a chance made by a circle.

## Review
A review with fresh eyes (2026-12-26) found eleven gaps. One is accepted and stands under limits (keeping a number back). The others are closed and tested: a new key on one's own case, one of two votes enough for the mildest answer, answers passing on to another key move, a few people keeping all members busy, declining without end, deadlines slipping behind the board's cases, too low a declared cost. A second look found three small ones, closed too.

## Tests
`pallets/deciders/src/tests.rs`, `pallets/writers/src/tests.rs`; on the whole ledger `runtime/src/tests/deciders.rs` (real signs of life, real lot, real votes); the rehearsal's complaints go to the board; the storm (`runtime/src/chaos.rs`) opens and decides quarrels of all four kinds; save states of runtime 42 are taken over.
