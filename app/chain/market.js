// SPDX-License-Identifier: AGPL-3.0-only
// What the market writes to and reads of the chain: the purchases
// (pallet-capita-market, index 30; ADR 0057) and the registry of works
// (pallet-capita-works, index 31; ADR 0058). The runtime decodes the calls
// (app/tests/call-vectors.json) and writes the values the tests read
// (app/tests/market-vectors.json, runtime/src/tests/market.rs). Shared: the
// market and the payment of a shop's order use it.
import { twox64, twox128 } from "./xxhash.js";
import { blake2b } from "./blake2b.js";
import { concat, fromHex, hex } from "./keys.js";

const enc = new TextEncoder();
export const MARKET = 30, WORKS = 31;
export const CALLS = Object.freeze({ buy: 0, sent: 1, confirm: 2, complain: 3, cancel: 4, giveBack: 5, settle: 8, settleMany: 10 });
/** In the order of `capita_core::escrow`. */
export const DELIVERY = Object.freeze(["digital", "pick-up", "shipping"]);
export const STAGES = Object.freeze(["waiting", "sent", "complained", "accepted", "paid", "refunded"]);

const bytes32 = (b, what) => {
  if (!(b instanceof Uint8Array) || b.length !== 32) throw new TypeError(`${what}: 32 bytes`);
  return b;
};
function u64le(n) {
  let v = BigInt(n);
  const out = new Uint8Array(8);
  for (let k = 0; k < 8; k++) { out[k] = Number(v & 255n); v >>= 8n; }
  return out;
}
function u64(b, i = 0) {
  let v = 0n;
  for (let k = 7; k >= 0; k--) v = (v << 8n) | BigInt(b[i + k]);
  if (v > BigInt(Number.MAX_SAFE_INTEGER)) throw new RangeError("a number this app cannot count");
  return Number(v);
}
/** SCALE's short number, below 16384. */
const compact = (n) => (n < 64 ? Uint8Array.of(n << 2) : Uint8Array.of(((n << 2) | 1) & 255, n >> 6));
const whole = (n, what) => {
  if (!Number.isSafeInteger(n) || n < 0) throw new TypeError(`${what}: a whole number`);
  return n;
};

// ---------------------------------------------------------------- calls

/** `market.buy(seller, item, order, amount, delivery)`: held in the buyer's account until delivered. */
export function buy({ seller, item, order, amount, delivery }) {
  const way = DELIVERY.indexOf(delivery);
  if (way < 0) throw new TypeError("delivery");
  if (!whole(amount, "amount")) throw new TypeError("amount: above zero");
  return concat(Uint8Array.of(MARKET, CALLS.buy), bytes32(seller, "seller"), bytes32(item, "item"), bytes32(order, "order"), u64le(amount), Uint8Array.of(way));
}
const step = (call) => (number) => concat(Uint8Array.of(MARKET, call), u64le(whole(number, "number")));
/** The seller: sent, or ready for download. */
export const sent = step(CALLS.sent);
/** The buyer: received, all fine; the seller is paid. */
export const confirm = step(CALLS.confirm);
/** The buyer: not sent in time; the Capita are free again. */
export const cancel = step(CALLS.cancel);
/** The seller gives the Capita back. */
export const giveBack = step(CALLS.giveBack);
/** Anybody: the time of this sale is over. */
export const settle = step(CALLS.settle);
/** Several sales whose time is over, or whose seller has shown the ID by now (`pallet_capita_market::MOST_AT_ONCE`: 1 to 20). */
export function settleMany(numbers) {
  if (!numbers.length || numbers.length > MOST_AT_ONCE) throw new TypeError("numbers: 1 to 20");
  return concat(Uint8Array.of(MARKET, CALLS.settleMany, numbers.length << 2), ...numbers.map((n) => u64le(whole(n, "number"))));
}
/** The buyer: something is wrong; `reason` is the hash of what. */
export const complain = (number, reason) => concat(step(CALLS.complain)(number), bytes32(reason, "reason"));
/** `works.offer(item)`: the seller's work (SHA-256 of the file) goes to the check for the registry. */
export const register = (item) => concat(Uint8Array.of(WORKS, 0), bytes32(item, "item"));

/** Works one call takes (`pallet_capita_works::MOST_AT_ONCE`). */
export const MOST_AT_ONCE = 20;
/** `works.offer_many(items)`: many works with one signature; one that is refused stops none of the others. */
export const registerMany = (items) => several(9, items);
/** `works.enter(works)`: a verified seller's works into the 1-cent corner (ADR 0153), each on the lowest free place; all or none. */
export const enter = (items) => several(11, items);
/** `works.leave(works)`: out of it again; the places are free. */
export const leave = (items) => several(12, items);
function several(call, items) {
  if (!items.length || items.length > MOST_AT_ONCE) throw new TypeError("items: 1 to 20");
  return concat(Uint8Array.of(WORKS, call, items.length << 2), ...items.map((i) => bytes32(i, "item")));
}

/** Works one package takes (`pallet_capita_works::MOST_IN_PACKAGE`). */
export const MOST_IN_PACKAGE = 50;
/** The ledger wants each work once, in ascending order. */
const inOrder = (works) => {
  const ids = [...new Set(works.map((w) => hex(bytes32(w, "work"))))].sort();
  if (ids.length !== works.length || ids.length < 2 || ids.length > MOST_IN_PACKAGE) throw new TypeError("works: 2 to 50, each once");
  return ids.map(fromHex);
};
/** `works.pack(works)`: works of the seller sold together, one item at the market. */
export const pack = (works) => { const all = inOrder(works); return concat(Uint8Array.of(WORKS, 10), compact(all.length), ...all); };
/** The name of a package, the item its purchases name; `first`: the seller's first key. */
export const packageName = (first, works) => blake2b(concat(enc.encode("capita/package/v1"), bytes32(first, "account"), ...inOrder(works)), 32);

/** `works.object(number, reason)`: the seller objects in a held case; `reason`: hash of the words. */
export const object = (number, reason) => concat(Uint8Array.of(WORKS, 2), u64le(whole(number, "number")), bytes32(reason, "reason"));

/** `works.report(item, within, reason)`: a registered work is not its seller's; `within`: the package it is sold in, or null; `reason`: hash of the words. */
export const report = (item, within, reason) => concat(Uint8Array.of(WORKS, 13), bytes32(item, "item"), within ? concat(Uint8Array.of(1), bytes32(within, "within")) : Uint8Array.of(0), bytes32(reason, "reason"));

// ---------------------------------------------------------------- storage

const prefix = (pallet, item) => concat(twox128(enc.encode(pallet)), twox128(enc.encode(item)));
const blake = (b) => concat(blake2b(b, 16), b);
const twox = (b) => concat(twox64(b), b);
export const at = Object.freeze({
  purchase: (number) => concat(prefix("Market", "Purchases"), twox(u64le(whole(number, "number")))),
  /** There while a sale could not be paid: how often the ledger tried. */
  unpaid: (number) => concat(prefix("Market", "Unpaid"), twox(u64le(whole(number, "number")))),
  /** The number of the purchase that pays an order; `first`: the seller's first key. */
  order: (first, order) => concat(prefix("Market", "Orders"), blake(bytes32(first, "account")), blake(bytes32(order, "order"))),
  /** Whether anything can be bought (`market.open`), where root changed it; else nothing is there. */
  open: () => twox128(enc.encode(":MarketOpen:")),
  /** Under it, one entry per sale and purchase of the account. */
  salesOf: (account) => concat(prefix("Market", "SalesOf"), blake(bytes32(account, "account"))),
  /** The cents an account's purchases hold back (`decodeBalance`). */
  held: (account) => concat(prefix("Market", "Held"), blake(bytes32(account, "account"))),
  /** The key an account had before it moved. */
  before: (account) => concat(prefix("Market", "Before"), blake(bytes32(account, "account"))),
  /** The first key the account ever had. */
  first: (account) => concat(prefix("Market", "First"), blake(bytes32(account, "account"))),
  /** Under it, one entry per work of a seller that waits for the check or a decision; `first`: the seller's first key. */
  casesOf: (first) => concat(prefix("Works", "CaseOf"), blake(bytes32(first, "account"))),
  /** A case by its number (`decodeCase`). */
  works: (number) => concat(prefix("Works", "Cases"), twox(u64le(whole(number, "number")))),
  /** A package by its name (`decodePackage`). */
  packed: (name) => concat(prefix("Works", "Packages"), blake(bytes32(name, "package"))),
  /** The places of a seller in the 1-cent corner (`decodeShop`), and the one of a work (`decodePlace`); `first`: the seller's first key. */
  shop: (first) => concat(prefix("Works", "Shops"), blake(bytes32(first, "account"))),
  place: (first, item) => concat(prefix("Works", "Places"), blake(bytes32(first, "account")), blake(bytes32(item, "item"))),
  work: (item) => concat(prefix("Works", "Works"), blake(bytes32(item, "item"))),
  /** The number of the open case about a reported work (`decodeNumber`). */
  reportOf: (item) => concat(prefix("Works", "ReportOf"), blake(bytes32(item, "item"))),
  /** What finders are still to get out of a seller's sales (`decodeRewards`). */
  rewards: (first) => concat(prefix("Market", "Rewards"), blake(bytes32(first, "account"))),
  /** Under it, one entry per work that was decided without a word of the seller. */
  missed: (first) => concat(prefix("Works", "MissedOf"), blake(bytes32(first, "account"))),
  missedOf: (first, item) => concat(prefix("Works", "MissedOf"), blake(bytes32(first, "account")), blake(bytes32(item, "item"))),
  caseOf: (first, item) => concat(prefix("Works", "CaseOf"), blake(bytes32(first, "account")), blake(bytes32(item, "item"))),
});
/** The number of a sale, from its address under `at.salesOf`. */
export const saleNumber = (address) => u64(address, address.length - 8);

/** The number of a purchase or of a case, from the bytes at `at.order`, `at.caseOf` or `at.missedOf`. */
export function decodeNumber(b) {
  if (b.length !== 8) throw new RangeError("order: not the bytes this app knows");
  return u64(b);
}

/** A purchase as the ledger holds it (hex, cents, seconds), or null. */
export function decodePurchase(b) {
  if (!b) return null;
  const [delivery, stage] = [DELIVERY[b[136]], STAGES[b[137]]];
  if (b.length !== 155 || !delivery || !stage || b[138] > 2) throw new RangeError("purchase: not the bytes this app knows");
  const part = (i) => hex(b.slice(i, i + 32));
  return {
    buyer: part(0), seller: part(32), item: part(64), order: part(96),
    amount: u64(b, 128), delivery, stage, blamed: b[138] !== 0, bought: u64(b, 139), due: u64(b, 147),
  };
}

/** Where an offered work stands (`capita_goods::case::Stage`). */
export const CASE_STAGES = Object.freeze(["checking", "same-file", "alike", "objected", "reported", "disputed", "missed", "late"]);
/** Where the end of a stage begins, after what the stage itself says (who reported it, for what price). */
const caseEnd = (b, stage) => 73 + ({ alike: 32, reported: 40, disputed: b[73] === 1 ? 42 : 2, missed: b[74] === 1 ? 34 : 2, late: b[74] === 1 ? 34 : 2 }[stage] ?? 0);
/** Where a stage names who reported the work: [the byte that says whether, the key]; for „reported" always. */
const FINDER = Object.freeze({ reported: [0, 73], disputed: [73, 74], missed: [74, 75], late: [74, 75] });
/** A case { seller (first key, hex), item, offered, stage, like (hash of the other work, or null), finder (who reported it, or null), due (when the stage ends by itself, or null) }, or null. */
export function decodeCase(b) {
  if (!b) return null;
  const stage = CASE_STAGES[b[72]], end = caseEnd(b, stage), timed = b[end] === 1;
  if (!stage || b[end] > 1 || b.length !== end + (timed ? 9 : 1)) throw new RangeError("case: not the bytes this app knows");
  return {
    seller: hex(b.slice(0, 32)), item: hex(b.slice(32, 64)), offered: u64(b, 64), stage,
    like: stage === "alike" ? hex(b.slice(73, 105)) : null,
    finder: FINDER[stage] && (stage === "reported" || b[FINDER[stage][0]] === 1) ? hex(b.slice(FINDER[stage][1], FINDER[stage][1] + 32)) : null, due: timed ? u64(b, end + 1) : null,
  };
}

/** What finders are still to get: [{ finder (first key, hex), left (cents), case }]. */
export function decodeRewards(b) {
  if (!b) return [];
  const n = b[0] >> 2;
  if (b[0] & 3 || b.length !== 1 + 56 * n) throw new RangeError("rewards: not the bytes this app knows");
  return Array.from({ length: n }, (_, i) => { const from = 1 + 56 * i; return { finder: hex(b.slice(from, from + 32)), left: u64(b, from + 32), case: u64(b, from + 48) }; });
}
/** So many finders can wait for one seller (`MOST_REWARDS`); then the oldest gives way. */
export const MOST_REWARDS = 20;

/** A package { seller (first key, hex), works (hex, in ascending order) }, or null. */
export function decodePackage(b) {
  if (!b) return null;
  const n = b[32] >> 2;
  if (b[32] & 3 || n < 2 || b.length !== 33 + 32 * n) throw new RangeError("package: not the bytes this app knows");
  return { seller: hex(b.slice(0, 32)), works: Array.from({ length: n }, (_, i) => hex(b.slice(33 + 32 * i, 65 + 32 * i))) };
}

/** The places of a seller { taken: how many, free: the lowest free one, buyers }. Nothing there: a shop with no work and no buyer. */
export function decodeShop(b) {
  if (!b) return { taken: 0, free: 1, buyers: 0 };
  if (b.length !== 18) throw new RangeError("shop: not the bytes this app knows");
  const places = Array.from({ length: 128 }, (_, i) => (b[i >> 3] >> (i & 7)) & 1);
  const free = places.indexOf(0);
  return { taken: places.filter(Boolean).length, free: free < 0 ? 129 : free + 1, buyers: b[16] | (b[17] << 8) };
}
/** The place of a work, or null. */
export function decodePlace(b) {
  if (!b) return null;
  if (b.length !== 2) throw new RangeError("place: not the bytes this app knows");
  return b[0] | (b[1] << 8);
}

/** A work in the registry { seller (first key, hex), registered, stolen }, or null. */
export function decodeWork(b) {
  if (!b) return null;
  if (b.length !== 73 || b[72] > 1) throw new RangeError("work: not the bytes this app knows");
  return { seller: hex(b.slice(0, 32)), registered: u64(b, 32), stolen: b[72] === 1 };
}
