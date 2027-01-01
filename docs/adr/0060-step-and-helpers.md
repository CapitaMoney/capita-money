# ADR 0060 – The step after a verification, and accredited helpers

Status: built 2026-12-22 (task 2.9, first half). The second half, the card for people without a phone: [ADR 0195](0195-card-with-pin.md).

## Decision
1. **A verification moves the account to the highest step it reaches, by itself.** Before, the holder had to send a second call (`capita.setTier`); who did not know it stood on the step of an unverified account. The question stood open in ADR 0012. Both steps pay 0.00 a month under the rules in force, so nobody gets more or less today. The call stays, for a rule set in which somebody wants a lower step. Downwards nothing is needed: a verification that ran out does not count.
2. **Helpers are accredited on the chain, one by one** (owner O48, O49: a path only by way of an accredited helper; in the alpha the owner accredits). `family.accredit(who, yes or no)`; who is named must be verified by a document of their own. The role is tied to the person, not to the phone: it moves along to a new key. Its one effect today: the brake of ten children a year does not hold for a helper (verification table C6).

## Not built: assisted payment
ADR 0022 wanted accounts without a key: the holder shows document and face for each payment, and the identity service signs it. The later design for people without a phone (verification §7) replaces that: their key sits on a card of their own, protected by a PIN. That design is built since (ADR 0195, off). Building the old way now would give the identity service the power to spend members' money, only to take it out again later.

Helping somebody **with** a phone and a document (helper mode, ADR 0022) stays open to every member: the document decides, not the helper.

## Offene Frage
Settled by ADR 0195: the old way is dropped, the card is paid from donations (owner 2026-12-26), a helper's role ends after a year unless renewed. Which card to buy is open.
