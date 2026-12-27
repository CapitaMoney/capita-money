# ADR 0193 – An account closes by itself after ten years without a verification

Status: built 2026-12-28 (task 5.13), switched off (`accounts.closes = false`). Rules 9, 14, 20. Builds on [ADR 0036](0036-payout-schedule.md), [ADR 0120](0120-years-of-life.md), [ADR 0170](0170-updates-over-many-blocks.md); the counting of members is that of [ADR 0191](0191-deciders-and-jury.md).

## Context
Without a verification an account is frozen and nothing is lost. After ten years it closes and its Capita are destroyed (rule 20). Until now nothing closed by itself, and whoever's account was closed could never come back: the ledger knew the person already.

## Decision

**The day.** When the verification of a member runs out or is taken back, the ledger notes the first day without it (`Capita.LapsedMembers`, by day in `Capita.LapsedOn`). A new verification takes the note back, and the ten years begin anew with its end. The days are noted whether the rule is on or off, so that nobody's time begins only when it is switched on.

**The closing.** Each block closes at most one account that is due, exactly as the authority would close it: the balance is destroyed, kudos and offers go, the place among the voters too. If that fails, nothing of it happened. An account asleep across more versions of the rules than one step loads (ADR 0043) is brought forward first, one step a block. An account is left alone and looked at again 30 days later if

- the authority has frozen it, or a move to a new key waits or is in dispute,
- it leads children,
- a purchase is open: the seller may have delivered already.

**Children.** Their ten years begin on their 18th birthday at the earliest. A child can do nothing about parents who no longer verify.

A lock by its holder does not stop the closing: whoever lost their phone and never verified again is just who the rule is about.

**Coming back.** Only for accounts that closed by themselves (`Capita.Rested`). The person verifies like anybody else.

- *With the old key* the same account opens again.
- *With a new key* what the ledger remembers of the person moves over at once. The seven days of waiting (ADR 0028) guard a balance, and here there is none. As for every move it takes the document, not only a check without a face.

Either way it is empty. Years of life already paid stay paid, so no year and no welcome gift comes twice. Birthdays in between bring nothing (rule 14), the next one does. Steps on the ladder of the shop rules come along: ten years are longer than any of them lasts, but nobody should have to rely on that.

**In the app.** The day stands in You from the moment the verification has run out: „Closes by itself on 16 May 2037. Verify again any time before, and everything stays as it is." In the last year a card in News says the same, and that what is in the account goes with it. A date, no counting down (owner O142). There is no button to close an account. While the rule is off the app says nothing.

| value | start | status |
|---|---|---|
| `accounts.closes` | off | default |
| `accounts.closes_after_years` | 10 | owner |
| `accounts.notice_days` | 365 | default |
| `accounts.after_death_years` | 10 | default, no effect yet |

## Who dies
Nothing tells the ledger of a death, so the ten years hold for the dead as for everybody. What heirs may ask for is a matter of law (P04.3). `accounts.after_death_years` is the place for a longer time once somebody reports deaths; no code reads it.

## The update
`ToV5` (`pallets/capita/src/migrations.rs`) files everybody whose verification had run out before, over as many blocks as it takes: by the day it ended, or by the day of the update for one that was taken back. The rehearsal runs it on states of runtime 42 and 44, and the storms close accounts after 45 days.

## Limits
- **Whoever was never verified is not touched.** Such an account was never a member's. It may hold a few Capita from sales in the 1-cent corner; they stay.
- **Closed by its holder or by the authority is closed for good**, as before. Whether somebody who left by their own wish may come back is open.
- Whose identity was revoked cannot come back with the old key: a new one works.
- A new key that already sells in the 1-cent corner takes over no other account (ADR 0153). The person needs a fresh one, as for every move.
- Whoever verified once and never opened the app again after the seven days of waiting has no welcome gift, is no counted member and is not closed. There is nothing in the account.
- **Switching on.** Whoever is past the ten years on that day closes at once, without the year in the News. That cannot happen before 2036. Later than that, the switch needs a date of its own first.
- One account a block is 14 400 a day. If more fall due, they close some days later than the app says.
- The app cannot reach those who have deleted it. Nothing is sent by mail: the ledger knows no address.
- The costs are estimated on the high side, not measured yet.
- The help pages do not mention the closing yet. They have to when the rule is switched on.
