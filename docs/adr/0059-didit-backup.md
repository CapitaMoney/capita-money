# ADR 0059 – Didit as the backup check

Status: built 2026-12-22 (task 2.10), engine only, tested against a made-up Didit. No account, no key; off without `[checks.didit]`. Rule 26 (own check first), verification table V1–V6 and T1–T10 (P04.2 §9.3). Didit's addresses and fields: docs.didit.me, API v3, read on 2026-12-22.

## Decision
1. **For whom:** three failed tries, no checked phone, no NFC, a chip photo nobody can read (German identity card), a document without a chip. The app says which; the service writes it down and cannot prove it. What limits misuse is the number of checks, not the reason.
2. **Only the identity service talks to Didit.** It opens the session, asks how it ended, makes person key and claim like after every check (level 2). The app is never believed about a result.
3. **It asks, Didit does not call.** The table planned a signed message from Didit (webhook). Asking when the app asks does the same without an open address on the machine at home, without a second secret, and with nothing to forge.
4. **What counts:** status approved; document, liveness and face match each present and approved; exactly one passport, identity card, residence permit or driving licence, not expired; the answer names our session, our random name and our workflow. Anything less: a person of the association, or not at all.
5. **Names must be in Latin letters throughout.** A letter that has no Latin form would be left out silently and make another person key than the passport does. Such names go to a person.
6. **What Didit learns** beside document and face: a random name for the check. Never the account.
7. **What stays:** here account, day, reason, how it ended. At Didit nothing: deleted when the phone has its claim, after a no, and at the latest a day later (two weeks while a person at Didit's console looks at it). What fails is repeated every hour. Didit's own retention is to be set to its shortest (one month) as a net.
8. **Limits:** `verification.didit_per_year` checks per account, then a person. `monthly_checks` in the configuration caps the bill for all; an open check holds a place until it is given up.
   One check at a time per account; asked again, the service answers the open one.
9. **Only the account itself opens a check:** its first key signs chain, account and time (five minutes). Else anybody could use up a stranger's two checks and the places of the month.
10. **A check at Didit moves no account.** Whoever starts a check can send its link to somebody else, who shows document and face in good faith. A lost phone is therefore not replaced this way: a person of the association decides, as with namesakes (ADR 0051).
11. **„Did you have an account before?"** is asked before, as at the front desk: nobody pays twice for a question.

| value | start | status |
|---|---|---|
| `verification.didit_per_year` | 2 | default |
| `monthly_checks` (configuration) | 30 (Didit's free credit, Stand 2026-11-15) | default |

## Before it is switched on
- **The sent link, first time:** the same trick gives the sender a claim with the data of somebody who has no account yet; that person is then refused until the board helps. Every check by link has this weakness. Didit can send the browser that did the check back to an address of ours; a one-time word in it would bind check and phone. Whether that word stays hidden from the sender shows only a trial with Didit's test environment, which needs an account there.
- The privacy text and the consent screen (P04.3).

## Not built
- Together with face dedup (ADR 0030): Didit's answer brings no face print, so the service refuses to start with both.
- The app's screens: the consent before the hand-over that names Didit and what it sees (T6) needs the legal check (P04.3).
- Didit through the front desk (ADR 0056): the identity service has to be on.
- Spot checks of own checks: cut (T10).

## Limits
- One person with a passport and a driving licence that write the name differently gets two person keys, and nothing here finds that.
- Accounts cost nothing: whoever makes many can open checks never done and so hold places of the month for some hours. The web server limits requests per address.
- Only the first key of an account can ask; a phone added later cannot (the service does not read the chain).

## Offene Frage
- Who pays once the free credit is used up, before sponsors are there: a closed door, or a waiting line people can see?

## Review
One fresh-context review of the code (2026-12-22): eight findings, all closed with tests or named above.
