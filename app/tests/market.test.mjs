// SPDX-License-Identifier: AGPL-3.0-only
// The market's app side (task 2.56, ADR 0090) without its module: the rules
// are those of the rules file and off, what is read of the ledger is what
// the runtime wrote, photos lose their notes, and buying, selling and the
// letters go their way also when something breaks in between. What the
// module does is tested in crates/capita-market, both against the chain in
// runtime/src/tests/market.rs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { RULES } from "../features/market/rules.js";
import { FEATURES } from "../features/list.js";
import * as M from "../chain/market.js";
import { small, withoutNotes } from "../features/market/photo.js";
import { market } from "../features/market/market.js";
import { concat, fromHex, hex } from "../chain/keys.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const toml = read("../../rules/alpha.toml");
const vectors = JSON.parse(read("./market-vectors.json"));
const bytes = (text) => fromHex(text.replace(/^0x/, ""));
const h = (b) => "0x" + hex(b);

test("the rules are those of rules/alpha.toml; the market has its screens and is off", () => {
  const value = (name) => toml.match(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = (\\[[\\s\\S]*?\\n?\\]|[^\\n]+)\\n`))?.[1];
  assert.equal(String(RULES.open), value("market.open"));
  assert.equal(RULES.open, false);
  assert.ok(FEATURES.includes("market"), "everybody may look (ADR 0182)");
  for (const key of ["days", "most", "titleChars", "textChars", "photos", "photoBytes", "sellerBytes", "fileBytes", "sampleBytes", "sellerFileBytes", "changesPerDay"]) {
    const name = key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    assert.equal(RULES[key], Number(value(`market.offers.${name}`)), name);
  }
  assert.equal(RULES.effortFee, Math.round(Number(JSON.parse(value("market.postage.effort_fee"))) * 100));
  assert.equal(RULES.chainFreshSecs, Number(value("chat.chain_fresh_secs")));
  assert.equal(RULES.chainStaleSecs, Number(value("chat.chain_stale_secs")));
  const words = (name) => [...value(name).matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(RULES.guards, words("market.offers.guards"));
  assert.deepEqual({ ...RULES.reports }, { chars: Number(value("safety.report_chars")), perDay: Number(value("safety.reports_per_day")), waiting: Number(value("safety.reports_waiting")), days: Number(value("safety.report_days")) });
  assert.deepEqual(RULES.ages, JSON.parse(value("safety.ages")));
  assert.deepEqual(RULES.bannedWords, words("market.offers.banned_words"));
  assert.ok(RULES.bannedWords.length > 50);
  assert.deepEqual(RULES.countries, words("market.offers.countries"));
  assert.equal(`"${RULES.earningsHoldDays} days"`, value("goods.earnings_hold"));
  const c = RULES.corner, corner = (name) => value(`market.corner.${name}`);
  assert.deepEqual([c.withoutId, c.needsEmail, c.places, c.most, c.sellerFileBytes], ["without_id", "needs_email", "places", "most", "seller_file_bytes"].map((n) => JSON.parse(corner(n))));
  assert.equal(c.withoutId, false);
  assert.equal(c.step, Math.round(Number(JSON.parse(corner("step"))) * 100));
  assert.equal(`"${c.showIdWithinDays} days"`, corner("show_id_within"));
});

test("purchases, works and their places are read as the runtime wrote them", () => {
  const [account, first, item] = [bytes(vectors.account), bytes(vectors.first), bytes(vectors.item)];
  const got = vectors.purchases.map((p) => M.decodePurchase(bytes(p)));
  assert.deepEqual(got.map((p) => p.stage), M.STAGES);
  assert.deepEqual(got.slice(0, 3).map((p) => p.delivery), M.DELIVERY);
  assert.deepEqual(got.map((p) => p.blamed), [false, false, true, false, false, true]);
  assert.deepEqual({ ...got[0] }, {
    buyer: "01".repeat(32), seller: "02".repeat(32), item: "03".repeat(32), order: "04".repeat(32),
    amount: 123456, delivery: "digital", stage: "waiting", blamed: false, bought: 1800000000, due: 1800604800,
  });
  assert.equal(M.decodePurchase(null), null);
  assert.throws(() => M.decodePurchase(bytes(vectors.purchases[0] + "00")), /not the bytes/);
  assert.deepEqual(M.decodeWork(bytes(vectors.work)), { seller: "05".repeat(32), registered: 1800000000, stolen: false });
  const cases = vectors.cases.map((c) => M.decodeCase(bytes(c)));
  // "disputed" with a finder and without one
  assert.deepEqual(cases.map((c) => c.stage), M.CASE_STAGES.flatMap((s) => (s === "disputed" ? [s, s] : [s])));
  assert.deepEqual(cases.map((c) => [c.like, c.due]), [[null, 1801209600], [null, 1801209600], ["07".repeat(32), 1801209600], [null, null],
    [null, 1801209600], [null, null], [null, null], [null, 1801209600], [null, null]]);
  // Who reported it: in „reported", in the first „disputed" and in „missed".
  assert.deepEqual(cases.map((c) => c.finder), [null, null, null, null, "01".repeat(32), "01".repeat(32), null, "01".repeat(32), null]);
  const rewards = M.decodeRewards(bytes(vectors.rewards));
  assert.deepEqual(rewards, [{ finder: "01".repeat(32), left: 256, case: 300 }, { finder: "04".repeat(32), left: 1, case: 7 }]);
  assert.deepEqual(M.decodeRewards(null), []);
  assert.throws(() => M.decodeRewards(bytes(vectors.rewards + "00")), /not the bytes/);
  assert.equal(M.MOST_REWARDS, Number(/MOST_REWARDS: u32 = (\d+)/.exec(read("../../pallets/market/src/lib.rs"))[1]));
  assert.deepEqual([cases[0].seller, cases[0].item, cases[0].offered], ["05".repeat(32), "03".repeat(32), 1800000000]);
  assert.equal(M.decodeCase(null), null);
  for (const c of vectors.cases) assert.throws(() => M.decodeCase(bytes(c + "00")), /not the bytes/);
  const { at } = vectors;
  assert.equal(h(M.at.works(300)), at.case300);
  assert.equal(h(M.at.purchase(300)), at.purchase300);
  assert.equal(h(M.at.reportOf(new Uint8Array(32).fill(3))), at.reportOf);
  assert.equal(h(M.at.rewards(first)), at.rewards);
  assert.ok(at.missedOf.startsWith(h(M.at.missed(first))));
  assert.equal(h(M.at.unpaid(300)), at.unpaid300);
  assert.ok(at.salesOf300.startsWith(h(M.at.salesOf(account))));
  assert.equal(M.saleNumber(bytes(at.salesOf300)), 300);
  assert.equal(h(M.at.before(account)), at.before);
  assert.equal(h(M.at.first(account)), at.first);
  assert.equal(h(M.at.open()), at.open);
  assert.equal(h(M.at.order(first, new Uint8Array(32).fill(4))), at.order);
  assert.equal(M.decodeNumber(bytes("0x2c01000000000000")), 300);
  assert.throws(() => M.decodeNumber(bytes("0x2c01")), /not the bytes/);
  assert.equal(h(M.at.work(item)), at.work);
  assert.equal(h(M.at.caseOf(first, item)), at.caseOf);
  assert.equal(h(M.at.missedOf(first, item)), at.missedOf);
  const good = { seller: account, item, order: item, amount: 1, delivery: "digital" };
  for (const wrong of [{ amount: 0 }, { amount: 1.5 }, { delivery: "drone" }, { seller: "02" }]) {
    assert.throws(() => M.buy({ ...good, ...wrong }), TypeError);
  }
});

const segment = (marker, ...data) => [0xff, marker, 0, data.length + 2, ...data];
test("a photo loses the camera's notes and gets small enough", async () => {
  const start = [0xff, 0xd8], picture = [...segment(0xdb, 5), ...segment(0xda, 1), 1, 2, 3, 0xff, 0xd9];
  const jfif = segment(0xe0, 9), exif = segment(0xe1, 7, 7), colours = segment(0xe2, 6), iptc = segment(0xed, 1), words = segment(0xfe, 2);
  const taken = Uint8Array.from([...start, ...jfif, ...exif, ...colours, ...iptc, ...words, ...picture]);
  const clean = [...start, ...jfif, ...colours, ...picture];
  assert.deepEqual([...withoutNotes(taken)], clean);
  assert.throws(() => withoutNotes(Uint8Array.of(0x89, 0x50, 1, 2)), /not a JPEG/);
  assert.throws(() => withoutNotes(taken.slice(0, 9)), /not a JPEG/);
  const tries = [];
  const draw = async (_, side, quality) => {
    tries.push([side, quality]);
    return Uint8Array.from([...taken, ...new Array(side < 1600 ? 0 : 100).fill(0)]);
  };
  assert.equal((await small({}, clean.length, draw)).length, clean.length);
  assert.equal(tries.at(-1)[0], 1200);
  await assert.rejects(small({}, 3, draw), (e) => e.code === "too-much");
});

// ---------------------------------------------------------------- the engine

const ME = "0a".repeat(32), OTHER = "0b".repeat(32), ORDER = "0c".repeat(32), ITEM = "0d".repeat(32);

/** A phone with a ledger of a few entries and a module that answers what a test says. */
function phone({ answers = {}, open = true, rules = {}, home } = {}) {
  for (const [k, v] of [["isSecureContext", true], ["indexedDB", {}], ["navigator", { locks: {} }]]) {
    Object.defineProperty(globalThis, k, { configurable: true, value: v });
  }
  const state = new Map(), acts = [], asked = [], box = new Map(), steps = [];
  let onAct = () => {};
  const D = {
    current: () => ({ account: ME, audience: "0x" + "ee".repeat(32) }),
    keyRaw: () => Uint8Array.of(0, 1),
    serviceInfo: async () => ({ chat: { mailbox: { key: "aa".repeat(32), relays: ["https://r"] } } }),
    read: async (at) => state.get(h(at)) ?? null,
    under: async (at) => [...state.keys()].filter((k) => k.startsWith(h(at))).map(bytes),
    prove: async () => ({ kind: "ed25519", signature: new Uint8Array(64) }),
    act: async (call, title, last) => { await last?.(); acts.push([h(call), title]); await onAct(call); },
  };
  let opened = null;
  const MarketPhone = {
    open: async (...args) => {
      opened = args;
      return new Proxy({}, {
        get: (_, name) => (name === "then" ? undefined : async (...a) => {
          asked.push([name, ...a]);
          const r = answers[name];
          if (r === undefined) throw Object.assign(new Error(name), { code: "app" });
          const v = typeof r === "function" ? await r(...a) : r;
          return typeof v === "string" || v === undefined || v instanceof Uint8Array ? v : JSON.stringify(v);
        }),
      });
    },
  };
  const store = { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) };
  const engine = market({
    D, store, home, rules: { ...RULES, open, ...rules },
    module: async () => ({ MarketPhone, marketCategories: () => "[]" }),
    db: async () => ({ close() {}, entries: async () => [["s-1", Uint8Array.of(1)]], step: async (s) => { steps.push(s); } }),
    lock: async () => () => {},
    wait: async (check) => { for (let i = 0; i < 3; i++) { const v = await check().catch(() => null); if (v) return v; } return null; },
    draw: async () => Uint8Array.from([0xff, 0xd8, ...segment(0xda, 1), 0xff, 0xd9]),
  });
  return { engine, state, acts, asked, box, steps, opened: () => opened, act: (fn) => { onAct = fn; } };
}
const sale = (stage, delivery = 2) => {
  const b = bytes(vectors.purchases[0]);
  b.set(bytes(ME), 0); b.set(bytes(OTHER), 32);
  b[136] = delivery; b[137] = M.STAGES.indexOf(stage);
  return b;
};
const at7 = h(M.at.purchase(7));

test("where the person lives is told to the own phone, and only once a law is in the table", async () => {
  let asked = 0;
  const home = async () => { asked++; return "DE"; };
  const answers = { liveIn: "", cost: 1300 }, offer = { seller: OTHER, hash: "ff".repeat(32) };
  const without = phone({ answers, home });
  await without.engine.cost(offer, "shipping", "FR");
  assert.deepEqual([asked, without.asked], [0, [["cost", OTHER, offer.hash, "shipping", "FR", undefined]]]);
  const p = phone({ answers, home, rules: { countries: ["DE/music"] } });
  await p.engine.cost(offer, "digital", null);
  assert.deepEqual(p.asked, [["liveIn", "DE"], ["cost", OTHER, offer.hash, "digital", undefined, undefined]]);
});

test("it opens with the rules, the hosts and what the phone kept, once", async () => {
  const p = phone({ answers: { sync: [{ host: "aa", changed: 1 }], find: { total: 0, found: [], tiers: [] } } });
  await Promise.all([p.engine.open(), p.engine.sync()]);
  const [audience, rules, hosts, entries] = p.opened();
  assert.equal(audience, "0x" + "ee".repeat(32));
  assert.equal(JSON.parse(rules).days, 60);
  assert.deepEqual(JSON.parse(hosts), [{ key: "aa".repeat(32), relays: ["https://r"] }]);
  assert.equal(entries[0][0], "s-1");
  assert.equal(await p.opened()[5]({ put: [], drop: ["x"] }), true);
  assert.deepEqual(p.steps, [{ put: [], drop: ["x"] }]);
  // Rule 13: who was hidden here shows in no search.
  p.engine.hide(OTHER);
  p.engine.hide(OTHER);
  await p.engine.find({ words: "rad" });
  assert.deepEqual(JSON.parse(p.asked.at(-1)[1]), { words: "rad", hidden: [OTHER] });
  p.engine.hide(OTHER, false);
  assert.deepEqual(p.engine.hidden(), []);
});

test("publishing: one confirmation, and one host that took it is enough", async () => {
  let hosts = [{ host: "a", code: "net" }, { host: "b", changed: null }];
  const p = phone({ answers: { draft: () => new Uint8Array(32), publish: () => hosts } });
  const { photo, data } = await p.engine.addPhoto({});
  assert.equal(photo.bytes, data.length);
  assert.match(photo.sha256, /^[0-9a-f]{64}$/);
  await p.engine.publish({ id: ITEM }, [data]);
  const [, me, , change] = p.asked.find(([n]) => n === "draft");
  assert.deepEqual([me, JSON.parse(change)], [ME, { put: [{ id: ITEM }], end: [] }]);
  assert.equal(p.asked.find(([n]) => n === "publish")[2][0], data);
  hosts = [{ host: "a", code: "outdated", about: "" }];
  await assert.rejects(p.engine.end(ITEM), (e) => e.code === "outdated");
});

const pay = { seller: OTHER, item: ITEM, order: ORDER, amount: 1300, delivery: "shipping" };
test("buying: the shown price or nothing, held on the ledger, then the letter", async () => {
  let there = false, deliver = [{ host: "a", changed: null }], cut = false;
  const p = phone({ answers: {
    order: pay, forget: "", sync: [], bought: [{ order: ORDER, seller: OTHER, offer: { id: ITEM } }],
    stands: () => { if (cut) throw Object.assign(new Error("x"), { code: "not-now" }); if (!there) throw Object.assign(new Error("x"), { code: "not-bought" }); return { number: 7, stage: "waiting", order: ORDER }; },
    deliver: () => { if (!there) throw Object.assign(new Error("x"), { code: "not-bought" }); return deliver; },
  } });
  const offer = { seller: OTHER, hash: "ff".repeat(32) }, choice = { delivery: "shipping", country: "DE", address: "Weg 1", cost: 1300 };
  await assert.rejects(p.engine.buy(offer, { ...choice, cost: 1000 }), (e) => e.code === "price" && e.about === "1300");
  assert.deepEqual([p.acts.length, p.asked.at(-1)], [0, ["forget", ORDER]]);
  // The ledger counted it and did not do it: said so, and nothing is told to the seller.
  await assert.rejects(p.engine.buy(offer, choice), (e) => e.code === "refused");
  assert.ok(!p.asked.some(([n]) => n === "deliver"));
  assert.deepEqual(JSON.parse(p.asked.find(([n]) => n === "order")[1]).buyer, ME);
  // Tapped again while the ledger cannot be asked: nothing is paid.
  cut = true;
  const paid = p.acts.length;
  await assert.rejects(p.engine.buy(offer, choice), (e) => e.code === "not-now");
  assert.equal(p.acts.length, paid);
  cut = false;
  p.act(() => { there = true; });
  const done = await p.engine.buy(offer, choice);
  assert.equal(done.again, undefined);
  assert.deepEqual([done.number, done.told], [7, true]);
  assert.equal(p.acts.at(-1)[0], h(M.buy({ ...pay, seller: fromHex(OTHER), item: fromHex(ITEM), order: fromHex(ORDER) })));
  assert.deepEqual(await p.engine.round(), []);
  // No host now: the purchase stands, the letter goes with a later round.
  deliver = [{ host: "a", code: "net" }];
  assert.equal((await p.engine.buy(offer, choice)).told, false);
  assert.deepEqual(await p.engine.round(), [ORDER]);
  deliver = [{ host: "a", code: "net" }, { host: "b", changed: null }];
  assert.deepEqual(await p.engine.round(), []);
});

test("a purchase whose answer got lost is found, not paid again", async () => {
  const there = new Set();
  let n = 0;
  const orders = ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"].map((x) => x.repeat(32)), items = [];
  let item = ITEM;
  const p = phone({ answers: {
    order: () => { items.push(item); return { ...pay, item, order: orders[n++] }; }, forget: "",
    bought: () => orders.slice(0, n).map((order, i) => ({ order, seller: OTHER, offer: { id: items[i] } })),
    stands: (order) => { if (order === there.arrives && asks++) there.add(order); if (!there.has(order)) throw Object.assign(new Error("x"), { code: "not-bought" }); return { number: 7, stage: "waiting", order }; },
    deliver: [{ host: "a", changed: null }],
  } });
  const offer = { seller: OTHER, hash: "ff".repeat(32) }, choice = { delivery: "shipping", country: "DE", address: "Weg 1", cost: 1300 };
  // The answer is lost, the payment is not.
  p.act(() => { throw new Error("The network did not take it."); });
  await assert.rejects(p.engine.buy(offer, choice), /did not take it/);
  there.add(orders[0]);
  const got = await p.engine.buy(offer, choice);
  assert.deepEqual([got.order, got.again, got.told, p.acts.length], [orders[0], true, true, 1]);
  assert.deepEqual(p.asked.filter(([w]) => w === "forget").at(-1), ["forget", orders[1]]);
  // Arrives while the next one gets its number: found as well.
  let asks = 0;
  p.act(() => { throw new Error("The network did not take it."); });
  await assert.rejects(p.engine.buy(offer, choice), /did not take it/);
  there.arrives = orders[2];
  const between = await p.engine.buy(offer, choice);
  assert.deepEqual([between.order, between.again, p.acts.length], [orders[2], true, 2]);
  // Another thing bought in between: the lost one is still found.
  p.act(() => { throw new Error("The network did not take it."); });
  await assert.rejects(p.engine.buy(offer, choice), /did not take it/);
  p.act(() => { there.add(orders[5]); there.add(orders[4]); });
  item = "ab".repeat(32);
  assert.equal((await p.engine.buy(offer, choice)).order, orders[5]);
  item = ITEM;
  assert.equal((await p.engine.buy(offer, choice)).order, orders[4]);
  // Wanted once more, that is another purchase.
  p.act(() => { there.add(orders[7]); });
  const more = await p.engine.buy(offer, choice);
  assert.deepEqual([more.order, more.again, p.acts.length], [orders[7], undefined, 5]);
});

test("received, complained, cancelled: true only once the ledger says so", async () => {
  const p = phone({ answers: { stands: { number: 7 } } });
  p.state.set(at7, sale("sent"));
  await assert.rejects(p.engine.received(ORDER), (e) => e.code === "refused");
  p.act(() => p.state.set(at7, sale("paid")));
  assert.equal((await p.engine.received(ORDER)).stage, "paid");
  assert.equal(p.acts.at(-1)[0], h(M.confirm(7)));
  p.act(() => p.state.set(at7, sale("complained")));
  const c = await p.engine.complain(ORDER, "Es ist zerbrochen");
  assert.equal(p.acts.at(-1)[0], h(M.complain(7, fromHex(c.reason))));
  assert.deepEqual(JSON.parse(c.text), { order: ORDER, words: "Es ist zerbrochen" });
  p.act(() => p.state.set(at7, sale("refunded")));
  assert.equal((await p.engine.cancel(ORDER)).stage, "refunded");
  // The words stay in the phone's sealed store, and were there before the ledger heard of it.
  assert.ok(p.steps.some((x) => x.put[0]?.[0] === `app-words-${ORDER}` && new TextDecoder().decode(x.put[0][1]) === c.text));
});

test("a purchase of another phone is confirmed by its number, one of somebody else is not", async () => {
  const p = phone({ answers: { stands: new Error("gone") } });
  const there = (stage) => { const b = sale(stage); b.set(bytes(ORDER), 96); return b; };
  p.state.set(at7, there("sent"));
  p.act(() => p.state.set(at7, there("paid")));
  assert.equal((await p.engine.received(ORDER, 7)).stage, "paid");
  assert.equal(p.acts.at(-1)[0], h(M.confirm(7)));
  await assert.rejects(p.engine.received("ab".repeat(32), 7), { code: "not-bought" });
  await assert.rejects(p.engine.cancel(ORDER, 8), { code: "not-bought" });
  assert.equal(p.acts.length, 1);
});

test("what is paid otherwise than offered is not sent", async () => {
  const p = phone({ answers: { ordered: { sale: { number: 7, delivery: "shipping" }, fits: "price" }, answer: [{ host: "a", changed: null }] } });
  await assert.rejects(p.engine.sent(ORDER, "RR 1"), { code: "other-purchase", about: "price" });
  assert.equal(p.acts.length, 0);
  assert.ok(!p.asked.some(([what]) => what === "answer"));
  const other = phone({ answers: { ordered: { sale: { number: 7, delivery: "shipping" }, fits: "offer" } } });
  await assert.rejects(other.engine.sent(ORDER), { code: "unknown-offer" });
});

test("the seller sees the sales of all own keys, sends, or gives back", async () => {
  const p = phone({ answers: { ordered: { sale: { number: 7, delivery: "shipping" }, fits: true }, answer: [{ host: "a", changed: null }] } });
  const old = "0e".repeat(32);
  p.state.set(h(M.at.before(fromHex(ME))), bytes(old));
  const under = (account, n) => h(concat(M.at.salesOf(fromHex(account)), new Uint8Array(8), Uint8Array.of(n, 0, 0, 0, 0, 0, 0, 0)));
  p.state.set(under(ME, 7), new Uint8Array(0));
  p.state.set(under(old, 3), new Uint8Array(0));
  p.state.set(at7, sale("waiting"));
  const early = sale("paid");
  early.set(bytes(OTHER), 0); early.set(bytes(old), 32);
  p.state.set(h(M.at.purchase(3)), early);
  assert.deepEqual((await p.engine.sales()).map((s) => [s.number, s.mine, s.stage]), [[7, "bought", "waiting"], [3, "sold", "paid"]]);
  p.act(() => p.state.set(at7, sale("sent")));
  assert.equal((await p.engine.sent(ORDER, "RR 1")).stage, "sent");
  assert.deepEqual(p.asked.at(-1), ["answer", ME, ORDER, "sent", "RR 1"]);
  p.act(() => p.state.set(at7, sale("refunded")));
  assert.equal((await p.engine.giveBack(7)).stage, "refunded");
});

test("a digital work goes into the registry before it can be sold", async () => {
  const p = phone();
  const id = await p.engine.newId(new Blob(["song"]));
  assert.equal(id.length, 64);
  assert.notEqual(await p.engine.newId(), await p.engine.newId());
  const caseOf = h(M.at.caseOf(fromHex(ME), fromHex(id)));
  assert.equal(await p.engine.registered(id), "no");
  p.act(() => p.state.set(caseOf, new Uint8Array(8)));
  assert.equal(await p.engine.register(id), "checking");
  assert.equal(await p.engine.register(id), "checking");
  assert.equal(p.acts.length, 1, "handed in once");
  p.state.delete(caseOf);
  const work = bytes(vectors.work);
  p.state.set(h(M.at.work(fromHex(id))), work);
  assert.equal(await p.engine.registered(id), "taken");
  work.set(bytes(ME), 0);
  assert.equal(await p.engine.registered(id), "yours");
});

test("rule 2: a price in the seller's money becomes a recommendation, or nothing", async () => {
  const p = phone();
  const table = JSON.parse(read("../chain/prices.json"));
  const before = globalThis.fetch;
  globalThis.fetch = async (url) => ({ ok: true, json: async () => (String(url).includes("prices.json") ? table : { usd: { eur: 0.9 } }) });
  try {
    assert.ok((await p.engine.recommend("DE", "12,50")) > 0);
    assert.equal(await p.engine.recommend("DE", "viel"), null);
    assert.equal(await p.engine.recommend("XX", "12"), null);
  } finally { globalThis.fetch = before; }
});
