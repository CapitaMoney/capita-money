# ADR 0081 – The borders between the pieces: storms, hostile bytes, repairs

Status: built 2026-12-23 (task 2.69).

## Context
Fourteen large pieces came together in one day, each with its own tests. Nobody had looked at what happens *between* them, nor at what they do with bytes made to hurt.

## Decision
- **Storms** (`runtime/src/chaos.rs`): invented members do thousands of random but plausible things – pay, move keys, object, freeze, close, sell, dispute, adopt, vote – on the real runtime. After every block each pallet checks its own books (`try_state`). The same seed gives the same storm. `CAPITA_CHAOS_SEEDS`, `CAPITA_CHAOS_FROM` look further.
- **Nonsense** (same file): random bytes that decode to a call are sent as such. Each is done or refused, and the books still balance.
- **Hostile bytes** (`tools/hostile`): good examples changed blindly, given to every reader of data from strangers – chat, mailbox, packages, front desk, tickets, passports, phone certificates, books, sound, pictures. None may crash or hang. `CAPITA_HOSTILE_ROUNDS` looks longer. Our own small crate, no dependency: a learning fuzzer (`cargo fuzz`) needs a nightly compiler and libclang and runs outside CI; it can be added on top.

## Found and repaired
1. **A forged phone passed as a clean one.** The key description was taken from any certificate of the chain. With one real phone key an attacker could sign a certificate below it that says „locked, genuine app". Now a description counts only in the last certificate (ADR 0024).
2. **Lifting a freeze gave a stolen account back to the thief.** The authority froze an account during a key move and lifted the freeze: the account was open again for its *old* key. Now it returns to the lock of the waiting move.
3. **A closed account left its move behind**; it ended days later on an account that no longer existed. Closing ends the move.
4. **Nobody ever left the voters' census** (ADR 0035): closed, revoked and lapsed members, and the old phone after a move, could go on voting.
5. **A parent could be blocked for ever** by a child whose account was closed or never came to be: „leads children" counted them. Now only living accounts count.
6. **Passport reader:** boxes in boxes used up the stack and would have taken the identity service down. At most 16 levels.
7. **Copyright marks:** a two-megabyte text of nothing but mark tokens kept the checking service busy for most of a minute. One pass now.
8. **Chat: found, not changed.** Any level above 0 may chat, so also a person only vouched for (level 1), once that way exists. Children cannot: their accounts have no key. Offene Frage: may a vouched person chat, or only after an own document check?
9. **A move to an account that is not there.** Anybody whose check named the person could ask for a move to a key without an open account: the old account was locked for a move that could not happen. Refused now (`TargetNotReady`). Found by the storm.
10. **Clocks.** The chain refuses a claim from the future, so an identity service whose clock ran a few seconds early was refused every time. A claim now dates back five minutes.

A fresh review of these repairs, by somebody who had not written them, found more on the same borders:

11. **Two votes for one person.** A new document can give a person another identifier (`replaces`). The place in the census stayed under the old one, and joining again made a second. The place goes along now.
12. **A frozen account still went back to the thief** (second way into 2.): during the freeze the old key could clear the waiting move away. Its objection now leads to the second check, as without the freeze. And the holder's own lock is remembered beside the status (`OwnLock`), so that a freeze does not wipe it.
13. **A verification that simply ends says so to nobody**, so those voters stayed in the census. The chain now notes when each ends and looks then (`LookAgain`), two in each block. Voters from before are looked at after the update.
14. **Renewed in time and still thrown out:** who renewed while waiting to be emptied lost the place. Only a move empties it whatever happens.
15. **A parent could leave a child's money without anybody to lead it**, by closing the own account while the child's was moving over. A child account waiting to take over counts as living.
16. **An account waiting to take over another could take a person of its own**; the move then could not happen and the old account stayed locked. Refused.
17. **The app** offered phones that had joined before this version no way to join again, and would have ended the changes of a vote in polls still open. It keeps the earlier keys for those.

Read through without finding a fault: two devices of one account (linked and home key, one place in the census), the front desk with the verification table and the new-member hold, the safe PIN with the look before a vote.

A second fresh review, of those repairs:

18. **The old key could close a frozen account** – older than all of this. The Capita in it would have been burnt and the person shut out for good. Only an account in normal operation can be closed by its key.
19. **The holder's own lock** („my key was stolen") now outlives every freeze by the authority, with or without a move: the first reopening goes back to that lock, a second one opens the account.
20. **The next look at a voter** is set anew with every statement, also one that ends earlier; and a person in the new-member hold keeps one place, not two, when the identifier changes.
21. **The app** said „You take part" also when the chain had refused, and told a voter of a lost place only after a failed vote.

## Consequences
+ Each has a test for the repaired behaviour, except 17 and 21 (the app: only read, no test of their own).
− The storm knows only what it was taught; new calls have to be added to it.
