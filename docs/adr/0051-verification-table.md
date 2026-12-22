# ADR 0051 – Verification table: level 2 for a document, claims to the birthday, namesakes, limits, trust list

Status: built 2026-12-22 (task 2.46). Owner O120 (2026-12-08): the parameter table of P04.2 `verification.md` §9 is the plan to program; its details are Claude's defaults and stay open values in `rules/alpha.toml`. Extends [ADR 0011](0011-identity-by-credentials.md), [0013](0013-person-key.md), [0014](0014-identity-service.md), [0028](0028-lost-key.md), [0038](0038-on-device-verification.md).

## Decision
1. **Levels (V4).** A document check states level 2 (`verification.document_level`), own phone or helper alike. Level 1 is for a child a parent checks and, later, a vouched person. `issuance.min_level` stays 1, so both are paid. The service's `policy.level` is optional now; `TOP_LEVEL` and with it the entry of the test issuer rise to 2.
2. **A claim ends the day after a birthday (Y3).** With a date of birth it holds to the end of the day after the next birthday that is at least `identity.claim_min` (90 days) away: 3 to 15 months the first time, then from birthday to birthday. So no birthday – the only day money is created on – is lost to a check that ran out a week before it. Without a date of birth `identity.membership_period` holds as before. The membership of the chain (`MembershipPeriod`) lasts as long as the longest possible claim (`LONGEST_CLAIM`), so the claim decides.
3. **Renewal window (Y2).** From `identity.renew_window` (30 days) before the end the home screen asks for the next check. A check in the window counts to the birthday a year later.
4. **Namesakes (A4).** Two people can share name and birthday, and most chips state no place of birth. Until now the second one's check would have moved – and so locked – the first one's account. Now, before the same data move an account, the service asks „Did you have a Capita account before?“ (409 `ask-before`, answered at `/v1/before` within 15 minutes; the finished check waits in memory only):
   - *yes* and the data fit exactly one account → the move of ADR 0028: locked at once, 7 days, the old phone can object;
   - *no*, or the data fit several accounts → held; the board decides in a video call (`capita-issuer … namesakes`, `namesake-of`, `namesake <account> different | same <other>`). „Different“ gives the person the next free person key (ADR 0013 counts namesakes), „same“ lets the move happen.
   - A person who is verified again is found by their own account first and never asked.
   The board's list holds account numbers, days and verdicts, no names.
5. **Five checks per account a day (O10).** `verification.sessions_per_day`. Counted when a genuine phone (ADR 0024) brings a check to its end, once per session. Not at the start: account numbers are public, and anybody could use up a stranger's checks.
6. **Monthly trust list (O2).** `services/issuer/deploy/`: a timer fetches the master list of the German BSI; `capita-issuer … trust-list <file>` puts it in place only if it is readable and holds at least half as many certificates as the one in use. Older than `verification.trust_list_max_age` (35 days) the service warns at its start.
7. **Free (`verification.price_eur` 0.00)** and **no spot checks (`ondevice.spot_check_one_in` 0).** The door sells no tickets while the price is zero. The spot-check hook stays; the new-member hold (ADR 0044) is the lever instead.

The lost key itself (A5) was built already (ADR 0028).

## Limits
- „Yes“ from a dishonest namesake starts a move of the other's account. Then the 7 days and the objection of the old phone protect it, as with any lost key. A comparison with the chip photo of that one account would close it; it waits for the legal check (O39, P04.3).
- The daily count lives in memory: a restart of the service forgets it.
- Offene Frage: the signature of the master list itself is not checked, only the TLS connection to the BSI (as before, `capita_mrtd::pa::master_list`).
- Offene Frage: where the board's contact address comes from once there are several identity services (`policy.contact` names one per service).

## Alternatives
- *Always hold when data match:* every lost phone would need a video call. No.
- *Counting sessions at the start:* simplest, but a stranger could block an account for the day.
- *Flat 365 days plus a grace period:* two dates to explain instead of one, the birthday.
