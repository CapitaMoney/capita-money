# ADR 0195 – People without a phone: a card with a PIN, and people who vouch

Status: in the making (task 2.9, second half), everything off. Owner 2026-12-26 (rule 41: „Yes I agree with the card“, „the card idea may change later“), O47–O51 (2026-11-29). Replaces the assisted accounts of [ADR 0022](0022-helper-stations.md); extends [0020](0020-keys-passkeys-linked-devices.md), [0024](0024-hardware-keys-checked-phones.md), [0051](0051-verification-table.md), [0060](0060-step-and-helpers.md).

## Decision
1. **The key lies on the person's own card.** `DeviceKey::Card` (index 3): P-256, made on the card, cannot leave it. The account derives from it like from every first key. Proof: ECDSA over SHA-256 of 32 bytes, as `Hardware`.
2. **A card never acts by itself.** `keys.carry(account, key, call, nonce, proof)` is signed by the phone that passes the action on. The card signs tag `capita/carry/v1` ‖ chain ‖ account ‖ **account of the carrier** ‖ nonce ‖ hash of the call: no other phone can send it, and the chain says for good whose phone it was. `act`, `open` and `add_key` refuse a card. The first `carry` opens the account.
3. **Who may carry:** `card.carrier` = `helper` (accredited, role not run out) or `member`.
4. **What a card may do:** open, be verified, move, claim, pay, vouch. Not vote, sell, chat, change keys. At most `card.daily_limit` (20.00) a day leaves the account: the bound on what a dishonest phone can take.
5. **A helper's role ends** after `helpers.term` (365 days) unless renewed.
6. **People without a document** (`vouching.on`): `family.vouch(who)` from an accredited helper and `vouching.vouchers` (2) others, all verified by a document, within `vouching.within`. Only then the chain takes a claim below the level of a document for an account that is no child's. At most `vouching.per_year` (10) per voucher, `helpers.vouched_per_day` per helper. `family.bar(who)`: who lied never vouches again.
7. **Payout:** below the level of a document an age counts at most `issuance.unproven_age.lid` (18) years. The rest is held (`held_age`), not created, and comes with the document; younger than said: in proportion, below pension age nothing.
8. **The identity service** checks a living face and compares it with everybody (not only the same birthday); needs `identity.face_dedup`. Only for helpers on its list, who sign with their key.
9. **The card is a port** (`app/native/card.js`), picked by `card.kind`: `openpgp` (OpenPGP card 3.4: three tries, signs P-256, open applets) and a made-up card for tests.
