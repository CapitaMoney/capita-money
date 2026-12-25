// SPDX-License-Identifier: AGPL-3.0-only
// The 1-cent corner (task 2.75, ADR 0153) from the phone: places, earnings
// that wait for the ID, works that go in and out. What the ledger and the
// hosts do themselves is tested where they are (pallets/works,
// pallets/market, runtime/src/tests/corner.rs, crates/capita-market).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { RULES } from "../features/market/rules.js";
import { market } from "../features/market/market.js";
import * as C from "../chain/calls.js";
import * as M from "../chain/market.js";
import { concat, fromHex, hex } from "../chain/keys.js";
import { inHold, verified, withoutId } from "./sellers.mjs";

const vectors = JSON.parse(readFileSync(new URL("./market-vectors.json", import.meta.url), "utf8"));
const bytes = (text) => fromHex(text.replace(/^0x/, "")), h = (b) => "0x" + hex(b);
const id = (n) => n.toString(16).padStart(2, "0").repeat(32);
const ME = "0a".repeat(32), OTHER = "0b".repeat(32);
const place2 = (n) => Uint8Array.of(n & 255, n >> 8);
const work = (n, more = {}) => ({ hash: id(200 + n), removed: null, offer: { id: id(n), kind: "work", category: 1, title: `Song ${n}`, lang: "de", price: n, age: 0, work: { id: id(100 + n), bytes: 9 }, parts: [], corner: null, ...more } });
const corner = { ...RULES.corner, withoutId: true };
/** A work of mine registered at `secs`. */
const workOf = (secs) => {
  const b = new Uint8Array(73);
  b.set(fromHex(ME), 0);
  new DataView(b.buffer).setBigUint64(32, BigInt(secs), true);
  return b;
};

/** `fn` at a moment of the device's clock (seconds). */
async function at(secs, fn) {
  const real = Date.now;
  Date.now = () => secs * 1000;
  try { return await fn(); } finally { Date.now = real; }
}
const DAY = 86400, T = 1_800_700_000;

/** A phone, and a ledger that gives places and pays. */
function phone({ account = withoutId(), own = [], buyers = 0, rules = { corner } } = {}) {
  for (const [k, v] of [["isSecureContext", true], ["indexedDB", {}], ["navigator", { locks: {} }]]) Object.defineProperty(globalThis, k, { configurable: true, value: v });
  const w = { state: new Map(), acts: [], drafts: [], own, places: new Map(), refuses: false, onAct: () => {} };
  const me = fromHex(ME);
  w.seller = (a) => w.state.set(h(C.at.capitaAccount(me)), a);
  w.write = () => {
    const shop = new Uint8Array(18);
    for (const n of w.places.values()) shop[(n - 1) >> 3] |= 1 << ((n - 1) & 7);
    shop.set(place2(buyers), 16);
    w.state.set(h(M.at.shop(me)), shop);
  };
  w.give = (item) => {
    let n = 1;
    while ([...w.places.values()].includes(n)) n++;
    w.places.set(item, n);
    w.state.set(h(M.at.place(me, fromHex(item))), place2(n));
    w.write();
  };
  w.sale = (number, amount, stage, { seller = ME, due = 5000, bought = 0, item = id(1) } = {}) => {
    const s = bytes(vectors.purchases[0]), v = new DataView(s.buffer);
    s.set(fromHex(seller === ME ? OTHER : ME), 0);
    s.set(fromHex(seller), 32);
    v.setBigUint64(128, BigInt(amount), true);
    s[137] = M.STAGES.indexOf(stage);
    v.setBigUint64(147, BigInt(due), true);
    v.setBigUint64(139, BigInt(bought), true);
    s.set(fromHex(item), 64);
    w.state.set(h(M.at.purchase(number)), s);
    w.state.set(h(M.at.salesOf(me)) + hex(new Uint8Array(8)) + hex(new Uint8Array(new BigUint64Array([BigInt(number)]).buffer)), Uint8Array.of());
  };
  w.seller(account);
  w.write();
  const D = {
    current: () => ({ account: ME, audience: "0x" + "ee".repeat(32) }), keyRaw: () => Uint8Array.of(0, 1),
    serviceInfo: async () => ({ chat: { mailbox: { key: "aa".repeat(32), relays: ["https://r"] } } }),
    read: async (at) => w.state.get(h(at)) ?? null,
    under: async (at) => [...w.state.keys()].filter((k) => k.startsWith(h(at))).map(bytes),
    prove: async () => ({ kind: "ed25519", signature: new Uint8Array(64) }),
    act: async (call) => {
      w.acts.push(call);
      if (w.refuses) return;
      const items = [];
      for (let i = 3; i < call.length; i += 32) items.push(hex(call.slice(i, i + 32)));
      if (call[0] === M.WORKS && call[1] === 11) items.forEach(w.give);
      if (call[0] === M.WORKS && call[1] === 12) { for (const i of items) { w.places.delete(i); w.state.delete(h(M.at.place(me, fromHex(i)))); } w.write(); }
      if (call[0] === M.WORKS && call[1] === 10) w.state.set(h(M.at.packed(M.packageName(me, items.map(fromHex)))), concat(me, Uint8Array.of(items.length << 2), ...items.map(fromHex)));
      await w.onAct(call);
    },
  };
  const module = {
    own: () => w.own, hasKeys: () => true, lookOver: () => undefined,
    draft: (me, key, change) => { w.drafts.push(JSON.parse(change)); return new Uint8Array(32); },
    publish: () => {
      for (const o of w.drafts.at(-1).put) {
        const at = w.own.findIndex((x) => x.offer.id === o.id), one = { hash: id(9), removed: null, offer: o };
        if (at < 0) w.own.push(one); else w.own[at] = one;
      }
      return [{ host: "a", changed: null }];
    },
  };
  const MarketPhone = { open: async () => new Proxy({}, { get: (_, name) => (name === "then" ? undefined : async (...a) => {
    const v = await module[name](...a);
    return typeof v === "boolean" || v === undefined || v instanceof Uint8Array ? v : JSON.stringify(v);
  }) }) };
  const box = new Map();
  w.engine = market({
    D, store: { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) }, rules: { ...RULES, open: true, ...rules },
    module: async () => ({ MarketPhone, marketCategories: () => "[]", marketLabels: () => "[]" }),
    db: async () => ({ close() {}, entries: async () => [], step: async () => {}, file: async () => null, files: async () => [], keepFiles: async () => {} }),
    lock: async () => () => {},
    wait: async (check) => { for (let i = 0; i < 3; i++) { const v = await check().catch(() => null); if (v) return v; } return null; },
  });
  return w;
}

test("shop and place are read as the runtime writes them", () => {
  const c = vectors.corner, first = bytes(vectors.first), item = bytes(vectors.item);
  assert.deepEqual([h(M.at.shop(first)), h(M.at.place(first, item))], [c.shopAt, c.placeAt]);
  assert.deepEqual(M.decodeShop(bytes(c.shop)), { taken: 4, free: 4, buyers: 300 });
  assert.equal(M.decodePlace(bytes(c.place)), 300);
  assert.deepEqual(M.decodeShop(null), { taken: 0, free: 1, buyers: 0 });
  assert.equal(M.decodeShop(new Uint8Array(18).fill(255)).free, 129);
  assert.equal(M.decodePlace(null), null);
  assert.throws(() => M.decodeShop(bytes(c.shop + "00")), /not the bytes/);
  assert.throws(() => M.decodePlace(bytes(c.place + "00")), /not the bytes/);
  for (const make of [M.enter, M.leave]) for (const bad of [[], Array(21).fill(fromHex(id(1)))]) assert.throws(() => make(bad), TypeError);
  for (const bad of [[], Array(21).fill(1), [-1]]) assert.throws(() => M.settleMany(bad), TypeError);
});

test("how somebody may sell: as the runtime decides it", async () => {
  const how = async (account, rules) => (await phone({ account, rules }).engine.corner()).selling;
  assert.equal(await how(verified()), "freely");
  assert.equal(await how(withoutId()), "corner");
  assert.equal(await how(withoutId(false)), "no-email");
  assert.equal(await how(withoutId(false), { corner: { ...corner, needsEmail: false } }), "corner");
  // In the new-member hold: known, so no address is asked for.
  const during = 1_800_000_100, after = 1_800_604_800, lapsed = 1_825_920_000;
  assert.equal(await at(during, () => how(inHold())), "corner");
  assert.equal(await at(after, () => how(inHold())), "corner", "over, but not claimed since");
  // The ledger would let them, the hosts show nothing of theirs.
  assert.equal(await at(lapsed, () => how(verified())), "no-longer");
  // The switch is off, as in the rules of today.
  assert.equal(await how(withoutId(), {}), "no-id");
  assert.equal(await at(during, () => how(inHold(), {})), "no-member-yet");
  assert.equal(await how(verified(), {}), "freely");
});

test("a screen sees the places, and the earnings that wait", async () => {
  const w = phone({ buyers: 3 });
  const empty = await w.engine.corner();
  assert.deepEqual(empty, { selling: "corner", step: 1, days: 60, places: 13, taken: 0, free: 1, buyers: 3, waiting: { cents: 0, sales: [], until: null } });
  [1, 2, 3].forEach((n) => w.give(id(n)));
  // The one is held for its new work until 900, and waits for the ID longer.
  w.sale(1, 3, "accepted", { due: 900, bought: 800 });
  w.sale(2, 4, "accepted", { due: 700 + 60 * DAY, bought: 700 });
  w.sale(3, 50, "paid");
  w.sale(4, 60, "accepted", { seller: OTHER });
  const now = await w.engine.corner();
  assert.deepEqual([now.taken, now.free, now.waiting], [3, 4, { cents: 7, sales: [1, 2], until: 700 + 60 * DAY }]);
  // Known by now: nothing goes back to the buyers any more.
  w.seller(inHold());
  assert.equal((await w.engine.corner()).waiting.until, null);
  // Shown, and one of them of a work too new to be paid to anybody.
  w.state.set(h(M.at.work(fromHex(id(7)))), workOf(T - 3 * DAY));
  w.sale(1, 3, "accepted", { item: id(7) });
  assert.deepEqual((await at(T, () => w.engine.corner())).waiting, { cents: 4, sales: [2], until: null });
  assert.equal((await at(T + 11 * DAY, () => w.engine.corner())).waiting.cents, 7);
  // Never more places than the rules allow, and a full shop has none free.
  const full = phone({ buyers: 500 });
  assert.equal((await full.engine.corner()).places, RULES.corner.most);
  const small = phone({ rules: { corner: { ...corner, places: 2 } } });
  [1, 2].forEach((n) => small.give(id(n)));
  assert.equal((await small.engine.corner()).free, null);
});

test("collecting: once the ID is shown, 20 at a time, and what is not paid is named", async () => {
  const w = phone();
  for (let n = 1; n <= 25; n++) w.sale(n, 2, "accepted");
  await assert.rejects(w.engine.collect(), { code: "no-id" });
  assert.equal(w.acts.length, 0);
  w.seller(verified());
  w.onAct = (call) => {
    for (let i = 3; i < call.length; i += 8) { const n = call[i]; w.sale(n, 2, n === 7 ? "accepted" : n === 8 ? "refunded" : "paid"); }
  };
  assert.deepEqual(await w.engine.collect(), { cents: 46, left: [7] });
  assert.deepEqual(w.acts.map((c) => [c[0], c[1], c[2] >> 2]), [[30, 10, 20], [30, 10, 5]]);
  // The first twenty cannot be paid (a locked buyer each): the others are.
  const jam = phone({ account: verified() });
  for (let n = 1; n <= 22; n++) jam.sale(n, 2, "accepted");
  jam.onAct = (call) => { if (call[2] >> 2 === 2) [21, 22].forEach((n) => jam.sale(n, 2, "paid")); };
  const got = await jam.engine.collect();
  assert.deepEqual([got.cents, got.left.length], [4, 20]);
  // A work too new: not even asked for.
  const fresh = phone({ account: verified() });
  fresh.state.set(h(M.at.work(fromHex(id(1)))), workOf(T - DAY));
  fresh.sale(1, 2, "accepted");
  assert.deepEqual([await at(T, () => fresh.engine.collect()), fresh.acts.length], [{ cents: 0, left: [1] }, 0]);
  // Nothing waits: nothing is asked for.
  const none = phone({ account: verified() });
  assert.deepEqual([await none.engine.collect(), none.acts.length], [{ cents: 0, left: [] }, 0]);
});

test("into the corner and out again, with the offers", async () => {
  const pack = work(50, { work: null, parts: [id(5), id(2)], price: 3, corner: 3 });
  const w = phone({ account: verified(), own: [work(5), work(2), work(3, { work: null, kind: "thing" }), work(4)] });
  for (const bad of [[], [id(9)], [id(3)], [id(5), id(5)]]) await assert.rejects(w.engine.enter(bad), { code: "field" });
  // The second asks more than place 1 allows: it comes down.
  assert.deepEqual(await w.engine.enter([id(5), id(2)]), [{ id: id(5), place: 1, price: 1 }, { id: id(2), place: 2, price: 2 }]);
  assert.deepEqual(w.drafts.at(-1).put.map((o) => [o.price, o.corner]), [[1, 1], [2, 2]]);
  // Once more, as after a break: the ledger is not asked again.
  await w.engine.enter([id(5), id(4)]);
  assert.deepEqual(w.acts.map((c) => c.slice(0, 3).join()), ["31,11,8", "31,11,4"]);
  assert.deepEqual(w.places, new Map([[id(5), 1], [id(2), 2], [id(4), 3]]));
  w.own.push(pack);
  let drafted = 0;
  w.onAct = () => { drafted = w.drafts.length; };
  await w.engine.outOf([id(5)]);
  // The offers go first, with the package that held it.
  assert.deepEqual([drafted, w.drafts.at(-1).put.map((o) => [o.id, o.corner])], [3, [[id(5), null], [id(50), null]]]);
  assert.ok(!w.places.has(id(5)));
  // Nothing left to do: nothing is asked for.
  const before = [w.acts.length, w.drafts.length];
  await w.engine.outOf([id(5)]);
  assert.deepEqual([w.acts.length, w.drafts.length], before);
  // More than there are places.
  const small = phone({ account: verified(), own: [work(1), work(2)], rules: { corner: { ...corner, places: 1 } } });
  await assert.rejects(small.engine.enter([id(1), id(2)]), { code: "corner-full", about: 1 });
  assert.equal(small.acts.length, 0);
  // Without an ID nothing goes out: the place is what limits the shop.
  const other = phone({ own: [work(1, { corner: 1 })] });
  other.give(id(1));
  await assert.rejects(other.engine.outOf([id(1)]), { code: "in-corner" });
  assert.equal(other.drafts.length, 0);
});

test("a package of the corner costs what its works may, and takes no place", async () => {
  const own = () => [work(1, { corner: 1 }), work(2, { corner: 2 }), work(3)];
  const given = { works: [id(1), id(2)], title: "Both", declared: true };
  const w = phone({ own: own() });
  await w.engine.pack({ ...given, price: 3 });
  assert.equal(w.drafts.at(-1).put[0].corner, 3);
  assert.equal(w.places.size, 0);
  // With a work from outside, somebody without an ID sells none.
  const acts = w.acts.length;
  await assert.rejects(w.engine.pack({ ...given, works: [id(1), id(3)], price: 1 }), { code: "no-id" });
  await assert.rejects(w.engine.pack({ ...given, price: 4 }), { code: "field", about: "price" });
  assert.equal(w.acts.length, acts, "nothing is registered that could not be sold");
  // Whoever has shown one asks what they like; then it is no corner package.
  const free = phone({ account: verified(), own: own() });
  await free.engine.pack({ ...given, price: 4 });
  assert.equal(free.drafts.at(-1).put[0].corner, null);
  await free.engine.pack({ ...given, price: 2 });
  assert.equal(free.drafts.at(-1).put[0].corner, 3);
});
