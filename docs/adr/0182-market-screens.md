# ADR 0182 – The market in the app: looking, buying, selling

Status: built 2026-12-26 (task 2.56). The market stays closed (`market.open = false`): everything can be looked at, what one could buy says "opens later". Every choice is a default until the owner has seen it. Rules 7, 13, 27, 28, 36, 42, 45. Builds on [ADR 0057](0057-escrow.md) (held payments), [ADR 0090](0090-market-offers.md) (offers), [ADR 0151](0151-upload-tool.md)–[0154](0154-listening-tickets.md) (files, packages, 1-cent corner, listening tickets), [ADR 0161](0161-safety-of-files.md) (safety of files), [ADR 0180](0180-app-shell.md) and [ADR 0181](0181-joining.md) (rooms, lock, looking around).

## Context
The engines of the market were there without a screen. The owner's word for the start: "the main thing would be to fill up the shop" (rule 45). So putting one thing on the shelf has to be as short and plain as buying one, also for somebody who is not technical, and giving things away has to have a place.

## Decision
**One feature, twelve screens** (`app/features/market/`), the front of the room Market. The front screen of the shops (ADR 0091) went away; orders in shops keep their entry in the room, with the scanner on their own list.

| For whom | Screens |
|---|---|
| everybody, also without an account | `market` (search field, kinds, what is new, the button to sell), `search`, `offer` |
| buyers | `buy`, `orders`, `order`, `complaint` |
| sellers | `sell` (one thing, a gift, online help), `upload` (many files), `shelf`, `sales`, `packages` (packages and listening tickets) |

**Two engines, one set of screens.** On a network `market.js` with the real module; in the demo `play.js` with made-up offers (`examples.js`), named as examples on the screen. A test holds the two together: every call the screens make must be there in both. Neither is loaded before the room is opened.

**Closed means visible.** While `market.open` is false every screen is there. Buying and putting files on sale stand behind the lock `app.unlock.closed` ("Opens later. Nothing is asked of you until then."); once it is true the lock is `app.unlock.buy`. A thing can be got ready already: it waits on the phone as a draft. Sellers can fill their shelf before the first day.

**Whoever only looks around** reads offers without an account and without a key. The module opens with an empty name for the seller and a database of its own on the phone; hosts see a network key that is new each time. The search runs on the phone, and the screen says so.

**Selling one thing** is one form: photo, name, category, price, where, how it gets to the buyer, a tick that all of it is true. Everything else is folded away or comes only when it is needed (postage only for who sends). Country, place and way are remembered for the next thing. The price has a helper ("Not sure about the price?") that turns an amount in one's own money into {units} by the price level (rule 2). What is typed is kept as a draft first and published then, so that a break loses nothing; many drafts go on the shelf with one confirmation.

**A place for the helpers of task 2.91.** `sell.js` has `fillIn(found, photos)`: it puts what a photo or a barcode told into the open form and overwrites nothing somebody typed. The empty `#sell-start` on top of the form is where their buttons go.

**Given away (rule 45).** An offer can be a gift (`gift`, version 8 of the offer). Its price is only what the giver would like in thanks. It is no sale: the module refuses to order it, the ledger never counts it as a purchase, and the thanks are kudos, a plain payment with the amount filled in and free to change. Only things, picked up in person: a posted gift would need an address, and an address goes to a seller only with a purchase. Any thing on the shelf goes away in one tap, "Given away".

**Buying** says before the tap: what it costs with packing, what postage comes on top in money, that the {units} stay held in the own account, and until when one can say that something is wrong. The purchase is one screen for both sides, with the one usual next step as the big button. News say when somebody bought, when something is on its way, when a buyer says something is wrong. They are read from the ledger alone, and only on phones that have bought or sold.

**What gives money away** is never the big button before its time. While nothing was sent, "Received, all fine" stands below as the second one; "Give back" always does. Both are asked for twice. A seller's buttons come only when the buyer's letter was looked for, so none changes under the finger. A purchase made on another phone of the same person is confirmed, complained about and cancelled by its number on the ledger. One the ledger does not show is called that, not "paid and held".

**What stays on the phone.** The words of a complaint are kept in the market's sealed store; the address of a delivery goes only into the sealed letter and is typed anew each time. Drafts are meant for everybody and lie in a database of their own: what somebody got ready in the demo or before the account began moves into it. All of it, and what stood in the forms, goes with the account.

**What strangers wrote** stays text: no markup, a test looks for it. An address in a seller's word opens only when it is a plain `https:` one, stands there in full before, and says that it leads out of the app. A free sample is a stranger's file: only pictures and sounds are shown, told from their first bytes and never from what the seller says, and only after the safety check let them through (operation `pass`, in a worker). Everything else waits for the reader (task 2.82).

**Words** follow owner O142: nobody loses anything, nothing counts down.

## What was checked
- `app/tests/shelf.test.mjs`: lists against the Rust source, days against the rules, amounts, who can do what, samples and addresses, forms there and back, the demo against the real engine.
- `app/tests/access/market.mjs`: clicked through in Chrome in English and German, closed as delivered and open on a page only the test sees; every filled screen is looked at for keyboard, contrast, large letters, right to left, tablet and computer.
- `app/tests/phones/market.mjs` (workflow phones): the real module in two browsers of different makers, a real relay and host with a rules file opened for the test: a gift with a photo is put on the shelf, found by somebody without an account, and gone when it was given away.
- `runtime/src/tests/market.rs`: purchases and gifts on the real chain code, the market opened in the test alone.

## Limits
- The keys of bought files arrive, but opening them is the library (task 2.82); so is listening with a ticket, and "keep this song", which takes the ticket's price off.
- Sellers have no name in the market ("a verified person"). Nobody can ask a seller something before buying.
- The personal mark of a bought file (ADR 0163) is not connected.
- The app of the job `ios` in `ci.yml` is built without the module of the upload tool; the workflow phones builds it with it.

## Offene Frage
1. **Play at buying in the demo** before the market opens (`app.market.play`)? Built: no. A pretended purchase looks like a promise.
2. **Gifts by post, or a question to the giver** in the app? Built: pick-up only, the place and time stand in the text. The chat could carry a question later.
3. **A name for sellers**, chosen by themselves? Built: none, so that no profile of a person comes from their shelf.
4. **What is new first on the front screen**, or a mix? Built: the newest six.
