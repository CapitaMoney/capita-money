// SPDX-License-Identifier: AGPL-3.0-only
// What the statistics page reads of the chain: the public sums over all
// events (`Capita::PublicTotals`), the members by age (`Capita::AgeCounts`)
// what was sold on a day (`Capita::SalesOn`), what the market's paid sales were for (`Market::PaidBy`) and, through
// chain/calls.js, the live numbers of the last closed day. The
// ledger keeps all of them itself: no indexer, no server that counts.
// The runtime writes the same bytes into vectors.json (runtime/src/tests.rs,
// the_app_reads_the_statistics_as_the_runtime_wrote_it).
import { twox128, twox64 } from "../../chain/xxhash.js";
import { concat } from "../../chain/keys.js";

const enc = new TextEncoder();
const prefix = (item, pallet) => concat(twox128(enc.encode(pallet ?? "Capita")), twox128(enc.encode(item)));

export const at = Object.freeze({
  totals: () => prefix("PublicTotals"),
  paidBy: () => prefix("PaidBy", "Market"),
  /** What was sold between members on one day (days since 1970). */
  salesOn: (day) => {
    const key = new Uint8Array(4);
    new DataView(key.buffer).setUint32(0, day, true);
    return concat(prefix("SalesOn"), twox64(key), key);
  },
  ofAge: (age) => {
    const key = Uint8Array.of(age & 255, age >>> 8);
    return concat(prefix("AgeCounts"), twox64(key), key);
  },
  /** The sums of a month of ratings in the chat (ADR 0173); the month is the time divided by `ratings.period`. */
  ratings: (month) => {
    const key = new Uint8Array(4);
    new DataView(key.buffer).setUint32(0, month, true);
    return concat(prefix("Months", "Ratings"), twox64(key), key);
  },
});

function number(bytes, from, size) {
  let v = 0n;
  for (let k = size - 1; k >= 0; k--) v = (v << 8n) | BigInt(bytes[from + k]);
  if (v > BigInt(Number.MAX_SAFE_INTEGER)) throw new RangeError("statistics: a number beyond what the app counts");
  return Number(v);
}

const SUMS = ["issuedCents", "purchasedCents", "demurrageCents", "closedCents", "paidCents", "lentCents", "repaidCents"];

/** `capita_core::totals::Totals`: { accountsOpened, issuedCents, paidCents, … }; zeros when nothing is stored. */
export function decodeTotals(bytes) {
  if (bytes && bytes.length !== 8 + 16 * SUMS.length) throw new RangeError("totals: not the bytes this app knows");
  const out = { accountsOpened: bytes ? number(bytes, 0, 8) : 0 };
  SUMS.forEach((name, i) => { out[name] = bytes ? number(bytes, 8 + 16 * i, 16) : 0; });
  return out;
}

/** How many members have one age (`u32`); 0 when nothing is stored. */
export function decodeCount(bytes) {
  if (!bytes) return 0;
  if (bytes.length !== 4) throw new RangeError("members by age: not the bytes this app knows");
  return number(bytes, 0, 4);
}

/** `Market::PaidBy`: paid sales by the way they came, [downloads, handed over, sent]; zeros when nothing is stored. */
export function decodePaidBy(bytes) {
  if (bytes && bytes.length !== 24) throw new RangeError("paid sales: not the bytes this app knows");
  return [0, 1, 2].map((k) => (bytes ? number(bytes, 8 * k, 8) : 0));
}

/** An amount in cents (`u64`); 0 when nothing is stored. */
export function decodeAmount(bytes) {
  if (!bytes) return 0;
  if (bytes.length !== 8) throw new RangeError("amount: not the bytes this app knows");
  return number(bytes, 0, 8);
}

/** Whose messages a row of the ratings is about, in the ledger's order (`capita_ratings::Group`). */
const GROUPS = ["unverified", "verified", "before", "after"];
const MOST_KINDS = 8;

/**
 * `capita_ratings::Sums`: { unverified: { raters, read, rated: [by kind] }, verified, before, after };
 * zeros when nothing is stored. Not to be shown as it is: see `ratingRows` in logic.js.
 */
export function decodeRatings(bytes) {
  const row = 12 + 8 * MOST_KINDS;
  if (bytes && bytes.length !== row * GROUPS.length) throw new RangeError("ratings: not the bytes this app knows");
  return Object.fromEntries(GROUPS.map((group, g) => [group, {
    raters: bytes ? number(bytes, g * row, 4) : 0,
    read: bytes ? number(bytes, g * row + 4, 8) : 0,
    rated: Array.from({ length: MOST_KINDS }, (_, k) => (bytes ? number(bytes, g * row + 12 + 8 * k, 8) : 0)),
  }]));
}
