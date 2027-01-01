# ADR 0195 – People without a phone: a card with a PIN, and people who vouch

Status: built (task 2.9, second half), everything off (`card.on`, `vouching.on`), tried with a card made of software only. Owner 2026-12-26 (rule 41: „Yes I agree with the card“, „the card idea may change later“), O47–O51 (2026-11-29). Replaces the assisted accounts of [ADR 0022](0022-helper-stations.md); extends [0020](0020-keys-passkeys-linked-devices.md), [0024](0024-hardware-keys-checked-phones.md), [0030](0030-face-dedup.md), [0051](0051-verification-table.md), [0060](0060-step-and-helpers.md).

## Context
Some people have no phone, or share one with somebody who controls it; some have no document. Both must be able to hold an account that is theirs, not the helper's. The one who helps has a phone with the app; the one who is helped has a card, and a PIN only they know.

## Decision: the card
1. **The key lies on the person's own card.** `DeviceKey::Card` (index 3): P-256, made on the card, cannot leave it. The account derives from it like from every first key. Proof: ECDSA over SHA-256 of 32 bytes, as `Hardware`.
2. **A card never acts by itself.** `keys.carry(account, key, call, nonce, proof)` is signed by the phone that passes the action on. The card signs tag `capita/carry/v1` ‖ chain ‖ account ‖ **account of the carrier** ‖ nonce ‖ hash of the call: no other phone can send it, and the chain says for good whose phone it was. `act`, `open` and `add_key` refuse a card. The first `carry` opens the account.
3. **Who may carry:** `card.carrier` = `helper` (accredited, role not run out) or `member`.
4. **What a card may do:** open, be verified, move, claim, pay, vouch. Not vote (the voting secret cannot lie on it), sell, chat or change keys. At most `card.daily_limit` (20.00) a day leaves the account: the bound on what a dishonest phone can take.
5. **The card is a port** (`app/native/card.js`), picked by `card.kind`. Built: `openpgp` (`card-openpgp.js`, OpenPGP card 3.4). The specification has what is needed: P-256, three tries of the PIN, a PIN that counts for one signature. Free programs for blank cards exist (SmartPGP of ANSSI, GPL 2 or later; NeoPGP, GPL 3 or later); their makers run them on JavaCard 3.0.4 and later. SmartPGP refuses plain commands over NFC only if an encrypted channel was set up on the card; the app sets none up.
6. **Setting up a card:** a card with a mark (`capita/card/v1`) is somebody's; one with a fingerprint beside its key signs somebody's mail. Neither is touched. Then: the curve, one signature per PIN, a new key, the PIN, a random admin PIN that is forgotten at once, last the mark. A card taken away in between has no mark and is set up again from the start. Nobody can open a locked card, the person neither: a new card and a new verification bring the account over.
7. **The phone only carries bytes** (`CapitaCard`, Android and iPhone). It keeps and logs nothing, and lets the card go when the app is left.

## Decision: people without a document
8. **A helper's role ends** after `helpers.term` (365 days) unless renewed. For helpers named before, the year starts with the update.
9. **Words** (`vouching.on`): `family.vouch(who)` from an accredited helper and `vouching.vouchers` (2) others, all verified by a document, within `vouching.within`. Only then the chain takes a claim below the level of a document for an account that is no child's. At most `vouching.per_year` (10) per voucher, `helpers.vouched_per_day` per helper. `family.bar(who)`: who lied never vouches again and is no helper any more.
10. **Payout:** below the level of a document an age counts at most `issuance.unproven_age.lid` (18) years. Past years above it wait (`YearsOfLife.held`); nothing is created for them. They come with the document; younger than said: in proportion; from a document below the lid on, nothing. The shared-room formulas still count the stated age in full: the careful side.
11. **The identity service** (`/v1/vouched/start`, `/v1/vouched/finish`) checks a living face and compares it with everybody, not only the same birthday; needs `identity.face_dedup`. The print is kept under the stated birthday, sealed like the others. Same face: one person, one account. Alike: held for the board. Only for helpers on its own list (`checks.vouched.helpers`), who sign for each check with the key their account began with; the chain keeps the list that counts.
12. **The person key** of somebody without a document comes from a tag and their first account: the same at every try, so that a held case and the board's answer find each other. It says nothing about who they are.
13. **A lost card:** new card, new words, new face check. The face finds the old account; „Did you have an account before?“ – yes, and the account moves with the delay and the objection of [ADR 0051](0051-verification-table.md). Who got a document since is renewed by document only, and a claim from a document ends a move that rests on words (`Outdone`).
14. Vouching is for everybody without a document, with a phone of their own or a card.

## What it does not do
- **A dishonest phone** can show one amount and have another signed, and it learns the PIN. Brakes: the daily limit, no second signature without the card, the carrier's name on the chain, the role that ends, `family.bar`. A card with a display would solve it; none is cheap.
- **The PIN crosses NFC unencrypted**, a few centimetres. Who records it still needs the card.
- **Nobody proves that a key lies on a card.** A dishonest helper can open an account whose key lies elsewhere. The person behind it must be verified like everybody: one face, one account.
- **A lost card in strange hands** pays nothing without the PIN; three wrong ones lock it.
- **Comparing with everybody** reads all groups of prints: right for a pilot, to be built anew before very many people.
- **The secret vote** is not possible with a card. Open.
- **No card was bought or held to a phone yet.** Before `card.on`: two kinds of card, one Android phone, one iPhone.

## Checked by
`pallets/{keys,family,credential,capita}` tests, `runtime/src/tests/cards.rs`, the storms (`runtime/src/chaos.rs`), the update from a state of version 45, `services/issuer/tests/vouched.rs`, `app/tests/{card,helper}.test.mjs`, `app/tests/access/cards.mjs` (every screen, English and German).
