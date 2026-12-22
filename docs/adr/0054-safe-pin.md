# ADR 0054 – A second, safe PIN: a vote under force changes nothing and shows nothing

Status: built 2026-12-22 (task 2.53): cryptography, chain, app. Owner H2 (2026-12-13), P04.2 `verification.md` §9.7 H2a, H2b. Extends [ADR 0035](0035-secret-ballot.md) and [0053](0053-face-check-per-vote.md).

## Why
A voter can change a ballot unseen (ADR 0035). That does not help somebody whose phone the other person keeps, or who is watched until the poll closes. The known answer (Juels, Catalano, Jakobsson 2005) are false credentials: a ballot under one looks valid to everybody and is dropped in the count.

## Decision
1. **Two PINs.** Under the voting PIN the ballot counts. Under the safe PIN it **leaves the voter's vote as it was**: a free vote cast before stays, and if there was none, nothing is chosen. The other person sees the digits, never which PIN they are.
2. **No dropping in the count.** JCJ drops false ballots by comparing all of them with all credentials while mixing: heavy, and new trustee steps. Here the ballot itself does nothing. Each proof of a ballot („this option holds 0 or 1“, „the number of options is allowed“) gets one more way to hold: „**the same as in this voter's ballot before**“. It is the same kind of proof (Cramer, Damgård, Schoenmakers 1994) with one more branch, and nobody can tell which branch is true. A safe ballot is the ballot before, encrypted anew. The trustees and the count stay as they are.
3. **Why this is sound.** Before the first ballot nothing is chosen. Every later option holds 0, 1 or what it held before, so always 0 or 1; every number of options is an allowed one or the one before, so always allowed or none. A changed app gains nothing by mixing the branches: whatever it makes is a valid choice or an empty one.
4. **„Before“ means as cast.** Block authors re-encrypt stored ballots. The chain therefore keeps the last ballot of each voter as it was cast as well (`LastCast`), so that a proof does not go stale. For a ballot from before this storage, the first re-encryption notes it. It is public in the block anyway. `spec_version` 26.
5. **On the phone** (`app/features/voting/pin.js`): both PINs are chosen when the voter joins the polls, not at the first vote (then somebody may stand beside them), and can be changed any time (Settings → Voting PINs). Which PIN counts stands nowhere in the open: two sealed slots of equal size in random order. A PIN that is neither says so, because a silent slip would cost an honest voter the vote. After `voting.pin_tries` (5) wrong ones within `voting.pin_wait` (15 minutes) the app waits; a right PIN in between takes none of them back, else whoever knows one PIN could try for the other without end. A try counts before it is looked at, so typing fast does not help either.
6. **A change under force.** Every change does the same: the two PINs before open nothing any more, two new ones do; a PIN of now is refused as a new one, for the same digits again could leave the voter without a PIN that counts and without a sign of it. After a change opened with the safe PIN neither new one counts. The voter gets a voting PIN back alone, by 7. (First built the other way – the voting PIN stayed the one it was. The review showed that trying the old PINs then gives the change away, and the voting PIN with it.)
7. **PINs are chosen anew after a full passport check on the phone** – forgotten ones, and after a change under force. Nobody is locked out.
8. The hint of ADR 0053 comes after both kinds of ballot.

## Limits
- **Somebody present when the PINs are first chosen, or at a reset with the passport, knows both.** The way out is a change while alone, or the account taken to a new phone (rule 15).
- A passport check opens one thing: a vote or a choice of new PINs. Between the check and the PIN, whoever takes the phone can choose new PINs with it. In a network without document checks, and before the first PINs are chosen, whoever holds the phone can choose them; the voter notices, because the own PINs no longer open.
- **The published result can show which PIN counted:** somebody who forces a vote for an option nobody else picks sees whether it got that vote. No ballot can hide that in a small poll; the invisible change of the vote afterwards leaves it open what happened.
- Somebody who learns both PINs and has the voter's living face can vote with each in turn; one of them counts.
- Ballots under the safe PIN use up the changes of a poll (`voting.max_revotes`) like any other: somebody who makes the voter send all of them locks the vote as it is then. The number of ballots of a tag is public, so they cannot be exempted.
- Leaving the network deletes the voter's secret and PINs on this phone, so that a new account on it finds neither.
- **How many ballots chose nothing can be worked out** in a poll with exactly one choice: ballots minus votes counted. It names nobody, but in a poll of very few people it says something. (JCJ shows the same number.)
- Four digits protect against a person, not against a laboratory: whoever copies the app's storage off the phone can try all PINs. The app is kept out of backups (ADR 0053).
- With the voting secret copied out of the phone, somebody can vote elsewhere without any PIN, as before (ADR 0035).
- The waiting time after wrong PINs goes by the phone's clock.
- The weights of `cast` and `reencrypt` are raised by hand (one more branch per proof, one more storage item) until `scripts/benchmark-pallet.sh` runs on the reference machine again.
- Like the whole ballot: no binding votes before an outside audit. This extension belongs in it.

## Alternatives
- *An empty ballot under the safe PIN:* simplest, but it would wipe out a free vote cast earlier.
- *The phone remembers the last choice and casts it again:* then the choice lies on the phone the other person holds.
- *JCJ with a mix network:* see 2; another count method behind the same trait, should ranked votes need one.
