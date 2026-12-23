// SPDX-License-Identifier: AGPL-3.0-only
// The rules the payment of a shop's order follows, as in rules/alpha.toml
// (ADR 0034). tests/shop.test.mjs fails when they differ from the file.
export const RULES = Object.freeze({
  /** Whether anything can be bought, unless the ledger says otherwise (`market.open`). */
  open: false,
  /** Days a seller has to send before the buyer may take the {units} back (`market.escrow.send_within`). */
  sendWithinDays: 7,
  /** Days after "sent" until the shop is paid if nobody complains (`market.escrow.release_digital`, `release_shipping`). */
  releaseDays: Object.freeze({ digital: 7, shipping: 30 }),
});
