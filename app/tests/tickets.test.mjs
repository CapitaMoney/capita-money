// SPDX-License-Identifier: AGPL-3.0-only
// Listening tickets (task 2.76, ADR 0154): the seller's copies and tickets,
// the listener's calls, and the ticket's price that comes off one purchase
// also when something breaks in between. What opens a song, how the time
// runs and what the seller's phone finds is tested where it is done
// (crates/capita-market/tests/tickets.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { RULES } from "../features/market/rules.js";
import { market } from "../features/market/market.js";
import { goods } from "../features/market/goods.js";
import * as M from "../chain/market.js";
import * as C from "../chain/calls.js";
import { fromHex, hex } from "../chain/keys.js";
import { inHold, verified, withoutId } from "./sellers.mjs";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const toml = read("../../rules/alpha.toml");
const vectors = JSON.parse(read("./market-vectors.json"));
const bytes = (text) => fromHex(text.replace(/^0x/, "")), h = (b) => "0x" + hex(b);
const id = (n) => n.toString(16).padStart(2, "0").repeat(32);
const sha = (b) => createHash("sha256").update(b).digest("hex");
const ME = "0a".repeat(32), OTHER = "0b".repeat(32), TICKET = "0c".repeat(32);
const oops = (code, about = "") => Object.assign(new Error(code), { code, about });
const song = (n, more = {}) => ({ hash: id(200 + n), removed: null, offer: { id: id(n), kind: "work", category: 1, title: `Song ${n}`, lang: "de", price: 50, age: 0, work: { id: id(100 + n), bytes: 9 }, listen: null, ticket: null, parts: [], ...more } });
const hour = (more = {}) => ({ hash: id(99), removed: null, offer: { id: id(98), kind: "work", category: 1, title: "An hour", lang: "de", price: 10, ticket: 60, work: { id: id(97), bytes: 9 }, parts: [], ...more } });

/** An own shelf that a change changes, hosts that can be away, a ledger with one sale. */
function phone({ own = [], answers = {}, account = verified(), box = new Map() } = {}) {
  for (const [k, v] of [["isSecureContext", true], ["indexedDB", {}], ["navigator", { locks: {} }]]) Object.defineProperty(globalThis, k, { configurable: true, value: v });
  const w = { state: new Map([[h(C.at.capitaAccount(fromHex(ME))), account]]), acts: [], asked: [], own, given: [], rings: 0, away: false, onAct: () => {}, box };
  const D = {
    current: () => ({ account: ME, audience: "0x" + "ee".repeat(32) }), keyRaw: () => Uint8Array.of(0, 1),
    serviceInfo: async () => ({ chat: { mailbox: { key: "aa".repeat(32), relays: ["https://r"] } } }),
    read: async (at) => w.state.get(h(at)) ?? null, under: async () => [],
    prove: async () => ({ kind: "ed25519", signature: new Uint8Array(64) }),
    act: async (call, title, last) => { await last?.(); w.acts.push(title); await w.onAct(call, title); },
  };
  const at = () => (w.away ? [{ host: "a", code: "net" }] : [{ host: "a", changed: null }]);
  let draft = null;
  const module = {
    own: () => w.own, lookOver: (t) => (/doubt/.test(JSON.parse(t).title) ? { reason: "money", words: "doubt" } : undefined),
    draft: (me, key, change) => { draft = JSON.parse(change); return new Uint8Array(32); },
    publish: () => {
      const put = draft.put.map((offer) => ({ hash: id(1), removed: null, offer: offer.ticket ? { ...offer, work: { id: id(97), bytes: 9 } } : offer }));
      w.own = [...w.own.filter((o) => !draft.end.includes(o.offer.id) && !put.some((p) => p.offer.id === o.offer.id)), ...put];
      w.draft = draft;
      return [{ host: "a", changed: null }];
    },
    ownFile: (item) => { if (w.lost?.includes(item)) throw oops("gone"); return new TextEncoder().encode(`mp3 ${item}`); },
    lock: (item, data) => { assert.equal(sha(data), item); return { work: { id: sha(`locked ${item}`), bytes: data.length } }; },
    give: (item) => { if (!w.away) w.given.push(item); return at(); },
    giveRing: () => { w.rings++; return at(); },
    sync: [], ...answers,
  };
  const MarketPhone = { open: async () => new Proxy({}, { get: (_, name) => (name === "then" ? undefined : async (...a) => {
    w.asked.push([name, ...a]);
    if (!(name in module)) throw oops("app", String(name));
    const v = typeof module[name] === "function" ? await module[name](...a) : module[name];
    return typeof v !== "object" || v instanceof Uint8Array ? v : JSON.stringify(v);
  }) }) };
  w.engine = market({
    D, store: { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) }, rules: { ...RULES, open: true },
    module: async () => ({ MarketPhone, marketCategories: () => "[]", marketLabels: () => "[]" }),
    db: async () => ({ close() {}, entries: async () => [], step: async () => {}, file: async () => null, files: async () => [], keepFiles: async () => {} }),
    lock: async () => () => {}, goods: { stop() {}, listen: async (f) => {
      const text = await f.text();
      if (text.includes(id(6))) throw oops("weak-sound");
      const data = new TextEncoder().encode(text.toUpperCase());
      return { files: [{ role: "listening", sha256: sha(data), data }] };
    } },
    wait: async (check) => { for (let i = 0; i < 3; i++) { const v = await check().catch(() => null); if (v) return v; } return null; },
  });
  return w;
}

test("the values are those of rules/alpha.toml", () => {
  const value = (name) => JSON.parse(toml.match(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = ([^\\n]+)\\n`))[1]);
  const t = RULES.tickets;
  assert.equal(`${t.lengthMinutes} minutes`, value("market.tickets.length"));
  assert.equal(t.price, Math.round(Number(value("market.tickets.price")) * 100));
  assert.equal(`${t.longestMinutes / 60} hours`, value("market.tickets.longest"));
  assert.equal(`${t.offWithinDays} days`, value("market.tickets.off_within"));
  assert.equal(RULES.formats.listen_kbps, value("formats.sound.listen_kbps"));
});

test("copies for listening: made from the works at the hosts, one confirmation for all", async () => {
  const w = phone({ own: [song(1), song(2), song(3, { category: 3 }), song(4, { parts: [id(1), id(2)], work: null }), song(6), song(7)] });
  w.lost = [id(7)];
  const got = await w.engine.prepareListening();
  assert.deepEqual(got.done, [id(1), id(2)]);
  assert.deepEqual(got.left.map((l) => [l.id, l.code]), [[id(6), "weak-sound"], [id(7), "gone"]]);
  assert.deepEqual(w.draft.put.map((o) => [o.id, !!o.listen, o.price, o.work.id]), [[id(1), true, 50, id(101)], [id(2), true, 50, id(102)]]);
  assert.equal(w.given.length, 2);
  assert.deepEqual((await w.engine.listenable()).map((s) => s.ready), [false, false, true, true]);
  // Once more: only what still lacks one.
  w.asked.length = 0;
  await w.engine.prepareListening([id(1), id(2)]);
  assert.ok(!w.asked.some(([n]) => ["draft", "ownFile", "give"].includes(n)));
  await assert.rejects(w.engine.prepareListening([id(3), id(4)]), { code: "field" });
  // Off again.
  await w.engine.endListening([id(1)]);
  assert.deepEqual(w.draft.put.map((o) => [o.id, o.listen]), [[id(1), null]]);
});

test("no host for the copies: a later call brings them without another confirmation", async () => {
  const w = phone({ own: [song(1)] });
  w.away = true;
  const got = await w.engine.prepareListening();
  assert.deepEqual(got.left.map((l) => l.code), ["net"]);
  assert.equal((await w.engine.listenable())[0].ready, false);
  // The app starts anew.
  const later = phone({ own: w.own, box: w.box });
  assert.deepEqual((await later.engine.prepareListening()).done, [id(1)]);
  assert.equal(later.draft, undefined);
  assert.equal((await later.engine.listenable())[0].ready, true);
});

test("a ticket: proposed by the rules, for who has shown an ID, and only with songs", async () => {
  const listen = { id: id(50), bytes: 5 };
  await assert.rejects(phone({ own: [song(1)] }).engine.offerTicket({ title: "x", declared: true }), { code: "ticket", about: "nothing" });
  for (const [account, code] of [[withoutId(), "no-id"], [inHold(), "no-member-yet"]]) {
    await assert.rejects(phone({ own: [song(1, { listen })], account }).engine.offerTicket({ title: "x", declared: true }), { code });
  }
  const w = phone({ own: [song(1, { listen }), song(2, { listen, age: 12 }), song(3, { age: 18 })] });
  assert.deepEqual(w.engine.ticketProposal(), { minutes: 60, price: 10, longest: 1440 });
  await assert.rejects(w.engine.offerTicket({ title: "doubt", declared: true }), { code: "doubt" });
  const got = await w.engine.offerTicket({ title: "An hour", declared: true });
  const [put] = w.draft.put;
  assert.deepEqual([put.id, put.ticket, put.price, put.age, put.category, put.lang, got.ring, w.rings], [got.id, 60, 10, 12, 1, "de", true, 1]);
  // Changed: what is not named stays.
  await w.engine.offerTicket({ id: got.id, price: 25 });
  assert.deepEqual([w.draft.put[0].price, w.draft.put[0].ticket, w.draft.put[0].title], [25, 60, "An hour"]);
  await assert.rejects(w.engine.offerTicket({ id: id(33) }), { code: "gone" });
  // A ticket is no work to bundle, to copy or to put into the corner.
  await assert.rejects(w.engine.pack({ works: [id(1), got.id], title: "x", price: 5 }), { code: "field" });
  await assert.rejects(w.engine.prepareListening([got.id]), { code: "field" });
  // No host took the keys: the next round brings them.
  w.away = true;
  assert.equal((await w.engine.offerTicket({ id: got.id, minutes: 90 })).ring, false);
  w.away = false;
  const before = w.rings;
  await w.engine.round();
  await w.engine.round();
  assert.equal(w.rings, before + 1);
});

const sale = (stage) => { const b = bytes(vectors.purchases[0]); b.set(bytes(ME), 0); b.set(bytes(OTHER), 32); b[137] = M.STAGES.indexOf(stage); return b; };
/** A listener with a ticket (sale 7) and a song to keep; `there`: orders the ledger has. */
function listener(stage) {
  const there = new Set(), KEPT = "0d".repeat(32), found = { seller: OTHER, hash: id(9), offer: song(1).offer };
  const bought = [{ order: TICKET, seller: OTHER, offer: hour().offer }];
  const w = phone({ answers: {
    cost: (seller, hash, way, ticket) => (ticket ? 40 : 50), bought: () => bought, forget: (o) => { bought.splice(bought.findIndex((b) => b.order === o), 1); },
    order: (t) => { const o = JSON.parse(t); if (w.no) throw oops("ticket", w.no); if (!bought.some((b) => b.order === KEPT)) bought.push({ order: KEPT, seller: OTHER, offer: found.offer }); return { seller: OTHER, item: id(1), order: KEPT, amount: o.ticket ? 40 : 50, delivery: "digital" }; },
    stands: (o) => { if (o === TICKET) return { number: 7, stage: w.stage, order: o }; if (!there.has(o)) throw oops("not-bought"); return { number: 8, stage: "waiting", order: o }; },
    deliver: [{ host: "a", changed: null }],
  } });
  w.stage = stage;
  w.state.set(h(M.at.purchase(7)), sale(stage));
  w.onAct = (_, title) => { if (title === "Received") w.state.set(h(M.at.purchase(7)), sale("paid")); else if (!w.lost) there.add(KEPT); };
  return { w, there, found, KEPT, bought };
}

test("keep this song: the ticket is paid out first, then its price comes off", async () => {
  const { w, found, KEPT } = listener("sent");
  assert.equal(await w.engine.keepCost(found, TICKET), 40);
  // Another price than shown: nothing is confirmed, the ticket can still be given back.
  await assert.rejects(w.engine.keep(TICKET, found, { cost: 50 }), { code: "price", about: "40" });
  assert.deepEqual(w.acts, []);
  const got = await w.engine.keep(TICKET, found, { cost: 40 });
  assert.deepEqual([w.acts, got.order, got.told], [["Received", "Buy"], KEPT, true]);
  assert.equal(JSON.parse(w.asked.find(([n]) => n === "order")[1]).ticket, TICKET);
  // Paid out by itself: one confirmation.
  const paid = listener("paid");
  await paid.w.engine.keep(TICKET, paid.found, { cost: 40 });
  assert.deepEqual(paid.w.acts, ["Buy"]);
  for (const [stage, about] of [["waiting", "open"], ["complained", "open"], ["refunded", "refunded"]]) {
    const { w: x, found: f } = listener(stage);
    await assert.rejects(x.engine.keep(TICKET, f, { cost: 40 }), { code: "ticket", about });
    assert.deepEqual(x.acts, []);
  }
});

test("a kept song whose answer got lost is found, never forgotten, never paid twice", async () => {
  const { w, there, found, KEPT, bought } = listener("paid");
  w.lost = true;
  const cut = w.onAct;
  w.onAct = () => { throw new Error("The network did not take it."); };
  await assert.rejects(w.engine.keep(TICKET, found, { cost: 40 }), /did not take it/);
  // Prepared again with the same number while the first may still arrive:
  // whatever goes wrong, the phone keeps it.
  await assert.rejects(w.engine.buy(found, { delivery: "digital", ticket: TICKET, cost: 1 }), { code: "price" });
  assert.ok(bought.some((b) => b.order === KEPT));
  // It did arrive. The module says „used" now; the purchase is found before.
  there.add(KEPT);
  w.no = "used";
  const acts = w.acts.length, got = await w.engine.keep(TICKET, found, { cost: 40 });
  assert.deepEqual([got.order, got.again, got.told, w.acts.length], [KEPT, true, true, acts]);
  // Another song with the same ticket: used.
  await assert.rejects(w.engine.keep(TICKET, { ...found, hash: id(8), offer: song(2).offer }, { cost: 40 }), { code: "ticket", about: "used" });
  w.onAct = cut;
});

test("listening: what the player asks for goes to the module as it is", async () => {
  const w = phone({ answers: { listening: { left: 3600, begun: false, songs: [] }, hear: () => Uint8Array.of(1, 2) } });
  assert.equal((await w.engine.listening(TICKET)).left, 3600);
  assert.deepEqual([...await w.engine.hear(TICKET, id(1))], [1, 2]);
  assert.deepEqual(w.asked.at(-1), ["hear", TICKET, id(1), 0, 1]);
});

test("the worker is asked for the copy with the rules alone", async () => {
  let sent;
  const worker = () => ({ terminate() {}, postMessage(m) { sent = m; this.onmessage({ data: { begun: true } }); this.onmessage({ data: { head: { good: { kind: "sound", facts: [], notes: [], files: [{ role: "listening", bytes: 2 }] } }, files: [Uint8Array.of(7, 8)] } }); } });
  const got = await goods({ worker }).listen(new Blob(["x"]), { rules: { listen_kbps: 96 } });
  assert.deepEqual([sent.head, sent.files.length, [...got.files[0].data]], [{ op: "listen", rules: { listen_kbps: 96 } }, 1, [7, 8]]);
});
