# ADR 0091 – The shop button: a payment that names its order

Status: built 2026-12-22 (task 2.63), works once the market is open (`market.open = false`). Rules 3, 16, 38, 42. The purchase itself is [ADR 0057](0057-escrow.md).

## Decision
1. **A shop's order is a purchase of the market**, not a plain transfer: held in the buyer's account until the goods are there, with the same complaint and the same time limits. A plain transfer would name no order and leave the buyer without protection (rule 42).
2. **The payment code** (QR and link):

   `capita:order?a=<shop account>&o=<order>&i=<item>&c=<cents>&d=<digital|pick-up|shipping>&s=<service>&n=<shop's name>&r=<order number of the shop>`

   `o` are 32 random bytes the shop makes per order; `i` stands for what was bought, as a hash with a secret of the shop, because the ledger is public. As a link: `https://systr.app/?order=<code>`; the QR carries the link, so any camera reads it. The app shows name, order number and amount, never the hashes (rule 16).
3. **The code is only a claim.** The app reads from the ledger whether the shop's owner is a verified member and whether the order is paid already. The shop's name is what the shop calls itself; the screen says so.
4. **The shop learns of the payment from the ledger**, never from the buyer's page or app. It asks one or more nodes, only about blocks that are final; several must agree. It compares order, item, amount and way of delivery; anything else is not a payment of this order.
5. **An order number can be taken by a stranger's small payment** (the ledger lets anybody pay any number of a seller once). Then the shop makes a new number, tells the owner, and the buyer sees a new code. Earlier numbers stay known, each with what was asked for under it: a payment under them still counts.
6. **The same code opens the same order again**: the buyer confirms or complains, the shop's owner says "sent" or gives the money back. No key ever lies on the shop's server.
7. **WooCommerce plugin** `integrations/wordpress/shop-button`: a price in the unit per product, typed by the shop (rule 3: no exchange rate, nothing computed from euros). Offered only if everything in the cart has such a price.

| value | start | where |
|---|---|---|
| goods that are sent | off | plugin setting; the postage is cash and cannot be paid here |
| effort fee for sent goods | 3.00 once per order | plugin setting, the start value is `market.postage.effort_fee` |
| the page asks for the payment | every 5 seconds, 1 hour | `assets/pay.js` |
| the shop asks on its own | every 5 minutes, 25 orders in turn, 120 days back | `shop-button.php` |
| reminder to say "sent" | after 4 days | `includes/order.php` |
| a sale the ledger does not show is taken as over | after 3 days | `includes/order.php` |
| new codes per order when strangers take the number | 20 | `includes/order.php` |

8. **An order is paid once.** The ledger gives an order's number free again after a refund, and forgets a sale 30 days after its end. So the app remembers the sale of every order it paid, and the shop's page shows no code once an order is over.
9. **Nothing goes out before the owner says so:** downloads stay closed until the sale is "sent" on the ledger, since the buyer could take the money back until then. The owner is reminded after 4 days.
10. **Changed orders wait for a person:** what was paid is compared with what the order holds at that moment.
11. **One at a time:** the open page, the clock and the checkout take turns per order (a row in the options table), so none overwrites the other's numbers.
12. **The ledger showing nothing is not an end.** A node may lie behind; only after 3 days without the sale is the owner asked to look.

## Limits
- A page of a dishonest shop can show the code of another shop's order. The app then names that other shop and its order number; who pays without reading pays the wrong order. Only the other shop's owner can give it back.
- A code does not run out. A payment later than 120 days after the order is not noticed by the shop; the buyer takes it back after 7 days.
- Whoever controls all nodes a shop asks can tell it that an order is paid. A shop should name its own node or several independent ones. Checking the chain's own proofs in PHP would remove this; not built.
- The plugin is published nowhere. It is tested against a stand-in for WooCommerce (CI) and in a real one, WordPress 7.2 with WooCommerce 11.4.1 and the oldest supported, 6.4 with 8.3.1 on PHP 8.1 (2026-12-24, `integrations/wordpress/tests/woocommerce/check.mjs`, run by hand): both ways of keeping orders, block checkout and old checkout, download mail, second code, refund, variations. Nothing in the plugin had to change. The node was made up; a payment from the app on a running chain is still to be tried.

## Open questions (owner)
- Must a digital work sold on a shop's own site be registered first (rules 27, 28)? The ledger refuses only works it knows as somebody else's; the plugin asks nothing.
- How does a buyer pay the postage in cash to a shop on the web?
- A complaint puts only the hash of its words on the ledger; the buyer's app keeps the words. How does the team get to read them?
