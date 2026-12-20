# ADR 0044 – The new-member hold: nothing created in the first week

Status: accepted (2026-12-20). Built: rule `issuance.new_member_hold_days` (alpha 7, dev-fast 0), `IssuanceParams::new_member_hold_days`, `AccountState::held_until`, `CoreError::OnHold`; `capita_core::issuance::{take_birth, plan_claim}`, `recovery::plan_move`; `pallet-capita` `do_attest`, `do_move`, `do_claim`, `person_of`; app `chain/calls.js`, `features/wallet/money.js` + `index.js`, `features/verify/index.js`; spec_version 19. Task 2.48.

## Context
- The owner chose the hold as the main lever against fake and bought accounts (2026-12-13, P04.2 `verification.md` §9.4c): „costs nothing; can't be hacked because the Capita aren't even created until release“. Didit spot checks were cut; face dedup stays off until the legal check.
- Until now the first verification with a date of birth paid the welcome gift at once (ADR 0036) and counted the person as a member at once: in `verified_members`, the total age weight the market room is shared over, and the census of the secret ballot.
- What §9.4c asks: H1 the gift and every payout of the first days are not created until release, member counter and census start at release; H2 7 days (a default the owner may change); H3 release at day N if no flag is open, created at once, a birthday inside the hold pays at release; H4 caught during the hold: account closed, nothing created; H5 only the first verification of a person.

## Options
- **A: a hold per account, released by the first claim from its end.** One field; issuance is lazy already (ADR 0002), so the gift and what falls due simply wait – set aside or accruing, not created.
- **B: a release queue per day, worked off in the block hook** (as the days close, ADR 0042), so the release comes exactly on day N even if the person never opens the app. More storage, a bounded worker per block, weights in a mandatory hook – for people who did not come back to receive anything.

Naive second opinions (Haiku, Sonnet; root `CLAUDE.md` Work 9): both chose A. Sonnet: test the boundary, keep the member check derived from the hold. Haiku: if exact counts on day N ever matter, make the release a call anyone may send. Chosen: A. The person's own app claims at the end of the hold by itself (it also sets a phone reminder for that moment); a permissionless release remains possible later without changing the state.

## Decision
1. **Rule.** `issuance.new_member_hold_days`: days, 0 = no hold, at most 90 (`MAX_NEW_MEMBER_HOLD_DAYS`). Alpha 7 (default; `params_version` 4), dev-fast 0 so a test chain shows the gift at once.
2. **Start.** The statement that accounts the welcome gift (`take_birth`: the first verification with a date of birth, once per person) sets `held_until = now + days`. The gift is set aside as before (`carried`): accounted, not created. Renewals, later birthdays and moves to a new key start no hold (H5); a hold not over yet follows the person to a new key (`plan_move`), with what was set aside.
3. **During the hold.** A claim is refused (`OnHold`); nothing is minted. Entitlement keeps accruing as for any verified account, so a birthday inside the hold is paid at release (H3). `pay_first` (the gift at once) does not run.
4. **Release.** The first claim from `held_until` on clears it and mints everything at once – even with nothing to mint it ends the hold. Only an active account claims: a flag open at the end (frozen by the authority: key-match, dedup or board case) keeps everything waiting until it is cleared (H3).
5. **Counting.** A person is counted as a member (`Members`, `verified_members`, birthday cohorts, age counts) only when welcomed and not held: at the attestation without a hold, at the release with one. Until then the account stays an expected new member (opened, not a member). `person_of` – the census of the ballot – answers nobody while the hold lasts. The free quota (`has_person`) stays: the person must be able to send the claim that releases.
6. **Caught.** Closed during the hold: what was set aside is dropped with the account, nothing was ever created, the account is no longer expected (H4).
7. **App.** Decodes `heldUntil` and `newMemberHoldDays`; while held the home card says text M7 (owner draft: „Your 1 Capita is created in 7 days – we use the week to make sure every account is one real person.“), the reminder is set for the end of the hold, the app claims by itself from then on and books the gift as the welcome gift. The verify screen says „after a week“.
8. **Weights.** `claim` + 6 reads, 6 writes for the counting at release; estimated, re-measure on capita-mini.

## Consequences
- A fake account gains nothing during the first week and weighs nothing in the payout schedule or a vote; catching it costs nothing extra.
- Honest people wait a week for the gift; nothing is lost (no claim window).
- Someone who verifies and never opens the app again is never counted – they received nothing either.
- Honest limit (§9.4c H8): deters opportunists, not a patient attacker the checks never catch.
- No storage migration: no chain with state of an older version runs; a test chain starts afresh.
