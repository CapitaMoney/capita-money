// SPDX-License-Identifier: AGPL-3.0-only
// What the statistics page reads of the chain: the public sums over all
// events (`Capita::PublicTotals`), the members by age (`Capita::AgeCounts`)
// and, through chain/calls.js, the live numbers of the last closed day. The
// ledger keeps all of them itself: no indexer, no server that counts.
// The runtime writes the same bytes into vectors.json (runtime/src/tests.rs,
// the_app_reads_the_statistics_as_the_runtime_wrote_it).
import { twox128, twox64 } from "../../chain/xxhash.js";
import { concat } from "../../chain/keys.js";

const enc = new TextEncoder();
const prefix = (item) => concat(twox128(enc.encode("Capita")), twox128(enc.encode(item)));

export const at = Object.freeze({
  totals: () => prefix("PublicTotals"),
  ofAge: (age) => {
    const key = Uint8Array.of(age & 255, age >>> 8);
    return concat(prefix("AgeCounts"), twox64(key), key);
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
