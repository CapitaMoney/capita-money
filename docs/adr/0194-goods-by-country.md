# ADR 0194: Goods by country

Status: accepted, table empty (2026-12-28). Task 5.14, rule 13. Belongs to ADR 0090 (offers) and 0151 (large works).

## Question

What is banned almost everywhere is refused by its words (`market.offers.banned_words`). But the law differs: something may be fine in one country and banned in the next, for the seller, for the buyer, or for both. What stands in such a table a lawyer says (P04.3). The app needs the place for it.

## Decision

**One table in the rules file**, `market.offers.countries`, empty. A line is `country/what`, with `/sell` or `/buy` behind it if it holds for one side only. What: a category, a kind (`works`, `things`, `services`) or `*`. `DE/media/sell`: nobody in Germany sells used books, records and films.

**Whoever knows the country checks.**

| | country | who checks |
|---|---|---|
| a thing, sold | in the offer | the seller's phone, every host, every buyer's phone |
| a thing, sent | where the parcel goes | the buyer's phone |
| a thing, picked up | where it is | the buyer's phone |
| work done online, sold | where the seller lives | the seller's phone |
| work done online, bought | where the buyer lives | the buyer's phone |

Where somebody lives is what the settings show („Where you live"): what they said, and until then what the language of the phone suggests, which they can change there. It is never sent: no offer, no order and no question to a host has it. Somebody who has not said it is asked only if a line speaks of what they want.

What cannot be bought in any way does not show in the search: work where the buyer lives, a thing neither picked up where it is nor sent where they look for it. Songs that a listening ticket opens follow the same rule. Whoever still comes to it (a link, a package) reads why it cannot be bought.

## Not chosen

- **The country in every offer and every order.** Then all could check everything, but everybody could read where each musician lives.
- **The country proven by a document.** Not every document says where somebody lives, and nobody should have to show one to buy a song.
- **The table on the ledger.** The ledger knows no categories, and must not learn who lives where.
- **A purchase undone.** What was bought before a line came stays bought, also on a new phone.
- **Words per country.** Can be added as a new form of line when a law needs it.

## Limits

- For work done online the app takes people at their word. A changed app gets around it, as with every check on one's own phone.
- A new line reaches phones and hosts with the next version of the app.
- Work that is on sale already stays there when a line is added; its seller's phone refuses it only when it is changed. For things all phones hide it at once.
- A package is refused to the buyer if one of its works is.
- The seller of a parcel is not warned: the order has an address, not a country.

## Before the first line goes in

- A lawyer says what stands in it (P04.3).
- The app tells sellers whose work is on sale already.
