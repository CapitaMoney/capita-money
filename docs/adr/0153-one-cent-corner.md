# ADR 0153 – The 1-cent corner: a ladder of prices, and sales without an ID

Status: built 2026-12-25 (task 2.75), engine only. No screen (they come with task 2.56), nothing switched on: the market stays closed, and selling without an ID has a switch of its own, off. Rules 27, 28, 36, 37. Builds on [ADR 0057](0057-market.md) (purchases), [ADR 0058](0058-registry-of-works.md) (registry), [ADR 0120](0120-years-of-life.md) (e-mail step), [ADR 0152](0152-packages.md) (packages), [ADR 0162](0162-asking-collections-of-others.md) (collections of others). Screens since 2026-12-26: [ADR 0182](0182-market-screens.md).

## Context
Rule 36: everyone can sell, only the verified receive. Rule 37: a hundred things for 1, 2, 3 … cents. The owner's answers (O150): a corner where file n costs at most n cents, with a few places to begin with; each sale to another verified buyer opens the next place; verified sellers may join; what somebody without an ID earns waits until they show it, and goes back to the buyer if they never do; violations add up on the person.

Whoever sells without an ID can begin anew under another address as often as they like. So the corner must make that worthless: little to earn per address, nothing paid out without an ID, and nothing that gets better by starting over.

## Decision

### The ladder
1. **Places.** A seller has `market.corner.places` = 10 of them. The work on place *n* costs at most *n* cents (`step`); the seller may ask less. Every further verified person who buys there opens the next place, up to `most` = 100. The ledger holds it (`Works::Shops`, `Places`, `Buyers`), because hosts and phones could be told anything.
2. **Without an ID every work handed in takes the lowest free place,** by itself. So nobody reaches a higher price by leaving low places empty, and the number of works that wait for our check stays small.
3. **When a place is free again.** The check never came, or a case ended with nobody to blame: free. A violation, or a work found stolen: it stays taken, sells nothing any more, and the same file is not handed in again. Whoever uploads what is not theirs uses up their own shop.
4. **What counts as a sale for the ladder:** the goods are the buyer's for good (they said so, or the time to complain is over), the buyer is verified, it is the first purchase of this buyer here, and it was made at a corner price. A second purchase, or a dear sale of a verified seller opens nothing. If the buyer has the Capita back later, the place that sale opened closes again.
5. **Verified sellers may join** with `works.enter(works)` and go with `works.leave(works)`, up to 20 works each. For them it is a place to be found, not a limit. Whoever has not shown an ID cannot leave: the place is what limits them.
6. **A package costs at most what its works may cost together.** Works on places 1, 2 and 3 make a package of up to 6 cents. It takes no place of its own, and selling it opens one place per new buyer like any other sale. All its works have to stand in the corner. Without an ID a seller registers at most as many packages as they have places open, because a package stays on the ledger for good.

### Without an ID
7. **The switch** `market.corner.without_id` is off. The rule file refuses to switch it on while `safety.outside_sound` is `none`: the registry knows only what was offered here, so the first to upload a song from the radio would count as its owner.
8. **Who may:** an account in normal operation with a proven e-mail address (`needs_email`), or a new member until the claim that ends the hold. Not an account that waits to take over another one. As long as no service of ours states e-mail addresses, nobody qualifies.
9. **Only downloads, only in the corner,** and only for the price the place allows; the ledger refuses anything else at the purchase (`AboveStep`). Nothing has to be sent, so a buyer risks neither parcel nor address.
10. **How often.** Such a key may send `offer`, `offer_many`, `object` and `pack` within the five actions a day new keys have (`spam.new_key_per_day`), while the switch is on. „Sent" and „give back" have a count of their own, as large as that of a person, and only while the sale waits for them: there is one per purchase, and a buyer pays first. So many buyers use up nothing of what the seller needs to show the ID.

### The earnings
11. **They wait in the buyer's account, as every purchase does.** When the sale would be paid and the seller has not shown an ID, the purchase stays „accepted" until 60 days after it was made (`show_id_within`). Shown in time: paid. Not shown: the buyer has the Capita back, and keeps the file. No Capita ever lies in an account nobody stands behind.
12. **It is decided when money would move, by who the seller is then,** not by how the sale began. A new member in the hold waits until it is over, by the clock, and loses nothing by it: the ID came in time. A verification that ran out changes nothing: the ledger knows who it is, and pays. (Hosts show nothing of such a seller but the corner until it is renewed, and the app says so before anything is handed in.)
13. **After showing the ID** the app collects with one confirmation for 20 sales: `market.settle_many(numbers)`. One that cannot be paid is named and stops none of the others. Earnings of a work registered less than 14 days ago are held for everybody (rule 28), and the app does not ask for them. Without it the ledger pays by itself at the end of the 60 days.

### Violations
14. **Counted one by one while nobody is known, and on the person's record from the day the ID is shown.** The record stands under the account's first key, so nothing has to be moved for that. A ban that began before begins anew on that day; otherwise somebody would sit it out as nobody. That holds for both ladders, that of the registry and that of the market (goods not as described).
15. **Verified person with a second, nameless account:** when an account moves to a key that has a record, the two records become one (`Works::joined`, `Market::joined`); what ran out by then is not counted. An account with a shop cannot become the new key of an older one: works, sales and packages name it by its key. While such a move waits, no shop can be opened.

### On the shelf
16. **An offer says so** with one number, `corner` (offer format 6): the most it may cost, in steps. For a work its place, for a package the sum. Hosts and phones compare it with the ledger. Of a seller without an ID they take nothing else, and 500 MB of files instead of 2 GB (`seller_file_bytes`). A list with one offer outside the corner is refused whole, and an empty list from somebody they do not hold yet as well: accounts cost nothing, and a thousand empty lists would fill a host.
17. **The search can show the corner alone** (`corner: true`). It does not mark who has shown no ID: the buyer risks nothing they would not risk with others – the file is checked, complaints work the same, and the money goes back at worst.
18. **The checking service holds back.** For a work on a place it signs no finding about a sound or a film unless a collection of others could be asked about that very sound. Not heard here (a rare format, more than two channels), silent, or too short: refused, not waved through. So a switch thrown too early on the ledger still lets no unknown song in.

## What a screen calls (2.56)
All of it hangs on `engine` of the market feature.

| call | for |
|---|---|
| `engine.corner()` | `{ selling, step, days, places, taken, free, buyers, waiting: { cents, sales, until } }`. `selling`: „freely", „corner", or what is missing first: „no-id", „no-email", „no-member-yet" (the hold), „no-longer" (verification to renew). `free`: the place the next work gets, null = none until one more person buys. `waiting.until`: when the first earnings go back; show it from the first sale on |
| `engine.upload` | as ever. Without an ID each work gets its place; `corner` says which, `lowered` what the seller had asked when the place allows less. „corner-full" waits, the next run goes on |
| `engine.collect()` | after the ID is shown: `{ cents, left }` |
| `engine.enter(works)`, `engine.outOf(works)` | for verified sellers, two confirmations each. `enter` answers place and price; `outOf` also takes packages of the corner out that hold one of them |
| `engine.pack(…)` | as ever; the package stands in the corner if all its works do and the price fits |
| `engine.find({ corner: true })` | the corner in the search |

Say before the first upload: the money waits for the ID, how long, and that it goes back to the buyers after that.

## What has to be there before the switch is turned
1. A collection of others for sound that is asked (`safety.outside_sound`, ADR 0162), with its agreement signed.
2. A service that states e-mail addresses (ADR 0120).
3. The screens, with the sentence above.
4. An answer for pictures and texts: there is no collection to ask. Our own comparison finds copies of what was offered here, not of what stands elsewhere.

## Attacks tested
- more works than places; a work above its place; a package above its sum, or with a work from outside; a thing or a parcel sold without an ID;
- the same buyer twice, a buyer without an ID, a dear sale: no place opens; a friend who buys, says yes and gets the Capita back: it closes again;
- a copy judged stolen, sold from the place it left behind; the same file handed in again to free that place;
- leaving and coming back to move works up; leaving without an ID; places kept after a violation, freed when the check never came;
- the money: never paid without an ID, not by asking early, not by asking often, not through `settle_many`; back to the buyer at the deadline; paid when the ID came in time although the hold still runs;
- a ban sat out as nobody; two records joined at a move; a shop used as the new key of an older account; a shop opened while such a move waits;
- new keys that send more than five actions a day, or anything but the four calls; „sent" for a sale that is not theirs, or twice;
- with the switch off, all of it is refused (`runtime/src/tests/corner.rs`, `pallets/works`, `pallets/market`);
- an offer that names another place than the ledger, none at all, or a price above it; a package whose number is not the sum; a shelf with too many files (`crates/capita-market/tests`);
- a thing offered by a new member in the hold; empty lists of accounts without a person;
- sound without an ID and without a collection to ask, in a format nobody here hears, or after two minutes of silence (`services/works/tests/outside.rs`);
- everything at random with everything else (`runtime/src/chaos.rs`).

## Measured
Cost claimed against measured (`runtime/src/tests.rs`; measured with real proofs on this project's laptop, times 3 as ADR 0082 asks; packages of 50 works):

| | claimed | measured |
|---|---|---|
| buying a full package from the corner | 4.3 ms | 3.9 ms |
| the buyer's yes to it, with the payment and the next place | 10.4 ms | 5.4 ms |
| 20 works into the corner | 4.2 ms | 2.9 ms |
| buying one thing | 4.3 ms | 1.0 ms |

The first claim for a package was too low (3.7 ms): each of its works is now asked for its place as well. Only calls of market and works were taken over from the new measurement; the others did not change.

## What the review found
Two fresh readers, one for ledger and money, one for shelf, app and checking service, tried to break it before the merge. On the ledger they found no way to be paid without an ID, and none to make or lose Capita. Changed because of them, each with a test:
- **A copy judged stolen could be sold.** Nobody owns an altered copy, so the registry did not know it; its place was still there, and after the ban the ledger would have sold it from there. Now a place counts only with a registered work.
- **Music the service cannot hear was signed as new.** A known song with six channels has no print here, so nobody was asked about it.
- **Eight buyers a day kept a seller from showing the ID:** answers to buyers used up the five actions of a new key.
- **Friends with their money back:** a sale given back after the buyer's yes still opened a place.
- **A ban of the market's own ladder could be sat out as nobody;** only the registry's began anew.
- **Violations that had run out counted again** when two records were joined.
- **A buyer's Capita could stay held without end** if a new member never claimed after the hold. The clock counts now, not the claim.
- **A place lost to a violation came free** by handing the same file in again and never delivering it.
- **Empty lists filled a host.** And a new member in the hold could offer at the hosts what the ledger refuses.
- **Collecting stopped at the first twenty** if none of them could be paid yet, also for ordinary sellers; and the app named a wrong day for the refund when a work was new.
- Smaller: a work that left the corner keeps the price asked for it; taken down offers leave the corner with the others; a phone that copied part of a list no longer takes it for the whole.

## What this does not do
- **Friends can open places.** Twenty verified people who each pay a cent for good open twenty places. It costs them their purchase and one of a day's free actions; what it brings is the right to sell a file for 30 cents. That is what the ladder is meant to cost.
- **One person can have several shops without an ID,** one per e-mail address. Each begins at ten places, and only one of them can ever be paid: one person, one account. The others' earnings go back.
- **A verified person who opened a shop on a second, nameless account cannot join the two.** The works stay with the nameless account.
- **A closed shop stays on the ledger:** up to 100 places and 90 buyers, about 25 KB, besides the works themselves. Nothing clears it yet.
- **Offers of format 5 are not read any more.** Fine with test data; from `market.open` on, a new format has to read the old one.
- **A song behind two minutes of noise** gets past AcoustID, which compares the beginning. That holds for verified sellers too; what is sold then is a song behind two minutes of noise, and complaints and the decider take it from there.
- **Silent films without an ID** are refused as well: the service cannot tell them from films it does not hear.
- **A wrong violation taken back** (`forgive`) does not give a seller without an ID the place back, nor can they hand the same file in again until they have shown the ID.
- **Nothing stored changed its form,** there are only new tables; so no migration is needed (ADR 0082).

## Open questions for the owner
Each has a value in `rules/alpha.toml` and can be changed there.
- How long the earnings wait (60 days). Recommendation: keep; it is the longest any purchase is held today.
- Ten places to begin with, a hundred at most. Recommendation: keep.
- E-mail address required. Recommendation: keep; without it a program opens shops without end.
- 500 MB of files per seller without an ID. Recommendation: keep until hosts say it is too much.
- Pictures and texts without an ID, while no collection can be asked for them. Recommendation: begin with sound only.

## Alternatives
- *Ladder in the app or at the hosts:* less on the ledger. But the price limit is what makes a throwaway account worthless, and a host of the seller's own would not keep it.
- *Earnings in the seller's account, locked:* Capita in an account nobody stands behind, which would have to be taken back out of it. Waiting at the buyer is what every purchase does already.
- *A pointer from the nameless account to the person instead of joining records* (two smaller models, asked for the simplest thing, proposed it): shorter to write, but every question about a ban would follow the pointer for good, and a second move would make a chain of them. Joining happens once.
- *The seller chooses the place:* then place 10 is taken first and the cheap ones never.
- *A package takes a place:* it would cost a seller a work, and packages are what makes small prices worth a payment.
