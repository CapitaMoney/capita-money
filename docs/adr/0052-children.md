# ADR 0052 – Children: an account led by a parent, the own check from fourteen

Status: built 2026-12-22 (task 2.47), chain and identity service; the screens follow with the interface concept (task 2.1). Owner A′ (2026-12-13): the table of P04.2 `verification.md` §9.4b; its numbers are Claude's defaults. Extends [ADR 0028](0028-lost-key.md), [0036](0036-payout-schedule.md), [0038](0038-on-device-verification.md), [0051](0051-verification-table.md).

## Decision
1. **A child has an account, but no key.** `pallets/family` computes the account number from the family and the child's mark, 16 random bytes the parent's phone draws: BLAKE2b-256 of `capita/child/v1`, the first account of the parent, the mark. No key can belong to it. So a claim made out to a child – the only claim without a face check – can never verify somebody's ordinary account. Nobody can guess the number either: the identity service binds each account it is asked about to a person, so with a running number a stranger could have taken the next child's place for good. The chain keeps the marks (`OfFamily`), so a new phone of the parent can renew.
2. **A parent opens it.** `family.addChild` takes the claim an identity service made out to the child. The parent needs level 2 (`verification.document_level`) and a claim that still holds; the child is under `children.own_check_from_age` (14). At most `children.max_per_year` (10) new children per parent in 365 days; renewals do not count.
3. **The check.** The parent's own checked phone (ADR 0024) reads the chip of the child's passport. No face check, no face print, no spot check. `POST /v1/document/start` with `child: { family, mark }` opens such a session. The kind of session decides, never what the phone sends: an ordinary session does not end without a face check. The claim states `children.level` (1).
4. **What a parent may do** (`family.actFor`): claim, pay, object to a move. Everything else is refused – vote, lend, close, move the account – and with no key a child cannot chat, sell or vouch. While the parent's own account is locked or frozen, only the objection to a move: whoever holds a lost phone does not get at the child's money either, and nobody takes the child away meanwhile. An account that leads children does not close; hand them over first.
5. **From 14 on the own check.** The child passes the full check on its own phone and asks for the move of its account, as after a lost key. A level 2 claim for a child's account moves it in the same block, if the child is 14 by the chain's clock and the date of birth is the one the chain knows: no waiting time, no objection; a move or a dispute between parents that was open ends (`credential` asks `Families::leaves_home`). An account frozen by the authority does not move.
6. **Until 18** (`children.parent_check_until_age`) a parent may still renew the check of a child already theirs. The claim ends on the 18th birthday at the latest; from then on nothing is paid without the own check.
7. **Two parents, one child.** The second parent's service answers with the move of ADR 0028: the first parent has 7 days to object, then the board decides.
8. **Votes only from level 2.** The census of the secret ballot (ADR 0035) admits who was verified by a document of their own. Until now any verified person could register.
9. **The money of children** is the parent's to spend (rule 4: Capita of children are for raising them). The dial `issuance.kids.hold_until_age` (0 = off) makes payments wait until an age; claiming goes on.

A parent who moves to a new key keeps the children: the family is named after the first account and follows (`Pallet::moved`).

## Limits
- **About a hundred years old:** a passport's machine-readable lines give the year of birth with two digits. Somebody of 100 to 113 reads as a child. They cannot verify alone (the refusal says whom to write to), and whoever holds their passport could open a „child“ with it, without a face check. Reading the full date from the chip (data group 11, where a country fills it) closes this.
- A hacked identity service can state false ages; the chain checks what it can (point 5).
- The identity service remembers whom it last gave a claim for a child, also if the chain never took it or the board refused the move. From 14 on the rightful parent may then no longer renew; the child's own check, free and at once, is the way out.
- A child whose name changed since the parent's check is not recognised at 14 by the former name alone: a person has to look (as for adults with a lost key and a new name).
- Offene Frage: a parent needs level 2, so somebody of 14 can lead children's accounts (a young mother; or a joker with a cousin's passport). An age for it?
- A borrowed or bought child's passport gives a small account (accepted, §9.4b C8). The yearly limit is the brake.
- The dishonest „yes“ of a namesake of the same birthday (ADR 0051) moves a child's account without the 7 days. Rare, and the board can revoke the claim. The price of the child's freedom from the parent.
- The verification of a parent may lapse: the children stay led, only new checks need a parent verified now.
- The census keeps who registered once; it is not asked again when a claim ends (as before).
- Offene Frage: helpers accredited by the association are to be exempt from the yearly limit. There is no accreditation on the chain yet, so nobody is exempt.
- Offene Frage: the law on guardians and children's data (P04.3).

## Alternatives
- *A second key on the parent's phone:* simplest, but the chain could not tell it from an adult's key, and a claim without a face check would verify any account.
- *Children as sub-balances of the parent:* the child could not take its account along.
- *Waiting time at 14 as after a lost key:* the parent could object, which the owner ruled out.
