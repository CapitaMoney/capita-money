# ADR 0058 – Copyright check: registry on the ledger, comparison in a service

Status: built 2026-12-22 (task 2.7). Rules 27 and 28, concept P04.8 (OW13–OW21), [ADR 0019](0019-sold-digital-goods.md). Nothing is sold yet (`market.open = false`, [ADR 0057](0057-escrow.md)), so nothing changes for members.

## Decision
1. **Three parts.** The ledger keeps who registered which file first, the open cases and the ladder (`pallet-capita-works`). A service of its own compares files (`services/works`; owner: later also for other platforms). What two works have in common is plain arithmetic in a crate (`capita-prints`).
2. **The way of a work** (`capita_goods::case`):

| stage | who goes on | if nobody does |
|---|---|---|
| offered (SHA-256) | the service gets the file, compares, signs | the offer lapses after 7 days |
| the very same file of somebody else | the seller objects | after 14 days a violation: the ladder, starting with the selling ban |
| much like another work | the seller objects | after 14 days not registered, **no sanction** |
| objected | the decider: the seller's · an honest mistake · stolen | goes on waiting |

3. **A machine sanctions only what is certain:** the same file, byte by byte, offered earlier by somebody whose work it still is on the last day. The ledger sees that itself; no service can claim it. Offered in the same block, or taken down as stolen meanwhile: a person decides. Likeness is a number, and a number can be wrong: there a person decides.
4. **The service needs no account and trusts no caller.** The case on the ledger says who offers which file; the service takes only that file. Its finding is signed for one case on one ledger. Who a work belongs to it asks the ledger each time, so a decision of the board counts for the next comparison. What was found stolen is held again whoever brings it, also with a byte changed. An own earlier work answers for a match only if the two are alike themselves: a jingle of one's own in front of a stranger's song answers for nothing.
5. **Prints, never files, are kept:**

| kind | print | found again (tested) | not found |
|---|---|---|---|
| every file | SHA-256 | the same file | one byte changed |
| text | runs of five words (ADR 0019) | other formats, small edits | translations |
| picture | 255 bits of its coarse shapes | other size, format, brightness, black and white | crops, mirror images |
| sound, also under a video | Chromaprint (AcoustID, free) | MP3 to AAC, a piece cut out, under a video | cover versions, changed speed |
| moving pictures, software, fonts | hash only | | everything else: reports |

6. **Files of strangers are read in a process of their own,** without keys, at most 5 minutes and 3 GB, and five unreadable files per seller and day. Largest file: 100 MiB. Comparing sounds takes time with their length only, whatever is in them.
7. **Speech into text on phones** is an interface only (`capita_prints::speech`): slices of two minutes that overlap by five seconds, two phones compared by their words, the whole compared with every book. No phone does it yet; the consent question (P04.3) comes first.
8. **The full ban reaches the ledger** (rule 27): no Capita sent or received, no kudos, no loan, no euro door, no buying or selling. The Capita of one's age, voting and objecting go on. A price already held for a purchase is still paid: the seller did nothing wrong.
9. **One record per person,** under the first key of the account, apart from the record for bad goods (rule 36).
10. **Earnings of a new work are held 14 days** from its offer (rule 28); the escrow asks the registry. A work the decider takes from a seller: sales not paid yet go back to the buyers. During a full ban the price of a sale stays held and is paid after it.

| value | start | status |
|---|---|---|
| `goods.check_within` | 7 days | default |
| `goods.open_offers` (per seller, waiting) | 20 | default |
| `goods.image_threshold` | 90 % | default; unlike pictures in the tests stay below 80 % |
| `goods.match_threshold` (text and sound) | 50 % | default, ADR 0019 |

## Not built
- The board's page for objections and reports, the published decisions; the ledger takes root's word on the test chain.
- Compensation (rule 27): the amount is there (`capita_goods::compensation`), nobody is charged. The finder's reward (rule 28) came with [ADR 0192](0192-finders-and-late-objections.md). Owner 2discuss AR asks whether anything may be deducted as a punishment.
- Paid outside checks after a report (OW15).
- Files above 100 MiB.

## Review
A fresh-context review found nine gaps, all closed with tests: the author held as the thief of an own work, the jingle, sounds and files made to stall the service, stolen works coming back with one byte changed, thieves still paid, the tie in one block, offers without limit, a full disk breaking the memory. The tenth is the first question below.

## Offene Fragen
- A parent under a full ban can still pay from the account of their child, and be paid there. Closing it would punish the child. What should count?
- An honest seller who overlooks the message gets a one-month selling ban after 14 days, because rule 27 lets the ladder follow by itself. Should somebody be able to withdraw an upload in that time without a sanction? **Answered by [ADR 0192](0192-finders-and-late-objections.md):** they may object once later, and if they are right the violation is taken out.
- An item the registry does not know is not refused: a shop on its own site sells things nobody uploads here. The market's own pages (2.56) must offer registered works only.

## Alternatives
- *Prints on the ledger:* a song has thousands of numbers; every node would keep and compare them. The ledger has their hash, which proves the day.
- *The phone computes the hash and the print, the service believes it:* a cheater's phone says what it likes. The service gets the file anyway, to sell it (OW18).
