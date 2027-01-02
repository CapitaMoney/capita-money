# ADR 0184 – A guided tour, the look of the statistics, a button to report

Status: built 2026-12-26 (task 2.16). The market stays closed (`market.open = false`), ratings stay off (`ratings.on = false`), nobody decides about reports yet (`safety.deciders = "none"`). Every choice is a default until the owner has seen it. Rules 4, 13, 16, 23, 24, 37. Builds on [ADR 0071](0071-demo-without-network.md) (the demo makes up no figures), [ADR 0161](0161-safety-of-files.md) (reports and notices), [ADR 0173](0173-ratings-in-the-chat.md) (ratings) and [ADR 0180](0180-the-shell.md) (rooms, one card, locks, doors).

## The guided tour
**Stops are data** (`app/features/tour/stops.js`): twelve of them, each a screen, one sentence and whether it needs an account. The door decides which come first (`doors/*.json`, `tour`). **One stop a day at most**, as a card on Money, the lowest kind of news: „Show me", „Not now" (tomorrow), „No tour" (off for good, one tap). A stop counts as seen once its screen was open, however one got there. What somebody has seen stays on the phone; there are no points and no counting. The screen „Tour" in You lists them all and turns the cards back on. `app.tour.on` switches the whole tour off.

## The statistics page
On top **three numbers**: verified members, new {units} this month, sales between members this month. Then the amount paid per year of age with the direction it moved, in calm words and without red (M10); **what people got with their {units}** in the market; **two curves** from nought over half a year (members, {units} in circulation), each with its numbers as a list; the other sums; members by age; the ratings of the chat once `ratings.on`. Groups under `statistics.smallest_group` (10) are not shown (O18). The demo shows no figures.

- „New this month" and „sales this month" are worked out from what the ledger already keeps: the circulation of the last closed day less that of the last day of the month before, and `Capita::SalesOn` of each day. So it is the change in circulation; with demurrage it could be below nought.
- **The ledger counts one thing more**: `Market::PaidBy`, paid sales by the way they came (download, handed over, sent). Only sales of the market, no account, nothing about what was bought. `spec_version` 42; the new entry starts empty and needs no migration.
- A curve reads one day record a week, at most 26.

**Nothing about what somebody opens, hears, reads or sells leaves the phone.** The page only reads what anybody can read on the ledger.

## Reporting
**A „…"** beside an offer, a bought work, the player, a message, a room and a person. Six reasons (somebody else's work, a forbidden thing, it harms a child, it harms somebody, cheating, something else) and own words. The concept named five; harm to a child has its own, because it goes to the front of the line. A report needs an e-mail address (`app.unlock.report`).

*(Since [ADR 0196](0196-way-to-the-deciders.md) the market's module writes, seals and sends reports; `note.js` and its vectors are gone.)* **The note** is signed by a key of the account and is version 2 of `capita_market::report` (version 1 had only offers and only a raw Ed25519 key, which a passkey or the phone's security chip is not). It names an offer, a person, a room or one message with its words. The app writes the same bytes (`features/report/note.js`); both sides check `app/tests/report-vectors.json`. It accuses somebody, so it is no news for everybody: it goes to those who decide only. **There are none yet and no desk to send to**: on a network the note waits on the phone; in the demo an answer is played. Sending it and showing the outcome is task 7.7. A note counts for a day when it arrives, so the phone keeps what it was about and 7.7 signs it anew at sending. Cases about people, rooms and messages have no notice yet; the line forgets them once nothing came to them for a while (`Line::forget`).

**Hidden at once** on the own phone: the offer in search and library, the person with their messages and calls, the room, the message. Whoever opened a room still sees a reported guest in the list, to take them out. „What you reported" (in You) lists the reports and shows a thing again with one tap. At most `safety.reports_per_day` a day.

## Ratings in the chat
The „…" of somebody else's message also rates it, where the chat says it can be rated; once a month the News bring the hand-in (`voting/ratings.js`, as ADR 0173 says): a look into the camera, the proof of `ballot.wasm`, a random wait, no signer. All of it is off with `ratings.on`.

## Open questions
1. **More than one tour stop a day at the start?** Recommendation: no, one, as built.
2. **Does handing in ratings need the look into the camera?** It opens the voting secret, as for a vote. Recommendation: keep it; a report once a month is not too much to ask.
3. **„New {units} this month" once demurrage is on**: show the change in circulation (as built) or count issuance apart on the ledger? Recommendation: count apart then.
4. **Who decides about reports, and how does a note reach them?** Still open (task 2.85, `safety.deciders`); notices end only cases about offers.
