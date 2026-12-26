# ADR 0090 – The market: signed offers on any host, searched on the phone

Status: built 2026-12-22 (task 2.56, the engine without a screen), closed (`market.open = false`). Rules 7, 13, 27, 28, 36, 42; the rule set's flea market items. The ledger side is [ADR 0057](0057-escrow.md) and [ADR 0058](0058-registry-of-works.md). Offers can name files (a work, a free sample) since [ADR 0130](0130-large-files.md): version 2 of the offer, and a seller's answer that brings the work's key. Screens since 2026-12-26: [ADR 0182](0182-market-screens.md). Version 8 of the offer has `gift` (rule 45): shown and fetched, never sold.

## Decision
1. **No market server.** An offer is a signed text, like a letter with a seal: who keeps or hands it on cannot change it. Any host may keep offers (`services/chat-mailbox`, section `[market]`); hosts copy from each other; a phone asks all hosts it knows. A host that leaves something out is found out by the next one. Hosts and phones apply the same checks (`crates/capita-market`), so a careless host changes nothing for a buyer.
2. **One list per seller** (the *shelf*): the hashes of all offers, a version, the day it ends, signed once with the money key. Creating, changing and ending an offer is a new list; ending needs no message that could be held back, because lists run out (60 days). The list names the one it replaces: a phone that has not seen the newest cannot wipe it out by mistake (`outdated`). Two phones of one person: each keeps the last list a host is known to have had; if both changed something meanwhile, the next change brings the two together, offer by offer (what was changed here counts here, all else as the other phone left it).
3. **The phone searches.** It takes the lists of all sellers and looks through them itself: no host learns what somebody looks for. Equal results are shuffled, so that nobody is first for good.
4. **What an offer must say**: kind (digital work, thing, online service), category, title, text, language, price above zero, photos, country and place, ways of delivery with the cash for the postage per country, and that the seller has the right to sell it and describes it truly.
5. **What is refused**, by hosts and phones alike:

| check | rule | how |
|---|---|---|
| the seller is a verified person in their one account, not locked, not banned by either ladder | 21, 27, 36 | read from the ledger; asked again before a purchase, and by the ledger at the purchase |
| the list is the seller's | – | the money key's signature, key still on the account |
| money-likes and banned goods | 13 | words in the title refuse; in the text, or for works about it (a book on weapons), the seller is asked to look again |
| a digital work is registered as the seller's | 27, 28 | registry of works; the offer's id is the hash of the file |
| camera notes in photos (place, time, device) | privacy | the app draws photos anew; hosts refuse the rest |
| a reported offer | 13 | a note signed by a key in `market.offers.guards` (none yet) hides it everywhere, and can bring it back; hosts delete its photos |

   A member can hide a seller on the own phone.
6. **Prices are free** (rule 2). The app offers the recommendation the wallet already has (`app/chain/price.js`): price level of the country × today's rate. Shipping adds the effort fee (rule 7); the postage is cash and only named.
7. **Buying**: the phone checks seller, offer and registry again, makes a **new order number** for this one purchase, and the ledger holds the price. Name and address travel in a **sealed letter** only the seller's devices can open, and only after the purchase is on the ledger. The order number is the hash of the letter's seal: seller and hosts see that letter and payment belong together, and nobody else can write a letter for it. The seller's phone compares buyer, item, price, delivery and time with its own offer before anything is sent (ADR 0057, point 4); without that match `sent` refuses. An answer of the ledger that got lost costs nobody a second payment: whoever taps again gets the purchase that is there. Answers (parcel number, download) go back the same way, under a key made for this purchase.
8. **The app side** is `app/features/market/`: `market.js` is what a screen calls, `index.js` the feature with its screens (ADR 0182). The Rust part lies behind the chat's module (`capita-chat-wasm`, `MarketPhone`) with a network key of its own that is made anew each time, so that a host cannot tell which member is looking.

| value | start | status |
|---|---|---|
| `market.offers.days` | 60 | default |
| `market.offers.most` | 500 per seller | default |
| `market.offers.title_chars` / `text_chars` | 80 / 4,000 | default |
| `market.offers.photos` / `photo_bytes` / `seller_bytes` | 8 / 200 kB / 40 MB | default |
| `market.offers.changes_per_day` | 50 | default |
| `market.offers.guards` | none | default |
| `market.offers.banned_words` | list in `rules/alpha.toml` | default |
| `market.postage.effort_fee` | 3.00 | default (rule 7, to be voted) |

## What this does not do
- A word list finds words, not lies. What slips through is reported and taken down.
- Every phone takes every list: right for thousands of sellers, not for a million. A list names the category of each offer, so a later version can take only some without a new format. Asking a light client about a new seller costs about four readings.
- A host sees the internet address of who asks and which photos are looked at. It does not see who that is, what is searched, or any letter.
- Whoever sees a purchase on its way can take its order number with a cent (ADR 0057). The phone notices (`other-purchase`), sends no letter, and nothing was paid; buying again makes a new number.
- A lost phone loses the letters of open purchases, not the purchases: they stand on the ledger, and time ends them.
- Two phones of one person that publish at two different hosts within the minutes before these copy from each other: the greater number wins at the hosts, and the other phone puts its own changes back with its next change.
- An offer that a second host left out because a guard had taken it down appears there again with the seller's next list, not at once when the note is taken back.
- The list of sales on the seller's phone reads at most 1,000 entries of the ledger per key (`core/device.js` `under`).
- **For the screens:** the text of a `download` answer is written by the seller. Only an `https:` address may become a link, shown in full before it opens.
- Whether paid sales count as market revenue is not decided (`market.count_sales`, ADR 0057).

## Open questions (owner)
Offene Frage: a seller's name in the market (names are on no public server, ADR 0070; built: none). · How the cash for the postage reaches the seller. · Who holds the takedown keys, how a report reaches them. · How the buyer gets the personal copy of a registered work (rule 28). · Work in person, food. · Who reads the words of a complaint, how they get there.
