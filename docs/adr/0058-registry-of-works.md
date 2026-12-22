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

3. **A machine sanctions only what is certain:** the same file, byte by byte. The ledger sees that itself; no service can claim it. Likeness is a number, and a number can be wrong: there a person decides.
4. **The service needs no account and trusts no caller.** The case on the ledger says who offers which file; the service takes only that file. Its finding is signed for one case on one ledger. Who a work belongs to it asks the ledger each time, so a decision of the board counts for the next comparison.
5. **Prints, never files, are kept:**

| kind | print | found again (tested) | not found |
|---|---|---|---|
| every file | SHA-256 | the same file | one byte changed |
| text | runs of five words (ADR 0019) | other formats, small edits | translations |
| picture | 255 bits of its coarse shapes | other size, format, brightness, black and white | crops, mirror images |
| sound, also under a video | Chromaprint (AcoustID, free) | MP3 to AAC, a piece cut out, under a video | cover versions, changed speed |
| moving pictures, software, fonts | hash only | | everything else: reports |

6. **Files of strangers are read in a process of their own,** without keys, at most 5 minutes and 3 GB. Largest file: 100 MiB.
7. **Speech into text on phones** is an interface only (`capita_prints::speech`): slices of two minutes that overlap by five seconds, two phones compared by their words, the whole compared with every book. No phone does it yet; the consent question (P04.3) comes first.
8. **The full ban reaches the ledger** (rule 27): no Capita sent or received, no kudos, no loan, no euro door, no buying or selling. The Capita of one's age, voting and objecting go on. A price already held for a purchase is still paid: the seller did nothing wrong.
9. **One record per person,** under the first key of the account, apart from the record for bad goods (rule 36).
10. **Earnings of a new work are held 14 days** from its offer (rule 28); the escrow asks the registry.

| value | start | status |
|---|---|---|
| `goods.check_within` | 7 days | default |
| `goods.image_threshold` | 90 % | default; unlike pictures in the tests stay below 80 % |
| `goods.match_threshold` (text and sound) | 50 % | default, ADR 0019 |

## Not built
- The board's page for objections and reports, the published decisions; the ledger takes root's word on the test chain.
- Compensation (rule 27) and finder's reward (rule 28): amounts are there (`capita_goods::compensation`), nobody is charged. Owner 2discuss AR asks whether anything may be deducted as a punishment.
- Paid outside checks after a report (OW15).
- Files above 100 MiB.

## Offene Fragen
- An honest seller who overlooks the message gets a one-month selling ban after 14 days, because rule 27 lets the ladder follow by itself. Should somebody be able to withdraw an upload in that time without a sanction?
- An item the registry does not know is not refused: a shop on its own site sells things nobody uploads here. The market's own pages (2.56) must offer registered works only.

## Alternatives
- *Prints on the ledger:* a song has thousands of numbers; every node would keep and compare them. The ledger has their hash, which proves the day.
- *The phone computes the hash and the print, the service believes it:* a cheater's phone says what it likes. The service gets the file anyway, to sell it (OW18).
