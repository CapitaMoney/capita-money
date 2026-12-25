# ADR 0173 – Ratings in the chat: numbers without names

Status: built 2026-12-25 (task 2.73), engine only, **off** (`ratings.on`). No screen yet.

## Context
The question to be answered: do people treat each other better when they are verified? A person who gets a message can say „helpful" or „bullying". Added up, the ratings of what verified and unverified people write can be compared, and so can the same people before and after they verified.

Three things must not come out of it: a list of who rated whom, a score of a person, and a tool for a group to push somebody down.

## Decision
1. **A rating stays on the phone of whoever gives it** (`crates/capita-chat-app/src/ratings.rs`, in the chat's encrypted store). The writer is not told, no other phone and no server hears of it. One rating per message, changed as often as one likes for `ratings.open_for`; then the message counts, rated or not.
2. **Once a month the phone hands in one report**: how many messages it got from each group of writers, and how many of them it rated how. No name, no message, no chat, no date. Messages that were not rated count too: only a share can be compared, not a number.
3. **The report goes to the ledger, not to a server** (`pallets/ratings`, index 42). It has no signer. It carries the proof of the secret ballot (ADR 0035): „I am one of the census, and this is my only report of this month." The proof is bound to every number. The ledger adds the report up; the sums stay, the tags are forgotten when the month is over. No service had to be built, run or trusted.
4. **Four rows**: unverified writers, verified writers, and the same people before and after. For the last two the phone counts as many messages after the verification as there were before it, and hands both in together. So the two rows hold the same people with the same weight.
5. **Only verified people rate** (`ratings.raters`). Anybody can make any number of accounts without a person; what these say could be made up by the thousand. Whom they rate makes no difference: verified and unverified writers are rated alike.
6. **Nothing follows from a rating.** No sanction, no notice, no order of messages. The sums inform.

## Why nobody can be pushed down
- There is no place where a number about a person stands, not even on the rater's phone in a form a screen could show. A ring that rates one person „bullying" a thousand times changes one of four sums a little.
- One person weighs at most `ratings.per_row` messages in a row of the sum. The ledger holds everybody to it, whatever their app says.
- On an honest phone one writer counts with at most `ratings.per_writer` messages, the first ones; which of them were rated plays no part.
- A sum is shown only from `statistics.smallest_group` raters on; before and after only together.

## What a report could give away, and what is done about it
Reports stand on the ledger one by one, without a name.
- **A report about one writer** would tell that writer what was thought of them: they know how much they wrote. So a row waits on the phone until it rests on `ratings.fewest_writers` different writers.
- **The moment of sending** is drawn by the phone within the first three quarters of the next month.
- **The months of one person** cannot be joined up: the tag is another one each month.
- **Few people**: no reports below `ratings.fewest_people` in the census.

## Rule values (`rules/alpha.toml`, `ratings.*`)
`on`, `kinds` (helpful, friendly, insulting, bullying, spam), `raters`, `period` (30 days), `open_for` (7 days), `per_day` (50), `per_writer` (50), `per_row` (500), `fewest_writers` (3), `fewest_people` (20), `per_block` (10). The kinds say what the words did, not whether one agrees: „I do not share this opinion" is not among them, so that nobody is marked for thinking differently. Their place in the list is their number on the ledger: add at the end only.

## What a screen has to call
In the chat (`ChatPhone`, `crates/capita-chat-wasm`):
- `rated()` → `{ message id: kind number or null }`: the messages that can be rated now. Show the choice only for these. The names are `RULES.ratings.kinds` in `app/features/chat/rules.js`.
- `rate(message id, kind number)`, without a kind to take it back. Errors: `unknown`, `enough` (for today), `me-not-verified`.
- `ratingsDue()` whenever the app is open → `{ month, report }` or nothing.

To hand a report in (as a petition's signature, `app/features/voting/petition.js`):
1. Read the round: `ratingsRoundAt()`, `decodeRatingsRound` (`app/features/voting/chain.js`). If its `month` is a later one: `ratingsHandedIn(month)`, too late. If there is none: try again another day.
2. Read the census up to `censusSize`, find the own leaf. Not on it: `ratingsHandedIn(month)`.
3. `ballot.wasm`, `ratings` with `{ genesis, month, report, secret, root, leaves, random }` → `call`. Send it as a bare transaction, not together with a signed one of the same person.
4. In a final block, or refused with 61 (handed in already): `ratingsHandedIn(month)`. Other refusals: 60 not open, 62 proof, 63 numbers.

The secret of the ballot opens with a look into the camera today (ADR 0053). For a report that is too much to ask; a screen may ask for it together with a vote, or the owner decides that a report needs none.

The statistics page: `at.ratings(month)`, `decodeRatings` (`app/features/statistics/chain.js`), then `ratingRows` (`logic.js`), which leaves out what too few people said. Never show the sums past it. The month is the time in seconds divided by `ratings.periodSecs`.

## Limits
- A changed app can hand in made-up numbers, one report per person and month, within `ratings.per_row`. That holds for every survey. What counts is how many people take part.
- Few raters, much weight: with 10 raters one of them can shift a share by several percent.
- Two different writers can still be guessed at if somebody knows all the people a rater writes with. `ratings.fewest_writers` makes that hard, not impossible.
- Whoever runs the node a phone sends to sees the address a report comes from, as with a ballot. A phone that sends through its usual node should do it apart from its other messages.
- The raw sums are readable on the ledger also where the app hides them. They hold no name.
- What unverified people think of others is not asked. It could only be a number nobody can check.
- Before and after leaves out people who stopped writing after they verified, or before.
- A second phone of the same person counts for itself; the ledger takes one report of the two.
- Ratings kept on a phone go with the phone.

## Alternatives
- *Tell the writer, or show a score:* the ring's tool. Left out. Whether a writer may see their own sum is a question for the owner; this design cannot answer it without somebody keeping it.
- *One entry on the ledger for each rating* (a quick suggestion of a second opinion): shows how often somebody rates and when, and costs a proof each time.
- *The mailboxes add up:* they know the account behind every connection, and could count for unverified people too. More trace, and a server whose sum has to be believed.
- *Encrypted reports, opened together by trustees* like votes: would hide single reports. The trustees would have to work every month. Worth it if the ratings are ever used for more than information.
- *Noise in every report:* with few raters the noise would be larger than what is looked for.

## Tests
`crates/capita-ratings` (limits, small groups), `crates/capita-chat-app/src/ratings.rs` and `tests/ratings.rs` (between phones: nothing is sent to the writer, restart, the day's limit, months, before and after), `pallets/ratings/src/tests.rs` (twice, strangers, changed numbers, wrong month, full block, off and on again), `runtime/src/tests/ratings.rs` with `app/tests/ratings.test.mjs` (a real proof; the app's call is the runtime's), the storms of ADR 0081.
