// SPDX-License-Identifier: AGPL-3.0-only
// Accounts as the ledger holds them, for the tests of the market: made of
// those the runtime wrote (state-vectors.json).
import { readFileSync } from "node:fs";
import { concat, fromHex } from "../chain/keys.js";

const { accounts } = JSON.parse(readFileSync(new URL("./state-vectors.json", import.meta.url), "utf8"));
const bytes = (name) => fromHex(accounts.find((a) => a.name === name).account.bytes.slice(2));

/** A verified person; one whose new-member hold is not over. */
export const verified = () => bytes("verified, has paid");
export const inHold = () => bytes("verified, in the new-member hold");
/** Nobody has shown an ID for it; `email`: the address is proven. */
export function withoutId(email = true) {
  const b = verified(), none = concat(b.slice(0, 32), Uint8Array.of(0), b.slice(65));
  // From the end: what waits for a document, locked cents, since, childhood's end (there), years paid, steps.
  none[none.length - 8 - 8 - 8 - 3 - 16 - 1] = email ? 1 : 0;
  return none;
}
