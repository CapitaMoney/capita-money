# ADR 0057 – Escrow: a sale is held in the buyer's account until the goods are there

Status: built 2026-12-22 (task 2.6, ledger side; with the engine half of task 2.63), closed on the ledger (`market.open = false`) until the app has a market (task 2.56). Rule 42 (owner O17 „hold the money, confirm them - and when confirmed, release“, O55 „Hold digital too“; Claude defaults C54, C135), rule 36 (owner O15, O17).

## Decision
1. **The buyer's own account holds.** A purchase locks the price in the buyer's account, like reserved kudos ([ADR 0048](0048-reserved-kudos.md)). Nobody can spend it, no third account ever has it, a refund moves nothing. Every held Capita ends in full with buyer or seller. Bought is what is there: never on credit.
2. **One flow for all goods** (`capita_core::escrow`):

| stage | who goes on | if nobody does |
|---|---|---|
| bought | seller: „sent“ / „download ready“; buyer: „received, all fine“ (pick-up: at the handover); after 7 days the buyer may cancel | refund after 60 days |
| sent | buyer: „received, all fine“ or „something is wrong“ | seller is paid after 7 days (digital) or 30 days (shipped) |
| complaint | decider: refund or pay; buyer: „all fine“ after all; seller gives back | refund after 60 days |
| accepted | – (earnings of a new work are held 14 days, rule 28, from task 2.7 on; or an account is locked) | seller is paid then; tried again after 1, 2, 4, 8 … days, at most a year |

3. **Time needs nobody.** The ledger settles what is due by itself, at the start of the next day, five sales per block. Whoever does not want to wait until midnight may ask for it (`settle`).
4. **A purchase names its order.** 32 bytes the shop makes for one order. The ledger finds the sale under seller and order, tells price and stage, and refuses to pay the same order twice. That holds across a new key of the seller; after a refund the order is free again. The buyer alone writes the purchase: **before it delivers, a shop compares item, price and way of delivery with its order** (task 2.63 builds that into the button). An ended sale stays readable for 30 days. This is the payment reference of the shop button (task 2.63): no memo in plain payments, because every sale is held anyway.
5. **The ladder of sellers** is the ladder of copyright violations with other numbers (`capita_goods::sanction`): warning, three months without selling, three months without selling and buying. Each has its own record, kept under the first key the account ever had: one person has one account for good, so neither a new key nor a new verification washes it. Giving the Capita back to whoever complains does not either: the decider can still record the violation. The decider can take the last violation back.
6. **Who decides** is an origin (`DeciderOrigin`): root on the test chain, for the board of the Verein; later a jury (rule 27, Q4). The words of a complaint are not on the ledger, only their hash.
7. **A closed account.** The owner of an account cannot close it while something bought is held in it. If the authority closes it (a double account, rule 21), the sale ends unpaid. If the seller's account is closed, the buyer has the Capita back. If buyer or seller is locked, or the buyer's verification ran out, when the seller should be paid, the seller's word stands (stage „accepted“), nobody can complain any more, and the payment is tried again after 1, 2, 4, 8 … days, at most a year. The Capita stay held, so whoever locks the own account to avoid paying wins nothing; once both accounts are in order, anybody may ask for the payment at once (`settle`; the app offers it to buyer and seller). An account closed meanwhile is found at the next try. While the ledger catches up after a halt nothing is tried and nothing counted as unpaid. Until 2026-12-24 every such sale was tried every day without end: sales of buyers who never come back would have filled the five places per block in time (red team, task 2.70). Stopping after ten tries was built and dropped in the review: a sale whose seller then closed the account would have kept the buyer's Capita held for good. The key of a locked account can neither confirm nor give back – it may be a thief's.

| value | start | status |
|---|---|---|
| `market.open` | off | default |
| `market.count_sales` | off | default |
| `market.escrow.send_within` | 7 days | default (C54) |
| `market.escrow.release_digital` | 7 days | default (C54) |
| `market.escrow.release_shipping` | 30 days | default (C54) |
| `market.escrow.max_hold` | 60 days | default (C135) |
| `market.escrow.keep_ended` | 30 days | default |
| `market.seller.ban_months` | 3 | decided (O17) |
| `market.seller.reset_after` | 2 years | default |

## What this does not do
- It cannot see whether goods arrived. Seller and buyer can both lie; then a person decides.
- Buyer, seller, price and the item's 32 bytes are public on the ledger, like every payment. The item's bytes should not be a readable name.
- The full step of rule 36 („ban from the entire app“) reaches only buying and selling here. Payments go on.

- Whoever sees a purchase on its way can take its order with a purchase of one cent; the shop gives that back and the order is free. The shop button should make a new order then.
- The hook settles 72,000 sales a day at blocks of 6 seconds. Beyond that they wait; `settle` is the way round.

## Review
One review with fresh eyes before the merge (2026-12-22): a buyer could lock the account and get goods and Capita; somebody whose verification ran out could buy and never pay; two ways to wash the record; the same order paid twice after a new key; a stolen key could give back a locked seller's sales. All closed, each with a test.

## Offene Fragen
- **Counting sales.** Rule 4 lets paid sales decide how many new Capita may come. Two members can sell each other things that do not exist, again and again. Until there is an answer, `market.count_sales` stays off.
- **Who sells when the yearly verification is missed?** Here: whoever has a verified person behind the account. 2discuss AR.
- **A complaint nobody decides** ends with the buyer (C135). If the decider is slow, a dishonest buyer keeps goods and Capita.

## Alternatives
- *A pot account of the market:* one more place that holds everybody's Capita, two payments per sale, and the funnel notice (ADR 0046) would see the pot as the receiver.
- *A list of open purchases per buyer, like kudos:* read at every payment, so it needs a limit. A sum does not.
