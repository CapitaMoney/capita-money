# ADR 0154 – Listening tickets: an hour of one seller's songs, paid before

Status: built 2026-12-25 (task 2.76), engines only, test data only; nothing is deployed, the market stays closed (`market.open = false`), screens come with task 2.56. Builds on [ADR 0090](0090-market-offers.md) (offers and orders), [ADR 0130](0130-large-files.md) (locked files in pieces), [ADR 0151](0151-upload-tool.md) (uploads) and [ADR 0160](0160-file-formats.md) (making files). Source: rule 37 and the owner's decision of 2026-12-24 (ticket per seller and time, paid before, one payment, no running meter; a short free taste; „Keep this song" takes the ticket price off the first purchase; pieces fetched as needed; songs passed on from device to device). Copies, ring, clock and the way the price comes off are Claude's design. Screens since 2026-12-26: [ADR 0182](0182-market-screens.md), for listening [ADR 0183](0183-library-and-player.md).

## Context
A listener pays, say, 10 cents and hears an hour of everything one musician has on sale. Three things make this harder than selling a file:
- Hosts give every locked file to everybody and ask nobody who paid (ADR 0130). Whoever has a key has the file for good. If a ticket opened the works on sale, one ticket of 10 cents would buy the whole catalog.
- Nobody but the listener's own app sees how long somebody listens. A meter would need somebody who watches, or a payment for each song.
- A price that comes off once must come off once also when the buyer changes their app, or when two phones of the seller answer.

## Decision
1. **What is heard is another file than what is sold.** A song can have a *copy for listening* beside it: the same sound at no more than half the bit rate, at most `formats.sound.listen_kbps` (96 kbit/s; half of that for one channel). It is locked with a key of its own and named in the song's offer (`listen`, offer format 7). A ticket opens these copies and never a work on sale; so there is a reason left to keep a song. The seller's app makes the copy from the MP3 on sale: it loads the seller's own locked work from a host, opens it, makes it smaller in the worker of ADR 0151 and locks it. The original file is not needed.
2. **A ticket is an offer** like any other digital one, with a random id and a length in minutes (`ticket`). Price, title and length are the seller's; the rules only propose (60 minutes for 10 cents) and set the longest (24 hours). The ledger is not changed: it does not know what an item is, and holds the money of a ticket as that of any purchase.
3. **What a ticket sells is the key of a ring.** The ring is a small locked file: for every song with a copy, the copy's name and key, and which ticket it belongs to. Each ticket has a ring of its own, so that one taken down takes nothing from another. It is the `work` of the ticket's offer, so hosts keep it, the seller's phone sends its key in the sealed answer, and a second phone of the buyer can fetch it again, all with what ADR 0090 and 0130 have. The app makes the ring by itself with each new list of offers. Other songs mean a new ring with a new key: **an old ticket does not open songs that came later**, and a ticket ends on the shelf when the last song with a copy does. The seller's phone keeps each ring whole, so it can be brought to a host at any time, whatever became of its songs. The app also marks the ticket for the age its oldest-marked song is for; a list with a ticket for younger people is not taken.
4. **The time** begins with the first song that plays, not with the purchase, and then runs by the clock, whether something plays or not. No meter runs and nothing is reported to anybody. The phone writes down how much is left and when it looked last; a clock that is put back gives nothing back, and while the app runs it also counts by a clock nobody can set: the longer of the two is taken off. A song that plays when the time is over may be played to its end (at most 15 minutes).
5. **What may be heard** is asked before the first piece of each song, and again after ten minutes. The song has to be on the seller's shelf today with this very copy; not taken down by the team; in the registry as this seller's, with no dispute; and registered for at least `goods.earnings_hold` (14 days). The last one closes a way around: the earnings of a new work wait 14 days, so that somebody whose song it really is can object. Those of a ticket do not wait, so new songs are not part of it yet. A ticket without a single song to hear, or whose ring no host has, is refused before it is paid.
6. **Pieces are fetched as the player needs them** (256 KiB, about 20 seconds). They stay in memory, locked, up to the size of the largest work, and the songs heard longest ago go first. An app that can open direct ways (never a browser) may ask other devices for them and pass them on (`ask_devices`, `heard` with `share::pass_on` of ADR 0130, still off): what it passes on is locked, and the ring's key is not.
7. **„Keep this song"** takes what the ticket cost off one purchase from the same seller – a work or a package, not another ticket –, within `market.tickets.off_within` (14 days) after the ticket was bought. At least one cent is left to pay.
   - **The ledger refuses the second one.** The number of an order is the hash of a key, and the ledger takes each number of a seller once. The order letter of a ticket names, sealed, the key of the one purchase that may take it off; that purchase's number is made of this key and nothing else. So a second one, from whichever phone or changed app, has the same number and is not taken. Two small models asked without context („the simplest thing that could work?") proposed the same idea.
   - **The seller's phone checks** before it sends anything: the ticket is on the ledger, paid as its offer asked, by the same person, no longer than 14 days before; its letter names this very key; what is paid is the price less the ticket's. All of that is on the ledger and in the letters at the hosts, so each phone of the seller finds the same.
   - **The ticket has to be settled**: its money is the seller's for good. Else somebody could take the price off and then have the ticket refunded. If it is not settled yet, the app first confirms „received" for the ticket. A screen has to say so, because after that the ticket cannot be complained about. Before it is confirmed the phone tries the whole purchase without paying (`try_order`): what could be in the way is said while the buyer can still complain.
   - **Given back, it counts again**: the ledger frees the number of an order that was refunded, so the next purchase has the same one. Its letter says, signed, when the ledger took the purchase: hosts and the seller's phone take no other, whatever a phone's clock says, and the answers to the earlier purchase do not open for the later one.
   - Works and packages alone, sent as files: a thing sent by post needs an address, and the number of a kept purchase does not say which address was paid for.
   - `off_within` has to be shorter than the time the ledger remembers an ended sale (`market.escrow.keep_ended`, 30 days). The rules file refuses anything else.
8. **Only who has shown an ID sells tickets.** The 1-cent corner (ADR 0153) lets others sell works that have a place on the ledger; a ticket has none, so the ledger's own rule leaves it out. A ticket cannot carry the name of a registered work or package either.
9. **Refund and complaint** are those of any purchase (ADR 0090): not answered in 7 days, the Capita are free again; a complaint stops the payment; a ticket given back plays nothing more, ten minutes later at the latest. The ledger forgets a sale 30 days after its end; time that was paid for stays: key and ring are fetched as soon as they are there, and a ticket the ledger no longer knows is refused only while it cannot have forgotten it yet (`off_within`). The buyer's reason is what they heard or did not hear; the ledger cannot know how long somebody listened.

| value | start | status |
|---|---|---|
| `market.tickets.length` (proposed) | 60 minutes | default |
| `market.tickets.price` (proposed) | 0.10 | default |
| `market.tickets.longest` | 24 hours | default |
| `market.tickets.off_within` | 14 days | default |
| `formats.sound.listen_kbps` | 96 | default |

The free taste is the sample every work can have (ADR 0130, 30 seconds by the upload tool).

## What a screen calls
`app/features/market/market.js`, all without a screen of their own:

| who | call | does |
|---|---|---|
| seller | `listenable()` | own works a ticket could be for, and which have their copy |
| | `prepareListening(ids?)` | makes the copies, puts them on the shelf (one confirmation for 20) and brings them to the hosts; answers `done` and `left` with the reason |
| | `endListening(ids)` | takes copies off again |
| | `ticketProposal()`, `offerTicket({ title, minutes, price, declared … })` | puts a ticket on sale, or changes one (`id`) |
| | `sent(order)` | as for any locked work: marks as sent and sends the key |
| buyer | `find({ tickets: true })`, `buy` | as any offer |
| | `listening(order)` | time left, whether it runs, the songs with their offers (title, picture, age mark) |
| | `hear(order, item, from, count)` | the next pieces of a song, MP3 |
| | `keepCost(found, order)`, `keep(order, found, { cost })` | „keep this song": says what is left to pay, confirms the ticket if need be, buys |

A screen has to say: the time runs from the first song on, also in a pause; „keep this song" settles the ticket; which songs are for adults (each keeps its own age mark, `listening` hands it over); that the key comes when the seller's phone is on; and, to a seller, that only the phone that made the copies can put up a new ticket (`ticket`/`no-key`).

## Attack tests
`crates/capita-market/tests/tickets.rs`, `tests/door.rs`, `app/tests/tickets.test.mjs`, `crates/capita-formats/tests/goods.rs`, `crates/capita-goods-wasm/tests/module.rs`: listening before paying, before the seller answered, after a refund; the keys of a ticket tried on the works on sale; the clock put back, a phone started again, the end in the middle of a song, and trying to go on after it; songs that came later, were ended, taken down, disputed or registered yesterday; a ticket without songs, too long, under the name of a registered work or package, from somebody without an ID; a phone of the seller that lacks the keys; a false key beside the true one; the price taken off twice, off another seller's work, off another ticket, with somebody else's ticket, with one given back, not settled, paid with less, too old, bought later than the song, or that the ledger forgot; a cent too little; a stranger who takes the number first; a purchase that was given back, and its old letter brought again; a ticket taken down beside another one; a ticket whose ring no host has; a clock put back each time; a sale the ledger forgot; a purchase whose answer got lost; bytes from `tools/hostile` into rings, kept tickets and offers.

## What this does not do
- **The end of the time is kept by the app alone.** Who changes their app keeps the ring's key and the copies for good, and can pass both on. What they have is the lesser copy of the songs of that day, not what is sold. No lock changes that: what can be heard can be recorded.
- **A deleted store is a fresh ticket.** Whoever deletes the app's data but still has the purchase can fetch key and ring again.
- **A copy can be another sound than the song.** Nobody but the listener hears it: hosts and the copyright check see a locked file. It is as with free samples: whoever notices reports it, and the team takes the offer down, copy and work together. For the same reason a seller could hide in a copy what the check would have found. The 14 days do not stop that: they are those of the registered song, and a copy can be exchanged later. The report has to do. Holding the money of tickets for 14 days as that of new works would close it, for a change of the ledger; left as an open question to the owner.
- **The seller can end songs while a ticket runs**, or all of them. Then there is less to hear; the buyer can complain as long as the ticket is not settled.
- **The key waits for the seller's phone**, as with every locked work (ADR 0130 describes a key keeper; owner's decision).
- **Every copy costs space**: up to half of the work, at the hosts and in the seller's room (`seller_file_bytes`). The seller's phone loads each work once to make it.
- **A stranger can be in the way.** Who watches the ledger's network can see the purchase of a kept song before it is taken and buy something under its number first. They gain nothing and have their own Capita held; the buyer has paid nothing, and gets the price off once the stranger's purchase is given back – or not within the 14 days.
- **A ticket refunded late** (more than 14 days after it was bought, after a complaint) may play what time is left on a phone that had opened it. One cent-sized ticket is not worth more rules.
- **A ban on buying** is not asked before the ticket is confirmed for „keep this song"; the ledger then refuses the purchase. What else the ledger counts before a payment is asked (what purchases and kudos hold, the years that wait for the document, a verification that ran out).
- **A clock put forward** while a song plays uses up the time. The phone cannot know which of the two was wrong.
- **A slow seller**: whoever opens the app only after the ledger forgot the ticket (30 days after its end) is told that it cannot be checked any more (`ticket`/`forgotten`), not that the purchase is wrong. The buyer's money comes back by itself.
- **The age mark** of a ticket is raised to that of its songs. Songs keep their own marks; the app must look at those, too.
- **A seller who changed their money key** cannot read letters sent to the old one with the new one (as with every order), so a ticket bought before does not come off after it. The buyer's app says so before anything is paid.
- Tickets for films or books read aloud in chapters, for several sellers together, or as a gift are not built. Books read aloud (sound) work as songs do.
- LAOM sells for others: whoever gave the rights for selling files has to be asked again for tickets.

## What the review found
Two fresh reviews without the builder's context (one for money and ledger, one for the rest) read the code before the first push. What they found is built in above:
- *One ticket came off up to eight times* (high): purchases after a refund had numbers counted up, and a helper could take the lower ones first and free them one by one. Now there is one number.
- *The ledger frees the number of a refunded order*; the first version and its tests assumed it stays. An honest order could be judged „used"; an old letter could take the place of a new one.
- *„Keep" confirmed the ticket before all else was checked.* Now it tries first, also whether enough Capita are free.
- *A paid ticket died when the ledger forgot the sale*; *silence could be bought* (songs taken down, ring at no host); *one ticket taken down silenced all others*, which shared its ring; *a ring could become undeliverable* when a song went between publishing and delivery.
- *Making copies wrote back old offers* when the seller had changed them meanwhile, and could fill the phone's memory; stopping uploads stopped it, too.
- *A clock set back before every song* gave endless time in an unchanged app; opening a ticket twice at once could reset its time; the age mark was checked nowhere.

A second look at the changed price rule found no way to take a price off twice any more, and three smaller gaps, closed too: an old letter for the same song could still be taken for the new one; the check for enough Capita left out part of what the ledger counts; a stranger could end a paid ticket after the ledger forgot it.

## Alternatives
- *The ticket opens the works on sale.* Simple, no copies. One ticket would then be worth the whole catalog in full quality, for whoever knows how.
- *A key for each song, sent when it is asked for.* The seller's phone would have to be on all the time, and would know who hears what and when. The ring tells nobody anything.
- *A payment for each song, or for each minute.* The owner decided against a running meter; it would also be a confirmation or an open purse each time.
- *Time only while something plays.* Friendlier, but nothing except the app's own count would bound it: a ticket would last for months. Left as an open question to the owner.
- *The seller's phone remembers which ticket was used.* Two phones of a seller do not know from each other; the ledger does.
- *A discount as a rule of the ledger.* Then the ledger would have to know tickets, prices and what belongs to what. It knows none of that today, and the market needs it for nothing else.
