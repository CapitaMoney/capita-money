# ADR 0192 – Finders of stolen works, and who missed the message

Status: built 2026-12-27 (task 2.5), engine only. Reports are switched off (`goods.reports = false`). Rules 27, 28; concept P04.8 (OW13–OW21). Builds on [ADR 0058](0058-registry-of-works.md), [ADR 0057](0057-escrow.md), [ADR 0191](0191-deciders-and-jury.md); belongs to [ADR 0183](0183-library-and-player.md) and [ADR 0188](0188-books-and-another-phone.md) for what buyers keep.

## Context
Two promises of the rules had no code. Whoever finds a stolen work gets one times its price, from what is held for the thief and from nothing else (OW15, and the owner's word that nothing is ever taken from the Capita of one's age). And a seller who misses the message about a held work goes on the ladder after 14 days, with nobody having heard them (first gap named in ADR 0058).

## Decision

**A report is a case like any other** (`capita_goods::case`).

1. A verified member says that a registered work is not its seller's (`Works.report`), with the hash of their words. They do it under their account, since somebody has to be paid. Reports without a name go the way of ADR 0184, without a reward.
2. The seller has 14 days to answer. Then, or as soon as they have, the case is the deciders' (`Subject::Work`): it stays the seller's, an honest mistake, stolen. Finder and seller are its parties and judge nothing about it, neither now nor after a late objection. Whoever answers only when the deciders already have the case keeps the late objection: some may have answered before they knew the words.
3. **A report alone moves nothing.** The work stays on sale and its earnings run until people have decided. Else three false accounts could empty a shop.
4. If the authority takes a reported work down itself, that answers the report too.

**The reward: 1 × the price, once people found it stolen on purpose.**

5. *The price* is the most the seller ever delivered the work for. Not what a buyer wrote: anybody can buy for any sum, and be refunded. So the seller's phone delivers a file only for exactly its price. Of a work found in a package its even share counts. A work that was never sold has no price, and nobody has earned anything with it.
6. *Where it comes from:* sales of this seller from before the decision that are still held. Whenever one of them is paid, the finder gets their part first and the seller the rest. Nothing is taken from the seller's account, and no later sale counts: that would be a debt (rule 10). What the held sales do not cover lapses.
7. *The buyers of the stolen work come first.* What is held for that work goes back to them, as before. So the reward comes out of the thief's other sales.
8. One sale pays one finder, so that each costs the ledger the same. Several finders take turns, one sale each, so that a large reward does not take everything. Is the account of one locked, the next one is asked; an account closed for good leaves the line.
9. The seller is credited with market revenue only for what they had.

**Wrong reports.** They earn nothing. From the third on, without two clean years between them, each brings one month in which that member reports nothing on the ledger. Nothing else is touched. An honest mistake of the seller is no wrong report. A work found to be the seller's cannot be reported again for 180 days.

**Who was not heard may object once later** (the same `Works.object`).

10. It holds for everything that went against a seller without a word of theirs: the 14 days ran out, or a report or the authority took the work down. For two years, as long as the step on the ladder counts.
11. The case goes to the deciders under a name of its own (`Subject::Late`), so that no answer given about the report counts for it.
12. If it is the seller's work or an honest mistake, exactly that violation is taken out of the record, and the others stand as if it had never been. For that the ledger keeps the last 20 violations of a member with the record before each. A reward not paid yet stays the seller's. If the work is theirs, it is theirs again, has its 180 days of peace, and the report counts as a wrong one.
13. If not, everything stands, without a further step. There is no third time. Only the key somebody uses now can object, so that whoever finds an old phone does not use it up.
14. The ban goes on until it is decided. Else every thief would object to be let off for a month.
15. Meanwhile the file cannot be handed in again: objecting is the way. The app says so where the seller sees their files, with the day until which it is possible.

`forgive`, the authority's word, now takes back the last violation in the same exact way, and ends the reward for it.

| value | start | status |
|---|---|---|
| `goods.finder_reward_factor` | 1 | owner |
| `goods.reports` | off | default |
| `goods.open_reports` (per finder) | 3 | default |
| `goods.wrong_reports` | 3 | number default, the pause owner (OW15) |
| `goods.report_again` | 180 days | default |
| `goods.late_objection` | 2 years | default |

## A work that was taken down, at the buyer's
**It stays with whoever paid for it. That is right, and stays so** (`standing()` in the app's library). They bought in good faith, and their Capita are with the seller for good: nothing is taken back from an account. Taking the work away as well would punish the one who did nothing. Whoever has their Capita back has the work no longer in the library.

Three things follow, and nobody should be told otherwise:
- **The hand-over to another phone moves the key of such a work too** (ADR 0188). It would be odd if the work stayed on the old phone and got lost with it.
- **A saved copy stays anyway,** also after a refund. There are no locks after the sale (rule 7). „Taken down" means: nobody sells it here any more.
- **The personal mark (ADR 0163) is not connected.** A copy that turns up elsewhere leads to nobody today. The app says nothing about such a mark, and must not until it is there.

## Limits
- **Often there is little or nothing for the finder.** A download is held for a week, a new work's earnings for two weeks from its offer. A thief with one work only leaves nothing: it all goes back to the buyers. That is what the rule says; it should not be advertised as a sure income.
- **The finder can be seen.** The ledger shows which account reported and was paid. Whoever fears the seller reports without a name and without a reward.
- A seller who confirms a report coming can give sales back before the decision. Then the buyers have more, and the finder less.
- While the seller is under a full ban or locked, the sale waits, and the finder with it, unless the finder's part is all of it.
- A thief who lets buyers confirm without ever saying „sent" leaves no price, so no reward. Counting the buyer's word instead would let finders name their own.
- An accomplice may report first and collect. It is the thief's own money, and the ban comes all the same.
- Two records that became one, or more than 20 violations: a late objection then takes back one step, all bans end (`Record::forgiven`), as before, and the list begins anew.
- The words of finder and seller do not reach the deciders yet, and there is no screen to report on the ledger, to answer a report or to decide (2.97). Until then the switches stay off. Cost of the new calls is counted by hand, like those of ADR 0191.
- The compensation of rule 27 (a leaked copy) is still charged to nobody: without the mark nobody can be found out.

## Prices of outside services (looked up 2026-12-27, nothing connected)
| Service | Looks for | Price | Terms |
|---|---|---|---|
| [Mojeek](https://www.mojeek.com/services/search/web-search-api/) | passages of text on the web | £2 per 1,000 questions, £3 with the right to keep answers; plus VAT; no minimum | keep answers one hour at the lower price; commercial use allowed |
| [TinEye](https://help.tineye.com/article/169-purchasing-search-bundles) | pictures on the web | bundles of 5,000 to 1,000,000, valid two years; [$200 for 5,000, $300 for 10,000](https://blog.tineye.com/new-image-search-pricing/) in their announcement, today's price only after signing in | – |
| AcoustID | known recordings | see [ADR 0162](0162-asking-collections-of-others.md) | see there |
| [AudD](https://audd.io/) | known recordings, also pieces | from $5 a month with 1,000 questions, then $5 per 1,000 | keeps prints, not recordings; free part for trying only |
| ACRCloud | known recordings, whole files | only after signing in | – |
| Copyleaks, Pex | text; sound and film | none public | – |

One question per report costs cents. Recommendation: start with Mojeek and AcoustID, a TinEye bundle once donations for copyright checks cover it (OW14, OW15).

## Review
Fresh eyes on everything that touches money: no way to make, lose or double Capita, and none to stop the ledger. Nine gaps, eight closed with tests: the reward a finder could raise by paying too much, one large reward in front of all others, the finder as judge of the late objection, the objection lost by a late answer, a step taken back that came back with a later one, no peace for a work won back, a reward left after `forgive`, an old key using up the objection. The ninth is the limit about „sent" above.

## Offene Fragen
- **Do the buyers of a stolen work come before its finder?** Built: yes. The other way round the deceived would pay for the reward. Recommendation: keep it.
- **Has the finder a reward when it was an honest mistake?** Built: no, the seller did nothing on purpose. Recommendation: keep it, and thank them.
- **Should a ban rest while a late objection is open?** Built: no. Recommendation: keep it; the deciders take late objections first.

## Alternatives
- *Take the reward from the thief's account:* surer for the finder, but nobody can tell earnings from the Capita of one's age there, and the owner ruled it out.
- *Hold a reported work's earnings until it is decided:* more would be left for the finder, and any three members could dry up a seller for weeks.
- *The finder names the price, or the deciders do:* one more thing to quarrel about, and the ledger knows it.
- *One step down for a late objection:* a first theft puts somebody on step two, so an innocent would keep a warning, and of ten files uploaded at once each would count wrongly.

## Tests
`crates/capita-goods/tests/goods.rs` (taking out one of several violations, wrong reports), `pallets/works/src/tests.rs` (reports, late objections), `pallets/market/src/tests.rs` (the finder's part, to the cent), `runtime/src/tests/deciders.rs` (report, board, reward and late objection on the whole ledger); in the rehearsal a finder is paid out of a thief's other sales and every account adds up; the storm reports, objects late and decides, and in it finders are paid.
