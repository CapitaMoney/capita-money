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
| accepted, new work | – (earnings of a new work are held 14 days, rule 28) | seller is paid then |

3. **Time needs nobody.** The ledger settles what is due by itself, at the start of the next day, five sales per block. Whoever does not want to wait until midnight may ask for it (`settle`).
4. **A purchase names its order.** 32 bytes the shop makes for one order. The ledger finds the sale under seller and order, tells price and stage, and refuses to pay the same order twice. An ended sale stays readable for 30 days. This is the payment reference of the shop button (task 2.63): no memo in plain payments, because every sale is held anyway.
5. **The ladder of sellers** is the ladder of copyright violations with other numbers (`capita_goods::sanction`): warning, three months without selling, three months without selling and buying. Each has its own record, kept by person, so a new key does not wash it. The decider can take the last violation back.
6. **Who decides** is an origin (`DeciderOrigin`): root on the test chain, for the board of the Verein; later a jury (rule 27, Q4). The words of a complaint are not on the ledger, only their hash.
7. **A closed account.** The owner of an account cannot close it while something bought is held in it. If the authority closes it (a double account, rule 21), the sale ends unpaid. If the seller's account is closed, the buyer has the Capita back. A locked account is tried again every day.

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

## Offene Fragen
- **Counting sales.** Rule 4 lets paid sales decide how many new Capita may come. Two members can sell each other things that do not exist, again and again. Until there is an answer, `market.count_sales` stays off.
- **Who sells when the yearly verification is missed?** Here: whoever has a verified person behind the account. 2discuss AR.
- **A complaint nobody decides** ends with the buyer (C135). If the decider is slow, a dishonest buyer keeps goods and Capita.

## Alternatives
- *A pot account of the market:* one more place that holds everybody's Capita, two payments per sale, and the funnel notice (ADR 0046) would see the pot as the receiver.
- *A list of open purchases per buyer, like kudos:* read at every payment, so it needs a limit. A sum does not.
