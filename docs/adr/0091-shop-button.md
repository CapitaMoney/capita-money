# ADR 0091 – The shop button: a payment that names its order

Status: built 2026-12-22 (task 2.63), works once the market is open (`market.open = false`). Rules 3, 16, 38, 42. The purchase itself is [ADR 0057](0057-escrow.md).

## Decision
1. **A shop's order is a purchase of the market**, not a plain transfer: held in the buyer's account until the goods are there, with the same complaint and the same time limits. A plain transfer would name no order and leave the buyer without protection (rule 42).
2. **The payment code** (QR and link):

   `capita:order?a=<shop account>&o=<order>&i=<item>&c=<cents>&d=<digital|pick-up|shipping>&s=<service>&n=<shop's name>&r=<order number of the shop>`

   `o` are 32 random bytes the shop makes per order; `i` stands for what was bought, as a hash with a secret of the shop, because the ledger is public. As a link: `https://systr.app/?order=<code>`; the QR carries the link, so any camera reads it. The app shows name, order number and amount, never the hashes (rule 16).
3. **The code is only a claim.** The app reads from the ledger whether the shop's owner is a verified member and whether the order is paid already. The shop's name is what the shop calls itself; the screen says so.
4. **The shop learns of the payment from the ledger**, never from the buyer's page or app. It asks one or more nodes, only about blocks that are final; several must agree. It compares order, item, amount and way of delivery; anything else is not a payment of this order.
5. **An order number can be taken by a stranger's small payment** (the ledger lets anybody pay any number of a seller once). Then the shop makes a new number, tells the owner, and the buyer sees a new code. Earlier numbers stay known: a payment under them still counts.
6. **The same code opens the same order again**: the buyer confirms or complains, the shop's owner says "sent" or gives the money back. No key ever lies on the shop's server.
7. **WooCommerce plugin** `integrations/wordpress/shop-button`: a price in the unit per product, typed by the shop (rule 3: no exchange rate, nothing computed from euros). Offered only if everything in the cart has such a price.

| value | start | where |
|---|---|---|
| goods that are sent | off | plugin setting; the postage is cash and cannot be paid here |
| effort fee for sent goods | 3.00 once per order | plugin setting, the start value is `market.postage.effort_fee` |
| the page asks for the payment | every 5 seconds, 1 hour | `assets/pay.js` |
| the shop asks on its own | every 5 minutes, 25 orders, 120 days back | `shop-button.php` |

## Limits
- Whoever controls all nodes a shop asks can tell it that an order is paid. A shop should name its own node or several independent ones. Checking the chain's own proofs in PHP would remove this; not built.
- The plugin is tested against a stand-in for WooCommerce, not yet in a real one, and is published nowhere.

## Open questions (owner)
- Must a digital work sold on a shop's own site be registered first (rules 27, 28)? The ledger refuses only works it knows as somebody else's; the plugin asks nothing.
- How does a buyer pay the postage in cash to a shop on the web?
- A complaint puts only the hash of its words on the ledger; the buyer's app keeps the words. How does the team get to read them?
