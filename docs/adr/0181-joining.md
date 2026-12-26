# ADR 0181 – Joining: look around, then an address, then a name

Status: built 2026-12-26 (task 2.14). Every choice is a default until the owner has seen it. No real mail can be sent; nothing is switched on anywhere.

## Context
The first thing the app asked for was a name, and with the name it made a key and an account. Nobody could look before joining. The interface concept (§4, owner O142, O144, O150) wants the opposite: look around freely, everything grey; the colour comes with the e-mail; the ID comes last.

## Decision
**Looking around.** Welcome has one button, "Look around". Who taps it has no key and no account; nothing leaves the phone except what reading public things needs. The phone remembers only that somebody has looked around (`core.visit`), so that the app opens in the rooms the next time. A screen says who may open it: `account: "any"` (everybody), `"need"` (with an account) or `"none"` (before it). A button to a "need" screen stands grey for a visitor; a tap leads to the lock of ADR 0180, which says what opens it, and after joining the person is back where they were. A front screen of a room must be "any". No visitor sees an empty room without a word.

**Grey** (`app.visitor.grey`). Without an account the whole page has the colour filter `grayscale(1)`. With the account the colour comes in softly, or at once where the device asks for less motion. One filter on the root instead of a second set of colours: every screen, also a future one, is right by itself. The contrast is checked in grey too.

**One calm line** above the rooms: "With your e-mail you can take part." It leads to joining. No countdown, no word about what one would lose.

**The age wheel** (`app.visitor.age_wheel`) between Welcome and the first room: the age, and what a birthday would bring by the rules and numbers of today; with the years of life on (ADR 0120) also the years behind the person. It can be skipped. The age stays on the phone and is deleted when an account begins.

**The e-mail step** (`app.join.email`): address, code, then the name. Key and account are made with the name, not before. Three cases, decided by the network and not by the person:

| Where | What happens |
|---|---|
| demo | no mail; the screen shows the code and says so |
| a network whose identity service offers `email` (`checks` of `GET /v1/info`) | the service sends the code |
| any other network | no address is asked for: the app does not collect what nobody uses |

Who has shown an ID needs no address any more. Accounts from before are asked only where a real mail can be sent, and only when they want something that needs it. The same holds for somebody who played the demo with a name and then joins a network: the account is there at once, the address is asked for later. Whether a network sends mails is asked again when the step opens.

**The service** (`services/issuer/src/email.rs`), off unless `[checks.email]` stands in the configuration. A way to send real mail is not built: the only `post` is `"play"`, which hands the code to the app, and the service refuses it unless `checks.test` is on. Who sends the mails is one more implementation of the trait `Post`.

**The years arrive** one screen after another ("Year 1 has arrived"), from the engine of ADR 0120, where the rules have it on. There is no gift screen then. Off, as today: the welcome gift as before.

**Back never leads into a passed step.** The lock, the address, the code, the name and the gift are replaced in the history when one goes on.

## What is kept, where, how long
| What | Where | Until |
|---|---|---|
| age of the wheel | the phone | an account begins, "Start again", or it is skipped |
| address, number of the session | the phone (`join.waiting`) | the code was right, 30 minutes, five wrong tries, "Another address", an account began another way, the network was left. Closed meanwhile, the app deletes it when it opens next |
| address, code | memory of the identity service | the same; also when the service stops |
| hash of the address, salted anew each day, with a count | memory of the identity service | the first mail of the next day |
| that an address was confirmed, when, for which network – not the address | the phone (`join.confirmed`) | the account or the network is removed from the phone |

Never on the ledger, never in a log, never on a disk of the service. A mail provider would see the address too; that belongs into the decision who sends.

## Limits
A code has 6 digits, counts 30 minutes and 5 tries. One address gets a mail at most every 60 seconds and 5 a day, everybody together 2,000 a day. What stands behind a `+` counts as the same box. So a stranger can guess a code with a chance of 25 in a million per address and day. Only plain letters are read as an address (a host with umlauts in its `xn--` form), so that no two addresses can be taken for one another.

The price: a stranger who types an address five times keeps its owner waiting until the next day, and one who types 2,000 invented addresses keeps everybody waiting. **Before real mails go out, the web server in front has to limit each caller**, and some mail companies put several spellings into one box (dots in the name), which these limits do not see.

## What this does not do yet
The confirmation is the app's own word. A changed app can skip it, as it can skip any sign on a door; the ledger does not ask. It protects nothing until the ledger asks for the claim `email` (`credential.prove`, ADR 0120). `EmailCheck::confirm` already answers what that claim is made from. **Before `issuance.years.on` or anything else that pays for an address is switched on, the claim has to be connected.** Whoever has many addresses then still gets many newborn accounts with nothing in them; ADR 0120 is built for that.

## Looked at and not taken
- *The key first, the address afterwards:* every curious visitor would leave an account behind.
- *Signed step of ADR 0120 (`StepCheck`):* it is made for an account; here there is none yet.
- *Keeping the address to win back a lost account:* it would be a list of all members' addresses, and whoever reads the mail would hold the account. A lost phone is replaced by verifying again.
- *A link in the mail instead of a code:* opens in another browser than the app, and teaches people to tap links in mails.
- *A second set of grey colours:* every new screen would have to be right twice.

## Consequences
+ Looking costs nothing and leaves nothing.
+ New public screens (market, library, tour) need one word in the manifest.
− One more step before an account, where a network sends mails.
− The bar of the browser around the page keeps its colour while the page is grey.
− The signed help page "Start" still says "No sign-up, no e-mail". New words need the publisher's signature (ADR 0041).

Tests: `app/tests/join.test.mjs`, `services/issuer/tests/email.rs`, `app/tests/access/joining.mjs` (clicked through in Chrome, on a play network with mails and years), every new screen in `app/tests/access/` and `app/tests/phones/`.
