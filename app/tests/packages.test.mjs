// SPDX-License-Identifier: AGPL-3.0-only
// Packages (task 2.77, ADR 0152): what a seller could sell together, and the
// engine that registers a package, puts it on the shelf and sends its keys.
// What the ledger and the market's module do themselves is tested where they
// are (pallets/works, crates/capita-market, runtime/src/tests/market.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { RULES } from "../features/market/rules.js";
import { market } from "../features/market/market.js";
import { ageFor, mostly, suggest } from "../features/market/packages.js";
import * as M from "../chain/market.js";
import { verified, withoutId } from "./sellers.mjs";
import * as C from "../chain/calls.js";
import { concat, fromHex, hex } from "../chain/keys.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const vectors = JSON.parse(read("./market-vectors.json"));
const bytes = (text) => fromHex(text.replace(/^0x/, "")), h = (b) => "0x" + hex(b);
const id = (n) => n.toString(16).padStart(2, "0").repeat(32);
const ladder = (n, category = 1) => Array.from({ length: n }, (_, i) => ({ id: id(i + 1), price: i + 1, category }));

test("the proposals are the owner's table", () => {
  const got = suggest(ladder(54)).map((p) => [p.size, parseInt(p.works[0].slice(0, 2), 16), parseInt(p.works.at(-1).slice(0, 2), 16), p.price]);
  assert.deepEqual(got, [
    [100, 1, 14, 105], [100, 15, 20, 105], [100, 21, 25, 115], [100, 26, 29, 110],
    [500, 1, 31, 496], [500, 32, 44, 494], [500, 45, 54, 495],
  ]);
});

test("proposals: never too many works, one category each, none twice", () => {
  assert.deepEqual(suggest([]), []);
  assert.deepEqual(suggest(ladder(5)), [], "too little for one unit");
  // Two hundred works of one cent: fifty of them are no hundred.
  const cheap = Array.from({ length: 200 }, (_, i) => ({ id: id(i + 1), price: 2, category: 1 }));
  for (const p of suggest(cheap)) assert.ok(p.works.length <= M.MOST_IN_PACKAGE && p.price >= p.size * 0.85, JSON.stringify(p));
  assert.equal(suggest(cheap).length, 4);
  // A dear one among them breaks nothing off.
  assert.deepEqual(suggest([...ladder(14), { id: id(99), price: 9_000, category: 1 }]).map((p) => p.works.length), [14]);
  const mixed = suggest([...ladder(14, 1), ...ladder(14, 2).map((w) => ({ ...w, id: id(100 + w.price) }))]);
  assert.deepEqual(mixed.map((p) => [p.category, p.works.length]), [[1, 14], [2, 14]]);
  // Works of one price come in any order: the proposals stay the same.
  assert.deepEqual(suggest([...cheap].reverse()), suggest(cheap));
  // What is a package already, in whatever order, is not proposed.
  const first = suggest(ladder(20))[0];
  assert.equal(suggest(ladder(20), [[...first.works].reverse()]).length, suggest(ladder(20)).length - 1);
  assert.equal(mostly([3, 1, 1, 3, 3]), 3);
  assert.equal(mostly([2, 1]), 2);
});

test("name, place and bytes of a package are the runtime's", () => {
  const p = vectors.package, works = p.works.map(bytes), first = bytes(vectors.first);
  assert.equal(h(M.packageName(first, works)), p.name);
  assert.equal(h(M.packageName(first, [...works].reverse())), p.name, "the order does not count");
  assert.notEqual(h(M.packageName(bytes(vectors.account), works)), p.name, "another seller's is another one");
  assert.equal(h(M.at.packed(bytes(p.name))), p.at);
  assert.deepEqual(M.decodePackage(bytes(p.bytes)), { seller: hex(first), works: works.map(hex) });
  assert.equal(M.decodePackage(null), null);
  for (const bad of [p.bytes + "00", p.bytes.slice(0, -2)]) assert.throws(() => M.decodePackage(bytes(bad)), /not the bytes/);
  const some = (n) => Array.from({ length: n }, (_, i) => fromHex(id(i + 1)));
  assert.equal(M.pack(some(50)).length, 3 + 50 * 32);
  for (const bad of [some(1), some(51), [some(1)[0], some(1)[0]], []]) assert.throws(() => M.pack(bad), TypeError);
});

// ---------------------------------------------------------------- the engine

const ME = "0a".repeat(32), ORDER = "0c".repeat(32);
const FIELDS = read("../../crates/capita-market/src/door.rs").match(/struct OfferText \{([^}]*)\}/)[1].match(/^ {4}(\w+):/gm).map((l) => l.trim().slice(0, -1).replace(/_(\w)/g, (_, c) => c.toUpperCase()));
const work = (n, more = {}) => ({ hash: id(200 + n), removed: null, offer: { id: id(n), kind: "work", category: 1, title: `Song ${n}`, lang: "de", price: n, age: 0, work: { id: id(100 + n), bytes: 9 }, parts: [], ...more } });

function phone({ own = [], keys = [], answers = {} } = {}) {
  for (const [k, v] of [["isSecureContext", true], ["indexedDB", {}], ["navigator", { locks: {} }]]) Object.defineProperty(globalThis, k, { configurable: true, value: v });
  const w = { state: new Map([[h(C.at.capitaAccount(fromHex(ME))), verified()]]), acts: [], asked: [], own, keys: new Set(keys), onAct: () => {} }, box = new Map();
  const D = {
    current: () => ({ account: ME, audience: "0x" + "ee".repeat(32) }), keyRaw: () => Uint8Array.of(0, 1),
    serviceInfo: async () => ({ chat: { mailbox: { key: "aa".repeat(32), relays: ["https://r"] } } }),
    read: async (at) => w.state.get(h(at)) ?? null, under: async () => [],
    prove: async () => ({ kind: "ed25519", signature: new Uint8Array(64) }),
    act: async (call) => { w.acts.push(call); await w.onAct(call); },
  };
  const locked = (offer) => (offer.parts.length ? offer.parts : [offer.id]).every((i) => w.keys.has(i));
  const module = {
    own: () => w.own, hasKeys: (me, item) => locked(w.own.find((o) => o.offer.id === item).offer),
    canSend: () => locked(module.ordered.offer),
    lookOver: (text) => {
      const o = JSON.parse(text);
      // As the real one: no field it does not know.
      for (const k of Object.keys(o)) assert.ok(FIELDS.includes(k), `unknown field ${k}`);
      return /doubt/.test(o.title) ? { reason: "money", words: "doubt" } : undefined;
    },
    draft: (me, key, change) => { w.draft = JSON.parse(change); return new Uint8Array(32); }, publish: () => [{ host: "a", changed: null }],
    find: () => ({ found: w.own }), sendKey: () => [{ host: "a", changed: null }], answer: () => [{ host: "a", changed: null }], stands: { number: 7 }, ...answers,
  };
  const MarketPhone = { open: async () => new Proxy({}, { get: (_, name) => (name === "then" ? undefined : async (...a) => {
    w.asked.push([name, ...a]);
    const v = typeof module[name] === "function" ? await module[name](...a) : module[name];
    if (!(name in module)) throw Object.assign(new Error(name), { code: "app" });
    return typeof v === "string" || typeof v === "boolean" || v === undefined || v instanceof Uint8Array ? v : JSON.stringify(v);
  }) }) };
  w.engine = market({
    D, store: { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) }, rules: { ...RULES, open: true },
    module: async () => ({ MarketPhone, marketCategories: () => "[]", marketLabels: () => "[]" }),
    db: async () => ({ close() {}, entries: async () => [], step: async () => {}, file: async () => null, files: async () => [], keepFiles: async () => {} }),
    lock: async () => () => {},
    wait: async (check) => { for (let i = 0; i < 3; i++) { const v = await check().catch(() => null); if (v) return v; } return null; },
  });
  return w;
}
/** The ledger takes a package. */
const takes = (w) => () => {
  const works = [];
  for (let i = 3; i < w.acts.at(-1).length; i += 32) works.push(w.acts.at(-1).slice(i, i + 32));
  w.state.set(h(M.at.packed(M.packageName(fromHex(ME), works))), concat(fromHex(ME), Uint8Array.of(works.length << 2), ...works));
};

test("a package: registered once, then on the shelf in the seller's order", async () => {
  const w = phone({ own: [work(1), work(2, { age: 12 }), work(3, { category: 2 })], keys: [1, 2, 3].map(id) });
  const given = { works: [id(3), id(1), id(2)], title: "All three", price: 5, declared: true };
  // The ledger did not take it: nothing goes on the shelf.
  await assert.rejects(w.engine.pack(given), { code: "refused" });
  assert.equal(w.draft, undefined);
  w.onAct = takes(w);
  const { id: name } = await w.engine.pack(given);
  assert.equal(name, hex(M.packageName(fromHex(ME), given.works.map(fromHex))));
  assert.equal(hex(w.acts.at(-1)), hex(M.pack([1, 2, 3].map((n) => fromHex(id(n))))));
  assert.deepEqual(w.draft, { end: [], put: [{ kind: "work", category: 1, lang: "de", age: 12, title: "All three", price: 5, declared: true, id: name, parts: given.works, work: null, sample: null, corner: null }] });
  // Once more (after a break, or with another price): nothing to register.
  const before = w.acts.length;
  await w.engine.pack({ ...given, price: 4 });
  assert.deepEqual([w.acts.length, w.draft.put[0].price], [before, 4]);
  // One on sale already keeps what is not named: words, pictures, category.
  const old = { ...w.draft.put[0], text: "Words", category: 2, age: 16, photos: [{ sha256: id(77), bytes: 5 }], since: 9 };
  w.own.push({ hash: id(78), removed: null, offer: old });
  w.keys.clear();
  await w.engine.pack({ works: given.works, price: 3, declared: true });
  assert.deepEqual(w.draft.put[0], { ...old, price: 3 });
  await assert.rejects(w.engine.pack({ works: given.works, price: 3, age: 6 }), { code: "field", about: "age" });
});

test("the age mark of a package: for no younger people than the work for the oldest", () => {
  const { ages } = RULES;
  for (const [marks, want] of [[[0, 0], 0], [[0, 12, 6], 12], [[null, null], null], [[null, 0], null], [[null, 12], 18], [[undefined, 18], 18]]) {
    assert.equal(ageFor(marks, ages), want, String(marks));
  }
});

test("a package that cannot stand asks for no confirmation", async () => {
  const w = phone({ own: [work(1), work(2), work(3, { work: null }), { ...work(4), removed: "guard" }, work(5, { work: null, parts: [id(1), id(2)] }), work(6)], keys: [id(1), id(2)] });
  const base = { title: "x", price: 5, declared: true };
  for (const works of [[], [1], [1, 1], [1, 9], [1, 3], [1, 4], [1, 5]]) {
    await assert.rejects(w.engine.pack({ ...base, works: works.map(id) }), { code: "field", about: "parts" }, String(works));
  }
  await assert.rejects(w.engine.pack({ ...base, title: "doubt", works: [id(1), id(2)] }), { code: "doubt" });
  await assert.rejects(w.engine.pack({ ...base, age: null, works: [id(1), id(2)] }), { code: "field", about: "age" });
  // A work whose key is on another phone: this one could never deliver.
  await assert.rejects(w.engine.pack({ ...base, works: [id(1), id(6)] }), { code: "no-key", about: "Song 6" });
  const full = phone({ own: Array.from({ length: RULES.most }, () => work(1)).concat(work(2)), keys: [id(1), id(2)] });
  await assert.rejects(full.engine.pack({ ...base, works: [id(1), id(2)] }), { code: "too-many" });
  assert.equal(full.acts.length, 0);
  assert.equal(w.acts.length, 0);
  w.onAct = takes(w);
  await w.engine.pack({ ...base, title: "doubt", sure: true, works: [id(1), id(2)] });
  assert.ok(!("sure" in w.draft.put[0]));
});

test("the keys of a package go all together or not at all", async () => {
  const pack = work(9, { work: null, parts: [id(1), id(2)] });
  const w = phone({ own: [work(1), work(2), pack], keys: [id(1)], answers: { ordered: { sale: { number: 7, delivery: "digital", stage: "waiting" }, fits: true, offer: pack.offer } } });
  const sale = bytes(vectors.purchases[0]);
  sale[137] = M.STAGES.indexOf("waiting");
  w.state.set(h(M.at.purchase(7)), sale);
  assert.deepEqual((await w.engine.onSale()).map((o) => o.key), [true, false, false]);
  await assert.rejects(w.engine.sent(ORDER), { code: "no-key" });
  // Nor with words instead: the buyer paid for all of them.
  await assert.rejects(w.engine.sent(ORDER, "later"), { code: "no-key" });
  assert.equal(w.acts.length, 0);
  w.keys.add(id(2));
  w.onAct = () => { const s = sale.slice(); s[137] = M.STAGES.indexOf("sent"); w.state.set(h(M.at.purchase(7)), s); };
  assert.equal((await w.engine.sent(ORDER)).stage, "sent");
  assert.ok(w.asked.some(([n]) => n === "sendKey"));
  assert.deepEqual((await w.engine.onSale()).map((o) => o.key), [true, true, true]);
});

test("what a screen shows: proposals, the packages of a work, what is inside, which works a complaint means", async () => {
  const own = Array.from({ length: 14 }, (_, i) => work(i + 1));
  const w = phone({ own });
  const [one] = await w.engine.suggest();
  assert.deepEqual([one.works.length, one.price], [14, 105]);
  const pack = work(99, { work: null, parts: one.works });
  own.push(pack);
  assert.deepEqual(await w.engine.suggest(), []);
  assert.deepEqual((await w.engine.packagesWith(id(3))).map((o) => o.offer.id), [id(99)]);
  assert.deepEqual(await w.engine.packagesWith(id(50)), []);
  const { works, alone } = await w.engine.inside({ seller: "0b".repeat(32), offer: pack.offer });
  assert.deepEqual([works.map((f) => f.offer.id), alone], [one.works, 105]);
  const sale = bytes(vectors.purchases[0]);
  w.onAct = () => { sale[137] = M.STAGES.indexOf("complained"); w.state.set(h(M.at.purchase(7)), sale); };
  const c = await w.engine.complain(ORDER, "Song 3 is noise", [id(3)]);
  assert.deepEqual(JSON.parse(c.text), { order: ORDER, words: "Song 3 is noise", works: [id(3)] });
});
