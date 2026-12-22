# ADR 0053 – A look into the camera opens every vote, and a private hint to vote again

Status: built 2026-12-22 (task 2.52), app only. Owner H1 and H2 (2026-12-13), P04.2 `verification.md` §9.7. Extends [ADR 0035](0035-secret-ballot.md) and [0038](0038-on-device-verification.md).

## Why
Accounts can be collected: somebody pays people to verify and keeps the phones. The prize is their votes. A look into the camera costs a voter three seconds. Whoever holds a thousand accounts needs a thousand living faces, for every poll.

## Decision
1. **Every ballot needs a fresh look** (`voting.face_check`), a changed one too. The voter's own checked phone makes the steps (two head movements and a blink), films them and measures them, with the thresholds and tries of the document check (`ondevice.*`). Paying and claiming need no look.
2. **Compared with what?** With the face print of the passport photo. The phone keeps it from the last document check of its own account (`core.face`), and only once the chain took the claim of that check for this account: otherwise a collector could check their own passport on a collected phone and open its votes with their own face. A new check replaces it; leaving the network deletes it. The thresholds are the app's own, never those a service names. When a helper's phone made the check, the person's phone gets the print through the hand-over box, sealed with a key that travels only in the scanned code; the helper's phone keeps nothing.
3. **Nothing leaves the phone.** Neither the pictures nor the result nor the fact that a look took place. The identity service is not asked: it would learn that somebody is about to vote.
4. **Never a final no** (rule 35). After the last try, and on a phone without a print, the app leads to the full check with the passport chip. That check opens one vote by itself for `voting.face_fresh` (15 minutes), for people whose face the short look does not recognise. It counts only while the app runs, so that a clock set back brings no old check to life.
5. **Votes are cast on a phone.** A browser cannot be a checked phone (ADR 0024). On networks whose identity service has no document check (test check only) there is no look: nobody has a print there. Once a phone has seen a network check documents, it keeps asking, whatever another service address says later.
6. **The hint to vote again.** Once after each vote, at the first start of the app after a random moment in the first half of the time left (`voting.revote_hint_within`), the home screen says: „If anyone watched you vote, you can vote again now – nobody can see whether you did.“ Random, so that nobody who stood beside the voter can wait for it. Coming back after five minutes counts as a start, because phones keep apps in memory for days. No hint when no change is left.
7. **No backups.** The Android app is taken out of cloud backups and phone-to-phone copies: they would have carried the print and the voting secret away. A new phone gets the account by verifying again (rule 15), as before.

## Limits
- **The look is a rule of our app, not of the chain.** The chain sees a ballot and a proof, never a phone; a ballot that says „checked“ would only be the word of the same phone. A changed app can vote without a look. What stands against it: the account key lives in the security chip and belongs to our app's signature, so a changed app cannot use the key of a phone that verified with ours. A person who builds their own app from the start gets past the look, as they could give the votes away by hand.
- **A passport check is seen, a look is not.** Whoever checks the passport to vote shows the identity service and the chain that this account was verified again, and a ballot follows soon after. So the app asks for the print when somebody joins the polls, not on the day of a vote, and offers a new look in better light first.
- Whoever runs a node and an identity service of their own can feed the unchanged app a false chain. That is the effort of changing the app.
- The print lies in the app's own storage, not in the security chip, like the voting secret (ADR 0035). Other apps cannot read it; somebody with full control of the phone can.
- If the phone threw its copy of the two public face models away, they are fetched again from the identity service at the look. It could guess why.
- iPhones: the document check there waits for the developer account (ADR 0024). Before it opens, the app's storage has to leave the iCloud backup too.
- The thresholds are unmeasured (ADR 0038): how many honest voters fail three times is part of the test with volunteers.
- Voting with a card and PIN at a helper for people who cannot or will not show their face waits for accredited helpers (§9.7 H1b).
- Offene Frage: does the law (GDPR, biometric data) ask for a consent of its own when a print stays on the person's own phone and nobody else ever has it? The app says it on the screen of the document (P04.3).

## Alternatives
- *Liveness alone, no comparison:* simplest, and no print to keep. One collector could then open a thousand phones with their own face.
- *The passport at every vote:* no print either, but a passport for every poll keeps people from voting.
- *The phone's own face unlock:* free, but whoever holds the phone and its code enrols their own face.
- *The check at the identity service:* it would learn who votes when.
