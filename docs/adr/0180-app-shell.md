# ADR 0180 – The app shell: rooms, one card, one lock, doors

Status: built 2026-12-25 (task 2.90). Every choice is a default until the owner has seen it; each is one line in `rules/app.toml` or one file in `app/doors/`.

## Context
The app had grown to 46 screens without an order. Home knew only money; the market had no place; statistics, kudos, trustee and voting PINs hung in Settings. Six features each wrote their own cards on top of home, up to six at once. The interface concept (task 2.1) puts everything into five rooms. All further screens (joining 2.14, market 2.56, library 2.82, tour 2.16) stand in this shell.

## Decision
**Rooms** (`core/rooms.js`). Money, Market, Talk, Vote, You. A feature says in its manifest which room its screens are in; one screen per room is its front, where the bar leads. A room without a front screen is not in the bar, so a feature can still be switched off by taking it off the list; its rows of other rooms move to You. Screens that come in front of a room (News, the camera, the lock) leave the person in the room they came from. The first minute has no bar. Names of the rooms: one line each in `core/words.js`.

**One card and the news** (`core/notes.js`). Features write nothing on Money any more. They hand in notes: kind, words, buttons. The core shows exactly one as the card on top of Money, by the order safety → somebody waits → something arrived → next step → a vote that ends soon → tour, and all of them under the bell, newest first. The bell counts what nobody has looked at. What needs nothing done (when the next Givens come) is a line under the balance, not a card. Notes that only the person may see (the hint to vote again, the funnel notice) are never written down. No countdown and no loss (O142).

**A poll that ends within two days** is news for everybody who may vote, whether they voted or not. Otherwise the missing news would tell somebody looking over the shoulder that this person has voted.

**When features look:** the event `core.look` – the app opens or comes back after a minute, Money or News is shown. No timer, as before.

**One lock** (`core/lock.js`). A thing that is not open yet is there, grey. A tap says in one sentence what opens it, with one button to that step; afterwards the person is back where they were. Which step opens what stands in `app.unlock.*`. A thing nobody can use yet says "Opens later" and sends nobody to verify for nothing. This is the sign on the door, not the door: vote and money are locked by the ledger. Until the e-mail step is built (2.14) an account on the phone counts as that step.

**Doors** (`core/doors.js`, `app/doors/<id>.json`). The same app behind each; a door changes the first sentence, the picture, the first screen, the order of the tour, and may hide rooms (never Money or You). It comes with the link (`?door=merchants`), is kept on the device and taken off the address. Without a link: oneness. You → "Other ways in" changes it. Off: birthday (O126, until the market has goods), revolution (O120, task 6.8).

**First room.** Somebody with an account opens on Money. A new person lands where the door says, if there is something there; else in the first of Market, Talk, Money that has something in it.

**Wide screens.** From 900 pixels the bar stands at the side and the front screen of the room beside the open item. The same screens, no second design.

**`rules/app.toml`** holds layout values only. The build of `capita-rules` leaves it out: the ledger never reads it.

## Looked at and not taken
- *Rooms as features of their own:* five more folders whose only content is a list.
- *One generic front screen for all rooms:* Money, Talk and Vote already had one that people know.
- *Unread messages in the bar:* belongs to 2.16; a number on every room would be the noise this change takes away.

## Consequences
+ A new feature says its room and its rows, and hands in news. It cannot clutter Money.
+ Who may do what is one table; the owner, later the members, change a line.
− The front of the Market is a placeholder until 2.56.
− A second device needs a verified account in the app's table. The ledger would allow it earlier.
− The signed help page "Verify" still says "open Settings" for "Help someone verify"; it now stands in You. New words need the publisher's signature (ADR 0041).

Tests: `app/tests/rooms.test.mjs` (without a screen), `app/tests/access/rooms.mjs` (clicked through in Chrome), every screen in `app/tests/access/` and `app/tests/phones/`.
