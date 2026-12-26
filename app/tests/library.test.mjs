// SPDX-License-Identifier: AGPL-3.0-only
// The library (task 2.82, ADR 0183): what was bought stays on the phone,
// opens without a network, and goes when it was given back. What opens a
// seller's key is tested where it is done (crates/capita-market,
// tests/files.rs), what a file has in it in tools/formats.
import { test } from "node:test";
import assert from "node:assert/strict";
import { library, FILES } from "../features/market/library.js";
import { save } from "../features/market/save.js";

const id = (n) => n.toString(16).padStart(2, "0").repeat(32);
const oops = (code, about = "") => Object.assign(new Error(code), { code, about });
const NOW = Date.now() / 1000;
const song = (n, more = {}) => ({ id: id(n), title: `Song ${n}`, category: 1, lang: "de", work: { id: id(100 + n), bytes: 9 }, parts: [], ticket: null, ...more });
const buy = (n, offer, at = NOW) => ({ order: id(n), seller: id(99), at, offer });

function store() {
  const entries = new Map(), files = new Map();
  return {
    entries: async () => [...entries], files: async () => [...files.keys()], file: async (n) => files.get(n),
    async step({ put, drop }) { drop.forEach((n) => entries.delete(n)); put.forEach(([n, v]) => entries.set(n, v)); },
    async keepFiles({ put = [], drop = [] }) { if (put.length && this.full) throw new Error("QuotaExceededError"); drop.forEach((n) => files.delete(n)); put.forEach(([n, v]) => files.set(n, v)); },
    all: { entries, files },
  };
}
/** A phone that bought `bought`, seen on the ledger unless `paid` is false; `keys`: order → { item: size }. */
function phone({ bought = [], sales = null, keys = {}, box = new Map(), disk = store(), shelf = [], paid = true } = {}) {
  if (paid && !box.has("paid")) box.set("paid", Object.fromEntries(bought.map((b) => [b.order, b.at])));
  const w = { asked: [], wait: [], box, disk, bought, sales, keys, shelf, ending: "mp3", work: new Uint8Array(9) };
  const module = {
    keysOf: (o) => w.keys[o] ?? {}, onItsWay: () => [1, 2],
    takeKeys: (o) => { if (w.sent?.[o]) w.keys[o] = w.sent[o]; else throw oops("net"); return w.keys[o]; },
    openBought: async (o, i) => { if (w.no) throw w.no; await w.slow; if (!w.keys[o]?.[i]) throw oops("ticket", "waiting"); return w.work; },
    hear: (o, i, at, n) => new Uint8Array(n).fill(at),
  };
  const ask = async (what, ...a) => { w.asked.push([what, ...a]); return module[what](...a); };
  w.lib = library({
    ask, read: ask, unseen: () => w.wait, isFile: async (i) => i !== id(77), ready: async () => {}, db: () => w.disk, pause: 1,
    kept: (k, other) => box.get(k) ?? other, keep: (k, v) => box.set(k, v),
    goods: { inside: async (b) => { w.checked = b.size; if (w.bad) throw oops(w.bad); return { ending: w.ending, title: "In the file", author: "Ada", chapters: [], subtitles: [], hosts: [] }; } },
    engine: () => ({ bought: async () => w.bought, sales: async () => { if (!w.sales) throw oops("not-now"); return w.sales; }, inside: async () => ({ works: w.shelf.map((offer) => ({ offer })) }) }),
  });
  Object.assign(w, w.lib.calls);
  return w;
}
const row = (l) => l.works.map((x) => [x.title, x.here, x.key, x.bytes]);

test("a bought work is fetched once, checked, and then opens without a network", async () => {
  const w = phone({ bought: [buy(1, song(1))], keys: { [id(1)]: { [id(1)]: 9 } } });
  assert.deepEqual(row(await w.library()), [["Song 1", false, true, 9]]);
  const told = [];
  w.slow = new Promise((r) => setTimeout(r, 30));
  // Asked for twice at once: fetched once, and both hear how far it is.
  const [got, too] = await Promise.all([w.openWork(id(1), id(1), (s) => told.push(s)), w.openWork(id(1), id(1))]);
  assert.deepEqual([got.kind, got.mime, got.title, got.author, got.stays, too.blob === got.blob], ["sound", "audio/mpeg", "Song 1", "Ada", true, true]);
  assert.ok(told.includes(0.5) && told.at(-1) === 1);
  assert.equal(w.asked.filter(([n]) => n === "openBought").length, 1);
  w.no = oops("net");
  assert.equal((await w.openWork(id(1), id(1))).title, "Song 1");
  // Another start of the app, no ledger, no hosts.
  const later = phone({ bought: w.bought, disk: w.disk });
  assert.deepEqual(row(await later.library(false)), [["Song 1", true, false, 9]]);
  assert.deepEqual(row(await later.library()), [["Song 1", true, false, 9]]);
  assert.equal((await later.openWork(id(1), id(1))).kind, "sound");
});

test("what the check refuses is not kept and not shown; without room it is shown all the same", async () => {
  const w = phone({ bought: [buy(1, song(1))], keys: { [id(1)]: { [id(1)]: 9 } } });
  w.bad = "damaged";
  await assert.rejects(w.openWork(id(1), id(1)), { code: "damaged" });
  assert.equal(w.disk.all.files.size, 0);
  w.bad = null;
  w.disk.full = true;
  assert.equal((await w.openWork(id(1), id(1))).stays, false);
  assert.equal((await w.library()).works[0].here, false);
});

test("without the key it says so, asks for it first, and the round brings it", async () => {
  const w = phone({ bought: [buy(1, song(1)), buy(2, song(2), NOW - 90 * 86_400), buy(3, song(3, { ticket: 60 })), buy(4, { ...song(4), work: null })] });
  w.sent = { [id(9)]: {} };
  await assert.rejects(w.openWork(id(1), id(1)), { code: "ticket", about: "waiting" });
  w.asked.length = 0;
  w.sent = { [id(1)]: { [id(1)]: 9 } };
  await w.lib.takeKeys();
  await w.lib.takeKeys();
  // Once it has them it asks no more that day; what is long over, tickets and words by hand never.
  assert.deepEqual(w.asked.filter(([n]) => n === "takeKeys").map(([, o]) => o), [id(1)]);
  const l = await w.library();
  assert.deepEqual([l.works.map((x) => x.order), l.tickets.map((x) => x.order)], [[id(1), id(2)], [id(3)]]);
});

test("a package: its works by name, also when the seller has taken them off", async () => {
  const pack = { ...song(50), work: null, title: "Both", parts: [id(1), id(2)] };
  const w = phone({ bought: [buy(7, pack)], keys: { [id(7)]: { [id(1)]: 9 } }, shelf: [song(1)] });
  assert.deepEqual((await w.library()).works.map((x) => [x.title, x.nr, x.from, x.key]), [["Song 1", 1, "Both", true], [null, 2, "Both", false]]);
  w.shelf = [];
  assert.equal((await w.library()).works[0].title, "Song 1");
  await w.openWork(id(7), id(1));
  assert.deepEqual(await w.has([id(1), id(2), id(3)]), [id(1), id(2)]);
});

test("given back: gone from the list and from the phone; bought elsewhere: counted", async () => {
  const w = phone({ bought: [buy(1, song(1)), buy(2, song(2))], keys: { [id(1)]: { [id(1)]: 9 }, [id(2)]: { [id(2)]: 9 } } });
  await w.openWork(id(1), id(1));
  await w.openWork(id(2), id(2));
  const s = (n, stage, more = {}) => ({ order: id(n), mine: "bought", delivery: "digital", stage, ...more });
  w.sales = [s(1, "refunded"), s(2, "paid"), s(3, "paid"), s(4, "refunded"), s(5, "paid", { delivery: "shipping" }), s(6, "paid", { mine: "sold" }), s(7, "paid", { item: id(77) })];
  const l = await w.library();
  assert.deepEqual([l.works.map((x) => x.title), l.elsewhere], [["Song 2"], 1]);
  assert.deepEqual([...w.disk.all.files.keys()], [`${FILES}${id(2)}-${id(2)}`]);
  assert.deepEqual(await w.has([id(1), id(2)]), [id(2)]);
});

test("off this phone: the file goes, its name and key stay", async () => {
  const w = phone({ bought: [buy(1, song(1))], keys: { [id(1)]: { [id(1)]: 9 } } });
  await w.openWork(id(1), id(1));
  await w.offPhone(id(1), id(1));
  assert.deepEqual(row(await w.library()), [["Song 1", false, true, 9]]);
  assert.equal((await w.openWork(id(1), id(1))).stays, true);
});

test("the phone belongs to another account meanwhile: nothing of the first one gets into its store", async () => {
  const w = phone({ bought: [buy(1, song(1))], keys: { [id(1)]: { [id(1)]: 9 } } });
  let go; w.slow = new Promise((r) => { go = r; });
  const opening = w.openWork(id(1), id(1)), other = store();
  await new Promise((r) => setTimeout(r, 5));
  w.disk = other;
  go();
  await assert.rejects(opening, { code: "other-account" });
  assert.equal(other.all.files.size + other.all.entries.size, 0);
});

test("a song of a ticket comes in pieces, is checked as a whole, and is not kept", async () => {
  const w = phone(), found = { hash: id(8), offer: song(1), pieces: 6 };
  const got = await w.song(id(3), found);
  assert.deepEqual(w.asked.map(([, , , at, n]) => [at, n]), [[0, 4], [4, 2]]);
  assert.deepEqual([w.checked, got.kind, got.stays, w.disk.all.files.size], [6, "sound", false, 0]);
  w.ending = "svg";
  await assert.rejects(w.song(id(3), found), { code: "other-kind" });
});

test("where somebody stopped is kept, for the newest 300 works", () => {
  const box = new Map(), w = phone({ box });
  w.setPlace(id(1), id(1), 61.4);
  assert.equal(w.placeIn(id(1), id(1)), 61);
  w.setPlace(id(1), id(1), 0);
  assert.equal(w.placeIn(id(1), id(1)), 0);
  for (let n = 0; n < 320; n++) w.setPlace(String(n), "x", 5);
  assert.equal(Object.keys(box.get("places")).length, 300);
});

test("a copy: downloaded as mere bytes, handed to Android in pieces, shared on an iPhone", async () => {
  const blob = new Blob([new Uint8Array(400_000).fill(7)], { type: "image/svg+xml" }), made = [], real = [URL.createObjectURL, setTimeout];
  URL.createObjectURL = (b) => { made.push(b.type); return "blob:x"; };
  try {
    const a = { click() { this.clicked = true; } };
    assert.equal(await save(blob, "a.svg", { doc: { createElement: () => a } }), "asked");
    assert.deepEqual([a.download, a.clicked, made], ["a.svg", true, ["application/octet-stream"]]);
  } finally { [URL.createObjectURL] = real; }
  const got = [], P = { saveFile: async () => ({ chosen: P.yes }), savePiece: async ({ data }) => { if (P.no) throw new Error("full"); got.push(Buffer.from(data, "base64")); }, saveEnd: async (x) => { P.end = x; } };
  const android = { shell: { getPlatform: () => "android", Plugins: { CapitaPhone: P } } };
  assert.equal(await save(blob, "a.svg", android), "stopped");
  P.yes = true;
  assert.equal(await save(blob, "a.svg", android), "saved");
  assert.deepEqual([got.length, Buffer.concat(got).equals(Buffer.alloc(400_000, 7)), P.end], [2, true, { whole: true }]);
  P.no = true;
  await assert.rejects(save(blob, "a.svg", android));
  assert.deepEqual(P.end, { whole: false });
  const ios = (share) => ({ shell: { getPlatform: () => "ios" }, nav: { share } });
  assert.equal(await save(blob, "a.svg", ios(async ({ files: [f] }) => { assert.equal(f.name, "a.svg"); })), "asked");
  assert.equal(await save(blob, "a.svg", ios(async () => { throw Object.assign(new Error(), { name: "AbortError" }); })), "stopped");
});

test("a song kept again after a refund has the number of the first one, and is not taken for it", async () => {
  const w = phone({ bought: [buy(1, song(1), NOW - 90)], keys: { [id(1)]: { [id(1)]: 9 } } });
  const s = (stage, item) => ({ order: id(1), mine: "bought", delivery: "digital", item, stage });
  w.sales = [s("refunded", id(1))];
  assert.equal((await w.library()).works.length, 0);
  // Asked for again: not paid yet, then paid.
  w.bought = [buy(1, song(2))];
  w.wait = [id(1)];
  assert.equal((await w.library()).works.length, 0);
  w.wait = [];
  w.sales = [s("sent", id(2)), s("refunded", id(1))];
  w.keys = { [id(1)]: { [id(2)]: 9 } };
  assert.deepEqual(row(await w.library()), [["Song 2", false, true, 9]]);
  await w.openWork(id(1), id(2));
  assert.equal((await w.library()).works[0].here, true);
  assert.deepEqual(await w.has([id(2)]), [id(2)]);
});

test("given back stays given back when the ledger has forgotten the sale", async () => {
  const w = phone({ bought: [buy(1, song(1))], keys: { [id(1)]: { [id(1)]: 9 } } });
  await w.openWork(id(1), id(1));
  w.sales = [{ order: id(1), mine: "bought", delivery: "digital", stage: "refunded" }];
  // Nobody opened the library: the round notices it.
  await w.lib.takeKeys();
  assert.equal(w.disk.all.files.size, 0);
  w.sales = [];
  assert.deepEqual([(await w.library()).works.length, await w.has([id(1)])], [0, []]);
  await assert.rejects(w.openWork(id(1), id(1)), { code: "ticket", about: "refunded" });
});

test("a purchase that was stopped before it was paid stands nowhere", async () => {
  const w = phone({ bought: [buy(1, song(1))], paid: false });
  w.wait = [id(1)];
  w.sales = [];
  await w.lib.takeKeys();
  assert.deepEqual([(await w.library()).works.length, (await w.library(false)).works.length, await w.has([id(1)]), w.asked.some(([n]) => n === "takeKeys")], [0, 0, [], false]);
  // Another purchase went through, and this one is known not to have: still nowhere.
  w.wait = [];
  assert.deepEqual([(await w.library()).works.length, await w.has([id(1)]), w.lib.lacks()], [0, [], []]);
  // It was paid after all, only the answer got lost: the look what is new knows whom to ask for.
  w.wait = [id(1)];
  assert.deepEqual(w.lib.lacks(), [id(1)]);
  w.sales = [{ order: id(1), mine: "bought", delivery: "digital", stage: "waiting" }];
  assert.equal((await w.library()).works.length, 1);
  // It stays, without a network and when the ledger has forgotten the sale.
  assert.equal((await w.library(false)).works.length, 1);
  w.sales = [];
  assert.deepEqual([(await w.library()).works.length, await w.has([id(1)])], [1, [id(1)]]);
});

test("a key that is still to come is known without opening the market", async () => {
  const w = phone({ bought: [buy(1, song(1))], paid: false });
  await w.lib.paid(id(1));
  assert.deepEqual(w.lib.lacks(), [id(1)]);
  await w.lib.takeKeys();
  assert.deepEqual(w.box.get("lacks"), [id(1)]);
  w.sent = { [id(1)]: { [id(1)]: 9 } };
  await w.lib.takeKeys();
  assert.deepEqual(w.box.get("lacks"), []);
});
