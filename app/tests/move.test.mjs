// SPDX-License-Identifier: AGPL-3.0-only
// What one phone bought, on another one of the same person (task 2.92, ADR
// 0188): the way through the hand-over box, with a box that is as strict as
// the real one (services/issuer/src/relay.rs), and the questions to sellers.
// What is sealed, signed and refused: crates/capita-market/tests/moving.rs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { library } from "../features/market/library.js";
import { moving, PIECE } from "../features/market/move.js";

const id = (n) => n.toString(16).padStart(2, "0").repeat(32);
const oops = (code, about = "") => Object.assign(new Error(code), { code, about });
const song = (n, more = {}) => ({ id: id(n), title: `Song ${n}`, category: 1, lang: "de", work: { id: id(100 + n), bytes: 9 }, parts: [], ticket: null, ...more });
const proof = { kind: "ed25519", signature: new Uint8Array(64) };

function relay() {
  const boxes = new Map(), seen = [];
  return {
    seen, boxes, breaks: 0, lose: 0,
    async put(box, slot, value) {
      if (this.breaks > 0) { this.breaks--; throw new Error("no network"); }
      const word = JSON.stringify(value);
      assert.match(box, /^[0-9a-f]{32}$/); assert.match(slot, /^[a-z]{1,16}$/); assert.ok(word.length <= 4096, `${word.length} letters`);
      const all = boxes.get(box) ?? boxes.set(box, new Map()).get(box);
      assert.ok(all.has(slot) || all.size < 4, "a box has four slots");
      all.set(slot, word); seen.push([box, slot, word]);
    },
    async take(box, slot) { const all = boxes.get(box), word = all?.get(slot); all?.delete(slot); if (word && slot === "b" && this.lose > 0) { this.lose--; return null; } return word === undefined ? null : JSON.parse(word); },
  };
}
/** A phone: its library as in library.test.mjs, and a Rust side that only passes bytes. */
function phone(net, { bought = [], sales = [], rust = {}, clock = { now: 1000 }, patience = 40 } = {}) {
  const box = new Map([["paid", Object.fromEntries(bought.map((b) => [b.order, b.at]))]]), entries = new Map(), asked = [], signed = [];
  const disk = { entries: async () => [...entries], files: async () => [], async step({ put }) { put.forEach(([n, v]) => entries.set(n, v)); }, async keepFiles() {} };
  const module = {
    keysOf: () => ({}), takeKeys: () => ({}),
    bring: () => new Uint8Array(32), brought: () => new Uint8Array(300).fill(7),
    given: () => module.bag, askAgain: () => new Uint8Array(32), askedAgain: () => {}, answerAgain: () => 0, ...rust,
  };
  const ask = async (what, ...a) => { asked.push([what, ...a]); return module[what](...a); };
  const kept = (k, other) => box.get(k) ?? other, keep = (k, v) => box.set(k, v);
  const lib = library({ ask, read: ask, ready: async () => {}, db: () => disk, kept, keep, goods: {}, engine: () => ({ bought: async () => bought, sales: async () => sales }) });
  const wait = async (check, secs, signal) => { for (let i = 0; i < (secs > 8 ? patience : 60); i++) { if (signal?.aborted) throw new DOMException("stopped", "AbortError"); const v = await check(); if (v) return v; await new Promise((r) => setTimeout(r, 1)); } return null; };
  const D = { newBox: () => "ab".repeat(16), put: (...a) => net.put(...a), take: (...a) => net.take(...a), libraryCode: (box, mark) => { net.mark = mark; return JSON.stringify({ box, mark }); }, keyRaw: () => new Uint8Array(33), prove: async (c, title) => { signed.push(title); return proof; } };
  const move = moving({ D, ask, read: ask, kept, keep, me: () => id(1), standing: lib.standing, beside: lib.beside, arrived: lib.arrived, missing: lib.missing, fetchKeys: async () => {}, wait, now: () => clock.now });
  return { box, entries, asked, signed, lib, move, module, bought, clock, D };
}
const buy = (n, offer, at = 500) => ({ order: id(n), seller: id(99), at, offer });

const open = (p) => Object.keys(p.box.get("again")?.left ?? {});
const markOf = async (text) => Buffer.from(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))).toString("hex").slice(0, 32);

test("the purchases go over in pieces, whole and in order, with what the app knew of them", async () => {
  const net = relay();
  const pack = song(9, { parts: [id(21), id(22)], work: null });
  const old = phone(net, { patience: 4000, bought: [buy(2, song(12)), buy(3, pack), buy(4, song(13, { ticket: 60 }))] });
  await old.lib.arrived([{ order: id(3), at: 500 }], { works: { [`${id(3)}-${id(21)}`]: { title: "First", category: 1, lang: "de" } } });
  old.box.set("places", { [`${id(2)}-${id(12)}`]: [33, 900], [`${id(4)}-${id(13)}`]: [5, 900] });
  const bag = new Uint8Array(PIECE * 9 + 5).map((_, i) => i % 251);
  old.module.bag = bag;
  let words;
  old.module.giveBag = (me, key, box, asked, orders, beside) => { assert.equal(asked.length, 300); words = beside; return { challenge: "00".repeat(32), count: JSON.parse(orders).length, left: 0 }; };
  const fresh = phone(net, { patience: 4000 }), said = [];
  fresh.module.takeBag = (me, got) => {
    assert.deepEqual(got, bag);
    fresh.bought.push(...old.bought.slice(0, 2));
    return { came: [{ order: id(2), at: 500, new: true }, { order: id(3), at: 500, new: true }], beside: words };
  };
  let code;
  const coming = fresh.move.calls.fetchFrom({ show: (c) => { code = c; }, tell: (s) => said.push(s) });
  while (!code) await new Promise((r) => setTimeout(r, 1));
  const read = JSON.parse(code);
  assert.match(read.mark, /^[0-9a-f]{32}$/);
  const over = await old.move.calls.handOver(read);
  assert.equal(over.count, 2, "a listening ticket stays");
  assert.deepEqual(old.signed, [], "nothing is given before the person said yes");
  net.breaks = 2; // a short break of the network costs nothing,
  net.lose = 2; // nor does an answer that got lost, and the word with it
  const [came, gave] = await Promise.all([coming, over.give()]);
  assert.deepEqual([came, gave], [{ all: 2, fresh: 2 }, { count: 2, left: 0, done: true }]);
  assert.equal(said.at(-1), 1);
  assert.deepEqual([fresh.signed, old.signed], [["Fetch your purchases"], ["Hand over your purchases"]]);
  assert.deepEqual(fresh.box.get("paid"), { [id(2)]: 500, [id(3)]: 500 });
  assert.deepEqual(fresh.box.get("places"), { [`${id(2)}-${id(12)}`]: [33, 900] });
  assert.equal((await fresh.lib.calls.library(false)).works.find((w) => w.item === id(21)).title, "First");
  assert.ok([...net.boxes.values()].every((b) => b.size === 0), "everything was taken");
});

test("what the other phone's app says is held to what came", async () => {
  const p = phone(relay(), { bought: [buy(2, song(12))] });
  p.box.set("paid", { [id(5)]: -7 });
  p.box.set("places", { [`${id(2)}-${id(12)}`]: [9, 9] });
  const name = `${id(2)}-${id(12)}`, other = `${id(8)}-${id(12)}`;
  for (const bad of [null, 5, "x", { works: null }, { works: { [name]: null, [other]: { title: "No" } }, places: { [name]: [1, 2], [other]: [1, 2] } }, { works: { [name]: { title: "x".repeat(300) } }, places: { [name]: ["a"] } }]) {
    await p.lib.arrived([{ order: id(2), at: 500 }, { order: id(5), at: 7 }], bad ?? undefined);
  }
  assert.equal(p.entries.size, 0);
  assert.deepEqual(p.box.get("places"), { [name]: [9, 9] }, "this phone's own place stays");
  assert.deepEqual(p.box.get("paid"), { [id(5)]: -7, [id(2)]: 500 }, "what was given back stays given back");
});

test("a hand-over that does not come to its end says why, and leaving stops it", async () => {
  const net = relay(), p = phone(net), box = "ab".repeat(16);
  await assert.rejects(p.move.calls.fetchFrom({ show() {} }), { code: "no-answer" });
  await assert.rejects(phone(relay()).move.calls.handOver({ box, mark: "0".repeat(32) }), { code: "no-code" });
  // The service puts a question of its own into the box.
  const swapped = relay();
  await swapped.put(box, "ask", btoa("theirs"));
  await assert.rejects(phone(swapped).move.calls.handOver({ box, mark: await markOf("mine") }), { code: "no-code" });
  for (const pieces of [0, -1, 1.5, 1e9, "3"]) {
    const q = phone(relay());
    await assert.rejects(q.move.calls.fetchFrom({ show: () => q.D.put(box, "head", { pieces }) }), { code: "no-answer" });
  }
  // A piece that never comes.
  const q = phone(relay());
  await assert.rejects(q.move.calls.fetchFrom({ show: () => q.D.put(box, "head", { pieces: 2 }) }), { code: "net" });
  const stop = new AbortController(), r = phone(relay());
  const left = r.move.calls.fetchFrom({ show: () => stop.abort(), signal: stop.signal });
  await assert.rejects(left, (e) => e.name === "AbortError" || e.code === "aborted");
  // Somebody else's phone.
  const s = phone(relay(), { bought: [buy(2, song(12))], rust: { giveBag: () => { throw oops("other-purchase", "person"); } } });
  await s.D.put(box, "ask", btoa("x"));
  await assert.rejects((await s.move.calls.handOver({ box, mark: await markOf("x") })).give(), { code: "not-yours" });
});

test("sellers are asked once for all, and each answer brings its purchase", async () => {
  const sale = (n, more = {}) => ({ mine: "bought", delivery: "digital", stage: "paid", order: id(n), seller: id(90 + n), item: id(50 + n), ...more });
  const there = {}, put = [], no = {};
  const p = phone(relay(), {
    sales: [sale(2), sale(3), sale(4), sale(5, { stage: "refunded" }), sale(6, { mine: "sold" }), sale(7, { delivery: "shipping" })],
    rust: {
      takeAgain: (me, seller, order) => { if (no[order]) throw oops(no[order]); return there[order] ?? null; },
      putAgain: (me, seller, order) => { put.push([seller, order]); return order === id(3) ? [{ code: "net" }] : [{ code: "net" }, {}]; },
    },
  });
  assert.deepEqual(await p.move.calls.lost(), { all: 3, asked: 0 });
  assert.deepEqual(await p.move.calls.askSellers(), { asked: 3 });
  assert.deepEqual(p.signed, ["Ask the sellers for your files"]);
  assert.deepEqual(put, [2, 3, 4].map((n) => [id(90 + n), id(n)]));
  assert.deepEqual(await p.move.calls.lost(), { all: 3, asked: 3 });
  // Told: not again before a day is over. Not told: at the next look.
  put.length = 0;
  await p.move.look();
  assert.deepEqual(put, [[id(93), id(3)]]);
  p.clock.now += 2 * 86_400;
  await p.move.look();
  assert.equal(put.length, 4);
  // One answers, one is forgotten by the ledger, one waits on.
  there[id(2)] = 480; no[id(4)] = "not-bought";
  p.bought.push(buy(2, song(12), 480));
  await p.move.look();
  assert.deepEqual(open(p), [id(3)]);
  assert.deepEqual(p.move.waiting(), [], "the app does not load the module at every look");
  p.clock.now += 3601;
  assert.deepEqual(p.move.waiting(), [id(3)]);
  assert.equal(p.box.get("paid")[id(2)], 480);
  assert.deepEqual(await p.move.calls.lost(), { all: 2, asked: 1 });
  // A ledger that is not there is no no.
  no[id(3)] = "not-now";
  await p.move.look();
  assert.deepEqual(open(p), [id(3)]);
});

test("no host there: said, and the question stays for the next look; sellers look every few minutes", async () => {
  const sales = [{ mine: "bought", delivery: "digital", stage: "paid", order: id(2), seller: id(92), item: id(52) }];
  const p = phone(relay(), { sales, rust: { takeAgain: () => null, putAgain: () => [{ code: "net" }] } });
  await assert.rejects(p.move.calls.askSellers(), { code: "net" });
  assert.deepEqual(open(p), [id(2)]);
  const answers = () => p.asked.filter(([w]) => w === "answerAgain").length;
  await p.move.round(); await p.move.round();
  assert.equal(answers(), 1);
  p.clock.now += 601;
  let many = [5, 5, 2];
  p.module.answerAgain = () => many.shift() ?? 0;
  await p.move.round();
  assert.equal(answers(), 4, "as long as there are more");
  assert.deepEqual(await phone(relay()).move.calls.askSellers(), { asked: 0 });
});

test("another phone has asked since, or the clock is wrong: said, and one can ask again", async () => {
  const sales = [{ mine: "bought", delivery: "digital", stage: "paid", order: id(2), seller: id(92), item: id(52) }];
  let hosts = [{}];
  const p = phone(relay(), { sales, rust: { takeAgain: () => null, putAgain: () => hosts } });
  assert.deepEqual(await p.move.calls.askSellers(), { asked: 1 });
  p.clock.now += 86_401;
  hosts = [{ code: "net" }, {}];
  await p.move.look();
  assert.deepEqual(open(p), [id(2)], "one host has it");
  p.clock.now += 86_401;
  hosts = [{ code: "net" }, { code: "outdated" }];
  await p.move.look();
  assert.deepEqual(await p.move.calls.lost(), { all: 1, asked: 0 });
  await assert.rejects(p.move.calls.askSellers(), { code: "asked-there" });
  hosts = [{ code: "malformed" }];
  await assert.rejects(p.move.calls.askSellers(), { code: "clock" });
  assert.deepEqual(await p.move.calls.lost(), { all: 1, asked: 0 });
});

test("the sizes fit the box of the service, and the largest bag", () => {
  const rust = (file, name) => Number(eval(new RegExp(`${name}: usize = ([\\d *]+);`).exec(readFileSync(new URL(`../../${file}`, import.meta.url), "utf8"))[1]));
  assert.ok(Math.ceil(PIECE / 3) * 4 + 2 <= rust("services/issuer/src/relay.rs", "MAX_WORD"));
  const most = Number(/const MOST = (\d+)/.exec(readFileSync(new URL("../features/market/move.js", import.meta.url), "utf8"))[1]);
  assert.equal(rust("crates/capita-market/src/phone/moving.rs", "AT_ONCE"), 5);
  assert.ok(most * PIECE > rust("crates/capita-market/src/phone/moving.rs", "MAX_BAG") + 4096);
});
