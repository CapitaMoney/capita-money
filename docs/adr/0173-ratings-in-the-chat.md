# ADR 0173 – Ratings in the chat: numbers without names

Status: built 2026-12-25 (task 2.73), engine only, **off** (`ratings.on`). No screen yet.

## Context
The question to be answered: do people treat each other better when they are verified? A person who gets a message can say „helpful" or „bullying". Added up, the ratings of what verified and unverified people write can be compared, and so can the same people before and after they verified.

Three things must not come out of it: a list of who rated whom, a score of a person, and a tool for a group to push somebody down.

## Decision
1. **A rating stays on the phone of whoever gives it** (`crates/capita-chat-app/src/ratings.rs`, in the chat's encrypted store). The writer is not told, no other phone and no server hears of it. One rating per message, changed as often as one likes for `ratings.open_for`; then the message counts, rated or not.
2. **Once a month the phone hands in one report**: of 20 messages of one group of writers (`ratings.per_row`), how many it rated how. No name, no message, no chat, no date. Messages that were not rated count too: only a share can be compared, not a number.
3. **The report goes to the ledger, not to a server** (`pallets/ratings`, index 42). It has no signer. It carries the proof of the secret ballot (ADR 0035): „I am one of the census, and this is my only report of this month." The proof is bound to every number. The ledger adds the report up; the sums stay, the tags are forgotten when the month is over. No service had to be built, run or trusted.
4. **A report is about one of three things**: unverified writers, verified writers, or the same people before and after. For the third the phone draws half of the unverified writers by a coin and only compares these with themselves: their last 5 messages before they verified and their first 5 since. The two rows hold the same people with the same weight, and lie so close together that the time two people know each other plays a small part. The other half counts among the unverified, and later the verified.
5. **Only verified people rate** (`ratings.raters`). Anybody can make any number of accounts without a person; what these say could be made up by the thousand. Whom they rate makes no difference: verified and unverified writers are rated alike.
6. **Nothing follows from a rating.** No sanction, no notice, no order of messages. The sums inform.

## Why nobody can be pushed down
- There is no place where a number about a person stands, not even on the rater's phone in a form a screen could show. A ring that rates one person „bullying" a thousand times changes one of four sums a little.
- Every report weighs the same: `ratings.per_row` messages in a row, no more and no fewer. The ledger holds everybody to it, whatever their app says.
- On an honest phone one writer has at most `ratings.per_writer` messages in a row, the first ones; which of them were rated plays no part. Writing more pushes nothing out: of one writer 50 messages can be rated at a time, of all who are not verified 1 000, of everybody 2 000, and what comes after does not count.
- A sum is shown only from `statistics.smallest_group` raters on; before and after only together.

## What a report could give away, and what is done about it
Reports stand on the ledger one by one, without a name.
- **A report about one writer** would tell that writer what was thought of them. So a row waits on the phone until it is full, and it takes four different writers to fill it (`ratings.per_row` 20, `ratings.per_writer` 5).
- **A number that stands out** would mark a report: whoever writes 37 messages to somebody could look for the 37. So all reports are about the same number.
- **Two rows laid side by side** could say what neither says alone. So no message counts in two rows, and a report is about one group. If two are ready, the phone draws one and the other waits a month.
- **The moment of sending** is drawn by the phone within the first three quarters of the next month. If the app was closed or asleep then, the report waits some minutes more after it comes back (up to 10).
- **The months of one person** cannot be joined up: the tag is another one each month, and no number comes back.
- **Few people**: no reports below `ratings.fewest_people` in the census.

## Rule values (`rules/alpha.toml`, `ratings.*`)
`on`, `kinds` (helpful, friendly, insulting, bullying, spam), `raters`, `period` (30 days), `open_for` (7 days), `per_day` (50), `per_writer` (5), `per_row` (20), `fewest_people` (20), `per_block` (10). The kinds say what the words did, not whether one agrees: „I do not share this opinion" is not among them, so that nobody is marked for thinking differently. Their place in the list is their number on the ledger: add at the end only.

## What a screen has to call
In the chat (`ChatPhone`, `crates/capita-chat-wasm`):
- `rated()` → `{ message id: kind number or null }`: the messages that can be rated now. Show the choice only for these. The names are `RULES.ratings.kinds` in `app/features/chat/rules.js`.
- `rate(message id, kind number)`, without a kind to take it back. Errors: `unknown`, `enough` (for today), `me-not-verified`.
- `ratingsDue()` every minute while the app is open → `{ month, report }` or nothing. After a pause it takes up to 10 minutes until there is one: whoever sees somebody come back must not find the report in the same moment. So asking only when the app opens never gets one.

To hand a report in (as a petition's signature, `app/features/voting/petition.js`):
1. Read the round: `ratingsRoundAt()`, `decodeRatingsRound` (`app/features/voting/chain.js`). If its `month` is a later one: `ratingsHandedIn(month)`, too late. If there is none: try again another day.
2. Read the census up to `censusSize`, find the own leaf. Not on it: `ratingsHandedIn(month)`.
3. `ballot.wasm`, `ratings` with `{ genesis, month, report, secret, root, leaves, random }` → `call`. Send it as a bare transaction, apart from a signed one, a vote or a petition of the same person: together they would point at each other.
4. In a final block, or refused with 61 (handed in already) or 63 (numbers: the ledger's rules are not the app's): `ratingsHandedIn(month)`. Other refusals: 60 not open, 62 proof.

The secret of the ballot opens with a look into the camera today (ADR 0053). For a report that is too much to ask. One look opens the secret for some minutes; a screen may keep the finished call from then and send it hours later. Or the owner decides that a report needs no look.

The statistics page: `at.ratings(month)`, `decodeRatings` (`app/features/statistics/chain.js`), then `ratingRows` (`logic.js`), which leaves out what too few people said. Never show the sums past it. The month is the time in seconds divided by `ratings.periodSecs`.

## Limits
- A changed app can hand in made-up numbers, one report per person and month, of the right size. That holds for every survey. What counts is how many people take part.
- Few raters, much weight: with 10 raters one of them can shift a share by several percent.
- **Many accounts of one person.** An unverified account costs nothing. Somebody who makes four of them, gets all four into a chat with one person and sends nothing but abuse can guess that a report with 20 times „bullying" is this person's. They learn that their abuse was called abuse, and no more: the report is about nothing else.
- For somebody who may yet verify the phone keeps how it rated their last 5 messages, for a year after the last one at most. It is gone once it went into a row, once they verify too early for a comparison, or once the person is forgotten in the chat. Of people one only met in a room it stays for the year. No screen can ask for it.
- Before and after also differ because people come to know each other. The rows lie close together; the rest of this effect stays and can only be guessed.
- When the rules change `ratings.per_row` or `ratings.per_writer`, the rows of a phone begin anew.
- Phones with few chats fill a row late or never. Their owners are missing in the sums.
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
- *All four rows in every report, with free numbers* (built first): the review found that rows could be subtracted from each other, and that numbers could be chosen to mark a report.
- *Noise in every report:* with few raters the noise would be larger than what is looked for.

## Second opinions
Asked before building: one proposed an entry on the ledger for each rating, the other a monthly report and warned that rare numbers give people away. The second is why a report hides its size. A review with fresh eyes then found the subtraction above, and that a flood of messages, or a clock once wrong, could have stopped the ratings of a phone. All repaired; a second look at the repairs found smaller gaps, repaired as well.

## Tests
`crates/capita-ratings` (limits, small groups), `crates/capita-chat-app/src/ratings.rs` and `tests/ratings.rs` (between phones: nothing is sent to the writer, restart, the day's limit, months, before and after), `pallets/ratings/src/tests.rs` (twice, strangers, changed numbers, wrong month, full block, off and on again), `runtime/src/tests/ratings.rs` with `app/tests/ratings.test.mjs` (a real proof; the app's call is the runtime's), the storms of ADR 0081.
