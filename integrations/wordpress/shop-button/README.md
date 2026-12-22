# Shop button – WooCommerce plugin

Rule 38, task 2.63, [ADR 0091](../../../docs/adr/0091-shop-button.md). For a shop on its own site (not Etsy, eBay, Amazon). Not published anywhere yet; paying is off until the market of the ledger opens (`market.open`).

What happens:
1. The buyer orders and chooses "Givens with SysTr". The order page shows a code (and a link for the same device).
2. The buyer's app shows shop, order number and amount, and pays. The Givens are **held in the buyer's account** until the goods are there ([ADR 0057](../../../docs/adr/0057-escrow.md)).
3. The shop reads the ledger, sees its order paid, and WooCommerce goes on as with any payment.
4. The owner opens the code on the order's admin page with their own app and says "It is on its way" or "The download is ready". The buyer confirms, or says that something is wrong.

Set up: copy this folder to `wp-content/plugins/shop-button/`, activate it, then WooCommerce → Settings → Payments → "Givens with SysTr":
- **Your payment code**: the link from the app (Settings → "Your kudos button"). It names the account that is paid; its owner must be verified.
- **Nodes**: https addresses of nodes the shop may ask. The shop believes what they say, so take your own or several that do not belong together: all must agree.
- **Price in Givens**: on each product, under "General". The app's market has no exchange rate, so the plugin computes none. Without a price a product cannot be bought this way.
- Goods that are sent are off by default: the postage cannot be paid with Givens.

The plugin holds no key and cannot move anything. It asks only the nodes named in its settings; the code is drawn in the page. Whatever the buyer's page says, only a payment on the ledger with this very order number, amount, goods and way of delivery makes an order paid.

Needs WordPress 6.4, WooCommerce 8.3 (also the checkout made of blocks), PHP 8.1.

Tests: `php integrations/wordpress/tests/shop-button.php` – against a stand-in for WordPress and WooCommerce and a made-up node; the ledger's bytes are the runtime's own (`app/tests/market-vectors.json`). Not yet tried in a real WooCommerce.
