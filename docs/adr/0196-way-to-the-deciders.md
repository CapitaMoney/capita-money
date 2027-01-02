# ADR 0196 – The way to the deciders: sealed words, desks, reports, a jury's secret

Status: being built since 2027-01-02 (task 2.97), one part after the other; each part says below whether it stands. Everything stays switched off (`deciders.on`, `goods.reports`, `market.open`). Rules 15, 27, 28, 42. Completes [ADR 0191](0191-deciders-and-jury.md) (who decides) and [ADR 0192](0192-finders-and-late-objections.md) (finders, late objections); builds on [ADR 0039](0039-chat-network.md) (sealed letters), [ADR 0090](0090-market-offers.md) (hosts), [ADR 0035](0035-secret-ballot.md) (secret ballot).

## Context
The ledger knows who decides a quarrel, and of what both sides wrote only the hash. Nobody who decides could read a word, there was no screen, and reports waited on phones.

## 1. Sealed words (built)
1. **Each side says its word once.** Whoever opens a case puts the hash of their words with it; every other party adds theirs (`Deciders.say`). Once, so that nobody changes their words after others have read them. The hash covers 32 random bytes, so that nobody finds out short words by trying.
2. **A desk for each person who takes part** (`Deciders.set_desk`): a key words are sealed to and a key that signs what one hands on. Both are made on the phone for this alone and named on the ledger from the first time somebody takes part. With a new phone a new desk takes the place of the old one. It goes when the account closes or moves to another phone: whoever has the old one reads nothing with it any more.
3. **The words go by way of the market's hosts** (`capita_market::hearing`), sealed to each one who decides and to nobody else: those who sit on the case, or the members of the board who are not party to it. The seal is the one of the chat's letters (HPKE, RFC 9180); no new cryptography.
4. **Whoever may read them hands them on.** A seat that is filled anew needs the words too, and the writer's phone may be off. So the phones of the others who sit on the case seal them again for the new one. Nobody can change a word on the way: the hash on the ledger says what was written, and by whom.
5. **A host takes a letter only** from the writer or from somebody who decides, signed by their desk, and only for somebody who decides, sealed to the desk the ledger names. It keeps one letter per word, sender and receiver, so nobody can fill it up. When a case is over, or somebody no longer sits on it, hosts forget the letters; phones forget the words a day later, since one answer alone may come from a node that lags behind, and nobody can write their words a second time.
6. The offer as the writer has it goes along with the words (up to 24 KB). It is the writer's word like the rest: the desk shows from whom it comes. Its photos are left out, and a text that turns the writing round is refused.
7. **The key of a locked account says nothing.** It names no desk, opens no case, says no word and answers none: a thief could turn the words to their own phone. Only in the quarrel about the account itself (`Subject::Move`) both keys are heard, and there a locked key gets a desk only while it decides nothing.
8. **Who is in a quarrel is heard, with or without an ID** (`runtime/src/quota.rs`): the new key of a stopped move and a seller without an ID may say their word, open the case and name a desk, and for nothing else.
9. **The ledger notes for each person the cases they are party to** (`PartyTo`), so that their phone finds them with one look. A case of the board whose subject was settled in another way goes by itself at the next look (every `deciders.answer_within`), and the words with it. Cases from before this update get their notes in one step of the update (`migrations::NoteAll`), with a new time to look at them.

The fresh review before the merge found twelve things; all are mended. The worst: a desk outlived the move to a new phone; copying the hash of the other side, or the desk of another member, kept words from those who decide (now letters count for whoever really wrote them, and each receiver is served apart); one wrong answer of a node deleted the only copy of the words; a silent host held up all the others.

Limits:
- **Everybody can see that words were handed on:** hosts see from whom and for whom, but both stand on the ledger already (ADR 0191, „Old blocks remember").
- Somebody who decides can copy what they read. No technique helps against that.
- If nobody who has the words is online before a new member's time is over, that member decides without them, or declines.
- No pictures: strangers' pictures would have to be checked for everybody who decides first (ADR 0161).
- The other side does not read the words either; see the open questions.

## 2. Screens (built, off with `deciders.on`)
1. **A feature of its own, `app/features/cases`.** One list („Cases", in the room You, there only while somebody has one): what one was asked to decide, one's own quarrels, what was decided. One screen for a case, whatever it is about and on whichever side one stands. Buttons beside a quarrel (a purchase with a complaint, a work that is held, a stopped move) ask the feature whether and how to lead there; so no other feature knows who decides.
2. **Who decides reads first.** Without a desk there is a button that makes one; the answers show only when the words can be read. Each side's words stand under „The seller", „The buyer", „The old phone" and never under a name. Somebody drawn may decline, without a reason.
3. **While one side is silent, the screen asks to wait** (`app.cases.wait_for_words`, 2 days). It is a request, not a rule of the ledger; see the open questions.
4. **What was decided stands in News**, read from what the case was about, because the ledger forgets a case. Nobody is named; the book of past cases stays on the phone (`app.cases.keep`, 30 days).
5. **Words that could not be handed on are handed on at the next look**, so a host that is away for an hour does not silence anybody.
6. The demo makes up one case to decide and one of one's own; both are examples of nobody.

## 3. Reports (built; to the board as soon as one is named, on the ledger off with `goods.reports`)
1. **Two kinds.** A report that a registered work is stolen goes on the ledger (`Works.report`): the seller is asked, and who found it gets a reward (rule 28). Every other report – about an offer, a person, a room, a message – goes sealed to the members of the board, by the same way as the words of a quarrel.
2. **The accused learn nothing, and neither do the hosts.** What is signed is an envelope: who sends, when, and the hash of the content with 32 random bytes. Hosts check on it that a key of the account signed and that nobody sends too many; about whom it is, why, and who sent it stand inside the seal. They hand a receiver only the sealed part (`capita_market::report`, version 3; versions 1 and 2 never left a phone).
3. **One signature, however many members.** The envelope names a key made for this one report; with it the phone seals the report again for somebody who joins the board later, without asking its owner once more. A report is read for `safety.report_days` (90).
4. **Hosts are not filled up:** `safety.reports_per_day` for each sender, and reports of people without an ID take at most half of `safety.reports_waiting`, so that they never crowd out the others.
5. **Reports that waited are signed anew, by their owner.** When there is a board, News says so once, and a button sends them. They are not sent by themselves: somebody may have changed their mind in the meantime.
6. **The board's desk** lists what was reported, the most pressing first, with the reasons and whether a verified person stands behind it, never with a name. For an offer a button lets the board decide (`Subject::Offer`). The case names the seller and, where a member of the board reported it themself, this member too, so that they do not decide it. Any other person who reported is not named on the ledger.
7. **The seller of a reported work** sees it in News with the last day for an answer. One text does both steps: the registry hears that they answer (`Works.object`), those who decide get the words.
8. **Who found it sees what they got.** The app reads no events, so the phone watches what is still to come out of the seller's sales (`Market.Rewards`); what goes from there was paid. Where others may have pushed the entry out, it says nothing rather than something wrong.

`safety.deciders` (ADR 0161: „none" or „guards") is gone: `deciders.on` and the board on the ledger take its place.

Limits:
- Reports about a person, a room or a message can only be read. There is no measure for them on the ledger; see the open questions.
- A host sees who sends a report to the board, not about what.
- „I have seen to it" is noted on the phone of one member; the others still see the report.

## 4. Hosts obey (built)
1. **Hosts and phones ask the ledger themselves** whether an offer was taken down (`Deciders.Offers`): a host when a list arrives and at each round of its housekeeping, a phone when it copies a list and before it buys. So a host that looks away changes nothing for a buyer.
2. **Phones hear it from their host and check it.** A phone holds thousands of offers and cannot ask about each. The host names the ones that were taken down (question 21); the phone asks the ledger about those it holds. The host's word alone takes nothing down.
3. **An offer taken down is treated like one a guard removed:** nobody is shown it, a package that contains it goes with it, its photos are deleted at the hosts. It stays on the seller's own list, with the words that it was taken down by those who decide.
4. **The decision is about this version.** A changed offer is another one (ADR 0191), and the seller may change it.

## 5. A jury answers in secret (built)
Who sits on a jury is drawn by name, and the ledger keeps the names. With open answers a seller would know which of five neighbours decided against them, and whoever answers last would know what the others said. So a jury answers like a secret ballot (ADR 0035), with the code of the ballot and nothing new:

1. **The answer is sealed on the phone** (`Deciders.answer_sealed`): one ciphertext per possible answer under the election key of the standing council of trustees, holding 1 at the answer given and 0 elsewhere; a proof per ciphertext that it is 0 or 1, and one that together they are 1 (`capita_ballot::jury`). The chain, the case, when it was opened, the election key and the juror are part of every proof: nobody can hand in somebody else's answer, or a part of it, as their own.
2. **Only the sum is kept and opened.** The ledger adds the ciphertexts up and throws the single ones away. Everybody sees who has answered – silence has to have a consequence –, nobody what.
3. **The trustees open the sum once all seats have answered, and not before** (`Deciders.count`). Opened twice, before and after one answer, it would show that answer. So a jury no longer ends as soon as three agree; it waits for all five, or for those drawn instead. The ledger finds the counts itself (at most five each), and out of them the middle answer as before.
4. **No trustees, no jury.** Without a council that stands ready when the case is opened, the board decides. The same when the trustees open nothing within `deciders.count_within` (3 days), or too many of them were left out meanwhile: their help is needed, but nobody can hold up a case.
5. **Whoever declines says so openly,** as before: somebody else has to be drawn.
6. **The board's answers stay open until the case is decided.** They are three to fifteen people the community named for this; they can think again while a case is open, and each answers for what they do. What ADR 0191 says about it stays.
7. Juries drawn before this update (none outside of tests) give way to the board (`migrations::NoOpenJury`): what they said so far stood open.
8. The phone asks the voting part of the app to seal („voting.seal"), and trustees find the juries waiting for them beside the polls; their phone tells them in News.

Limits:
- **When all five agree, everybody knows what each of them said.** With five people no technique hides that: the decision itself says it. When four agree, each of them is known with four to one.
- **Three trustees together could open a single answer,** out of an old block. That is the trust the secret ballot rests on too.
- **A juror can prove their answer** by showing the randomness their phone used, with an app of their own making. In a poll changing one's vote helps against that; a jury's answer is given once. Nobody can be forced before they are drawn, and a case lasts a week.
- A trustee's phone believes its node that all have answered, as with polls. A node that lies to three trustees at once could have them open less than the whole sum.
- The last trustee to count sees the outcome a moment before the others and can keep silent; any other trustee can take their place. They can also warn a seller, who then gives the money back before the decision stands on their record. That way is open to a seller at any time before.
- **A juror's own node could name a key of its own** instead of the trustees', and read what is sealed to it. The ledger refuses such an answer, but it is out. The app's own light client checks what it reads; whoever sets another node in Settings trusts that node.
- Trustees read the newest block, not the finalized one. If two branches of the chain had two different last jurors and three trustees counted on both, the two sums would differ by those two answers.
- A trustee's phone looks at 200 juries at most; the board has those that nobody counts.

A review with fresh eyes before the merge found no way through the cryptography or the ledger, and one in the app: if a case went to the board while a juror looked at it, the phone sent the answer in the open. Now it sends nothing unless the case is still what the screen showed.

## 6. What it costs (measured)
Everything counted by hand in ADR 0191, 0192 and 0195 is measured on the real runtime (`runtime/src/costs.rs`), and the test that compares claims with measurements knows it. Times for the reference machine, in milliseconds:

| Call | Claims | Takes |
|---|---|---|
| open a case | 28.2 | 1.2 |
| the board's last answer, carried out | 28.2 | 1.2 |
| one sealed answer of a jury (three possible answers) | 68.2 | 13.1 |
| one trustee's part, and the decision carried out | 68.2 | 10.1 |
| a work reported / the seller's answer / the decision | 1.7 | 0.7 / 0.3 / 0.6 |
| a card's action carried by a phone | 9.8 | 5.3 |
| one's word for somebody / barring a helper | 0.7 / 0.3 | 0.5 / 0.3 |

- **Too low were** vouching, barring, the purchase of a full package out of the 1-cent corner, and one or two entries read or written by a writer's leaving, blacklisting, punishment and choice and by every action with a key. All are raised.
- The proofs of a sealed answer claimed 90 ms by guess and now 40, enough for eight possible answers.
- Drawing the lots of an hour for five cases takes 14 ms in a block that belongs to the change of shift anyway.
- A case claims far more than it takes, because it may be carried out in the dearest way there is. That is the safe side: a block still takes some fifty of them.
- The laptop's processor ran slower than in December. Calls that did not change since the reference machine measured them took 0.51 to 0.65 of its time, so the factor is 2 this time (ADR 0082: 3).

## Offene Fragen
- **A seller who changes one letter is back.** The offer has to be reported and decided again. Recommendation: whoever had three offers taken down in a year goes one step up the ladder (rule 36), on the ledger; to be decided before `market.open`.
- **What can the board do about a person, a room or a message?** Nothing yet. Recommendation: for a message and a room the chat's posting ban that exists (rule 23), as a subject of its own; to be talked about before the chat opens to strangers.
- **Should each side read what the other wrote?** Built: no, only those who decide (as the task says). Recommendation: yes before the first real case, as a switch: a fair hearing means knowing the reproach. What speaks against it: a buyer's words may hold things the seller should not know; the screen would have to say so beforehand.

- **Should the wait for the other side be a rule of the ledger?** Recommendation: yes, before the first jury sits: no answer counts before both sides have written or `app.cases.wait_for_words` is over.

## Alternatives
- *One key for each case, held by the board:* a jury's cases would be open to the board too.
- *The words encrypted on the ledger:* they would stay in old blocks for ever, and a key that gets lost later opens them.
- *Only the writer's phone seals:* a seat filled anew would wait for a phone that may be off for weeks.
- *Money keys sign each letter:* a look into the camera or a finger for each of them, several times a case.

## Tests
`pallets/deciders/src/tests.rs` (words once, desks, locked keys, parties find their case, settled cases go), `crates/capita-market/tests/hearing.rs` (both sides reach those drawn and nobody else, a seat filled anew, a new phone, the board after the jury, false letters refused, copied hashes and desks, a node that lags behind, a silent host, all forgotten at the end), `runtime/src/tests/deciders.rs` (hosts read a case as the ledger writes it; a stopped move: both keys are heard, and the desks go with the move).
`app/tests/cases.test.mjs` with `app/tests/cases-vectors.json` (the app reads what the ledger writes), `app/tests/access/cases.mjs` (every screen clicked through, English and German, small phones, large letters, keyboard, screen reader).
`crates/capita-market/tests/reports.rs` (sealed to the board, hosts learn nothing, later members, limits, false ones), `app/tests/report.test.mjs`, the board's desk in `app/tests/access/cases.mjs`.
`crates/capita-market/tests/market.rs` (`what_the_board_took_down_is_shown_nowhere`).
`crates/capita-ballot/src/jury.rs` (any three of five trustees find the counts, two do not; an answer holds for its juror, case, key and number of answers only), `pallets/deciders/src/tests.rs` (nothing opened before the last answer, no trustees, trustees who open nothing, a jury of before), `tools/ballot-trustee/tests/trustee.rs`, `crates/capita-ballot-wasm`, `runtime/src/tests/deciders.rs` (a jury on the whole ledger, from the lot to the money).
