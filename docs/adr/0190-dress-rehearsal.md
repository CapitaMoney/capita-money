# ADR 0190 – Dress rehearsal of the market

Status: built 2026-12-26 (task 2.86). The market stays closed (`market.open = false`). Rules 28, 35, 36, 37. Builds on [ADR 0130](0130-large-files.md), [ADR 0183](0183-library-and-player.md), [ADR 0187](0187-quick-listing.md), [ADR 0188](0188-books-and-another-phone.md).

## Context
Every part of the market has its own tests. Nobody had seen all of them work together: many people for weeks, with hosts that lie or say nothing, phones that are closed in the middle, complaints and takedowns, and at the end the question whether every cent and every file is where it belongs.

## Decision
**One rehearsal on the real parts** (`runtime/src/tests/rehearsal.rs`). The ledger is the runtime itself; phones and hosts are the ones of the app, joined by a network in memory; the clock is a made-up one, so months pass in seconds. People, wares and mishaps come from a number, so a run can be repeated. In the short form it is one of the runtime's tests in CI (7 people, 12 days, 10 seconds). By hand:

```
CAPITA_REHEARSAL_PEOPLE=100 CAPITA_REHEARSAL_DAYS=20 CAPITA_REHEARSAL_SEEDS=3 \
CAPITA_REHEARSAL_LIBRARY=2000 CAPITA_REHEARSAL_FILM=100 \
cargo test --release -p capita-runtime --features try-runtime rehearsal -- --nocapture
```

**What happens in it:** works, packages, things to post and to pick up; sales that go well, are late, forgotten, given back, complained about and decided either way or never; everybody buys one song at once; a payment sent twice; the node away; hosts that change pieces or never answer; uploads and downloads that break off; a work taken down; a phone without room; a seller away for weeks while two new phones ask for a purchase; a work first opened months later; a library handed to a new phone; an hour of listening and the song kept from it; the 1-cent corner. At the end the books are compared: the money of each person, nothing held for nothing, every work opened byte for byte, nothing opened that was not paid.

**The quick listing** (`app/tests/quick-series.test.mjs`): 30 things in one go with a collection that is slow, silent, broken or lies; photos that cannot be read; a phone that is full; the app closed in the middle.

## What it showed
Ran on 2026-12-26 with 100 people for 20 days, three times (3,310 sales), and once with a library of 2,000 purchases: money and files add up.

**Faults, repaired here**
| Fault | Now |
|---|---|
| A work with its key on the phone, never opened, stayed shut once the ledger had forgotten the sale (30 days after its end) | It opens. A sale the ledger does not know is taken for given back only while it could not have forgotten it (`market.escrow.keep_ended`) |
| A new phone asked the ledger about 4 things per offer, one after the other: at 0.1 s an answer 68 s for 34 sellers, by reckoning almost 3 hours for 10,000 members | Eight sellers and 32 offers at a time: 6.5 s; by reckoning 1 minute for 1,000 members, 8 for 10,000 |
| Looking at a film of 96 MB took 433 MB of memory in the module, making it ready 434 MB | 195 MB and 292 MB: buffers get their size at once |
| A host could send blobs as offers that no offer can be as long as | Not kept |
| Photos lost in a quick series were told in a line the next photo wiped away | A line that stays until the series is through |

**Large, a task of their own**
1. **A seller can sell 100 times a day.** Each sale costs its seller one action on the ledger ("sent"), and a person has 100 free ones a day (`spam.person_per_day`). One popular song meets that wall. Recommendation: one action that marks many sales as sent, as `settle_many` does already.
2. **The list of all offers does not grow for ever.** Each phone holds all of it: 1.4 MB for 1,000 members, 14 MB for 10,000, asked about on the ledger offer by offer. Recommendation, before 10,000: fetch by category and place, and check what somebody looks at.

**Small, left as they are**
- A bought file lies in memory twice while it opens, locked and open (100 MB film: 193 MB on the laptop), then once more in the worker that checks it. The same for a PDF page with a picture of 35 million dots: 420 MB. Above about 100 million dots a file is refused. A phone with little memory can close the app over it; the file is not lost.
- A host answers 64 at once and four lines of one device; whoever comes then tries again.
- "The seller has not sent the letter" is also shown when no host could be reached.
- After five reports a day (`safety.reports_per_day`) nothing more can be reported, and so nothing more be hidden that day.
- A sale refunded more than 30 days after the purchase leaves the key with its buyer, as every key that was sent.

Not tried: real phones, real lines, and more than a hundred people at once. The memory was measured on a laptop with Node, not on a phone. The monthly ratings have their own tests with a full block and a pause (`pallets/ratings/src/tests.rs`, `runtime/src/tests/ratings.rs`); they are not part of the rehearsal.

## What it costs
`node tools/market-costs/costs.mjs` makes this table; every assumption stands at its top and can be given another value (`hours=30`).

| members | 100 | 1,000 | 10,000 |
|---|--:|--:|--:|
| offers on the shelves | 240 | 2,400 | 24,000 |
| room at each host | 2.3 GB | 23 GB | 233 GB |
| given out by all hosts, a month | 27 GB | 271 GB | 3.1 TB |
| – of it bought works | 3.1 GB | 31 GB | 312 GB |
| – of it listening tickets | 22 GB | 216 GB | 2.2 TB |
| – of it free samples | 1.0 GB | 10 GB | 100 GB |
| – of it photos | 900 MB | 9.0 GB | 90 GB |
| – of it lists of offers | 46 MB | 4.6 GB | 459 GB |
| line needed in the evening, all hosts | 1 Mbit/s | 3 Mbit/s | 39 Mbit/s |
| list of all offers on each phone | 141 KB | 1.4 MB | 14 MB |
| asked for in every round of the app | 6 KB | 65 KB | 648 KB |
| sales on the ledger at any time | 360 KB | 3.6 MB | 36 MB |
| into blocks, a month | 165 KB | 1.6 MB | 17 MB |
| three rented servers, a month | about 27 € | about 27 € | about 57 € |
| – per member | 27 cent | 2.7 cent | 0.6 cent |

**Assumed, for nobody has used it yet:** three hosts that each keep everything. Three of ten members sell, each 4 works of 12 MB and 4 things with 3 photos of 150 KB. A member buys 2 works and 1 thing a month, listens 5 hours on tickets, tastes 20 samples, looks at 60 offers and opens the app 60 times. Evenings need four times the average. **Measured in the rehearsal:** what offers, lists, letters and sales weigh. **Guessed:** the prices. A server with 80 GB and 20 TB for 9 € stood on comparison pages in 2026; more room is taken at 0.06 € a GB. To be checked before anybody pays.

Listening is what costs: an hour a day instead of five a month makes six times as much of it. A library fetches a work again only on a new phone or after taking it off; that is taken as 30 % on top.

`tools/market-costs/memory.mjs` measures the memory of the goods module for films and PDFs.

## Limits
The rehearsal has no real network: it shows that nothing gets lost or paid twice, not how fast it is. What only people and phones can show stays for the test with the first members.
