# ADR 0196 – The way to the deciders: sealed words, desks, reports, a jury's secret

Status: being built since 2027-01-02 (task 2.97), one part after the other; each part says below whether it stands. Everything stays switched off (`deciders.on`, `goods.reports`, `market.open`). Rules 15, 27, 28, 42. Completes [ADR 0191](0191-deciders-and-jury.md) (who decides) and [ADR 0192](0192-finders-and-late-objections.md) (finders, late objections); builds on [ADR 0039](0039-chat-network.md) (sealed letters), [ADR 0090](0090-market-offers.md) (hosts), [ADR 0035](0035-secret-ballot.md) (secret ballot).

## Context
The ledger knows who decides a quarrel, and of what both sides wrote only the hash. Nobody who decides could read a word, there was no screen, and reports waited on phones.

## 1. Sealed words (built)
1. **Each side says its word once.** Whoever opens a case puts the hash of their words with it; every other party adds theirs (`Deciders.say`). Once, so that nobody changes their words after others have read them. The hash covers 32 random bytes, so that nobody finds out short words by trying.
2. **A desk for each person who takes part** (`Deciders.set_desk`): a key words are sealed to and a key that signs what one hands on. Both are made on the phone for this alone and named on the ledger from the first time somebody takes part. With a new phone a new desk takes the place of the old one. It goes when the account closes.
3. **The words go by way of the market's hosts** (`capita_market::hearing`), sealed to each one who decides and to nobody else: those who sit on the case, or the members of the board who are not party to it. The seal is the one of the chat's letters (HPKE, RFC 9180); no new cryptography.
4. **Whoever may read them hands them on.** A seat that is filled anew needs the words too, and the writer's phone may be off. So the phones of the others who sit on the case seal them again for the new one. Nobody can change a word on the way: the hash on the ledger says what was written, and by whom.
5. **A host takes a letter only** from the writer or from somebody who decides, signed by their desk, and only for somebody who decides, sealed to the desk the ledger names. It keeps one letter per word, sender and receiver, so nobody can fill it up. When a case is over, or somebody no longer sits on it, hosts and phones forget the letters.
6. The offer as the writer has it goes along with the words (up to 24 KB). It is the writer's word like the rest: the desk shows from whom it comes.

Limits:
- **Everybody can see that words were handed on:** hosts see from whom and for whom, but both stand on the ledger already (ADR 0191, „Old blocks remember").
- Somebody who decides can copy what they read. No technique helps against that.
- If nobody who has the words is online before a new member's time is over, that member decides without them, or declines.
- No pictures: strangers' pictures would have to be checked for everybody who decides first (ADR 0161).
- The other side does not read the words either; see the open questions.

## Offene Fragen
- **Should each side read what the other wrote?** Built: no, only those who decide (as the task says). Recommendation: yes before the first real case, as a switch: a fair hearing means knowing the reproach. What speaks against it: a buyer's words may hold things the seller should not know; the screen would have to say so beforehand.

## Alternatives
- *One key for each case, held by the board:* a jury's cases would be open to the board too.
- *The words encrypted on the ledger:* they would stay in old blocks for ever, and a key that gets lost later opens them.
- *Only the writer's phone seals:* a seat filled anew would wait for a phone that may be off for weeks.
- *Money keys sign each letter:* a look into the camera or a finger for each of them, several times a case.

## Tests
`pallets/deciders/src/tests.rs` (words once, desks), `crates/capita-market/tests/hearing.rs` (both sides reach those drawn and nobody else, a seat filled anew, a new phone, the board after the jury, false letters refused, all forgotten at the end), `runtime/src/tests/deciders.rs` (hosts read a case as the ledger writes it).
